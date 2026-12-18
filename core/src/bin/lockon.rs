//! lockon CLI: passes / look / solve-image / sim / replay.
use lockon_core::astro::{self, Observer};
use lockon_core::catalog::{star_name, Catalog};
use lockon_core::detect::{self, DetectParams};
use lockon_core::engine::{nominal_dev_cam, Engine, FrameIn};
use lockon_core::mathx::*;
use lockon_core::sim::{self, Rng, SimCamera};
use lockon_core::solve::{self, Cam, SolveParams};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../data")
}

fn engine_with_data() -> Engine {
    let cat = std::fs::read(data_dir().join("catalog.bin")).expect("catalog.bin");
    let mut e = Engine::new(&cat);
    let gp = std::fs::read_to_string(data_dir().join("gp.json")).expect("gp.json");
    e.load_gp_json(&gp).unwrap();
    e
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("help");
    match cmd {
        "passes" => {
            // passes <lat> <lon> [hours] [norad | filter-json] [min_el]
            let lat: f64 = args[2].parse().unwrap();
            let lon: f64 = args[3].parse().unwrap();
            let hours: f64 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(12.0);
            let sel = args.get(5).cloned().unwrap_or_else(|| "{\"visible_only\":true}".to_string());
            let filter = if sel.trim_start().starts_with('{') { sel } else { format!("{{\"norads\":[{}]}}", sel) };
            let min_el: f64 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(10.0);
            let mut e = engine_with_data();
            e.set_observer(lat, lon, 100.0);
            eprintln!("loaded {} satellites; groups {}", e.sats.len(), e.groups_json());
            let t0 = std::time::Instant::now();
            let v: Value = serde_json::from_str(&e.passes_filtered_json(now(), hours, min_el, &filter)).unwrap();
            eprintln!("filter {} -> {} satellites, {} passes, computed in {:.0} ms (core reports {} ms)", filter, v["n_satellites"], v["total"],
                t0.elapsed().as_secs_f64() * 1000.0, v["compute_ms"]);
            for p in v["passes"].as_array().unwrap().iter().take(40) {
                println!("{:<26} rise {} max_el {:5.1} vis {} mag {} groups {}", p["name"].as_str().unwrap(),
                    fmt_t(p["rise_unix"].as_f64().unwrap()), p["max_el"].as_f64().unwrap(), p["visible"], p["est_mag"], p["groups"]);
            }
        }
        "look" => {
            // look <norad> <lat> <lon> <unix>...
            let norad: u32 = args[2].parse().unwrap();
            let obs = Observer { lat_deg: args[3].parse().unwrap(), lon_deg: args[4].parse().unwrap(), alt_m: 0.0 };
            let e = engine_with_data();
            let s = e.sats.get(&norad).expect("sat");
            for t in &args[5..] {
                let t: f64 = t.parse().unwrap();
                let l = s.look(&obs, t).unwrap();
                println!("{:.1} az {:.4} el {:.4} range {:.3} sunlit {}", t, l.az, l.el, l.range_km, l.sunlit);
            }
        }
        "solve-image" => solve_image(&args[2..]),
        "sim" => run_sim(&args[2..]),
        "replay" => replay(Path::new(&args[2])),
        "blobs" => debug_blobs(&args[2]),
        "skytest" => skytest(&args[2..]),
        "teme" => debug_teme(args[2].parse().unwrap(), args[3].parse().unwrap()),
        _ => {
            eprintln!("usage: lockon passes <lat> <lon> [hours] [norad] | look <norad> <lat> <lon> <unix>.. | solve-image <pgm> <ra_deg> <dec_deg> <fov_x_deg> [prior_err_deg] | sim [scenario] | replay <session_dir>");
        }
    }
}

fn fmt_t(t: f64) -> String {
    let d = chrono::DateTime::from_timestamp(t as i64, 0).unwrap();
    d.format("%Y-%m-%d %H:%M:%S UTC").to_string()
}

/// Solve a real sky image in the inertial (J2000) frame with a prior pointing; validates the star-ID
/// pipeline on real camera data (e.g. ESA tetra3's sample images).
fn solve_image(a: &[String]) {
    let path = Path::new(&a[0]);
    let ra: f64 = a[1].parse().unwrap();
    let dec: f64 = a[2].parse().unwrap();
    let fov: f64 = a[3].parse().unwrap();
    let prior_err: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(8.0);
    let (w, h, img) = sim::read_pgm(path).expect("pgm");
    let cat = Catalog::from_bytes(&std::fs::read(data_dir().join("catalog.bin")).unwrap());
    let refs: Vec<V3> = cat.stars.iter().map(|s| s.v_j2000).collect();
    // Treat J2000 as the reference frame; put "up" (z) at the celestial pole so cone() min-elevation works.
    let mags: Vec<f32> = cat.stars.iter().map(|s| s.mag).collect();
    let fx = (w as f64 / 2.0) / (fov / 2.0 * D2R).tan();
    let cam = Cam { fx, fy: fx, cx: w as f64 / 2.0, cy: h as f64 / 2.0, w: w as f64, h: h as f64, k1: 0.0 };
    let t = std::time::Instant::now();
    let (blobs, st) = detect::detect(&img, w, h, w, &DetectParams::default());
    let dt_det = t.elapsed().as_secs_f64() * 1000.0;
    // prior: boresight offset by prior_err degrees
    let b = V3::new((dec * D2R).cos() * (ra * D2R).cos(), (dec * D2R).cos() * (ra * D2R).sin(), (dec * D2R).sin());
    let perp = b.cross(&V3::new(0.0, 0.0, 1.0)).normalize();
    let b_prior = axis_angle(&perp, prior_err * D2R) * b;
    let zc = b_prior;
    let xc = zc.cross(&V3::new(0.0, 0.0, 1.0)).normalize();
    let yc = zc.cross(&xc);
    let prior = M3::from_columns(&[xc, yc, zc]);
    let p = SolveParams { min_el_deg: -90.0, prior_radius_deg: prior_err + 5.0, ..SolveParams::default() };
    // cone() treats z as "up": in J2000 that would drop southern stars; disable via min_el -90.
    let t2 = std::time::Instant::now();
    let sol = solve::lost_in_space(&blobs, &cam, &refs, &mags, &prior, &p);
    let dt = t2.elapsed().as_secs_f64() * 1000.0;
    println!("{}: {}x{} blobs {} (bg {:.1} noise {:.1}) detect {:.1} ms", path.display(), w, h, blobs.len(), st.background, st.noise, dt_det);
    match sol {
        Some(s) => {
            let bo = s.r * V3::new(0.0, 0.0, 1.0);
            let sra = bo.y.atan2(bo.x) * R2D;
            let sdec = bo.z.asin() * R2D;
            let err = ang(&bo, &b) * R2D;
            let names: Vec<String> = s.matches.iter().filter_map(|&(_, c)| star_name(cat.stars[c].hip).map(|n| n.to_string())).collect();
            println!("  SOLVED ({}) in {:.1} ms: RA {:.3} Dec {:.3}  matched {}  rms {:.1}\"  k1 {:.3}  |  vs reference: {:.4} deg  prior was {:.1} deg off  {:?}",
                s.method, dt, (sra + 360.0) % 360.0, sdec, s.matches.len(), s.rms_arcsec, s.k1, err, prior_err, names);
        }
        None => println!("  NOT SOLVED in {:.1} ms", dt),
    }
}

struct Scenario {
    name: &'static str,
    compass_yaw_deg: f64,
    compass_tilt_deg: f64,
    dev_cam: M3,
    clock_skew_s: f64,
    cloud: f64,
    drop_every: usize,
    point_lag_deg: f64,
    fps: f64,
    /// no satellite in the images; bright fixed decoys (planet-like, not in the catalog) sit on the predicted track
    decoy: bool,
    /// no satellite; a bright camera-fixed spot (hot pixel cluster / flare) sits near the image centre, i.e.
    /// near the prediction while the user keeps the prediction centred
    hot_spot: bool,
}

fn run_sim(a: &[String]) {
    let which = a.first().map(|s| s.as_str()).unwrap_or("all");
    let alt_mount = M3::new(0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, -1.0);
    let scenarios = vec![
        Scenario { name: "nominal", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.0, drop_every: 0, point_lag_deg: 4.0, fps: 4.0, decoy: false, hot_spot: false },
        Scenario { name: "unknown_mount", compass_yaw_deg: -12.0, compass_tilt_deg: 2.0, dev_cam: alt_mount, clock_skew_s: 0.0, cloud: 0.0, drop_every: 0, point_lag_deg: 4.0, fps: 4.0, decoy: false, hot_spot: false },
        Scenario { name: "bad_compass_25deg", compass_yaw_deg: 25.0, compass_tilt_deg: 3.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.0, drop_every: 0, point_lag_deg: 4.0, fps: 4.0, decoy: false, hot_spot: false },
        Scenario { name: "clock_skew_0.3s", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.3, cloud: 0.0, drop_every: 0, point_lag_deg: 4.0, fps: 4.0, decoy: false, hot_spot: false },
        Scenario { name: "clouds_60pct", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.6, drop_every: 0, point_lag_deg: 4.0, fps: 4.0, decoy: false, hot_spot: false },
        Scenario { name: "dropped_frames", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.0, drop_every: 3, point_lag_deg: 4.0, fps: 4.0, decoy: false, hot_spot: false },
        Scenario { name: "sloppy_pointing_12deg", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.0, drop_every: 0, point_lag_deg: 12.0, fps: 4.0, decoy: false, hot_spot: false },
        Scenario { name: "decoy_no_satellite", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.0, drop_every: 0, point_lag_deg: 4.0, fps: 4.0, decoy: true, hot_spot: false },
        Scenario { name: "decoy_no_satellite_15fps", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.0, drop_every: 0, point_lag_deg: 4.0, fps: 15.0, decoy: true, hot_spot: false },
        Scenario { name: "steady_tracking_0.1deg", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.0, drop_every: 0, point_lag_deg: 0.1, fps: 15.0, decoy: false, hot_spot: false },
        Scenario { name: "hot_spot_steady_no_sat", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.0, drop_every: 0, point_lag_deg: 0.1, fps: 15.0, decoy: false, hot_spot: true },
        Scenario { name: "hot_spot_handheld_no_sat", compass_yaw_deg: 7.0, compass_tilt_deg: 1.0, dev_cam: nominal_dev_cam(), clock_skew_s: 0.0, cloud: 0.0, drop_every: 0, point_lag_deg: 4.0, fps: 4.0, decoy: false, hot_spot: true },
    ];
    let mut failures = 0;
    for sc in scenarios.iter().filter(|s| which == "all" || s.name == which) {
        let ok = sim_scenario(sc);
        if !ok {
            failures += 1;
        }
    }
    if failures > 0 {
        eprintln!("{failures} scenario(s) FAILED");
        std::process::exit(1);
    }
}

fn sim_scenario(sc: &Scenario) -> bool {
    let mut e = engine_with_data();
    let obs = Observer { lat_deg: 35.994, lon_deg: -78.899, alt_m: 120.0 };
    e.set_observer(obs.lat_deg, obs.lon_deg, obs.alt_m);
    // pick the next ISS pass (any) with max el > 45
    // deterministic: first ISS pass >45 deg after the GP epoch
    let epoch = e.sats.get(&25544).unwrap().epoch_unix;
    let v: Value = serde_json::from_str(&e.passes_json(epoch, 72.0, 45.0, 25544)).unwrap();
    let p = &v["passes"][0];
    eprintln!("sim pass: rise {} max_el {:.1}", fmt_t(p["rise_unix"].as_f64().unwrap()), p["max_el"].as_f64().unwrap());
    let (rise, set) = (p["rise_unix"].as_f64().unwrap(), p["set_unix"].as_f64().unwrap());
    e.set_target(25544);
    if std::env::var("LO_NOGATE").is_ok() {
        // baseline: pre-gate behaviour (promote on the 2nd consecutive hit)
        e.cfg.gate_tol_deg = 1e9;
        e.cfg.gate_sep_factor = 0.0;
    }
    let world = engine_with_data();
    let iss = world.sats.get(&25544).unwrap();
    let (w, h) = (1920usize, 1440usize);
    let mut scam = SimCamera::iphone_main(w, h);
    scam.cloud = sc.cloud;
    let cam = scam.cam;
    let mut rng = Rng::new(7);
    let cat = &world.cat;
    let mags: Vec<f32> = cat.stars.iter().map(|s| s.mag).collect();
    let compass_err = axis_angle(&V3::new(0.0, 0.0, 1.0), sc.compass_yaw_deg * D2R) * axis_angle(&V3::new(1.0, 0.0, 0.0), sc.compass_tilt_deg * D2R);
    let exposure = 0.25;
    let mut t = rise + 90.0;
    let mut i = 0usize;
    let mut last: Value = Value::Null;
    let mut states = std::collections::BTreeMap::new();
    let mut compass_seen = None;
    let mut ms_total = 0.0;
    let mut n_proc = 0;
    // decoys: fixed sky points (ENU) on the predicted track every 15 s, each as bright as a planet (mag -1.5)
    let decoys: Vec<V3> = if sc.decoy {
        let mut v = Vec::new();
        let mut td = rise + 100.0;
        while td < set - 100.0 { v.push(iss.apparent_dir(&obs, td, true).unwrap()); td += 15.0; }
        v
    } else { Vec::new() };
    let decoy_mag = -1.5 - 2.5 * (decoys.len().max(1) as f64).log10();
    let mut track_frames = 0;
    let (mut first_acq, mut first_track) = (None::<f64>, None::<f64>);
    while t < set - 90.0 {
        i += 1;
        t += 1.0 / sc.fps;
        if sc.drop_every > 0 && i % sc.drop_every == 0 {
            continue;
        }
        let t_mid = t + exposure / 2.0;
        let sat_dir = iss.apparent_dir(&obs, t_mid, true).unwrap();
        let (saz, sel) = astro::az_el(&sat_dir);
        // human pointing: boresight wobbles around the satellite
        let wob = sc.point_lag_deg * D2R;
        let bore = astro::enu_from_az_el(saz + (wob * R2D) * (0.3 * t).sin() / sel.to_radians().cos().max(0.2), sel + (wob * R2D) * 0.5 * (0.23 * t).cos());
        let up = V3::new(0.0, 0.0, 1.0);
        let xc = bore.cross(&up).normalize();
        let yc = bore.cross(&xc);
        let att_true = M3::from_columns(&[xc, yc, bore]) * axis_angle(&V3::new(0.0, 0.0, 1.0), 0.2 * (0.1 * t).sin());
        let rdev_true = att_true * sc.dev_cam.transpose();
        let rdev_rep = compass_err * rdev_true;
        let refs = cat.enu_vectors(&obs, t_mid, true);
        let samples: Vec<V3> = (0..16).map(|k| iss.apparent_dir(&obs, t + exposure * (k as f64 + 0.5) / 16.0, true).unwrap()).collect();
        let img = if sc.hot_spot {
            let mut im = sim::render(&scam, &refs, &mags, &att_true, None, &mut rng);
            // camera-fixed spot 0.25 deg right / 0.1 deg below centre, as bright as a mag ~0 star
            let (hx, hy) = (cam.cx + 0.25 / cam.pixel_scale_deg(), cam.cy + 0.1 / cam.pixel_scale_deg());
            for y in (hy as i64 - 4)..=(hy as i64 + 4) {
                for x in (hx as i64 - 4)..=(hx as i64 + 4) {
                    let d2 = (x as f64 - hx).powi(2) + (y as f64 - hy).powi(2);
                    let k = y as usize * w + x as usize;
                    im[k] = (im[k] as f64 + 180.0 * (-d2 / (2.0 * 1.3 * 1.3)).exp()).min(255.0) as u8;
                }
            }
            im
        } else if sc.decoy {
            sim::render(&scam, &refs, &mags, &att_true, Some((&decoys, decoy_mag)), &mut rng)
        } else {
            sim::render(&scam, &refs, &mags, &att_true, Some((&samples, -1.5)), &mut rng)
        };
        let f = FrameIn { unix_time: t + sc.clock_skew_s, exposure_s: exposure, width: w, height: h, stride: w,
            fx: cam.fx, fy: cam.fy, cx: cam.cx, cy: cam.cy, r_enu_dev: m3_to_rows(&rdev_rep), row_time_s: 0.0 };
        let r: Value = serde_json::from_str(&e.process_frame_json(&f, &img)).unwrap();
        if std::env::var("LO_SIMDBG2").is_ok() && i < 30 {
            let tg = &r["target"];
            eprintln!("i {} state {} solve {} need_stars {} el {} cands {} acq_hits {} held {} found {} streak {} rate {}", i, r["state"], r["solve"]["method"], tg["need_stars"], tg["el"], tg["candidates"], tg["acq_hits"], tg["acq_held_pixel"], tg["found"], tg["streak_candidates"], tg["rate_deg_s"]);
        }
        if std::env::var("LO_SIMDBG").is_ok() && i % 150 == 1 {
            eprintln!("i {} solve {} {} state {} target {}", i, r["solve"]["method"], r["solve"]["matched"], r["state"], r["target"]);
        }
        ms_total += r["proc_ms"].as_f64().unwrap_or(0.0);
        n_proc += 1;
        *states.entry(r["state"].as_str().unwrap_or("?").to_string()).or_insert(0) += 1;
        if r["state"] == "TRACK" { track_frames += 1; first_track.get_or_insert(t); }
        if r["state"] == "ACQUIRE" && r["target"]["need_stars"] != true { first_acq.get_or_insert(t); }
        if let Some(c) = r["heading_err_deg"].as_f64() {
            compass_seen = Some(c);
        }
        last = r;
    }
    let lock = &last["lock"];
    let med = lock["median_resid_deg"].as_f64().unwrap_or(99.0);
    let cross = lock["median_abs_cross_deg"].as_f64().unwrap_or(99.0);
    let along = lock["median_abs_along_deg"].as_f64().unwrap_or(99.0);
    let pct = lock["tracked_pct"].as_f64().unwrap_or(0.0);
    let expect_ok = if sc.decoy || sc.hot_spot { track_frames == 0 } else { match sc.name {
        "clock_skew_0.3s" => cross < 0.03 && along > 2.0 * cross && pct > 50.0,
        "clouds_60pct" => pct > 60.0 && med < 0.06,
        _ => pct > 90.0 && med < 0.05,
    } };
    println!(
        "[{}] {:<22} frames {:>4}  tracked {:>5.1}%  median resid {:.4}°  |cross| {:.4}°  |along| {:.4}°  heading err est {:?} (truth {:+.1})  mount {}  avg {:.0} ms/frame  gate rejects {} px-held {}  time-to-lock {}  states {:?}",
        if expect_ok { "PASS" } else { "FAIL" }, sc.name, n_proc, pct, med, cross, along, compass_seen, -sc.compass_yaw_deg,
        last["dev_cam"], ms_total / n_proc.max(1) as f64, lock["gate_rejects"], lock["held_pixel_fixed"],
        match (first_acq, first_track) { (Some(a), Some(b)) => format!("{:.2}s", b - a), _ => "-".into() }, states
    );
    expect_ok
}

fn replay(dir: &Path) {
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).expect("meta.json")).unwrap();
    let cat = std::fs::read(data_dir().join("catalog.bin")).unwrap();
    let mut e = Engine::new(&cat);
    let gp_path = dir.join(meta["gp_json_file"].as_str().unwrap_or("gp.json"));
    let gp = std::fs::read_to_string(&gp_path).unwrap_or_else(|_| std::fs::read_to_string(data_dir().join("gp.json")).unwrap());
    e.load_gp_json(&gp).unwrap();
    let o = &meta["observer"];
    e.set_observer(o["lat"].as_f64().unwrap_or(0.0), o["lon"].as_f64().unwrap_or(0.0), o["alt_m"].as_f64().unwrap_or(0.0));
    e.set_target(meta["target_norad"].as_i64().unwrap_or(0) as i32);
    let lines = std::fs::read_to_string(dir.join("frames.jsonl")).expect("frames.jsonl");
    let (mut n, mut with_img, mut solved_live, mut solved_replay) = (0, 0, 0, 0);
    for line in lines.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        n += 1;
        if v["result"]["solve"]["ok"].as_bool() == Some(true) {
            solved_live += 1;
        }
        let Some(pgm) = v["pgm"].as_str() else { continue };
        let Some((w, h, img)) = sim::read_pgm(&dir.join(pgm)) else { continue };
        with_img += 1;
        let fr = &v["frame"];
        let g = |k: &str| fr[k].as_f64().unwrap_or(0.0);
        let rows: Vec<f64> = fr["r_enu_dev"].as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect()).unwrap_or(vec![0.0; 9]);
        let f = FrameIn { unix_time: g("unix_time"), exposure_s: g("exposure_s"), width: w, height: h, stride: w,
            fx: g("fx"), fy: g("fy"), cx: g("cx"), cy: g("cy"), r_enu_dev: rows.try_into().unwrap_or([0.0; 9]), row_time_s: g("row_time_s") };
        let r: Value = serde_json::from_str(&e.process_frame_json(&f, &img)).unwrap();
        if r["solve"]["ok"].as_bool() == Some(true) {
            solved_replay += 1;
        }
        println!("{} blobs {:>3} solve {:<14} matched {:>3} rms {:>7}\" heading_err {:>7} state {:<9} target {}",
            pgm, r["n_blobs"], r["solve"]["method"].as_str().unwrap_or("-"), r["solve"]["matched"], r["solve"]["rms_arcsec"],
            r["heading_err_deg"], r["state"].as_str().unwrap_or("-"),
            if r["target"].is_null() { "-".to_string() } else { format!("found={} resid={} cross={} along={}", r["target"]["found"], r["target"]["resid_deg"], r["target"]["cross_deg"], r["target"]["along_deg"]) });
    }
    println!("frames logged {n}, live star solves {solved_live}; frames with images {with_img}, replay solves {solved_replay}");
}

#[allow(dead_code)]
pub fn debug_teme(norad: u32, t: f64) {
    let e = engine_with_data();
    let s = e.sats.get(&norad).unwrap();
    let r = s.teme(t).unwrap();
    let jd = astro::jd_from_unix(t);
    let ecef = astro::r_ecef_inertial(jd) * r;
    println!("epoch_unix {:.3} teme {:.3} {:.3} {:.3} ecef {:.3} {:.3} {:.3} gmst_deg {:.6}", s.epoch_unix, r.x, r.y, r.z, ecef.x, ecef.y, ecef.z, astro::gmst(jd) * R2D);
}

#[allow(dead_code)]
pub fn debug_blobs(path: &str) {
    let (w, h, img) = sim::read_pgm(Path::new(path)).unwrap();
    let (b, st) = detect::detect(&img, w, h, w, &DetectParams::default());
    println!("bg {} noise {} n {}", st.background, st.noise, b.len());
    for x in b.iter().take(25) {
        println!("{:7.1} {:7.1} flux {:8.0} peak {:5.0} area {:4} fwhm {:4.2} elong {:4.2}", x.px, x.py, x.flux, x.peak, x.area, x.fwhm, x.elong);
    }
}

/// Monte-Carlo star-fix test for the phone's wide camera: random pointings, compass errors,
/// sky brightness limits. Reports success rate, attitude error and timing.
pub fn skytest(a: &[String]) {
    let limit: f32 = a.first().and_then(|s| s.parse().ok()).unwrap_or(4.0);
    let n: usize = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(50);
    let fov_x: f64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(69.0);
    let compass_deg: f64 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let world = engine_with_data();
    let mut e = engine_with_data();
    let obs = Observer { lat_deg: 35.994, lon_deg: -78.899, alt_m: 120.0 };
    e.set_observer(obs.lat_deg, obs.lon_deg, obs.alt_m);
    let (w, h) = (1920usize, 1440usize);
    let mut sc = SimCamera::iphone_main(w, h);
    sc.cam.fx = (w as f64 / 2.0) / (fov_x / 2.0 * D2R).tan();
    sc.cam.fy = sc.cam.fx;
    sc.limit_mag = limit;
    sc.background = 40.0;
    sc.noise = 4.0;
    let mags: Vec<f32> = world.cat.stars.iter().map(|s| s.mag).collect();
    let mut rng = Rng::new(42);
    let (mut ok, mut errs, mut ms) = (0, Vec::new(), Vec::new());
    let t0 = 1797_550_000.0;
    for k in 0..n {
        let t = t0 + k as f64 * 3600.0 * 0.37;
        let az = rng.uniform() * 360.0;
        let el = 25.0 + rng.uniform() * 60.0;
        let bore = astro::enu_from_az_el(az, el);
        let xc = bore.cross(&V3::new(0.0, 0.0, 1.0)).normalize();
        let yc = bore.cross(&xc);
        let att = M3::from_columns(&[xc, yc, bore]) * axis_angle(&V3::new(0.0, 0.0, 1.0), (rng.uniform() - 0.5) * 0.5);
        let refs = world.cat.enu_vectors(&obs, t, true);
        let img = sim::render(&sc, &refs, &mags, &att, None, &mut rng);
        let err_rot = axis_angle(&V3::new(0.0, 0.0, 1.0), (rng.uniform() * 2.0 - 1.0) * compass_deg * D2R);
        let rdev = err_rot * att * nominal_dev_cam().transpose();
        e.reset_tracking();
        let f = FrameIn { unix_time: t - 0.125, exposure_s: 0.25, width: w, height: h, stride: w, fx: sc.cam.fx, fy: sc.cam.fy, cx: sc.cam.cx, cy: sc.cam.cy, r_enu_dev: m3_to_rows(&rdev), row_time_s: 0.0 };
        let r: Value = serde_json::from_str(&e.process_frame_json(&f, &img)).unwrap();
        ms.push(r["proc_ms"].as_f64().unwrap_or(0.0));
        if r["solve"]["ok"].as_bool() == Some(true) {
            let baz = r["solve"]["boresight_az"].as_f64().unwrap();
            let bel = r["solve"]["boresight_el"].as_f64().unwrap();
            let err = ang(&astro::enu_from_az_el(baz, bel), &bore) * R2D;
            if err < 0.2 {
                ok += 1;
            } else {
                eprintln!("  WRONG solve: err {:.2} deg matched {}", err, r["solve"]["matched"]);
            }
            errs.push(err);
        }
    }
    let mut m2 = ms.clone();
    println!("skytest limit_mag {limit} fov {fov_x} compass ±{compass_deg}°: correct {ok}/{n}, median pointing error {:?} deg, median {:.0} ms, max {:.0} ms",
        median(&mut errs).map(|x| round_to(x, 4)), median(&mut m2).unwrap_or(0.0), ms.iter().cloned().fold(0.0, f64::max));
}
