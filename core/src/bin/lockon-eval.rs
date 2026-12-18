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
    let mut refs_in: Vec<Value> = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(eval_dir().join("ref")).expect("eval/ref").filter_map(|e| e.ok()).map(|e| e.path()).collect();
    names.sort();
    for p in names {
        if let Ok(v) = serde_json::from_str::<Value>(&std::fs::read_to_string(&p).unwrap()) {
            if v["accepted"].as_bool() == Some(true) { refs_in.push(v); }
        }
    }
    let cat = Catalog::from_bytes(&std::fs::read(root().join("data/catalog.bin")).unwrap());
    let refs: Vec<V3> = cat.stars.iter().map(|s| s.v_j2000).collect();
    let mags: Vec<f32> = cat.stars.iter().map(|s| s.mag).collect();
    let dp = DetectParams::default();
    let sp = SolveParams { min_el_deg: -90.0, ..SolveParams::default() };
    let mut rng = Rng::new(2026);
    let mut out = Vec::new();
    for r in &refs_in {
        let id = r["id"].as_str().unwrap().to_string();
        if let Some(o) = &only { if o != &id { continue; } }
        let Some((w, h, img)) = read_pgm(&eval_dir().join(format!("frames/{id}.pgm"))) else { continue };
        let t = Instant::now();
        let (blobs, st) = detect::detect(&img, w, h, w, &dp);
        let det_ms = t.elapsed().as_secs_f64() * 1000.0;
        let scale = r["scale_deg_px"].as_f64().unwrap();
        let fov = r["fov_x_deg"].as_f64().unwrap();
        let fx = R2D / scale;
        let bore_ref = radec(r["ra"].as_f64().unwrap(), r["dec"].as_f64().unwrap());
        let tol_deg = (3.0 * scale).max(0.1);
        // ---- detection recall: reference stars that tetra3's extractor also saw (centroid_px != null)
        let rs: Vec<&Value> = r["stars"].as_array().unwrap().iter().filter(|s| !s["centroid_px"].is_null()).collect();
        let mut by_mag = [(0usize, 0usize); 4]; // <2, 2-3.5, 3.5-5, >5
        let mut found = 0;
        for s in &rs {
            let (x, y, m) = (s["x"].as_f64().unwrap(), s["y"].as_f64().unwrap(), s["mag"].as_f64().unwrap());
            let k = if m < 2.0 { 0 } else if m < 3.5 { 1 } else if m < 5.0 { 2 } else { 3 };
            by_mag[k].0 += 1;
            if blobs.iter().any(|b| (b.px - x).hypot(b.py - y) < 3.0) { found += 1; by_mag[k].1 += 1; }
        }
        // ---- lost in space with compass-grade priors
        let mut lis = Vec::new();
        let mut good: Option<(M3, f64)> = None;
        for &off in &[5.0, 15.0, 25.0] {
            for trial in 0..3 {
                let fe = 1.0 + (rng.uniform() - 0.5) * 0.04; // +/-2% focal length uncertainty
                let cam = Cam { fx: fx * fe, fy: fx * fe, cx: w as f64 / 2.0, cy: h as f64 / 2.0, w: w as f64, h: h as f64, k1: 0.0 };
                let prior = att_from_bore(&perturb(&bore_ref, off, &mut rng), rng.uniform() * 6.28);
                let p = SolveParams { prior_radius_deg: off.max(10.0) + 5.0, ..sp.clone() };
                let t = Instant::now();
                let s = solve::lost_in_space(&blobs, &cam, &refs, &mags, &prior, &p);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let (res, err, nm, rms) = match &s {
                    Some(s) => {
                        let e = ang(&(s.r * V3::new(0.0, 0.0, 1.0)), &bore_ref) * R2D;
                        if e < tol_deg && good.is_none() { good = Some((s.r, s.k1)); }
                        (if e < tol_deg { "correct" } else { "WRONG" }, e, s.matches.len(), s.rms_arcsec)
                    }
                    None => ("unsolved", f64::NAN, 0, f64::NAN),
                };
                lis.push(json!({"prior_off_deg": off, "trial": trial, "result": res, "err_deg": err, "matched": nm, "rms_arcsec": rms, "ms": ms}));
            }
        }
        // ---- whole-field accuracy of our solution: project every reference star, pixel residual
        let mut field = Value::Null;
        let mut track = Vec::new();
        if let Some((att, k1)) = good {
            let cam = Cam { fx, fy: fx, cx: w as f64 / 2.0, cy: h as f64 / 2.0, w: w as f64, h: h as f64, k1 };
            let mut rp: Vec<f64> = Vec::new();
            for s in r["stars"].as_array().unwrap() {
                let v = radec(s["ra"].as_f64().unwrap(), s["dec"].as_f64().unwrap());
                if let Some((u, vv)) = cam.project(&(att.transpose() * v)) {
                    rp.push((u - s["x"].as_f64().unwrap()).hypot(vv - s["y"].as_f64().unwrap()));
                }
            }
            let n = rp.len();
            field = json!({"n": n, "median_px": pct(&mut rp.clone(), 0.5), "p90_px": pct(&mut rp, 0.9), "scale_deg_px": scale});
            for _ in 0..5 {
                let prior = axis_angle(&perturb(&V3::new(0.0, 0.0, 1.0), 90.0, &mut rng), 0.5 * D2R) * att;
                let t = Instant::now();
                let s = solve::track(&blobs, &cam, &refs, &mags, &prior, &sp);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                track.push(match s {
                    Some(s) => json!({"ok": ang(&(s.r * V3::new(0.0,0.0,1.0)), &(att * V3::new(0.0,0.0,1.0))) * R2D < 0.05, "matched": s.matches.len(), "ms": ms}),
                    None => json!({"ok": false, "ms": ms}),
                });
            }
        }
        let n_ok = lis.iter().filter(|x| x["result"] == "correct").count();
        let n_wrong = lis.iter().filter(|x| x["result"] == "WRONG").count();
        let n_tr = track.iter().filter(|x| x["ok"] == true).count();
        println!("{id} fov {:5.1} blobs {:>4} recall {:>3}/{:<3} [<2:{}/{} 2-3.5:{}/{} 3.5-5:{}/{} >5:{}/{}]  LIS {}/9 wrong {}  track {}/{}  field med {:.2}px  {:.0}ms",
            fov, blobs.len(), found, rs.len(), by_mag[0].1, by_mag[0].0, by_mag[1].1, by_mag[1].0, by_mag[2].1, by_mag[2].0, by_mag[3].1, by_mag[3].0,
            n_ok, n_wrong, n_tr, track.len(), field["median_px"].as_f64().unwrap_or(f64::NAN), det_ms);
        out.push(json!({"id": id, "w": w, "h": h, "fov": fov, "scale_deg_px": scale, "n_blobs": blobs.len(), "background": st.background, "noise": st.noise, "detect_ms": det_ms,
            "detect": {"ref_stars": rs.len(), "found": found, "by_mag": by_mag.iter().map(|(n, f)| json!([n, f])).collect::<Vec<_>>()},
            "lis": lis, "track": track, "field": field,
            "blobs": blobs.iter().take(150).map(|b| json!([round_to(b.px,2), round_to(b.py,2), round_to(b.flux,1), round_to(b.fwhm,2), round_to(b.elong,2)])).collect::<Vec<_>>()}));
    }
    // summary
    let n = out.len();
    let tot = |f: &dyn Fn(&Value) -> usize| out.iter().map(|o| f(o)).sum::<usize>();
    let lis_ok = tot(&|o| o["lis"].as_array().unwrap().iter().filter(|x| x["result"] == "correct").count());
    let lis_wrong = tot(&|o| o["lis"].as_array().unwrap().iter().filter(|x| x["result"] == "WRONG").count());
    let lis_n = tot(&|o| o["lis"].as_array().unwrap().len());
    let rf = tot(&|o| o["detect"]["found"].as_u64().unwrap() as usize);
    let rn = tot(&|o| o["detect"]["ref_stars"].as_u64().unwrap() as usize);
    let imgs_solved = out.iter().filter(|o| o["lis"].as_array().unwrap().iter().any(|x| x["result"] == "correct")).count();
    println!("SUMMARY images {n}  any-solve {imgs_solved}/{n}  LIS trials correct {lis_ok}/{lis_n} WRONG {lis_wrong}  detect recall {rf}/{rn} = {:.1}%", 100.0 * rf as f64 / rn.max(1) as f64);
    std::fs::write(eval_dir().join("results_stars.json"), serde_json::to_string(&out).unwrap()).unwrap();
}
