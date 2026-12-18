//! lockon-demo: renders a SIMULATED pass for a demo video.
//! The sky (stars from the catalog, satellite from its published orbit) is synthetic; every overlay value
//! (star ID, compass error, prediction, acquisition, lock, residuals) is produced by the real Lock-On engine
//! processing those synthetic frames, exactly as on the phone.
//! usage: lockon-demo OUTDIR [norad lat lon start_unix]
//! writes OUTDIR/fNNNNN.gray (display frame, portrait 1206x1608, 8-bit) and OUTDIR/frames.jsonl
use lockon_core::astro::{self, Observer};
use lockon_core::engine::{nominal_dev_cam, Engine, FrameIn};
use lockon_core::mathx::*;
use lockon_core::sim::{self, Rng, SimCamera};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;

fn data_dir() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../data") }
fn engine() -> Engine {
    let mut e = Engine::new(&std::fs::read(data_dir().join("catalog.bin")).unwrap());
    e.load_gp_json(&std::fs::read_to_string(data_dir().join("gp.json")).unwrap()).unwrap();
    e
}
fn smooth(x: f64) -> f64 { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) }
fn m3_rows(m: &M3) -> [f64; 9] { [m[(0,0)], m[(0,1)], m[(0,2)], m[(1,0)], m[(1,1)], m[(1,2)], m[(2,0)], m[(2,1)], m[(2,2)]] }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(&a[1]);
    std::fs::create_dir_all(&out).unwrap();
    let norad: u32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(48274);
    let obs = Observer { lat_deg: a.get(3).and_then(|s| s.parse().ok()).unwrap_or(29.969), lon_deg: a.get(4).and_then(|s| s.parse().ok()).unwrap_or(-95.697), alt_m: 45.0 };
    let mut e = engine();
    e.set_observer(obs.lat_deg, obs.lon_deg, obs.alt_m);
    let t_search: f64 = a.get(5).and_then(|s| s.parse().ok()).unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64());
    let pv: Value = serde_json::from_str(&e.passes_filtered_json(t_search, 240.0, 30.0, &json!({"norads": [norad], "visible_only": true}).to_string())).unwrap();
    // highest visible pass in the window
    let p = pv["passes"].as_array().unwrap().iter().max_by(|x, y| x["max_el"].as_f64().partial_cmp(&y["max_el"].as_f64()).unwrap()).expect("no visible pass").clone();
    let (rise, set, tmax) = (p["rise_unix"].as_f64().unwrap(), p["set_unix"].as_f64().unwrap(), p["max_unix"].as_f64().unwrap());
    let world = engine();
    let sat = world.sats.get(&norad).unwrap();
    // choose a sunlit stretch around the peak
    let sunlit = |t: f64| world.sats.get(&norad).unwrap().look(&obs, t).map(|l| l.sunlit).unwrap_or(false);
    let mut t_end = tmax + 15.0;
    while !sunlit(t_end) && t_end > rise + 60.0 { t_end -= 5.0; }
    let dur_track = 26.0;
    let pan = 4.5;
    let t_video0 = t_end - dur_track - pan - 2.0;
    eprintln!("pass {} rise {} max_el {} peak {} video window {:.0}..{:.0} (sunlit at end {})", p["name"], rise, p["max_el"], tmax, t_video0, t_end, sunlit(t_end));
    e.set_target(norad as i32);

    let (w, h) = (1920usize, 1440usize);
    let mut scam = SimCamera::iphone_main(w, h);
    if let Ok(k) = std::env::var("DEMO_K1") { scam.cam.k1 = k.parse().unwrap(); }
    let max_frames: usize = std::env::var("DEMO_MAX").ok().and_then(|x| x.parse().ok()).unwrap_or(usize::MAX);
    let cam = scam.cam;
    let mut rng = Rng::new(11);
    let mags: Vec<f32> = world.cat.stars.iter().map(|s| s.mag).collect();
    let compass_err = axis_angle(&V3::new(0.0, 0.0, 1.0), 6.0 * D2R) * axis_angle(&V3::new(1.0, 0.0, 0.0), 1.2 * D2R);
    let dev_cam = nominal_dev_cam();
    let lead_s = 0.12; // the "real" satellite runs ~1 km ahead of its published orbit
    let vfps = 30.0;
    let every = 3; // engine at 10 fps
    let exposure = 0.1;
    let (dw, dh) = (1206usize, 1608usize);
    let s = dw as f64 / h as f64; // display px per sensor px
    let mut jl = std::fs::File::create(out.join("frames.jsonl")).unwrap();
    let mut last_r = Value::Null;
    let n = ((t_end - t_video0) * vfps) as usize;
    let start_dir = {
        let d = sat.apparent_dir(&obs, t_video0, true).unwrap();
        let (az, el) = astro::az_el(&d);
        (az - 55.0, (el - 30.0).max(16.0))
    };
    for i in 0..n.min(max_frames) {
        let t = t_video0 + i as f64 / vfps;
        let tv = i as f64 / vfps;
        let sat_dir = sat.apparent_dir(&obs, t + lead_s, true).unwrap();
        let (saz, sel) = astro::az_el(&sat_dir);
        // where the user aims: start low-left, hold 1.5 s, pan to the satellite, then follow it with a small lag/wobble
        let k = smooth((tv - 1.5) / pan);
        let mut daz = saz - start_dir.0; if daz > 180.0 { daz -= 360.0 } if daz < -180.0 { daz += 360.0 }
        let wob = 0.35 * (1.0 - k) + 0.22;
        let baz = start_dir.0 + daz * k + wob * ((0.9 * tv).sin() + 0.4 * (2.3 * tv).sin()) / sel.to_radians().cos().max(0.2) - 0.6 * k;
        let bel = start_dir.1 + (sel - start_dir.1) * k + wob * 0.6 * ((0.7 * tv).cos() + 0.3 * (1.9 * tv).sin()) - 0.4 * k;
        let bore = astro::enu_from_az_el(baz, bel);
        let up = V3::new(0.0, 0.0, 1.0);
        let xc = bore.cross(&up).normalize();
        let yc = bore.cross(&xc);
        // portrait hold: sensor u axis points down the sky; small hand roll
        let att_true = M3::from_columns(&[xc, yc, bore]) * axis_angle(&V3::new(0.0, 0.0, 1.0), 90f64.to_radians() + 0.03 * (0.5 * tv).sin());
        let rdev_rep = compass_err * (att_true * dev_cam.transpose());
        let t_mid = t + exposure / 2.0;
        let refs = world.cat.enu_vectors(&obs, t_mid, true);
        let samples: Vec<V3> = (0..12).map(|j| sat.apparent_dir(&obs, t + lead_s + exposure * (j as f64 + 0.5) / 12.0, true).unwrap()).collect();
        let img = sim::render(&scam, &refs, &mags, &att_true, Some((&samples, -1.5)), &mut rng);
        let mut rec = json!({"i": i, "tv": tv, "t": t});
        if i % every == 0 {
            let f = FrameIn { unix_time: t, exposure_s: exposure, width: w, height: h, stride: w, fx: cam.fx, fy: cam.fy, cx: cam.cx, cy: cam.cy, r_enu_dev: m3_rows(&rdev_rep), row_time_s: 0.0 };
            last_r = serde_json::from_str(&e.process_frame_json(&f, &img)).unwrap();
            last_r["blobs"] = Value::Null;
            rec["engine_frame"] = json!(true);
        }
        let g: Value = serde_json::from_str(&e.guide_json(t, &m3_rows(&rdev_rep), w as u32, h as u32, cam.fx, cam.fy, cam.cx, cam.cy)).unwrap();
        rec["r"] = last_r.clone();
        rec["g"] = g;
        // true elevation / azimuth on a coarse display grid (for sky gradient + tree line), display = rotate sensor 90 deg
        let (gx, gy) = (41usize, 53usize);
        let mut els = Vec::with_capacity(gx * gy);
        let mut azs = Vec::with_capacity(gx * gy);
        for yi in 0..gy {
            for xi in 0..gx {
                let (dx, dy) = (xi as f64 / (gx - 1) as f64 * dw as f64, yi as f64 / (gy - 1) as f64 * dh as f64);
                let (u, v) = (dy / s, h as f64 - 1.0 - dx / s);
                let d = att_true * cam.ray(u, v);
                let (az, el) = astro::az_el(&d);
                els.push(round_to(el, 3));
                azs.push(round_to(az, 2));
            }
        }
        rec["el_grid"] = json!(els);
        rec["az_grid"] = json!(azs);
        rec["grid"] = json!([gx, gy]);
        rec["sat_true"] = json!({"az": saz, "el": sel});
        writeln!(jl, "{}", rec).unwrap();
        // display frame: rotate + resample (nearest-ish bilinear) to dw x dh
        let mut d = vec![0u8; dw * dh];
        for y in 0..dh {
            let u = y as f64 / s;
            for x in 0..dw {
                let v = h as f64 - 1.0 - x as f64 / s;
                let (u0, v0) = (u.floor() as usize, v.floor().max(0.0) as usize);
                let (fu, fv) = (u - u0 as f64, v - v0 as f64);
                let (u1, v1) = ((u0 + 1).min(w - 1), (v0 + 1).min(h - 1));
                let px = |uu: usize, vv: usize| img[vv * w + uu] as f64;
                let val = px(u0, v0) * (1.0 - fu) * (1.0 - fv) + px(u1, v0) * fu * (1.0 - fv) + px(u0, v1) * (1.0 - fu) * fv + px(u1, v1) * fu * fv;
                d[y * dw + x] = val.round().clamp(0.0, 255.0) as u8;
            }
        }
        std::fs::write(out.join(format!("f{:05}.gray", i)), &d).unwrap();
        if i % 90 == 0 {
            eprintln!("frame {i}/{n} state {} stars {} hits {}", last_r["state"], last_r["solve"]["matched"], last_r["target"]["acq_hits"]);
        }
    }
    eprintln!("lock {}", last_r["lock"]);
    std::fs::write(out.join("meta.json"), json!({"pass": p, "observer": [obs.lat_deg, obs.lon_deg], "display": [dw, dh], "sensor": [w, h], "scale": s, "lead_s": lead_s, "compass_err_deg": 6.0, "engine_fps": vfps / every as f64, "exposure": exposure, "vfps": vfps}).to_string()).unwrap();
}
