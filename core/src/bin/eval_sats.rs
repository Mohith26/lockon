//! eval_sats: satellite-finder tests on REAL night-sky photographs.
//! Truth attitude per photo comes from eval/ref/NNN.json (astrometry.net, self-validated) via our own
//! star ID re-solve (must agree with the reference). Tests:
//!   inject  - injection-recovery of a satellite PSF/streak at real star brightness levels
//!   null    - no satellite: does the finder + motion gate lock onto a star / planet / noise?
//!   seq     - multi-frame sequences (4-15 fps): satellite moving 0.3-1.5 deg/s at a constant offset from its
//!             prediction, through the same finder + MotionGate code the engine uses
//!   photos  - hand-labelled real satellite trails (eval/labels_sats.json)
use lockon_core::catalog::Catalog;
use lockon_core::detect::{self, Blob, DetectParams};
use lockon_core::finder::{candidates, find_target, gate_tol_deg, Acquirer, FindParams};
use lockon_core::mathx::*;
use lockon_core::sim::{read_pgm, Rng};
use lockon_core::solve::{self, Cam, SolveParams};
use serde_json::{json, Value};
use std::path::PathBuf;

fn root() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..") }
fn eval_dir() -> PathBuf { std::env::var("LOCKON_EVAL").map(PathBuf::from).unwrap_or(root().join("eval")) }
fn radec(ra: f64, dec: f64) -> V3 { let (a, d) = (ra * D2R, dec * D2R); V3::new(d.cos() * a.cos(), d.cos() * a.sin(), d.sin()) }
fn att_from_bore(b: &V3, roll: f64) -> M3 {
    let up = if b.z.abs() > 0.95 { V3::new(1.0, 0.0, 0.0) } else { V3::new(0.0, 0.0, 1.0) };
    let x = b.cross(&up).normalize(); let y = b.cross(&x);
    M3::from_columns(&[x, y, *b]) * axis_angle(&V3::new(0.0, 0.0, 1.0), roll)
}
fn perturb(b: &V3, deg: f64, rng: &mut Rng) -> V3 {
    let t = if b.z.abs() < 0.9 { V3::new(0.0, 0.0, 1.0) } else { V3::new(1.0, 0.0, 0.0) };
    let p1 = b.cross(&t).normalize(); let p2 = b.cross(&p1);
    let phi = rng.uniform() * 2.0 * std::f64::consts::PI;
    axis_angle(&(p1 * phi.cos() + p2 * phi.sin()), deg * D2R) * b
}
/// add fresh gaussian read/shot noise (the photo already contains one noise realisation; this models the next frame)
fn add_noise(img: &mut [u8], sigma: f64, rng: &mut Rng) {
    for p in img.iter_mut() {
        *p = (*p as f64 + sigma * 0.7 * rng.gauss()).round().clamp(0.0, 255.0) as u8;
    }
}
fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() { return f64::NAN; }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * p).round() as usize]
}
pub fn add_streak(img: &mut [u8], w: usize, h: usize, cx: f64, cy: f64, len: f64, theta: f64, flux: f64, sigma: f64) {
    let n = (len.max(1.0) * 2.0).ceil() as usize + 1;
    let r = (3.5 * sigma).ceil() as i64;
    let mut acc: std::collections::HashMap<usize, f64> = std::collections::HashMap::new();
    for k in 0..n {
        let f = if n == 1 { 0.0 } else { k as f64 / (n - 1) as f64 - 0.5 };
        let (u, v) = (cx + f * len * theta.cos(), cy + f * len * theta.sin());
        let norm = flux / n as f64 / (2.0 * std::f64::consts::PI * sigma * sigma);
        for y in (v.round() as i64 - r)..=(v.round() as i64 + r) {
            for x in (u.round() as i64 - r)..=(u.round() as i64 + r) {
                if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 { continue; }
                let (dx, dy) = (x as f64 - u, y as f64 - v);
                *acc.entry(y as usize * w + x as usize).or_insert(0.0) += norm * (-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp();
            }
        }
    }
    for (i, a) in acc { img[i] = (img[i] as f64 + a).round().min(255.0) as u8; }
}

/// local (along, cross) basis at `dir` for motion `mv` (unit, perpendicular)
fn offsets(o: &V3, pred: &V3, mv: &V3) -> (f64, f64) {
    let c = pred.cross(mv);
    let dv = o - pred;
    (dv.dot(mv) * R2D, dv.dot(&c) * R2D)
}
/// rotate `d` by `deg` along unit direction `mv` (great circle)
fn advance(d: &V3, mv: &V3, deg: f64) -> (V3, V3) {
    let ax = d.cross(mv).normalize();
    let r = axis_angle(&ax, deg * D2R);
    (r * d, r * mv)
}

struct Ctx { refs: Vec<V3>, mags: Vec<f32>, bright: Vec<V3>, dp: DetectParams, sp: SolveParams }

/// same as engine Config::gate_px_span_factor (camera-fixed artifact check); env PX_SPAN overrides
static PX_SPAN_FACTOR_DEFAULT: f64 = 1.5;
#[allow(non_snake_case)]
fn PX_SPAN() -> f64 { std::env::var("PX_SPAN").ok().and_then(|x| x.parse().ok()).unwrap_or(PX_SPAN_FACTOR_DEFAULT) }

fn main() {
    let which: String = std::env::args().nth(1).unwrap_or("all".into());
    let cat = Catalog::from_bytes(&std::fs::read(root().join("data/catalog.bin")).unwrap());
    let refs: Vec<V3> = cat.stars.iter().map(|s| s.v_j2000).collect();
    let mags: Vec<f32> = cat.stars.iter().map(|s| s.mag).collect();
    let bright: Vec<V3> = refs.iter().zip(mags.iter()).take_while(|(_, m)| **m <= 6.5).map(|(v, _)| *v).collect();
    let cx = Ctx { refs, mags, bright, dp: DetectParams { max_blobs: std::env::var("MAX_BLOBS").ok().and_then(|x| x.parse().ok()).unwrap_or(DetectParams::default().max_blobs), ..DetectParams::default() }, sp: SolveParams { min_el_deg: -90.0, ..SolveParams::default() } };
    let mut rng = Rng::new(20261217);
    let mut out = json!({});
    if which == "merge" {
        let mut imgs = Vec::new();
        let mut photos = Value::Null;
        for f in std::env::args().skip(2) {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
            imgs.extend(v["images"].as_array().cloned().unwrap_or_default());
            if !v["photos"].is_null() { photos = v["photos"].clone(); }
        }
        out["images"] = Value::Array(imgs);
        out["photos"] = photos;
        summarize(&out);
        std::fs::write(eval_dir().join("results_sats.json"), serde_json::to_string(&out).unwrap()).unwrap();
        return;
    }
    if which == "all" || which == "inject" || which == "null" || which == "seq" {
        let mut names: Vec<_> = std::fs::read_dir(eval_dir().join("ref")).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        names.sort();
        let mut per = Vec::new();
        let shard: Option<(usize, usize)> = std::env::var("SHARD").ok().and_then(|x| { let v: Vec<usize> = x.split('/').filter_map(|y| y.parse().ok()).collect(); if v.len() == 2 { Some((v[0], v[1])) } else { None } });
        for (pi, p) in names.into_iter().enumerate() {
            if let Some((k, n)) = shard { if pi % n != k { continue; } }
            let Ok(r) = serde_json::from_str::<Value>(&std::fs::read_to_string(&p).unwrap()) else { continue };
            let acc = r["accepted"].as_bool().unwrap_or(r["accepted"].as_f64().unwrap_or(0.0) > 0.0); if !acc { continue; }
            if let Some(v) = run_image(&r, &cx, &mut rng, &which) { per.push(v); }
        }
        out["images"] = Value::Array(per);
    }
    if which == "all" || which == "photos" {
        out["photos"] = photos(&cx);
    }
    summarize(&out);
    let f = match std::env::var("OUT") { Ok(o) => PathBuf::from(o), Err(_) => eval_dir().join("results_sats.json") };
    std::fs::write(&f, serde_json::to_string(&out).unwrap()).unwrap();
    eprintln!("wrote {}", f.display());
}

fn run_image(r: &Value, cx: &Ctx, rng: &mut Rng, which: &str) -> Option<Value> {
    let id = r["id"].as_str()?.to_string();
    let (w, h, img) = read_pgm(&eval_dir().join(format!("frames/{id}.pgm")))?;
    let (blobs, st) = detect::detect(&img, w, h, w, &cx.dp);
    let scale = r["scale_deg_px"].as_f64()?;
    let fx = R2D / scale;
    let bore = radec(r["ra"].as_f64()?, r["dec"].as_f64()?);
    // truth attitude: our solver from a 5 deg prior, accepted only if it agrees with the reference
    let cam0 = Cam { fx, fy: fx, cx: w as f64 / 2.0, cy: h as f64 / 2.0, w: w as f64, h: h as f64, k1: 0.0 };
    let mut att = None;
    for _ in 0..4 {
        let prior = att_from_bore(&perturb(&bore, 5.0, rng), rng.uniform() * 6.28);
        if let Some(s) = solve::lost_in_space(&blobs, &cam0, &cx.refs, &cx.mags, &prior, &SolveParams { prior_radius_deg: 15.0, ..cx.sp.clone() }) {
            if ang(&(s.r * V3::new(0.0, 0.0, 1.0)), &bore) * R2D < (3.0 * scale).max(0.1) { att = Some((s.r, s.k1)); break; }
        }
    }
    let Some((att, k1)) = att else { println!("{id}: no agreeing star solution, skipped"); return None };
    let cam = Cam { k1, ..cam0 };
    let sol = solve::track(&blobs, &cam, &cx.refs, &cx.mags, &att, &cx.sp)?;
    let matched: Vec<usize> = sol.matches.iter().map(|m| m.0).collect();
    let mut fl: Vec<f64> = matched.iter().map(|&b| blobs[b].flux).collect();
    let mut fw: Vec<f64> = matched.iter().map(|&b| blobs[b].fwhm).collect();
    let sigma = (pct(&mut fw, 0.5) / 2.3548).clamp(0.6, 4.0);
    let levels = [("faint_p10", pct(&mut fl.clone(), 0.10)), ("median", pct(&mut fl.clone(), 0.5)), ("bright_p90", pct(&mut fl, 0.9))];
    let tol = gate_tol_deg(&cam);
    let track_r: f64 = std::env::var("TRACK_R").ok().and_then(|x| x.parse().ok()).unwrap_or((2.5 * tol).max(0.12));
    let fp = FindParams { radius_deg: 2.5, star_exclusion_deg: 0.12 };
    let mut res = json!({"id": id, "w": w, "h": h, "scale_deg_px": scale, "n_blobs": blobs.len(), "n_matched": matched.len(), "noise": st.noise, "background": st.background,
        "psf_sigma": sigma, "levels": levels.iter().map(|(n, f)| json!([n, f])).collect::<Vec<_>>(), "gate_tol_deg": tol});
    // ---------- injection-recovery (single frame)
    if which == "all" || which == "inject" {
        let mut inj = Vec::new();
        for (lvl, flux) in levels.iter() {
            if !flux.is_finite() { continue; }
            for &len in &[0.0, 8.0, 20.0, 40.0] {
                for &perr_max in &[1.5, 3.0] {
                    for _ in 0..4 {
                        let (mut px, mut py);
                        let mut tries = 0;
                        loop {
                            px = w as f64 * (0.08 + 0.84 * rng.uniform()); py = h as f64 * (0.08 + 0.84 * rng.uniform());
                            tries += 1;
                            if tries > 50 || !blobs.iter().any(|b| (b.px - px).hypot(b.py - py) < 10.0) { break; }
                        }
                        let theta = rng.uniform() * std::f64::consts::PI;
                        let mut im2 = img.clone();
                        add_streak(&mut im2, w, h, px, py, len, theta, *flux, sigma);
                        let (b2, _) = detect::detect(&im2, w, h, w, &cx.dp);
                        let m2: Vec<usize> = solve::track(&b2, &cam, &cx.refs, &cx.mags, &att, &cx.sp).map(|s| s.matches.iter().map(|m| m.0).collect()).unwrap_or_default();
                        let truth = att * cam.ray(px, py);
                        let perr = perr_max * rng.uniform();
                        let exp = perturb(&truth, perr, rng);
                        let mut mv = att * V3::new(theta.cos(), theta.sin(), 0.0);
                        mv -= truth * mv.dot(&truth);
                        let mv = if len > 0.0 { mv.normalize() } else { V3::zeros() };
                        let detected = b2.iter().any(|b| (b.px - px).hypot(b.py - py) < 3.0 + len / 2.0);
                        // the satellite must lie within the search radius for "recovered" to be possible
                        let in_radius = perr <= fp.radius_deg;
                        let pick = find_target(&b2, &cam, &att, &exp, &mv, &m2, &cx.bright, &fp);
                        let outcome = match pick {
                            Some(i) if (b2[i].px - px).hypot(b2[i].py - py) < 3.0 + len / 2.0 => "recovered",
                            Some(_) => "wrong_pick",
                            None if detected => "detected_not_picked",
                            None => "not_detected",
                        };
                        inj.push(json!({"level": lvl, "len_px": len, "perr_max": perr_max, "pred_err_deg": perr, "in_radius": in_radius, "outcome": outcome}));
                    }
                }
            }
        }
        res["inject"] = Value::Array(inj);
    }
    // ---------- null + seq: multi-frame finder + gate (static background: stars do not move between frames)
    if which == "all" || which == "null" || which == "seq" {
        let mut nulls = Vec::new();
        let mut seqs = Vec::new();
        // decoy targets: unmatched bright blobs (planets/uncatalogued/noise) and matched stars
        let unmatched: Vec<usize> = (0..blobs.len()).filter(|i| !matched.contains(i)).take(30).collect();
        let n_null: usize = std::env::var("N_NULL").ok().and_then(|x| x.parse().ok()).unwrap_or(12);
        for k in 0..n_null {
            for &fps in &[4.0, 15.0] {
                let rate = 0.3 + 1.2 * rng.uniform();
                // prediction start: random, near an unmatched blob, or near a matched star
                let (u0, v0, kind) = match k % 3 {
                    0 => (w as f64 * (0.15 + 0.7 * rng.uniform()), h as f64 * (0.15 + 0.7 * rng.uniform()), "random"),
                    1 if !unmatched.is_empty() => { let b = &blobs[unmatched[(rng.next_u64() as usize) % unmatched.len()]]; (b.px, b.py, "near_unmatched_blob") }
                    _ => { let b = &blobs[matched[(rng.next_u64() as usize) % matched.len()]]; (b.px, b.py, "near_star") }
                };
                let theta = rng.uniform() * std::f64::consts::PI * 2.0;
                let mut p = att * cam.ray(u0, v0);
                // start the prediction up to 1.5 deg *before* the decoy so it slides across it
                let mut mv0 = att * V3::new(theta.cos(), theta.sin(), 0.0);
                mv0 = (mv0 - p * mv0.dot(&p)).normalize();
                let (p1, m1) = advance(&p, &mv0, -1.5 * rng.uniform());
                p = p1; let mut mv = m1;
                let (mut acq, mut acq_ng, mut picks, mut locked_at, mut locked_ng) = (Acquirer::default(), Acquirer::default(), 0, None::<f64>, false);
                let dt = 1.0 / fps;
                let n = (4.0 * fps) as usize;
                for i in 0..n {
                    // fresh sensor noise each frame (detections flicker, centroids jitter) + 0.02 deg attitude error
                    let mut im2 = img.clone();
                    add_noise(&mut im2, st.noise.max(1.0), rng);
                    let (blobs, _) = detect::detect(&im2, w, h, w, &cx.dp);
                    let att = axis_angle(&perturb(&V3::new(0.0, 0.0, 1.0), 90.0, rng), 0.02 * D2R) * att;
                    let matched: Vec<usize> = solve::track(&blobs, &cam, &cx.refs, &cx.mags, &att, &cx.sp).map(|s| s.matches.iter().map(|m| m.0).collect()).unwrap_or_default();
                    let n_reg = blobs.len();
                    let blobs = with_streaks(blobs, &im2, w, h, &cam, &att, &p, &mv, fp.radius_deg, rate * (dt * 0.9_f64).min(0.25));
                    let all_dirs: Vec<V3> = blobs.iter().map(|b| att * cam.ray(b.px, b.py)).collect();
                    let cands = candidates(&blobs, &cam, &att, &p, &matched, &cx.bright, &fp);
                    if !cands.is_empty() { picks += 1; }
                    let offs: Vec<(usize, f64, f64, V3)> = cands.iter().map(|&bi| { let o = att * cam.ray(blobs[bi].px, blobs[bi].py); let (a, c) = offsets(&o, &p, &mv); (bi, a, c, o) }).collect();
                    // ungated baseline: lock on the 2nd frame with any candidate (pre-gate engine behaviour)
                    if acq_ng.update(&offs, &[], &p, 1e9, 0.0, 3).is_some() { locked_ng = true; }
                    if locked_at.is_none() {
                        acq.cand_px = cands.iter().map(|&bi| (blobs[bi].px, blobs[bi].py)).collect();
                        acq.cand_seed = cands.iter().map(|&bi| bi < n_reg).collect();
                        acq.streak_deg = if std::env::var("NO_STREAK").is_ok() { 0.0 } else { rate * (dt * 0.9_f64).min(0.25) };
                        acq.min_px_span = PX_SPAN() * tol / scale;
                        if acq.update(&offs, &all_dirs, &p, tol, 2.0, 3).is_some() { locked_at = Some(i as f64 * dt); }
                    }
                    let (pn, mn) = advance(&p, &mv, rate * dt); p = pn; mv = mn;
                }
                // ungated (old engine: 2 consecutive hits) false-lock: any two consecutive frames with a pick
                nulls.push(json!({"kind": kind, "fps": fps, "rate": rate, "frames_with_pick": picks, "false_lock_gated": locked_at.is_some(), "lock_t": locked_at, "false_lock_ungated": locked_ng}));
            }
        }
        res["null"] = Value::Array(nulls);
        // true-satellite sequences on this background

        let n_seq: usize = std::env::var("N_SEQ").ok().and_then(|x| x.parse().ok()).unwrap_or(6);
        for k in 0..n_seq {
            let fps: f64 = [4.0, 8.0, 15.0][k % 3];
            let (lvl_name, fl_med) = levels[(k / 3) % 3];
            let rate = 0.3 + 1.2 * rng.uniform();
            let dt = 1.0 / fps;
            let exposure: f64 = (dt * 0.9_f64).min(0.25);
            let theta = rng.uniform() * std::f64::consts::PI * 2.0;
            let (u0, v0) = (w as f64 * (0.3 + 0.4 * rng.uniform()), h as f64 * (0.3 + 0.4 * rng.uniform()));
            let mut sat = att * cam.ray(u0, v0);
            let mut mv = att * V3::new(theta.cos(), theta.sin(), 0.0);
            mv = (mv - sat * mv.dot(&sat)).normalize();
            // constant prediction error (orbit/clock): along + cross, up to 1.5 deg
            let (pa, pc) = ((rng.uniform() - 0.5) * 2.0, (rng.uniform() - 0.5) * 2.0);
            let n = (8.0 * fps) as usize;
            let (mut acq, mut lock_t, mut tracked, mut errs, mut wrong) = (Acquirer::default(), None::<f64>, 0, Vec::new(), 0);
            let mut offset: Option<(f64, f64)> = None;
            let mut ohist: Vec<(f64, f64, f64)> = Vec::new();
            let mut drops = 0usize;
            let mut frames_after = 0usize;
            let noise = st.noise.max(1.0);
            for i in 0..n {
                // attitude jitter 0.02 deg
                let jit = axis_angle(&perturb(&V3::new(0.0, 0.0, 1.0), 90.0, rng), 0.02 * D2R);
                let att_f = jit * att;
                let pred = (sat - mv * (pa * D2R) - sat.cross(&mv) * (pc * D2R)).normalize();
                let sc = att_f.transpose() * sat;
                let Some((su, sv)) = cam.project(&sc) else { break };
                if !cam.in_image(su, sv, 10.0) { break; }
                let mc = att_f.transpose() * mv;
                let len = rate * exposure / scale;
                let mut im2 = img.clone();
                add_noise(&mut im2, noise, rng);
                add_streak(&mut im2, w, h, su, sv, len, mc.y.atan2(mc.x), fl_med, sigma);
                let (b2, _) = detect::detect(&im2, w, h, w, &cx.dp);
                let s2 = solve::track(&b2, &cam, &cx.refs, &cx.mags, &att_f, &cx.sp);
                let a2 = s2.as_ref().map(|s| s.r).unwrap_or(att_f);
                let m2: Vec<usize> = s2.as_ref().map(|s| s.matches.iter().map(|m| m.0).collect()).unwrap_or_default();
                let n_reg = b2.len();
                let b2 = with_streaks(b2, &im2, w, h, &cam, &a2, &pred, &mv, fp.radius_deg, rate * exposure);
                let exp = match (lock_t.is_some(), offset) { (true, Some((a, c))) => (pred + mv * (a * D2R) + pred.cross(&mv) * (c * D2R)).normalize(), _ => pred };
                if lock_t.is_some() && offset.is_none() { frames_after += 1; }
                if lock_t.is_none() || offset.is_none() {
                    let cands = candidates(&b2, &cam, &a2, &pred, &m2, &cx.bright, &fp);
                    let offs: Vec<(usize, f64, f64, V3)> = cands.iter().map(|&bi| { let o = a2 * cam.ray(b2[bi].px, b2[bi].py); let (a, c) = offsets(&o, &pred, &mv); (bi, a, c, o) }).collect();
                    let all_dirs: Vec<V3> = b2.iter().map(|b| a2 * cam.ray(b.px, b.py)).collect();
                    acq.cand_px = cands.iter().map(|&bi| (b2[bi].px, b2[bi].py)).collect();
                    acq.cand_seed = cands.iter().map(|&bi| bi < n_reg).collect();
                    acq.streak_deg = if std::env::var("NO_STREAK").is_ok() { 0.0 } else { rate * exposure };
                    acq.min_px_span = PX_SPAN() * tol / scale;
                    let upd = acq.update(&offs, &all_dirs, &pred, tol, 2.0, 3);
                    if std::env::var("DBG_SEQ").ok().and_then(|x| x.parse::<usize>().ok()) == Some(k) {
                        let near = b2.iter().enumerate().map(|(j, b)| (j, (b.px - su).hypot(b.py - sv))).min_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
                        let (nj, nd) = near.unwrap_or((usize::MAX, 1e9));
                        let ci = cands.iter().position(|&c| c == nj);
                        eprintln!("f{i:>3} len {len:5.1}px nearest blob {nd:6.1}px flux {:7.0} elong {:4.2} matched_as_star {} cand {:?} static {:?} ncands {} lock {:?}",
                            if nj < b2.len() { b2[nj].flux } else { 0.0 }, if nj < b2.len() { b2[nj].elong } else { 0.0 }, m2.contains(&nj), ci, ci.map(|c| acq.last_static[c]), cands.len(), upd.map(|u| u.0));
                    }
                    if let Some((bi, _, _)) = upd {
                        let ok = (b2[bi].px - su).hypot(b2[bi].py - sv) < 3.0 + len / 2.0;
                        if lock_t.is_none() { lock_t = Some(i as f64 * dt); }
                        let (a, c) = offsets(&(a2 * cam.ray(b2[bi].px, b2[bi].py)), &pred, &mv);
                        offset = Some((a, c));
                        ohist.clear();
                        acq = Acquirer::default();
                        if !ok { wrong += 1; }
                    }
                } else {
                    frames_after += 1;
                    let fpp = FindParams { radius_deg: track_r, ..fp.clone() };
                    let pick = find_target(&b2[..n_reg], &cam, &a2, &exp, &mv, &m2, &cx.bright, &fpp).or_else(|| find_target(&b2, &cam, &a2, &exp, &mv, &m2, &cx.bright, &fpp));
                    if let Some(bi) = pick {
                        let ok = (b2[bi].px - su).hypot(b2[bi].py - sv) < 3.0 + len / 2.0;
                        let (a, c) = offsets(&(a2 * cam.ray(b2[bi].px, b2[bi].py)), &pred, &mv);
                        tracked += 1;
                        if !ok { wrong += 1; }
                        if !ok && std::env::var("DBG_WRONG").is_ok() {
                            let near = b2.iter().map(|b| (b.px - su).hypot(b.py - sv)).fold(1e9, f64::min);
                            eprintln!("WRONG k{k} f{i} lvl {lvl_name} len {len:.1} picked d={:.1}px tbd={} flux {:.0} | nearest blob to truth {:.1}px | exp-truth {:.3} deg",
                                (b2[bi].px - su).hypot(b2[bi].py - sv), b2[bi].fwhm == 2.0 && b2[bi].area > 3, b2[bi].flux, near, ang(&exp, &sat) * R2D);
                        }
                        let o = offset.unwrap();
                        offset = Some((0.6 * o.0 + 0.4 * a, 0.6 * o.1 + 0.4 * c));
                        // engine-equivalent drift check: a locked fixed object's offset slides at the predicted rate
                        ohist.push((i as f64 * dt, a, c));
                        if let Some(&(_, a0, c0)) = ohist.iter().rev().find(|x| i as f64 * dt - x.0 >= 0.7) {
                            if (a - a0).hypot(c - c0) > 2.0 * tol { offset = None; drops += 1; }
                        }
                        ohist.retain(|x| i as f64 * dt - x.0 <= 1.5);
                        errs.push(ang(&(a2 * cam.ray(b2[bi].px, b2[bi].py)), &sat) * R2D);
                    }
                }
                let (s_n, m_n) = advance(&sat, &mv, rate * dt); sat = s_n; mv = m_n;
                let _ = i;
            }
            seqs.push(json!({"level": lvl_name, "fps": fps, "rate": rate, "pred_err": [pa, pc], "lock_t": lock_t, "tracked": tracked, "frames_after_lock": frames_after,
                "median_err_deg": pct(&mut errs, 0.5), "wrong_frames": wrong, "drift_drops": drops}));
        }
        res["seq"] = Value::Array(seqs);
    }
    println!("{id}: done (blobs {} matched {} tol {:.3} deg)", blobs.len(), matched.len(), tol);
    Some(res)
}

fn photos(cx: &Ctx) -> Value {
    let Ok(s) = std::fs::read_to_string(root().join("eval/labels_sats.json")) else { return Value::Null };
    let labels: Vec<Value> = serde_json::from_str(&s).unwrap_or_default();
    let mut out = Vec::new();
    for l in labels {
        let id = l["id"].as_str().unwrap_or("").to_string();
        let Some((w, h, img)) = read_pgm(&eval_dir().join(format!("frames/{id}.pgm"))) else { continue };
        let (blobs, _) = detect::detect(&img, w, h, w, &cx.dp);
        let mut per = Vec::new();
        for (k, tr) in l["trails"].as_array().cloned().unwrap_or_default().iter().enumerate() {
            let e = tr["endpoints"].as_array().unwrap();
            let (x0, y0, x1, y1) = (e[0][0].as_f64().unwrap(), e[0][1].as_f64().unwrap(), e[1][0].as_f64().unwrap(), e[1][1].as_f64().unwrap());
            let (len, th) = ((x1 - x0).hypot(y1 - y0), (y1 - y0).atan2(x1 - x0));
            // detections lying on the labelled segment (within 4 px of the line, inside the endpoints)
            let on: Vec<&Blob> = blobs.iter().filter(|b| {
                let (dx, dy) = (b.px - x0, b.py - y0);
                let t = (dx * th.cos() + dy * th.sin()) / len.max(1.0);
                let d = (-dx * th.sin() + dy * th.cos()).abs();
                (-0.05..=1.05).contains(&t) && d < 4.0 + b.fwhm
            }).collect();
            // finder in pixel space: a pinhole camera with a guessed 60 deg FOV, identity attitude, prediction
            // within 1 deg of the trail midpoint, motion along the trail; no star exclusion (no star solution).
            let fx = (w as f64 / 2.0) / (30.0 * D2R).tan();
            let cam = Cam { fx, fy: fx, cx: w as f64 / 2.0, cy: h as f64 / 2.0, w: w as f64, h: h as f64, k1: 0.0 };
            let att = M3::identity();
            let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            let mut rng = Rng::new(k as u64 + 1);
            let mut hits = 0;
            for _ in 0..10 {
                let exp = perturb(&cam.ray(mx, my), rng.uniform(), &mut rng);
                let mv = { let m = V3::new(th.cos(), th.sin(), 0.0); (m - exp * m.dot(&exp)).normalize() };
                let fp = FindParams { radius_deg: (len * R2D / fx / 2.0).max(2.5), star_exclusion_deg: 0.0 };
                if let Some(bi) = find_target(&blobs, &cam, &att, &exp, &mv, &[], &[], &fp) {
                    if on.iter().any(|b| std::ptr::eq(*b, &blobs[bi])) { hits += 1; }
                }
            }
            per.push(json!({"trail": k, "len_px": len, "detections_on_trail": on.len(), "max_elong_on_trail": on.iter().map(|b| b.elong).fold(0.0, f64::max), "finder_hits_of_10": hits}));
        }
        println!("photo {id}: {:?}", per);
        out.push(json!({"id": id, "title": l["title"], "has_star_ref": l["has_star_ref"], "trails": per}));
    }
    Value::Array(out)
}

fn tbd_k() -> f64 { std::env::var("TBD_K").ok().and_then(|x| x.parse().ok()).unwrap_or(6.0) }

/// engine-equivalent: append streak matched-filter candidates around the prediction (env NO_TBD disables)
fn with_streaks(mut b: Vec<Blob>, img: &[u8], w: usize, h: usize, cam: &Cam, att: &M3, pred: &V3, mv: &V3, radius_deg: f64, streak_deg: f64) -> Vec<Blob> {
    if std::env::var("NO_TBD").is_ok() { return b; }
    let at = att.transpose();
    let (Some((pu, pv)), Some((qu, qv))) = (cam.project(&(at * pred)), cam.project(&(at * (pred + mv * 1e-3).normalize()))) else { return b };
    let (dx, dy) = (qu - pu, qv - pv);
    let dn = dx.hypot(dy);
    if dn < 1e-9 { return b; }
    let scale = cam.pixel_scale_deg();
    let extra = lockon_core::finder::streak_candidates(img, w, h, w, (pu, pv), radius_deg / scale, (dx / dn, dy / dn), streak_deg / scale, &b, tbd_k());
    b.extend(extra);
    b
}

fn summarize(out: &Value) {
    let imgs = out["images"].as_array().cloned().unwrap_or_default();
    let mut tab: std::collections::BTreeMap<String, [usize; 5]> = Default::default();
    for im in &imgs {
        for t in im["inject"].as_array().cloned().unwrap_or_default() {
            if t["in_radius"] != true { continue; }
            let key = format!("{:<10} len {:>2} perr<= {}", t["level"].as_str().unwrap(), t["len_px"].as_f64().unwrap(), t["perr_max"]);
            let e = tab.entry(key).or_default();
            e[0] += 1;
            match t["outcome"].as_str().unwrap() { "recovered" => e[1] += 1, "wrong_pick" => e[2] += 1, "detected_not_picked" => e[3] += 1, _ => e[4] += 1 }
        }
    }
    println!("INJECTION (trials within search radius)   n  recovered  wrong  det_not_picked  not_detected");
    for (k, v) in &tab { println!("  {k:<32} {:>3}  {:>5.1}%  {:>4.1}%  {:>4}  {:>4}", v[0], 100.0 * v[1] as f64 / v[0] as f64, 100.0 * v[2] as f64 / v[0] as f64, v[3], v[4]); }
    let nulls: Vec<Value> = imgs.iter().flat_map(|im| im["null"].as_array().cloned().unwrap_or_default()).collect();
    let fg = nulls.iter().filter(|n| n["false_lock_gated"] == true).count();
    let fu = nulls.iter().filter(|n| n["false_lock_ungated"] == true).count();
    println!("NULL sequences {}  false locks: ungated(2 hits) {} ({:.1}%)  gated {} ({:.2}%)", nulls.len(), fu, 100.0 * fu as f64 / nulls.len().max(1) as f64, fg, 100.0 * fg as f64 / nulls.len().max(1) as f64);
    for kind in ["random", "near_unmatched_blob", "near_star"] {
        let s: Vec<&Value> = nulls.iter().filter(|n| n["kind"] == kind).collect();
        println!("   {kind:<20} n {:>4}  ungated {:>4}  gated {:>3}", s.len(), s.iter().filter(|n| n["false_lock_ungated"] == true).count(), s.iter().filter(|n| n["false_lock_gated"] == true).count());
    }
    let seqs: Vec<Value> = imgs.iter().flat_map(|im| im["seq"].as_array().cloned().unwrap_or_default()).collect();
    let locked: Vec<&Value> = seqs.iter().filter(|s| !s["lock_t"].is_null()).collect();
    let mut lt: Vec<f64> = locked.iter().map(|s| s["lock_t"].as_f64().unwrap()).collect();
    let (tr, fa): (usize, usize) = locked.iter().fold((0, 0), |a, s| (a.0 + s["tracked"].as_u64().unwrap() as usize, a.1 + s["frames_after_lock"].as_u64().unwrap() as usize));
    let wrong: usize = seqs.iter().map(|s| s["wrong_frames"].as_u64().unwrap_or(0) as usize).sum();
    let mut me: Vec<f64> = locked.iter().filter_map(|s| s["median_err_deg"].as_f64()).filter(|x| x.is_finite()).collect();
    for lv in ["faint_p10", "median", "bright_p90"] {
        let s: Vec<&Value> = seqs.iter().filter(|x| x["level"] == lv).collect();
        let l = s.iter().filter(|x| !x["lock_t"].is_null()).count();
        let (t, f) = s.iter().fold((0, 0), |a, x| (a.0 + x["tracked"].as_u64().unwrap_or(0), a.1 + x["frames_after_lock"].as_u64().unwrap_or(0)));
        println!("   SEQ {lv:<10} n {:>3} locked {:>3}  tracked after lock {}/{}  wrong {}", s.len(), l, t, f, s.iter().map(|x| x["wrong_frames"].as_u64().unwrap_or(0)).sum::<u64>());
    }
    for (name, lo, hi) in [("phone-like 0.03-0.06 deg/px", 0.03, 0.06), ("finer than 0.03 deg/px", 0.0, 0.03), ("coarser than 0.06 deg/px", 0.06, 9.0)] {
        let ims: Vec<&Value> = imgs.iter().filter(|im| { let sc = im["scale_deg_px"].as_f64().unwrap_or(0.0); sc >= lo && sc < hi }).collect();
        let ss: Vec<Value> = ims.iter().flat_map(|im| im["seq"].as_array().cloned().unwrap_or_default()).collect();
        let nn: Vec<Value> = ims.iter().flat_map(|im| im["null"].as_array().cloned().unwrap_or_default()).collect();
        let l = ss.iter().filter(|x| !x["lock_t"].is_null()).count();
        let fl = nn.iter().filter(|n| n["false_lock_gated"] == true).count();
        let mut parts = Vec::new();
        for fps in [4.0, 8.0, 15.0] {
            let sf: Vec<&Value> = ss.iter().filter(|x| x["fps"].as_f64() == Some(fps)).collect();
            let mut t: Vec<f64> = sf.iter().filter_map(|x| x["lock_t"].as_f64()).collect();
            parts.push(format!("{fps}fps {}/{} ttl med {:.2}s", t.len(), sf.len(), pct(&mut t, 0.5)));
        }
        println!("  [{name}] images {}  SEQ locked {}/{} ({:.1}%)  {}  NULL false locks {}/{}", ims.len(), l, ss.len(), 100.0 * l as f64 / ss.len().max(1) as f64, parts.join(", "), fl, nn.len());
    }
    let nfl = nulls.len() as f64;
    println!("NULL 95% upper bound on false-lock rate: {:.3}% (n {})", if fg == 0 { 300.0 / nfl.max(1.0) } else { 100.0 * (fg as f64 + 1.96 * (fg as f64).sqrt() + 2.0) / nfl.max(1.0) }, nulls.len());
    println!("SEQ true-satellite sequences {}  locked {} ({:.1}%)  time-to-lock median {:.2}s p90 {:.2}s  tracked {}/{} frames after lock ({:.1}%)  median err {:.4} deg  wrong-blob frames {}",
        seqs.len(), locked.len(), 100.0 * locked.len() as f64 / seqs.len().max(1) as f64, pct(&mut lt.clone(), 0.5), pct(&mut lt, 0.9), tr, fa, 100.0 * tr as f64 / fa.max(1) as f64, pct(&mut me, 0.5), wrong);
}
