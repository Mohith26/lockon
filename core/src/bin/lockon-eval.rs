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
use lockon_core::detect::{self, DetectParams};
use lockon_core::mathx::*;
use lockon_core::sim::{read_pgm, Rng};
use lockon_core::solve::{self, Cam, SolveParams};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Instant;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}
fn eval_dir() -> PathBuf {
    std::env::var("LOCKON_EVAL").map(PathBuf::from).unwrap_or(root().join("eval"))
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

#[allow(dead_code)]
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


struct RefStar { x: f64, y: f64, v: V3, mag: f64, seen: bool }

/// Identity check of a solution against the reference: for each (blob, catalog star) match,
/// verified = a reference star of the same sky position lies within 3 px of the blob;
/// contradicted = a reference star of a DIFFERENT sky position lies within 3 px of the blob.
fn id_check(m: &[(usize, usize)], blobs: &[lockon_core::detect::Blob], refs: &[V3], rs: &[RefStar]) -> (usize, usize) {
    let (mut ver, mut con) = (0, 0);
    for &(b, c) in m {
        let (bx, by) = (blobs[b].px, blobs[b].py);
        if let Some(r) = rs.iter().filter(|r| (r.x - bx).hypot(r.y - by) < 3.0).min_by(|a, b2| (a.x - bx).hypot(a.y - by).partial_cmp(&(b2.x - bx).hypot(b2.y - by)).unwrap()) {
            if ang(&r.v, &refs[c]) * R2D < 0.05 { ver += 1 } else { con += 1 }
        }
    }
    (ver, con)
}

#[allow(dead_code)]
struct Ctx<'a> { refs: &'a [V3], mags: &'a [f32], sp: SolveParams }

/// One solve trial. verdict: correct (ID-consistent, boresight within tol), imprecise (ID-consistent, boresight off by more
/// than tol but < 1 deg), WRONG (ID contradicted or boresight > 1 deg off), unsolved.
fn verdict(s: &Option<solve::Solution>, blobs: &[lockon_core::detect::Blob], ctx: &Ctx, rs: &[RefStar], bore_ref: &V3, tol_deg: f64) -> (&'static str, f64, usize, usize, usize) {
    match s {
        None => ("unsolved", f64::NAN, 0, 0, 0),
        Some(s) => {
            let e = ang(&(s.r * V3::new(0.0, 0.0, 1.0)), bore_ref) * R2D;
            let (ver, con) = id_check(&s.matches, blobs, ctx.refs, rs);
            let v = if e > 1.0 || con > ver { "WRONG" } else if e > tol_deg { "imprecise" } else { "correct" };
            (v, e, s.matches.len(), ver, con)
        }
    }
}

/// Camera calibration from the reference star list (eval-only "ground-truth intrinsics", standing in for the
/// phone's known intrinsics). Model: pinhole with principal point (cx, cy), focal fx=fy, radial k1, k2 on the
/// normalized undistorted->distorted inverse used by Cam (k2 term handled here only). Levenberg-Marquardt over
/// [rotation(3), fx, cx, cy, k1, k2]. Returns (R cam->sky, fx, cx, cy, k1, k2, median px residual, p90).
struct Calib { r: M3, fx: f64, cx: f64, cy: f64, k1: f64, k2: f64, med: f64, p90: f64 }

fn proj_k12(d: &V3, fx: f64, cx: f64, cy: f64, k1: f64, k2: f64) -> Option<(f64, f64)> {
    if d.z <= 1e-6 { return None; }
    let (xu, yu) = (d.x / d.z, d.y / d.z);
    let (mut xd, mut yd) = (xu, yu);
    for _ in 0..10 {
        let r2 = xd * xd + yd * yd;
        let s = 1.0 + k1 * r2 + k2 * r2 * r2;
        xd = xu / s; yd = yu / s;
    }
    Some((xd * fx + cx, yd * fx + cy))
}

fn calibrate(rs: &[RefStar], w: usize, h: usize, fx0: f64, use_k2: bool, free_pp: bool) -> Calib {
    let ray0 = |x: f64, y: f64| V3::new((x - w as f64 / 2.0) / fx0, (y - h as f64 / 2.0) / fx0, 1.0).normalize();
    let mut r = wahba(&rs.iter().map(|s| ray0(s.x, s.y)).collect::<Vec<_>>(), &rs.iter().map(|s| s.v).collect::<Vec<_>>(), &vec![1.0; rs.len()]);
    let mut q = [0.0f64, 0.0, 0.0, fx0, w as f64 / 2.0, h as f64 / 2.0, 0.0, 0.0];
    let np = if use_k2 { 8 } else { 7 };
    let resid = |r: &M3, q: &[f64; 8]| -> Vec<f64> {
        let rr = axis_angle_vec(&V3::new(q[0], q[1], q[2])) * r;
        let rt = rr.transpose();
        let mut out = Vec::with_capacity(rs.len() * 2);
        for s in rs {
            match proj_k12(&(rt * s.v), q[3], q[4], q[5], q[6], q[7]) {
                Some((u, v)) => { out.push(u - s.x); out.push(v - s.y); }
                None => { out.push(1e3); out.push(1e3); }
            }
        }
        out
    };
    let cost = |e: &[f64]| -> f64 { e.iter().map(|x| { let a = x.abs(); if a < 3.0 { a * a } else { 6.0 * a - 9.0 } }).sum() };
    let mut lam = 1e-3;
    let mut e = resid(&r, &q);
    let mut c = cost(&e);
    for _ in 0..60 {
        let n = e.len();
        let mut j = nalgebra::DMatrix::<f64>::zeros(n, np);
        let steps = [1e-6, 1e-6, 1e-6, 1e-3 * fx0, 0.1, 0.1, 1e-5, 1e-5];
        for k in 0..np {
            if !free_pp && (k == 4 || k == 5) { continue; }
            let mut q2 = q; q2[k] += steps[k];
            let e2 = resid(&r, &q2);
            for i in 0..n { j[(i, k)] = (e2[i] - e[i]) / steps[k]; }
        }
        // Huber weights
        let wts: Vec<f64> = e.iter().map(|x| if x.abs() < 3.0 { 1.0 } else { 3.0 / x.abs() }).collect();
        let mut jtj = nalgebra::DMatrix::<f64>::zeros(np, np);
        let mut jte = nalgebra::DVector::<f64>::zeros(np);
        for i in 0..n { for a in 0..np { jte[a] += wts[i] * j[(i, a)] * e[i]; for b in 0..np { jtj[(a, b)] += wts[i] * j[(i, a)] * j[(i, b)]; } } }
        let mut improved = false;
        for _ in 0..8 {
            let mut m = jtj.clone();
            for a in 0..np { m[(a, a)] *= 1.0 + lam; m[(a, a)] += 1e-12; }
            let Some(dx) = m.lu().solve(&(-&jte)) else { lam *= 10.0; continue };
            let mut q2 = q;
            for a in 0..np { q2[a] += dx[a]; }
            let e2 = resid(&r, &q2);
            let c2 = cost(&e2);
            if c2 < c {
                // fold rotation increment into r
                r = axis_angle_vec(&V3::new(q2[0], q2[1], q2[2])) * r;
                q2[0] = 0.0; q2[1] = 0.0; q2[2] = 0.0;
                q = q2; e = resid(&r, &q); c = cost(&e); lam = (lam * 0.3).max(1e-9); improved = true; break;
            }
            lam *= 10.0;
        }
        if !improved { break; }
    }
    let mut d: Vec<f64> = (0..e.len() / 2).map(|i| e[2 * i].hypot(e[2 * i + 1])).collect();
    let med = pct(&mut d.clone(), 0.5);
    let p90 = pct(&mut d, 0.9);
    Calib { r, fx: q[3], cx: q[4], cy: q[5], k1: q[6], k2: q[7], med, p90 }
}

fn axis_angle_vec(v: &V3) -> M3 {
    let a = v.norm();
    if a < 1e-15 { return M3::identity(); }
    axis_angle(&(v / a), a)
}

fn main() {
    let only: Option<String> = std::env::args().nth(1);
    let variant = std::env::var("LOCKON_VARIANT").unwrap_or_default();
    let titles: Vec<String> = std::fs::read_to_string(eval_dir().join("commons_candidates.json")).ok()
        .and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok())
        .map(|v| v.iter().map(|c| c["title"].as_str().unwrap_or("").to_string()).collect()).unwrap_or_default();
    let mut refs_in: Vec<Value> = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(eval_dir().join("ref")).expect("eval/ref").filter_map(|e| e.ok()).map(|e| e.path()).collect();
    names.sort();
    for p in names {
        if let Ok(v) = serde_json::from_str::<Value>(&std::fs::read_to_string(&p).unwrap()) {
            // annotated renderings (drawn constellation lines / labels, Commons "-ann" files) are not camera frames
            let idn: usize = v["id"].as_str().and_then(|x| x.parse().ok()).unwrap_or(usize::MAX);
            let title = titles.get(idn).cloned().unwrap_or_default();
            if title.contains("-ann") || title.to_lowercase().contains("annotated") { continue; }
            if v["accepted"].as_bool() == Some(true) || v["accepted"].as_f64() == Some(1.0) { refs_in.push(v); }
        }
    }
    let cat = Catalog::from_bytes(&std::fs::read(root().join("data/catalog.bin")).unwrap());
    let refs: Vec<V3> = cat.stars.iter().map(|s| s.v_j2000).collect();
    let mags: Vec<f32> = cat.stars.iter().map(|s| s.mag).collect();
    let dp = DetectParams::default();
    let ctx = Ctx { refs: &refs, mags: &mags, sp: SolveParams { min_el_deg: -90.0, ..SolveParams::default() } };
    let sp = ctx.sp.clone();
    let mut rng = Rng::new(2026);
    let mut out = Vec::new();
    for r in &refs_in {
        let id = r["id"].as_str().unwrap().to_string();
        if let Some(o) = &only { if o != &id && o != "all" { continue; } }
        let Some((w0, h0, img0)) = read_pgm(&eval_dir().join(format!("frames/{id}.pgm"))) else { continue };
        let mut scale = r["scale_deg_px"].as_f64().unwrap();
        // reference stars in (possibly transformed) pixel coordinates
        let mut rs: Vec<RefStar> = r["stars"].as_array().unwrap().iter().map(|s| RefStar {
            x: s["x"].as_f64().unwrap(), y: s["y"].as_f64().unwrap(), v: radec(s["ra"].as_f64().unwrap(), s["dec"].as_f64().unwrap()),
            mag: s["mag"].as_f64().unwrap(), seen: !s["centroid_px"].is_null() }).collect();
        let bore_full = radec(r["ra"].as_f64().unwrap(), r["dec"].as_f64().unwrap());
        let (w, h, img, _bore_wcs) = match apply_variant(&variant, w0, h0, &img0, &mut rs, &mut scale, &bore_full, &mut rng) { Some(x) => x, None => continue };
        if rs.iter().filter(|s| s.seen).count() < 3 { continue; }
        let cal = calibrate(&rs, w, h, R2D / scale, true, true);
        // solver-facing intrinsics: principal point at the image centre unless freeing it clearly helps (cropped frames)
        let cal1c = calibrate(&rs, w, h, R2D / scale, false, false);
        let cal1f = calibrate(&rs, w, h, R2D / scale, false, true);
        let cal1 = if cal1f.med + 0.3 < cal1c.med { cal1f } else { cal1c };
        // single-camera check: the reference must be explained by ONE pinhole+radial camera (rejects mosaics, composites, insets)
        let single_cam = cal.med <= 2.0 && cal.p90 <= 5.0;
        let fx = cal1.fx;
        let (pcx, pcy) = (cal1.cx, cal1.cy);
        let bore_ref = cal1.r * V3::new(0.0, 0.0, 1.0); // boresight through the calibrated principal point
        let fov = 2.0 * ((w as f64 / 2.0) / fx).atan() * R2D;
        if std::env::var("LO_CAL").is_ok() {
            eprintln!("CAL {id}: fx {:.1} (scale-derived {:.1}) cx {:.1} cy {:.1} (centre {} {}) k1 {:.4} k2 {:.4} med {:.2} p90 {:.2} | k1-only: k1 {:.4} med {:.2} p90 {:.2} | single_cam {}",
                cal.fx, R2D / scale, cal.cx, cal.cy, w / 2, h / 2, cal.k1, cal.k2, cal.med, cal.p90, cal1.k1, cal1.med, cal1.p90, single_cam);
        }
        let tol_deg = (3.0 * scale).max(0.05);
        let t = Instant::now();
        let (blobs, st) = detect::detect(&img, w, h, w, &dp);
        let det_ms = t.elapsed().as_secs_f64() * 1000.0;
        // ---- detection recall vs reference stars the independent extractor also saw
        let mut by_mag = [(0usize, 0usize); 4];
        let mut found = 0;
        let mut n_seen = 0;
        for s in rs.iter().filter(|s| s.seen) {
            n_seen += 1;
            let k = if s.mag < 2.0 { 0 } else if s.mag < 3.5 { 1 } else if s.mag < 5.0 { 2 } else { 3 };
            by_mag[k].0 += 1;
            if blobs.iter().any(|b| (b.px - s.x).hypot(b.py - s.y) < 3.0) { found += 1; by_mag[k].1 += 1; }
        }
        // ---- diagnostic: reference attitude (Wahba on reference stars) and pattern purity of the brightest detections
        let rcam = Cam { fx, fy: fx, cx: pcx, cy: pcy, w: w as f64, h: h as f64, k1: cal1.k1 };
        let r_ref = cal1.r;
        let purity: Vec<Value> = blobs.iter().take(30).map(|b| {
            let ray = r_ref * rcam.ray(b.px, b.py);
            let mut best = (99.0f64, 99.0f32);
            for (i, v) in refs.iter().enumerate() { let a = ang(&ray, v) * R2D / scale; if a < best.0 { best = (a, mags[i]); } }
            json!([round_to(best.0, 1), best.1, round_to(b.flux, 0), round_to(b.peak, 0), round_to(b.fwhm, 2), round_to(b.elong, 2), b.area])
        }).collect();
        if std::env::var("LO_PURITY").is_ok() {
            for (i, p) in purity.iter().enumerate() { eprintln!("  blob{i:02} near-cat-star {}px mag {}  flux {} peak {} fwhm {} elong {} area {}", p[0], p[1], p[2], p[3], p[4], p[5], p[6]); }
        }
        if std::env::var("LO_PROBE").is_ok() {
            let mut ids = Vec::new();
            for (bi, b) in blobs.iter().enumerate().take(20) {
                let ray = r_ref * rcam.ray(b.px, b.py);
                let (mut bc, mut bd) = (0usize, 9.0f64);
                for (i, v) in refs.iter().enumerate() { let a = ang(&ray, v) * R2D; if a < bd { bd = a; bc = i; } }
                ids.push((bi, bc, bd / scale, mags[bc]));
            }
            eprintln!("PROBE nearest cat: {:?}", ids.iter().map(|x| format!("b{}->c{} {:.1}px m{:.1}", x.0, x.1, x.2, x.3)).collect::<Vec<_>>());
            let tri = [2usize, 10, 13];
            let d: Vec<V3> = tri.iter().map(|&b| rcam.ray(blobs[b].px, blobs[b].py)).collect();
            let c: Vec<V3> = tri.iter().map(|&b| refs[ids[b].1]).collect();
            for (x, y) in [(0, 1), (0, 2), (1, 2)] { eprintln!("PROBE side det {:.3} cat {:.3}", ang(&d[x], &d[y]) * R2D, ang(&c[x], &c[y]) * R2D); }
            let cand = solve::cone(&refs, &mags, &(r_ref * V3::new(0.0, 0.0, 1.0)), rcam.half_diag_rad() + 0.05, 7.0, -90.0, 20000);
            for k1 in [0.0, -0.05, -0.1] {
                let c2 = Cam { k1, ..rcam };
                let m = solve::match_stars_r(&blobs, &c2, &r_ref, &refs, &cand, 8.0 * scale * D2R, 0.016, 40);
                let rf = solve::refine(&blobs, &c2, &refs, &cand, &r_ref, &sp, true);
                eprintln!("PROBE k1 {k1}: cand {} verify-score(40 blobs) {} refine {:?}", cand.len(), m.len(), rf.as_ref().map(|s| (s.matches.len(), s.k1, s.rms_arcsec as i64, ang(&(s.r*V3::new(0.0,0.0,1.0)), &bore_ref)*R2D)));
            }
        }
        // ---- lost in space with compass-grade priors
        let mut lis = Vec::new();
        let mut good: Option<solve::Solution> = None;
        let mut first_wrong: Option<solve::Solution> = None;
        let run = |off: f64, fe: f64, kind: &str, lis: &mut Vec<Value>, rng: &mut Rng, good: &mut Option<solve::Solution>, first_wrong: &mut Option<solve::Solution>| {
            let cam = Cam { fx: fx * fe, fy: fx * fe, cx: pcx, cy: pcy, w: w as f64, h: h as f64, k1: 0.0 };
            let prior = att_from_bore(&perturb(&bore_ref, off, rng), rng.uniform() * 6.28);
            let p = SolveParams { prior_radius_deg: off.max(10.0) + 5.0, ..sp.clone() };
            let t = Instant::now();
            let s = solve::lost_in_space(&blobs, &cam, &refs, &mags, &prior, &p);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let (v, e, nm, ver, con) = verdict(&s, &blobs, &ctx, &rs, &bore_ref, tol_deg);
            if v == "correct" && good.is_none() && kind == "compass" { *good = s.clone().map(|mut g| { g.f_scale *= fe; g }); }
            if v == "WRONG" && first_wrong.is_none() { *first_wrong = s.clone(); }
            lis.push(json!({"kind": kind, "prior_off_deg": off, "focal_err": fe, "result": v, "err_deg": e, "matched": nm, "id_ok": ver, "id_bad": con,
                "rms_arcsec": s.as_ref().map(|s| s.rms_arcsec).unwrap_or(f64::NAN), "f_fit_err": s.as_ref().map(|s| s.f_scale * fe - 1.0).unwrap_or(f64::NAN), "ms": ms}));
        };
        for &off in &[5.0, 15.0, 25.0] {
            for _ in 0..3 {
                let fe = if std::env::var("LO_FE0").is_ok() { 1.0 } else { 1.0 + (rng.uniform() - 0.5) * 0.04 };
                run(off, fe, "compass", &mut lis, &mut rng, &mut good, &mut first_wrong);
            }
        }
        // deliberately wrong FOV guess: app assumes the phone 1x (~70 deg) on this photo
        let fe70 = fx / ((w as f64 / 2.0) / (35.0f64 * D2R).tan());
        if (fe70 - 1.0).abs() > 0.05 {
            for _ in 0..2 { run(15.0, fe70, "wrong_fov70", &mut lis, &mut rng, &mut good, &mut first_wrong); }
        }
        // ---- whole-field accuracy of our fitted attitude + distortion
        let mut field = Value::Null;
        let mut track = Vec::new();
        if let Some(sol) = &good {
            let cam = Cam { fx: fx * sol.f_scale, fy: fx * sol.f_scale, cx: pcx, cy: pcy, w: w as f64, h: h as f64, k1: sol.k1 };
            let att = sol.r;
            let mut rp: Vec<f64> = Vec::new();
            for s in &rs {
                if let Some((u, vv)) = cam.project(&(att.transpose() * s.v)) { rp.push((u - s.x).hypot(vv - s.y)); }
            }
            let n = rp.len();
            let med = pct(&mut rp.clone(), 0.5);
            field = json!({"n": n, "median_px": med, "p90_px": pct(&mut rp, 0.9), "median_arcmin": med * scale * 60.0, "k1": sol.k1});
            for _ in 0..5 {
                let prior = axis_angle(&perturb(&V3::new(0.0, 0.0, 1.0), 90.0, &mut rng), 0.5 * D2R) * att;
                let t = Instant::now();
                let s = solve::track(&blobs, &cam, &refs, &mags, &prior, &sp);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let (v, e, nm, _, _) = verdict(&s, &blobs, &ctx, &rs, &bore_ref, tol_deg);
                track.push(json!({"result": v, "err_deg": e, "matched": nm, "ms": ms}));
            }
        }
        let show = good.as_ref().or(first_wrong.as_ref());
        let matches_out: Vec<Value> = show.map(|s| s.matches.iter().map(|&(b, c)| {
            let (ra, dec) = to_radec(&refs[c]);
            let (ver, con) = id_check(&[(b, c)], &blobs, &refs, &rs);
            json!([round_to(blobs[b].px, 2), round_to(blobs[b].py, 2), round_to(ra, 4), round_to(dec, 4), if con > 0 { "bad" } else if ver > 0 { "ok" } else { "unk" }])
        }).collect()).unwrap_or_default();
        let cnt = |k: &str, v: &str| lis.iter().filter(|x| x["kind"] == k && x["result"] == v).count();
        let n_tr = track.iter().filter(|x| x["result"] == "correct").count();
        println!("{id}{}{} fov {:5.1} blobs {:>4} recall {:>3}/{:<3} [<2:{}/{} 2-3.5:{}/{} 3.5-5:{}/{} >5:{}/{}]  LIS ok {} imp {} WRONG {} / 9 | fov70 ok {} WRONG {} | track {}/{} | field med {:.2}px p90 {:.2}px | {:.0}ms",
            if variant.is_empty() { String::new() } else { format!("[{variant}]") }, if single_cam { "" } else { " (COMPOSITE)" }, fov, blobs.len(), found, n_seen, by_mag[0].1, by_mag[0].0, by_mag[1].1, by_mag[1].0, by_mag[2].1, by_mag[2].0, by_mag[3].1, by_mag[3].0,
            cnt("compass", "correct"), cnt("compass", "imprecise"), cnt("compass", "WRONG"), cnt("wrong_fov70", "correct") + cnt("wrong_fov70", "imprecise"), cnt("wrong_fov70", "WRONG"),
            n_tr, track.len(), field["median_px"].as_f64().unwrap_or(f64::NAN), field["p90_px"].as_f64().unwrap_or(f64::NAN), det_ms);
        let idn: u32 = id.parse().unwrap_or(0);
        out.push(json!({"id": id, "split": if idn % 2 == 0 { "dev" } else { "heldout" }, "single_cam": single_cam,
            "calib": {"fx": cal1.fx, "cx": pcx, "cy": pcy, "k1": cal1.k1, "med_px": cal1.med, "p90_px": cal1.p90, "k12_med_px": cal.med, "k12_p90_px": cal.p90, "k1_k12": cal.k1, "k2_k12": cal.k2}, "variant": variant, "w": w, "h": h, "fov": fov, "scale_deg_px": scale,
            "n_blobs": blobs.len(), "background": st.background, "noise": st.noise, "detect_ms": det_ms,
            "detect": {"ref_stars": n_seen, "found": found, "by_mag": by_mag.iter().map(|(n, f)| json!([n, f])).collect::<Vec<_>>()},
            "lis": lis, "track": track, "field": field, "matches": matches_out,
            "ref_stars": rs.iter().map(|s| json!([round_to(s.x, 2), round_to(s.y, 2), round_to(s.mag, 2), s.seen])).collect::<Vec<_>>(),
            "blobs": blobs.iter().map(|b| json!([round_to(b.px,2), round_to(b.py,2), round_to(b.flux,1), round_to(b.fwhm,2), round_to(b.elong,2)])).collect::<Vec<_>>()}));
    }
    for split in ["dev", "heldout"] {
        let o: Vec<&Value> = out.iter().filter(|o| o["split"] == split && o["single_cam"] == true).collect();
        let c = |v: &str| o.iter().map(|o| o["lis"].as_array().unwrap().iter().filter(|x| x["kind"] == "compass" && x["result"] == v).count()).sum::<usize>();
        let n = o.iter().map(|o| o["lis"].as_array().unwrap().iter().filter(|x| x["kind"] == "compass").count()).sum::<usize>();
        let rf: u64 = o.iter().map(|o| o["detect"]["found"].as_u64().unwrap()).sum();
        let rn: u64 = o.iter().map(|o| o["detect"]["ref_stars"].as_u64().unwrap()).sum();
        let mut fm: Vec<f64> = o.iter().filter_map(|o| o["field"]["median_px"].as_f64()).collect();
        println!("SUMMARY {split}: images {} | LIS correct {}/{} imprecise {} WRONG {} unsolved {} | recall {}/{} | median-of-field-medians {:.2}px", o.len(), c("correct"), n, c("imprecise"), c("WRONG"), c("unsolved"), rf, rn, pct(&mut fm, 0.5));
    }
    let name = if variant.is_empty() { "results_stars.json".to_string() } else { format!("results_stars_{variant}.json") };
    std::fs::write(eval_dir().join(name), serde_json::to_string(&out).unwrap()).unwrap();
}

/// Degraded variants of a real photo; transforms reference pixel positions accordingly.
#[allow(clippy::type_complexity)]
fn apply_variant(v: &str, w: usize, h: usize, img: &[u8], rs: &mut Vec<RefStar>, scale: &mut f64, bore: &V3, rng: &mut Rng) -> Option<(usize, usize, Vec<u8>, V3)> {
    match v {
        "" => Some((w, h, img.to_vec(), *bore)),
        "half" => {
            let (w2, h2) = (w / 2, h / 2);
            let mut o = vec![0u8; w2 * h2];
            for y in 0..h2 { for x in 0..w2 {
                let s = img[2*y*w + 2*x] as u32 + img[2*y*w + 2*x + 1] as u32 + img[(2*y+1)*w + 2*x] as u32 + img[(2*y+1)*w + 2*x + 1] as u32;
                o[y * w2 + x] = ((s + 2) / 4) as u8;
            }}
            for s in rs.iter_mut() { s.x = (s.x - 0.5) / 2.0; s.y = (s.y - 0.5) / 2.0; }
            *scale *= 2.0;
            Some((w2, h2, o, *bore))
        }
        "noise" => {
            // add gaussian read noise sigma 4 DN + JPEG-like 8x8 block quantization of low bits
            let mut o = img.to_vec();
            for p in o.iter_mut() {
                let g = (-2.0 * rng.uniform().max(1e-12).ln()).sqrt() * (2.0 * std::f64::consts::PI * rng.uniform()).cos();
                *p = (*p as f64 + 4.0 * g).round().clamp(0.0, 255.0) as u8;
            }
            Some((w, h, o, *bore))
        }
        "gamma" => {
            // darker, compressed shadows (gamma 1.8) like an underexposed phone frame
            let lut: Vec<u8> = (0..256).map(|i| (255.0 * (i as f64 / 255.0).powf(1.8)).round() as u8).collect();
            Some((w, h, img.iter().map(|&p| lut[p as usize]).collect(), *bore))
        }
        "crop43" => {
            // centred 4:3 subframe covering 60% of the short side (a narrower phone-like frame)
            let sh = (w.min(h) as f64 * 0.6) as usize;
            let (cw, ch) = if w >= h { (sh * 4 / 3, sh) } else { (sh, sh * 4 / 3) };
            let (cw, ch) = (cw.min(w), ch.min(h));
            let (x0, y0) = ((w - cw) / 2, (h - ch) / 2);
            let mut o = vec![0u8; cw * ch];
            for y in 0..ch { o[y * cw..(y + 1) * cw].copy_from_slice(&img[(y0 + y) * w + x0..(y0 + y) * w + x0 + cw]); }
            for s in rs.iter_mut() { s.x -= x0 as f64; s.y -= y0 as f64; }
            rs.retain(|s| s.x >= 0.0 && s.y >= 0.0 && s.x < cw as f64 && s.y < ch as f64);
            // new boresight: the reference star nearest the crop centre is not exact; use the full-frame boresight
            // shifted by the crop offset (crop is centred within 1 px, so the boresight is unchanged)
            Some((cw, ch, o, *bore))
        }
        _ => None,
    }
}
