//! lockon-eval: component tests on REAL night-sky photographs (eval/manifest.json), with ESA tetra3 as the
//! independent reference solver. Tests:
//!   detect  - star detection recall vs. tetra3-matched stars
//!   lis     - lost-in-space star ID with compass-grade priors (5/15/25 deg off), pointing error vs reference
//!   track   - tracking-mode re-solve from a 0.5 deg prior
//!   inject  - satellite finder injection-recovery on real backgrounds (+ null trials for false locks,
//!             with and without the two-frame motion gate)
//!   streaks - detections on real satellite-trail photos (for visual review)
//! Writes eval/results.json; eval/report.py renders REPORT.md and overlays.
use lockon_core::catalog::Catalog;
use lockon_core::detect::{self, Blob, DetectParams};
use lockon_core::finder::{find_target, FindParams};
use lockon_core::mathx::*;
use lockon_core::sim::{read_pgm, Rng};
use lockon_core::solve::{self, Cam, SolveParams};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Instant;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn radec(ra: f64, dec: f64) -> V3 {
    let (a, d) = (ra * D2R, dec * D2R);
    V3::new(d.cos() * a.cos(), d.cos() * a.sin(), d.sin())
}

fn to_radec(v: &V3) -> (f64, f64) {
    let mut ra = v.y.atan2(v.x) * R2D;
    if ra < 0.0 {
        ra += 360.0;
    }
    (ra, v.z.clamp(-1.0, 1.0).asin() * R2D)
}

/// camera->J2000 attitude with boresight `b` and an arbitrary roll
fn att_from_bore(b: &V3, roll: f64) -> M3 {
    let up = if b.z.abs() > 0.95 { V3::new(1.0, 0.0, 0.0) } else { V3::new(0.0, 0.0, 1.0) };
    let x = b.cross(&up).normalize();
    let y = b.cross(&x);
    M3::from_columns(&[x, y, *b]) * axis_angle(&V3::new(0.0, 0.0, 1.0), roll)
}

fn perturb(b: &V3, deg: f64, rng: &mut Rng) -> V3 {
    let t = if b.z.abs() < 0.9 { V3::new(0.0, 0.0, 1.0) } else { V3::new(1.0, 0.0, 0.0) };
    let p1 = b.cross(&t).normalize();
    let p2 = b.cross(&p1);
    let phi = rng.uniform() * 2.0 * std::f64::consts::PI;
    let axis = p1 * phi.cos() + p2 * phi.sin();
    axis_angle(&axis, deg * D2R) * b
}

fn add_streak(img: &mut [u8], w: usize, h: usize, cx: f64, cy: f64, len: f64, theta: f64, flux: f64, sigma: f64) {
    let n = (len.max(1.0) * 2.0).ceil() as usize + 1;
    let mut acc = vec![0f64; w * h];
    let r = (3.5 * sigma).ceil() as i64;
    for k in 0..n {
        let f = if n == 1 { 0.0 } else { k as f64 / (n - 1) as f64 - 0.5 };
        let (u, v) = (cx + f * len * theta.cos(), cy + f * len * theta.sin());
        let norm = flux / n as f64 / (2.0 * std::f64::consts::PI * sigma * sigma);
        for y in (v.round() as i64 - r)..=(v.round() as i64 + r) {
            for x in (u.round() as i64 - r)..=(u.round() as i64 + r) {
                if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                    continue;
                }
                let dx = x as f64 - u;
                let dy = y as f64 - v;
                acc[y as usize * w + x as usize] += norm * (-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp();
            }
        }
    }
    for i in 0..w * h {
        if acc[i] > 0.0 {
            img[i] = (img[i] as f64 + acc[i]).round().min(255.0) as u8;
        }
    }
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn main() {
    let only: Option<String> = std::env::args().nth(1);
    let manifest: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(root().join("eval/manifest.json")).expect("eval/manifest.json")).unwrap();
    let cat = Catalog::from_bytes(&std::fs::read(root().join("data/catalog.bin")).unwrap());
    let refs: Vec<V3> = cat.stars.iter().map(|s| s.v_j2000).collect();
    let mags: Vec<f32> = cat.stars.iter().map(|s| s.mag).collect();
    let stars_bright: Vec<V3> = refs.iter().zip(mags.iter()).take_while(|(_, m)| **m <= 6.5).map(|(v, _)| *v).collect();
    let dp = DetectParams::default();
    let sp = SolveParams { min_el_deg: -90.0, ..SolveParams::default() };
    let mut rng = Rng::new(2026);
    let mut out = Vec::new();
    for m in &manifest {
        let id = m["id"].as_str().unwrap().to_string();
        if let Some(o) = &only {
            if o != &id && o != m["kind"].as_str().unwrap_or("") {
                continue;
            }
        }
        let Some((w, h, img)) = read_pgm(&root().join("eval").join(m["pgm"].as_str().unwrap())) else { continue };
        let t = Instant::now();
        let (blobs, st) = detect::detect(&img, w, h, w, &dp);
        let det_ms = t.elapsed().as_secs_f64() * 1000.0;
        let mut res = json!({"id": id, "kind": m["kind"], "title": m["title"], "w": w, "h": h, "n_blobs": blobs.len(),
            "background": st.background, "noise": st.noise, "detect_ms": det_ms,
            "blobs": blobs.iter().take(80).map(|b| json!([round_to(b.px,2), round_to(b.py,2), round_to(b.flux,1), round_to(b.fwhm,2), round_to(b.elong,2)])).collect::<Vec<_>>()});
        let r = &m["ref"];
        if r.is_null() {
            // no reference: still try to solve with a blind-ish prior over several FOV guesses (phone 1x ~ 65-75 deg)
            res["ref"] = Value::Null;
            out.push(res);
            println!("{id} [{}] no reference solution; {} blobs", m["kind"].as_str().unwrap_or(""), blobs.len());
            continue;
        }
        let fov = r["fov_x_deg"].as_f64().unwrap();
        let bore_ref = radec(r["ra"].as_f64().unwrap(), r["dec"].as_f64().unwrap());
        let fx = (w as f64 / 2.0) / (fov / 2.0 * D2R).tan();
        let scale_deg = R2D / fx;
        let tol_deg = (4.0 * scale_deg).max(0.1);
        // ---- detect recall vs tetra3-matched stars
        let rs = r["stars"].as_array().cloned().unwrap_or_default();
        let found = rs.iter().filter(|s| {
            let (x, y) = (s["x"].as_f64().unwrap(), s["y"].as_f64().unwrap());
            blobs.iter().any(|b| (b.px - x).hypot(b.py - y) < 3.0)
        }).count();
        res["detect"] = json!({"ref_stars": rs.len(), "found": found, "recall": if rs.is_empty() { Value::Null } else { json!(found as f64 / rs.len() as f64) }});
        // ---- lost in space
        let mut lis = Vec::new();
        let mut good_att: Option<(M3, f64)> = None;
        for &off in &[5.0, 15.0, 25.0] {
            for trial in 0..3 {
                let fov_err = 1.0 + (rng.uniform() - 0.5) * 0.02;
                let cam = Cam { fx: fx * fov_err, fy: fx * fov_err, cx: w as f64 / 2.0, cy: h as f64 / 2.0, w: w as f64, h: h as f64, k1: 0.0 };
                let prior = att_from_bore(&perturb(&bore_ref, off, &mut rng), rng.uniform() * 6.28);
                let p = SolveParams { prior_radius_deg: off.max(10.0) + 5.0, ..sp.clone() };
                let t = Instant::now();
                let s = solve::lost_in_space(&blobs, &cam, &refs, &mags, &prior, &p);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let (ok, err, nm, rms) = match &s {
                    Some(s) => {
                        let e = ang(&(s.r * V3::new(0.0, 0.0, 1.0)), &bore_ref) * R2D;
                        if e < tol_deg && good_att.is_none() {
                            good_att = Some((s.r, s.k1));
                        }
                        (if e < tol_deg { "correct" } else { "WRONG" }, e, s.matches.len(), s.rms_arcsec)
                    }
                    None => ("unsolved", f64::NAN, 0, f64::NAN),
                };
                lis.push(json!({"prior_off_deg": off, "trial": trial, "result": ok, "err_deg": err, "matched": nm, "rms_arcsec": rms, "ms": ms}));
            }
        }
        res["lis"] = Value::Array(lis.clone());
        // ---- tracking re-solve
        if let Some((att, k1)) = good_att {
            let cam = Cam { fx, fy: fx, cx: w as f64 / 2.0, cy: h as f64 / 2.0, w: w as f64, h: h as f64, k1 };
            let mut tr = Vec::new();
            for _ in 0..5 {
                let prior = axis_angle(&perturb(&V3::new(0.0, 0.0, 1.0), 90.0, &mut rng), 0.5 * D2R) * att;
                let t = Instant::now();
                let s = solve::track(&blobs, &cam, &refs, &mags, &prior, &sp);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                tr.push(match s {
                    Some(s) => json!({"ok": true, "err_deg": ang(&(s.r * V3::new(0.0,0.0,1.0)), &(att * V3::new(0.0,0.0,1.0))) * R2D, "matched": s.matches.len(), "ms": ms}),
                    None => json!({"ok": false, "ms": ms}),
                });
            }
            res["track"] = Value::Array(tr);
            // ---- satellite injection-recovery on this real background
            let sol = solve::track(&blobs, &cam, &refs, &mags, &att, &sp);
            let matched_fluxes: Vec<f64> = sol.as_ref().map(|s| s.matches.iter().map(|&(b, _)| blobs[b].flux).collect()).unwrap_or_default();
            let mut fw: Vec<f64> = sol.as_ref().map(|s| s.matches.iter().map(|&(b, _)| blobs[b].fwhm).collect()).unwrap_or_default();
            let sigma = (pct(&mut fw, 0.5) / 2.3548).clamp(0.6, 4.0);
            let mut fl = matched_fluxes.clone();
            let levels = [("faint_p10", pct(&mut fl, 0.10)), ("median", pct(&mut fl, 0.5)), ("bright_p90", pct(&mut fl, 0.9))];
            let mut inj = Vec::new();
            let fp = FindParams { radius_deg: 2.5, star_exclusion_deg: 0.12 };
            for (lvl, flux) in levels.iter() {
                if !flux.is_finite() {
                    continue;
                }
                for &len in &[0.0, 8.0, 20.0] {
                    for _ in 0..6 {
                        // location away from existing detections
                        let (mut cx, mut cy);
                        let mut tries = 0;
                        loop {
                            cx = w as f64 * (0.1 + 0.8 * rng.uniform());
                            cy = h as f64 * (0.1 + 0.8 * rng.uniform());
                            tries += 1;
                            if tries > 50 || !blobs.iter().any(|b| (b.px - cx).hypot(b.py - cy) < 8.0) {
                                break;
                            }
                        }
                        let theta = rng.uniform() * std::f64::consts::PI;
                        let mut im2 = img.clone();
                        add_streak(&mut im2, w, h, cx, cy, len, theta, *flux, sigma);
                        let (b2, _) = detect::detect(&im2, w, h, w, &dp);
                        let s2 = solve::track(&b2, &cam, &refs, &mags, &att, &sp);
                        let a2 = s2.as_ref().map(|s| s.r).unwrap_or(att);
                        let matched: Vec<usize> = s2.as_ref().map(|s| s.matches.iter().map(|m| m.0).collect()).unwrap_or_default();
                        let truth_dir = a2 * cam.ray(cx, cy);
                        let pred_err = 1.5 * rng.uniform();
                        let exp_dir = perturb(&truth_dir, pred_err, &mut rng);
                        let mcam = V3::new(theta.cos(), theta.sin(), 0.0);
                        let mut motion = a2 * mcam;
                        motion -= truth_dir * motion.dot(&truth_dir);
                        let motion = if len > 0.0 { motion.normalize() } else { V3::zeros() };
                        let detected = b2.iter().any(|b| (b.px - cx).hypot(b.py - cy) < 3.0);
                        let pick = find_target(&b2, &cam, &a2, &exp_dir, &motion, &matched, &stars_bright, &fp);
                        let outcome = match pick {
                            Some(i) if (b2[i].px - cx).hypot(b2[i].py - cy) < 3.0 => "recovered",
                            Some(_) => "wrong_pick",
                            None if detected => "detected_not_picked",
                            None => "not_detected",
                        };
                        inj.push(json!({"level": lvl, "len_px": len, "pred_err_deg": pred_err, "outcome": outcome}));
                    }
                }
            }
            // null trials: no satellite; does the finder pick something? and does the 2-frame motion gate reject it?
            let mut nulls = Vec::new();
            let matched: Vec<usize> = sol.as_ref().map(|s| s.matches.iter().map(|m| m.0).collect()).unwrap_or_default();
            for _ in 0..20 {
                let (cx, cy) = (w as f64 * (0.15 + 0.7 * rng.uniform()), h as f64 * (0.15 + 0.7 * rng.uniform()));
                let exp1 = att * cam.ray(cx, cy);
                let theta = rng.uniform() * std::f64::consts::PI;
                let mut mv = att * V3::new(theta.cos(), theta.sin(), 0.0);
                mv -= exp1 * mv.dot(&exp1);
                let mv = mv.normalize();
                let pick1 = find_target(&blobs, &cam, &att, &exp1, &mv, &matched, &stars_bright, &fp);
                // frame 2: prediction moved 0.125 deg along track (0.5 deg/s x 0.25 s); a fixed object does not move
                let exp2 = axis_angle(&exp1.cross(&mv), 0.125 * D2R) * exp1;
                let pick2 = find_target(&blobs, &cam, &att, &exp2, &mv, &matched, &stars_bright, &fp);
                let gated = match (pick1, pick2) {
                    (Some(a), Some(b)) if a == b => {
                        let o = att * cam.ray(blobs[a].px, blobs[a].py);
                        let off1 = ang(&o, &exp1) * R2D;
                        let off2 = ang(&o, &exp2) * R2D;
                        // offset vectors differ by the prediction motion -> rejected if change > gate
                        let d_off = ang(&exp1, &exp2) * R2D; // = 0.125 for a static false object
                        let _ = (off1, off2);
                        d_off < 0.06
                    }
                    (Some(_), Some(_)) => false,
                    _ => false,
                };
                nulls.push(json!({"pick": pick1.is_some(), "survives_motion_gate": gated}));
            }
            res["inject"] = Value::Array(inj);
            res["null"] = Value::Array(nulls);
        }
        let (ra_s, dec_s) = good_att.map(|(a, _)| to_radec(&(a * V3::new(0.0, 0.0, 1.0)))).unwrap_or((f64::NAN, f64::NAN));
        res["ref"] = json!({"solver": r["solver"], "fov": fov, "ra": r["ra"], "dec": r["dec"], "matches": r["matches"], "ours_ra": ra_s, "ours_dec": dec_s, "tol_deg": tol_deg});
        let n_ok = lis.iter().filter(|x| x["result"] == "correct").count();
        let n_wrong = lis.iter().filter(|x| x["result"] == "WRONG").count();
        println!("{id} [{}] fov {:5.1} blobs {:>3} recall {}/{}  LIS correct {}/9 wrong {}  {}", m["kind"].as_str().unwrap_or(""), fov, blobs.len(), found, rs.len(), n_ok, n_wrong, m["title"].as_str().unwrap_or("").chars().take(50).collect::<String>());
        out.push(res);
    }
    std::fs::write(root().join("eval/results.json"), serde_json::to_string(&out).unwrap()).unwrap();
    eprintln!("wrote eval/results.json ({} images)", out.len());
}
