//! eval_orbit: dump Lock-On's orbit/pass/astro outputs for a stratified sample so eval/orbit/compare.py
//! can score them against Skyfield (independent SGP4 + frames + JPL ephemeris).
//! usage: eval_orbit [out.json]   (default ../eval/orbit/ours.json)
use lockon_core::astro::{self, Observer};
use lockon_core::engine::Engine;
use lockon_core::mathx::*;
use lockon_core::orbit::{self, Sat};
use serde_json::{json, Value};
use std::time::Instant;

struct Lcg(u64);
impl Lcg {
    fn f(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn main() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let out_path = std::env::args().nth(1).map(std::path::PathBuf::from).unwrap_or(root.join("eval/orbit/ours.json"));
    let gp = std::fs::read_to_string(root.join("data/gp.json")).unwrap();
    let raw: Vec<Value> = serde_json::from_str(&gp).unwrap();
    // stratified sample: by group, plus forced objects and every high-ecc object
    let mut rng = Lcg(20261217);
    let mut pick: Vec<usize> = Vec::new();
    let mut by_group: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for (i, v) in raw.iter().enumerate() {
        let g = v["LOCKON_GROUPS"].as_array().and_then(|a| a.first()).and_then(|x| x.as_str()).unwrap_or("none").to_string();
        by_group.entry(g).or_default().push(i);
        let n = v["NORAD_CAT_ID"].as_u64().unwrap_or(0);
        if n == 25544 || n == 100903 || n == 48274 || n == 20580 || v["ECCENTRICITY"].as_f64().unwrap_or(0.0) > 0.05 {
            pick.push(i);
        }
    }
    for (_, ids) in &by_group {
        let k = if ids.len() > 1000 { 200 } else { ids.len().min(30) };
        for _ in 0..k {
            pick.push(ids[(rng.f() * ids.len() as f64) as usize]);
        }
    }
    pick.sort();
    pick.dedup();
    let sats: Vec<Sat> = pick.iter().filter_map(|&i| serde_json::from_value::<sgp4::Elements>(raw[i].clone()).ok().and_then(|e| Sat::from_elements(&e))).collect();
    eprintln!("sample {} sats", sats.len());
    let sites = [("durham", 35.99, -78.90, 100.0), ("sydney", -33.87, 151.21, 30.0), ("tromso", 69.65, 18.96, 10.0)];
    let t_pass0 = 1797465600.0; // 2026-12-18T00:00:00Z
    // 1) look angles + sunlit at random times within +/-3 d of each sat's epoch
    let mut looks = Vec::new();
    for s in &sats {
        for (sn, la, lo, al) in sites {
            let obs = Observer { lat_deg: la, lon_deg: lo, alt_m: al };
            for _ in 0..4 {
                let t = (s.epoch_unix + (rng.f() * 6.0 - 3.0) * 86400.0).round();
                if let Some(l) = s.look(&obs, t) {
                    looks.push(json!([s.norad, sn, t, l.az, l.el, l.range_km, l.sunlit, astro::sun_el(&obs, t)]));
                } else {
                    looks.push(json!([s.norad, sn, t, null, null, null, null, astro::sun_el(&obs, t)]));
                }
            }
        }
    }
    // 2) passes over 24 h (min_el 0 and 10), all-passes path and visible-only (dark windows) path
    let mut passes = Vec::new();
    for (sn, la, lo, al) in sites {
        let obs = Observer { lat_deg: la, lon_deg: lo, alt_m: al };
        let dark = orbit::dark_intervals(&obs, t_pass0, 24.0);
        for s in &sats {
            for (mode, min_el) in [("all0", 0.0), ("all10", 10.0)] {
                for p in orbit::passes(s, &obs, t_pass0, 24.0, min_el) {
                    passes.push(json!({"norad": s.norad, "site": sn, "mode": mode, "rise": p.rise_unix, "max": p.max_unix, "max_el": p.max_el, "set": p.set_unix, "visible": p.visible, "vis_start": p.vis_start_unix, "vis_end": p.vis_end_unix}));
                }
            }
            for p in orbit::passes_in(s, &obs, t_pass0, 24.0, 10.0, Some(&dark)) {
                passes.push(json!({"norad": s.norad, "site": sn, "mode": "dark10", "rise": p.rise_unix, "max": p.max_unix, "max_el": p.max_el, "set": p.set_unix, "visible": p.visible, "vis_start": p.vis_start_unix, "vis_end": p.vis_end_unix}));
            }
        }
    }
    // 3) astro: sun direction, GMST, precession-applied star directions (apparent alt/az w/ and w/o refraction)
    let mut astro_rows = Vec::new();
    let stars = [("Sirius", 101.287155, -16.716116), ("Vega", 279.234735, 38.783689), ("Polaris", 37.954561, 89.264109), ("Canopus", 95.987958, -52.695661), ("Arcturus", 213.915300, 19.182410), ("Rigel", 78.634467, -8.201638)];
    for k in 0..40 {
        let t = t_pass0 + (rng.f() * 2.0 - 1.0) * 400.0 * 86400.0;
        let jd = astro::jd_from_unix(t);
        let sun = astro::sun_inertial_km(jd).normalize();
        let (sra, sdec) = (sun.y.atan2(sun.x) * R2D, sun.z.asin() * R2D);
        let mut st = Vec::new();
        for (sn, la, lo, al) in sites {
            let obs = Observer { lat_deg: la, lon_deg: lo, alt_m: al };
            for (name, ra, dec) in stars {
                let (a, d) = (ra * D2R, dec * D2R);
                let v = V3::new(d.cos() * a.cos(), d.cos() * a.sin(), d.sin());
                let enu = astro::star_enu(&obs, jd, &v);
                let (az, el) = astro::az_el(&enu);
                let (_, elr) = astro::az_el(&astro::refract(&enu.normalize()));
                let refr = astro::refraction_deg(el); st.push(json!([sn, name, az, el, elr, refr]));
            }
        }
        astro_rows.push(json!({"t": t, "gmst_deg": astro::gmst(jd + astro::dut1() / 86400.0) * R2D, "sun_ra": sra, "sun_dec": sdec, "stars": st, "k": k}));
    }
    // 4) robustness: decayed/garbage elements must not panic
    let mut robust = Vec::new();
    let s0 = sats.iter().find(|s| s.norad == 25544).unwrap();
    for dt_days in [-400.0, 60.0, 365.0, 3650.0] {
        let obs = Observer { lat_deg: 35.99, lon_deg: -78.9, alt_m: 0.0 };
        let r = std::panic::catch_unwind(|| (s0.look(&obs, s0.epoch_unix + dt_days * 86400.0).is_some(), orbit::passes(s0, &obs, s0.epoch_unix + dt_days * 86400.0, 24.0, 10.0).len()));
        robust.push(json!({"case": format!("ISS at epoch{:+} d", dt_days), "ok": r.is_ok(), "result": format!("{:?}", r.ok())}));
    }
    let mut bad = raw[pick[0]].clone();
    bad["MEAN_MOTION"] = json!(17.5);
    bad["BSTAR"] = json!(0.5);
    let bs = serde_json::from_value::<sgp4::Elements>(bad).ok().and_then(|e| Sat::from_elements(&e));
    let r = std::panic::catch_unwind(|| bs.as_ref().map(|s| (s.look(&Observer { lat_deg: 0.0, lon_deg: 0.0, alt_m: 0.0 }, s.epoch_unix + 30.0 * 86400.0).is_some(), orbit::passes(s, &Observer { lat_deg: 0.0, lon_deg: 0.0, alt_m: 0.0 }, s.epoch_unix + 20.0 * 86400.0, 48.0, 0.0).len())));
    robust.push(json!({"case": "decaying elements (n=17.5, bstar 0.5) +20..+30 d", "ok": r.is_ok(), "result": format!("{:?}", r.ok())}));
    let mut eng = Engine::new(&std::fs::read(root.join("data/catalog.bin")).unwrap());
    let garbage = ["", "not json", "[{\"OBJECT_NAME\":\"X\"}]", "{}", "[{\"NORAD_CAT_ID\":1,\"MEAN_MOTION\":-3}]"];
    for g in garbage {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| format!("{:?}", eng.load_gp_json(g))));
        robust.push(json!({"case": format!("load_gp_json({:?})", g), "ok": r.is_ok(), "result": r.unwrap_or_default()}));
    }
    // 5) speed: full catalog through the engine's parallel filtered search
    let mut speed = Vec::new();
    let mut eng = Engine::new(&std::fs::read(root.join("data/catalog.bin")).unwrap());
    eng.load_gp_json(&gp).unwrap();
    for (sn, la, lo, al) in sites {
        eng.set_observer(la, lo, al);
        for (label, filt) in [("visible_only", "{\"visible_only\":true,\"max_results\":100000}"), ("all_passes", "{\"visible_only\":false,\"max_results\":100000}")] {
            let t = Instant::now();
            let s = eng.passes_filtered_json(t_pass0, 12.0, 10.0, filt);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let v: Value = serde_json::from_str(&s).unwrap();
            speed.push(json!({"site": sn, "mode": label, "wall_ms": ms, "total": v["total"], "n_satellites": v["n_satellites"]}));
        }
    }
    let out = json!({"t_pass0": t_pass0, "sample": sats.iter().map(|s| s.norad).collect::<Vec<_>>(), "looks": looks, "passes": passes, "astro": astro_rows, "robust": robust, "speed": speed});
    std::fs::write(&out_path, serde_json::to_string(&out).unwrap()).unwrap();
    eprintln!("wrote {}", out_path.display());
}
