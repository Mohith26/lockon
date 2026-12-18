//! The Lock-On engine: holds catalog, satellites, calibration and lock state.
//! Three stages, mirroring an optical terminal's acquisition/tracking/pointing:
//!  1. coarse guide from CoreMotion attitude (compass-grade, degrees of error)
//!  2. star tracker: plate-solve the frame -> true camera attitude; learns the compass error
//!     and the device->camera mounting rotation
//!  3. fine lock: find the satellite among non-star detections near its predicted pixel,
//!     measure its residual vs. the published orbit (cross-track / along-track)
use crate::astro::{self, Observer};
use crate::catalog::{star_name, Catalog};
use crate::detect::{self, Blob, DetectParams};
use crate::finder::{candidates, find_target, gate_tol_deg, Acquirer, FindParams};
use crate::mathx::*;
use crate::orbit::{self, Sat};
use crate::solve::{self, Cam, SolveParams};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

pub struct FrameIn {
    pub unix_time: f64,
    pub exposure_s: f64,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub fx: f64,
    pub fy: f64,
    pub cx: f64,
    pub cy: f64,
    pub r_enu_dev: [f64; 9],
    pub row_time_s: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub detect_k_sigma: f64,
    pub detect_min_delta: f64,
    pub detect_min_area: u32,
    pub solve_n_det: usize,
    pub solve_prior_radius_deg: f64,
    pub solve_tol_deg: f64,
    pub solve_tol_frac: f64,
    pub solve_verify_tol_deg: f64,
    pub solve_min_matches: usize,
    pub solve_mag_limit: f32,
    pub solve_fit_k1: bool,
    pub refraction: bool,
    /// search radius around the prediction when the frame attitude comes from stars
    pub search_radius_deg: f64,
    /// search radius once locked (around prediction + running offset)
    pub track_radius_deg: f64,
    /// search radius when only the compass attitude is available
    pub compass_search_radius_deg: f64,
    /// frames without detection before TRACK -> LOST
    pub lost_after: u32,
    /// reject candidates closer than this to a catalog star (deg)
    pub star_exclusion_deg: f64,
    /// seconds a star-derived compass correction stays valid for the guide overlay
    pub correction_ttl_s: f64,
    /// manual clock offset added to frame times (s), for timing experiments
    pub time_offset_s: f64,
    /// motion gate: a candidate is only promoted to TRACK if its offset from the prediction stays within
    /// this tolerance (deg; 0 = auto: max(3 px, 0.05 deg)) across frames ...
    pub gate_tol_deg: f64,
    /// ... while the prediction itself moved at least gate_sep_factor x tolerance on the sky. A fixed star or
    /// planet stays put while the prediction slides past, so its offset changes by rate x dt and it is rejected.
    pub gate_sep_factor: f64,
    /// camera-fixed artifact rejection: the supporting detections must span >= this x gate tolerance in pixels
    /// before a lock (a hot pixel under steady hand tracking never moves in the image). 0 disables.
    pub gate_px_span_factor: f64,
    /// streak matched filter around the prediction for faint streaked satellites (finder::streak_candidates)
    pub streak_filter: bool,
}

impl Default for Config {
    fn default() -> Self {
        let sp = SolveParams::default();
        Config {
            detect_k_sigma: 5.0,
            detect_min_delta: 5.0,
            detect_min_area: 2,
            solve_n_det: sp.n_det,
            solve_prior_radius_deg: sp.prior_radius_deg,
            solve_tol_deg: sp.tol_deg,
            solve_tol_frac: sp.tol_frac,
            solve_verify_tol_deg: sp.verify_tol_deg,
            solve_min_matches: sp.min_matches,
            solve_mag_limit: sp.mag_limit,
            solve_fit_k1: true,
            refraction: true,
            search_radius_deg: 2.5,
            track_radius_deg: 0.0,
            compass_search_radius_deg: 10.0,
            lost_after: 4,
            star_exclusion_deg: 0.12,
            correction_ttl_s: 600.0,
            time_offset_s: 0.0,
            gate_tol_deg: 0.0,
            gate_sep_factor: 2.0,
            gate_px_span_factor: 0.0,
            streak_filter: false, // off by default: on real photos it raised gated false locks 0.26% -> 1.15% (n=1560) with no gain at phone pixel scale (36/36 both)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LockState {
    NoTarget,
    Search,
    Acquire,
    Track,
    Lost,
}

impl LockState {
    fn as_str(&self) -> &'static str {
        match self {
            LockState::NoTarget => "NO_TARGET",
            LockState::Search => "SEARCH",
            LockState::Acquire => "ACQUIRE",
            LockState::Track => "TRACK",
            LockState::Lost => "LOST",
        }
    }
}

#[derive(Default)]
struct LockStats {
    frames: u32,
    tracked: u32,
    resid: Vec<f64>,
    cross: Vec<f64>,
    along: Vec<f64>,
    first_t: Option<f64>,
    last_t: Option<f64>,
}

pub struct Engine {
    pub cat: Catalog,
    mags: Vec<f32>,
    pub sats: HashMap<u32, Sat>,
    pub obs: Option<Observer>,
    pub target: u32,
    pub cfg: Config,
    /// camera -> device rotation
    dev_cam: M3,
    dev_cam_calibrated: bool,
    dev_cam_votes: Vec<M3>,
    /// ENU correction: true = C * compass
    corr: Option<(M3, f64)>,
    k1: f64,
    /// fitted focal-length correction (solver f_scale, blended like k1): the OS-reported focal length can be ~1-3% off
    f_scale: f64,
    last_solve_t: f64,
    state: LockState,
    hits: u32,
    misses: u32,
    offset: Option<(f64, f64)>, // running (along, cross) residual in degrees
    /// multi-hypothesis motion-consistency acquisition (see finder::Acquirer)
    acq: Acquirer,
    /// recent raw (t, along, cross) offsets while tracking (drift check)
    offset_hist: std::collections::VecDeque<(f64, f64, f64)>,
    drift_drops: u32,
    stats: LockStats,
    pass_cache: Option<(u32, f64, Value)>,
}

/// Nominal camera->device rotation for an iPhone back camera, sensor-native landscape buffer:
/// buffer x = -device y, buffer y = -device x, optical axis = -device z. (Verified/overridden by the first star fix.)
pub fn nominal_dev_cam() -> M3 {
    M3::new(0.0, -1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, -1.0)
}

fn r3(x: f64) -> f64 {
    round_to(x, 3)
}

impl Engine {
    pub fn new(catalog: &[u8]) -> Self {
        let cat = Catalog::from_bytes(catalog);
        let mags = cat.stars.iter().map(|s| s.mag).collect();
        Engine {
            cat,
            mags,
            sats: HashMap::new(),
            obs: None,
            target: 0,
            cfg: Config::default(),
            dev_cam: nominal_dev_cam(),
            dev_cam_calibrated: false,
            dev_cam_votes: Vec::new(),
            corr: None,
            k1: 0.0,
            f_scale: 1.0,
            last_solve_t: 0.0,
            state: LockState::NoTarget,
            hits: 0,
            misses: 0,
            acq: Acquirer::default(),
            offset_hist: Default::default(),
            drift_drops: 0,
            offset: None,
            stats: LockStats::default(),
            pass_cache: None,
        }
    }

    pub fn set_observer(&mut self, lat: f64, lon: f64, alt_m: f64) {
        self.obs = Some(Observer { lat_deg: lat, lon_deg: lon, alt_m });
        self.pass_cache = None;
    }

    pub fn load_gp_json(&mut self, s: &str) -> Result<usize, String> {
        self.load_gp_json_group(s, None)
    }

    /// Merge CelesTrak OMM JSON. Group membership comes from each object's "LOCKON_GROUPS" field when present,
    /// plus `group` if given; memberships merge when the same NORAD id appears in several groups.
    pub fn load_gp_json_group(&mut self, s: &str, group: Option<&str>) -> Result<usize, String> {
        let v: Vec<Value> = serde_json::from_str(s).map_err(|e| e.to_string())?;
        for item in v {
            let mut groups: Vec<String> = item
                .get("LOCKON_GROUPS")
                .and_then(|g| g.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|x| x.to_string())).collect())
                .unwrap_or_default();
            if let Some(g) = group {
                if !g.is_empty() && !groups.iter().any(|x| x == g) {
                    groups.push(g.to_string());
                }
            }
            if let Ok(e) = serde_json::from_value::<sgp4::Elements>(item) {
                if let Some(mut sat) = Sat::from_elements(&e) {
                    let old_groups = self.sats.get(&sat.norad).map(|o| o.groups.clone()).unwrap_or_default();
                    let mut merged = old_groups;
                    for g in groups {
                        if !merged.contains(&g) {
                            merged.push(g);
                        }
                    }
                    let newer = self.sats.get(&sat.norad).map(|o| sat.epoch_unix >= o.epoch_unix).unwrap_or(true);
                    if newer {
                        sat.groups = merged;
                        self.sats.insert(sat.norad, sat);
                    } else if let Some(o) = self.sats.get_mut(&sat.norad) {
                        o.groups = merged;
                    }
                }
            }
        }
        self.pass_cache = None;
        Ok(self.sats.len())
    }

    pub fn satellites_json(&self) -> String {
        let mut v: Vec<_> = self
            .sats
            .values()
            .map(|s| json!({"norad": s.norad, "name": s.name, "epoch": s.epoch_str, "groups": s.groups}))
            .collect();
        v.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Value::Array(v).to_string()
    }

    pub fn groups_json(&self) -> String {
        let mut m: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for s in self.sats.values() {
            for g in &s.groups {
                *m.entry(g.as_str()).or_insert(0) += 1;
            }
        }
        let mut v: Vec<Value> = m.into_iter().map(|(g, c)| json!({"group": g, "count": c})).collect();
        v.sort_by(|a, b| b["count"].as_u64().cmp(&a["count"].as_u64()));
        Value::Array(v).to_string()
    }

    pub fn passes_json(&mut self, t0: f64, hours: f64, min_el: f64, norad: i32) -> String {
        let f = if norad != 0 { json!({"norads": [norad]}) } else { json!({}) };
        self.passes_filtered_json(t0, hours, min_el, &f.to_string())
    }

    /// filter: {"groups":[..],"norads":[..],"visible_only":bool,"max_results":n,"max_mag":x}
    /// An object matches if it is in any listed group OR listed by NORAD id (no groups and no norads = all).
    pub fn passes_filtered_json(&mut self, t0: f64, hours: f64, min_el: f64, filter: &str) -> String {
        let Some(obs) = self.obs else {
            return json!({"error": "observer not set", "passes": []}).to_string();
        };
        let fv: Value = serde_json::from_str(filter).unwrap_or(json!({}));
        let groups: Vec<String> = fv["groups"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let norads: Vec<u32> = fv["norads"].as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as u32)).collect()).unwrap_or_default();
        let visible_only = fv["visible_only"].as_bool().unwrap_or(false);
        let max_results = fv["max_results"].as_u64().map(|n| n as usize);
        let max_mag = fv["max_mag"].as_f64();
        let all_sats = groups.is_empty() && norads.is_empty();
        let sel: Vec<&Sat> = self
            .sats
            .values()
            .filter(|s| all_sats || norads.contains(&s.norad) || s.groups.iter().any(|g| groups.contains(g)))
            .collect();
        let t_start = std::time::Instant::now();
        let dark = if visible_only { Some(orbit::dark_intervals(&obs, t0, hours)) } else { None };
        let mut all: Vec<orbit::Pass> = Vec::new();
        if !(visible_only && dark.as_ref().map(|d| d.is_empty()).unwrap_or(false)) {
            let nthreads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16);
            let chunk = sel.len().div_ceil(nthreads).max(1);
            let dref = dark.as_deref();
            std::thread::scope(|sc| {
                let hs: Vec<_> = sel
                    .chunks(chunk)
                    .map(|c| {
                        sc.spawn(move || {
                            let mut v = Vec::new();
                            for s in c {
                                let mut ps = orbit::passes_in(s, &obs, t0, hours, min_el, dref);
                                if visible_only {
                                    ps.retain(|p| p.visible);
                                }
                                v.extend(ps);
                            }
                            v
                        })
                    })
                    .collect();
                for h in hs {
                    if let Ok(v) = h.join() {
                        all.extend(v);
                    }
                }
            });
        }
        if let Some(mm) = max_mag {
            all.retain(|p| p.est_mag.map(|m| m <= mm).unwrap_or(false));
        }
        all.sort_by(|a, b| a.rise_unix.partial_cmp(&b.rise_unix).unwrap());
        let total = all.len();
        if let Some(n) = max_results {
            all.truncate(n);
        }
        json!({"observer": {"lat": obs.lat_deg, "lon": obs.lon_deg, "alt_m": obs.alt_m},
               "n_satellites": sel.len(), "total": total, "compute_ms": round_to(t_start.elapsed().as_secs_f64() * 1000.0, 1),
               "passes": all}).to_string()
    }

    pub fn set_target(&mut self, norad: i32) -> bool {
        if norad != 0 && !self.sats.contains_key(&(norad as u32)) {
            return false;
        }
        self.target = norad.max(0) as u32;
        self.state = if self.target == 0 { LockState::NoTarget } else { LockState::Search };
        self.hits = 0;
        self.misses = 0;
        self.offset = None;
        self.acq = Acquirer::default();
        self.stats = LockStats::default();
        self.pass_cache = None;
        true
    }

    pub fn reset_tracking(&mut self) {
        self.dev_cam = nominal_dev_cam();
        self.dev_cam_calibrated = false;
        self.dev_cam_votes.clear();
        self.corr = None;
        self.k1 = 0.0;
        self.f_scale = 1.0;
        self.last_solve_t = 0.0;
        let t = self.target as i32;
        self.set_target(t);
    }

    pub fn configure(&mut self, s: &str) -> String {
        if let Ok(Value::Object(over)) = serde_json::from_str::<Value>(s) {
            let mut cur = serde_json::to_value(&self.cfg).unwrap();
            if let Value::Object(ref mut m) = cur {
                for (k, v) in over {
                    m.insert(k, v);
                }
            }
            if let Ok(c) = serde_json::from_value::<Config>(cur) {
                self.cfg = c;
            }
        }
        serde_json::to_string(&self.cfg).unwrap()
    }

    fn solve_params(&self) -> SolveParams {
        SolveParams {
            n_det: self.cfg.solve_n_det,
            prior_radius_deg: self.cfg.solve_prior_radius_deg,
            tol_deg: self.cfg.solve_tol_deg,
            tol_frac: self.cfg.solve_tol_frac,
            verify_tol_deg: self.cfg.solve_verify_tol_deg,
            min_matches: self.cfg.solve_min_matches,
            mag_limit: self.cfg.solve_mag_limit,
            fit_k1: self.cfg.solve_fit_k1,
            ..SolveParams::default()
        }
    }

    fn correction(&self, t: f64) -> Option<M3> {
        self.corr.and_then(|(c, tc)| if (t - tc).abs() <= self.cfg.correction_ttl_s { Some(c) } else { None })
    }

    /// Best available camera->ENU attitude from the device attitude.
    fn attitude(&self, r_enu_dev: &M3, t: f64) -> (M3, bool) {
        let base = r_enu_dev * self.dev_cam;
        match self.correction(t) {
            Some(c) => (orthonormalize(&(c * base)), true),
            None => (base, false),
        }
    }

    fn compass_err(&self, r_enu_dev: &M3, t: f64) -> (Option<f64>, Option<f64>) {
        let Some(c) = self.correction(t) else { return (None, None) };
        let b = r_enu_dev * self.dev_cam * V3::new(0.0, 0.0, 1.0);
        let bt = c * b;
        let (az_c, _) = astro::az_el(&b);
        let (az_t, _) = astro::az_el(&bt);
        (Some(r3(rot_angle(&c) * R2D)), Some(r3(wrap180(az_c - az_t))))
    }

    fn cam(&self, w: f64, h: f64, fx: f64, fy: f64, cx: f64, cy: f64) -> Cam {
        Cam { fx: fx * self.f_scale, fy: fy * self.f_scale, cx, cy, w, h, k1: self.k1 }
    }

    fn next_pass(&mut self, t: f64) -> Value {
        if self.target == 0 {
            return Value::Null;
        }
        if let Some((n, tc, v)) = &self.pass_cache {
            if *n == self.target && (t - tc).abs() < 60.0 {
                return v.clone();
            }
        }
        let v = match (self.obs, self.sats.get(&self.target)) {
            (Some(obs), Some(s)) => {
                let ps = orbit::passes(s, &obs, t, 24.0, 0.0);
                ps.into_iter()
                    .find(|p| p.set_unix > t)
                    .map(|p| json!({"rise_unix": p.rise_unix, "max_unix": p.max_unix, "max_el": r3(p.max_el), "set_unix": p.set_unix, "visible": p.visible}))
                    .unwrap_or(Value::Null)
            }
            _ => Value::Null,
        };
        self.pass_cache = Some((self.target, t, v.clone()));
        v
    }

    /// Project a direction to pixels; if behind the camera return a far point in its direction.
    fn project_any(cam: &Cam, d_cam: &V3) -> (f64, f64, bool) {
        if let Some((u, v)) = cam.project(d_cam) {
            if d_cam.z > 0.05 {
                return (u, v, true);
            }
        }
        let (dx, dy) = (d_cam.x, d_cam.y);
        let n = (dx * dx + dy * dy).sqrt().max(1e-9);
        let far = 4.0 * cam.w.max(cam.h);
        (cam.cx + dx / n * far, cam.cy + dy / n * far, false)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn guide_json(&mut self, t: f64, r: &[f64; 9], w: u32, h: u32, fx: f64, fy: f64, cx: f64, cy: f64) -> String {
        let t = t + self.cfg.time_offset_s;
        let rdev = orthonormalize(&m3_from_rows(r));
        let (att, from_stars) = self.attitude(&rdev, t);
        let cam = self.cam(w as f64, h as f64, fx, fy, cx, cy);
        let bore = att * V3::new(0.0, 0.0, 1.0);
        let (baz, bel) = astro::az_el(&bore);
        let (cerr, herr) = self.compass_err(&rdev, t);
        let mut out = json!({
            "t": t,
            "attitude_source": if from_stars { "stars" } else { "compass" },
            "compass_err_deg": cerr, "heading_err_deg": herr,
            "boresight": {"az": r3(baz), "el": r3(bel)},
            "state": self.state.as_str(),
            "target": Value::Null, "next_pass": Value::Null, "labels": [],
            "dev_cam": if self.dev_cam_calibrated { "calibrated" } else { "nominal" },
        });
        let Some(obs) = self.obs else { return out.to_string() };
        out["sun_el"] = json!(r3(astro::sun_el(&obs, t)));
        // star labels
        let mut labels = Vec::new();
        let jd = astro::jd_from_unix(t);
        let m = obs.r_enu_ecef() * astro::r_ecef_j2000(jd);
        let att_t = att.transpose();
        for s in self.cat.stars.iter() {
            if s.mag > 2.6 {
                break;
            }
            let Some(name) = star_name(s.hip) else { continue };
            let mut v = m * s.v_j2000;
            if v.z < 0.0 {
                continue;
            }
            if self.cfg.refraction {
                v = astro::refract(&v);
            }
            let d = att_t * v;
            if let Some((u, vv)) = cam.project(&d) {
                if d.z > 0.1 && cam.in_image(u, vv, 0.0) {
                    labels.push(json!({"px": r3(u), "py": r3(vv), "name": name, "mag": s.mag}));
                }
            }
        }
        out["labels"] = Value::Array(labels);
        if self.target != 0 {
            if let Some(s) = self.sats.get(&self.target) {
                if let (Some(l), Some(l2)) = (s.look(&obs, t), s.look(&obs, t + 1.0)) {
                    let dir = if self.cfg.refraction { astro::refract(&l.enu.normalize()) } else { l.enu.normalize() };
                    let d = att_t * dir;
                    let (u, v, front) = Self::project_any(&cam, &d);
                    let rate = ang(&l.enu, &l2.enu) * R2D;
                    let sun_el = astro::sun_el(&obs, t);
                    out["target"] = json!({
                        "norad": s.norad, "name": s.name, "az": r3(l.az), "el": r3(l.el), "range_km": r3(l.range_km),
                        "sunlit": l.sunlit, "visible": l.sunlit && sun_el < -6.0 && l.el > 0.0,
                        "in_front": front, "on_image": front && cam.in_image(u, v, 0.0),
                        "px": r3(u), "py": r3(v), "off_deg": r3(ang(&d, &V3::new(0.0, 0.0, 1.0)) * R2D),
                        "rate_deg_s": r3(rate),
                    });
                }
            }
            out["next_pass"] = self.next_pass(t);
        }
        out.to_string()
    }

    pub fn process_frame_json(&mut self, f: &FrameIn, luma: &[u8]) -> String {
        let t_start = std::time::Instant::now();
        let t0 = f.unix_time + self.cfg.time_offset_s;
        let t_mid = t0 + f.exposure_s * 0.5;
        let rdev = orthonormalize(&m3_from_rows(&f.r_enu_dev));
        let mut cam = self.cam(f.width as f64, f.height as f64, f.fx, f.fy, f.cx, f.cy);
        let dp = DetectParams {
            k_sigma: self.cfg.detect_k_sigma,
            min_delta: self.cfg.detect_min_delta,
            min_area: self.cfg.detect_min_area,
            ..DetectParams::default()
        };
        let (blobs, dstats) = detect::detect(luma, f.width, f.height, f.stride, &dp);
        // focus metric
        let mut fw: Vec<f64> = blobs.iter().filter(|b| b.elong < 1.8 && b.area >= 2).map(|b| b.fwhm).collect();
        let n_stars = fw.len();
        let med_fwhm = median(&mut fw);

        let mut out = json!({
            "t": t_mid,
            "n_blobs": blobs.len(),
            "focus": {"n_stars": n_stars, "median_fwhm_px": med_fwhm.map(r3), "background": r3(dstats.background), "noise": r3(dstats.noise), "saturated_px": dstats.saturated_px},
            "solve": {"ok": false, "method": "none"},
            "matched_stars": [],
            "state": self.state.as_str(),
            "target": Value::Null,
        });
        let Some(obs) = self.obs else {
            out["error"] = json!("observer not set");
            out["blobs"] = blobs_json(&blobs, &[]);
            out["proc_ms"] = json!(r3(t_start.elapsed().as_secs_f64() * 1000.0));
            return out.to_string();
        };
        let refs = self.cat.enu_vectors(&obs, t_mid, self.cfg.refraction);
        let p = self.solve_params();
        let (prior, have_corr) = self.attitude(&rdev, t_mid);
        let mut sol = None;
        if have_corr && (t_mid - self.last_solve_t) < 20.0 {
            sol = solve::track(&blobs, &cam, &refs, &self.mags, &prior, &p);
        }
        if sol.is_none() {
            sol = solve::lost_in_space(&blobs, &cam, &refs, &self.mags, &prior, &p);
        }
        let mut frame_att = prior;
        let mut matched_idx: Vec<usize> = Vec::new();
        if let Some(s) = &sol {
            frame_att = s.r;
            matched_idx = s.matches.iter().map(|m| m.0).collect();
            // Lens model: LIS solves and well-matched tracking solves both refine k1 / focal. Tracking must
            // contribute too: with k1 stuck at the first LIS estimate, edge stars never fall inside the tight
            // match tolerance and k1 cannot converge (demo sim, true k1 -0.03: stuck at -0.009, star-fit rms 450").
            let lens_w = if s.method == "lost_in_space" && s.matches.len() >= 10 { 0.3 } else if s.matches.len() >= 15 { 0.15 } else { 0.0 };
            if lens_w > 0.0 {
                self.k1 = (1.0 - lens_w) * self.k1 + lens_w * s.k1;
                if s.f_scale.is_finite() {
                    self.f_scale = ((1.0 - lens_w) * self.f_scale + lens_w * self.f_scale * s.f_scale).clamp(0.9, 1.1);
                }
            }
            cam.k1 = s.k1;
            if s.f_scale.is_finite() && (s.f_scale - 1.0).abs() < 0.05 {
                cam.fx *= s.f_scale;
                cam.fy *= s.f_scale;
            }
            // device->camera mounting calibration
            if !self.dev_cam_calibrated {
                let x = rdev.transpose() * s.r;
                let (snap, _d) = snap_axis(&x);
                self.dev_cam_votes.push(snap);
                let agree = self.dev_cam_votes.iter().filter(|m| rot_angle(&(m.transpose() * snap)) < 0.1).count();
                if agree >= 2 || self.dev_cam_votes.len() == 1 {
                    self.dev_cam = snap;
                }
                if agree >= 2 {
                    self.dev_cam_calibrated = true;
                }
            }
            let c = orthonormalize(&(s.r * (rdev * self.dev_cam).transpose()));
            self.corr = Some((c, t_mid));
            self.last_solve_t = t_mid;
            let fov_x = cam.fov_x_deg();
            let bore = s.r * V3::new(0.0, 0.0, 1.0);
            let (baz, bel) = astro::az_el(&bore);
            let up_cam = s.r.transpose() * V3::new(0.0, 0.0, 1.0);
            let roll = up_cam.x.atan2(-up_cam.y) * R2D;
            out["solve"] = json!({"ok": true, "method": s.method, "matched": s.matches.len(), "rms_arcsec": r3(s.rms_arcsec),
                "boresight_az": r3(baz), "boresight_el": r3(bel), "roll_deg": r3(roll), "fov_x_deg": r3(fov_x), "k1": r3(s.k1), "f_scale": round_to(self.f_scale, 5)});
            let ms: Vec<Value> = s.matches.iter().map(|&(bi, ci)| {
                let st = &self.cat.stars[ci];
                json!({"px": r3(blobs[bi].px), "py": r3(blobs[bi].py), "name": star_name(st.hip), "mag": st.mag, "hip": st.hip})
            }).collect();
            out["matched_stars"] = Value::Array(ms);
        }
        let (cerr, herr) = self.compass_err(&rdev, t_mid);
        out["compass_err_deg"] = json!(cerr);
        out["heading_err_deg"] = json!(herr);
        out["dev_cam"] = json!(if self.dev_cam_calibrated { "calibrated" } else { "nominal" });

        // ---- fine lock on the target
        if self.target != 0 {
            let star_att = sol.is_some();
            let tgt = self.lock_target(f, luma, t0, &obs, &cam, &frame_att, star_att, &blobs, &matched_idx, &refs);
            out["target"] = tgt;
        }
        out["state"] = json!(self.state.as_str());
        out["lock"] = self.lock_json();
        out["blobs"] = blobs_json(&blobs, &matched_idx);
        out["proc_ms"] = json!(r3(t_start.elapsed().as_secs_f64() * 1000.0));
        out.to_string()
    }

    #[allow(clippy::too_many_arguments)]
    fn lock_target(&mut self, f: &FrameIn, luma: &[u8], t0: f64, obs: &Observer, cam: &Cam, att: &M3, star_att: bool, blobs: &[Blob], matched: &[usize], refs: &[V3]) -> Value {
        let Some(s) = self.sats.get(&self.target) else { return Value::Null };
        let mut t_obs = t0 + f.exposure_s * 0.5;
        let att_t = att.transpose();
        let mut pred_dir = match s.apparent_dir(obs, t_obs, self.cfg.refraction) { Some(d) => d, None => return Value::Null };
        let mut d_cam = att_t * pred_dir;
        let mut pp = cam.project(&d_cam);
        if f.row_time_s > 0.0 {
            if let Some((_, v)) = pp {
                t_obs = t0 + f.exposure_s * 0.5 + v.clamp(0.0, cam.h) * f.row_time_s;
                if let Some(d) = s.apparent_dir(obs, t_obs, self.cfg.refraction) {
                    pred_dir = d;
                    d_cam = att_t * pred_dir;
                    pp = cam.project(&d_cam);
                }
            }
        }
        let look = s.look(obs, t_obs).unwrap();
        // motion direction (ENU, perpendicular to line of sight)
        let d2 = s.apparent_dir(obs, t_obs + 0.5, self.cfg.refraction).unwrap_or(pred_dir);
        let d1 = s.apparent_dir(obs, t_obs - 0.5, self.cfg.refraction).unwrap_or(pred_dir);
        let mut mv = d2 - d1;
        mv -= pred_dir * mv.dot(&pred_dir);
        let rate = mv.norm() * R2D;
        let m_hat = if mv.norm() > 1e-12 { mv.normalize() } else { V3::new(0.0, 0.0, 1.0) };
        let c_hat = pred_dir.cross(&m_hat);

        let mut out = json!({"norad": s.norad, "name": s.name, "az": r3(look.az), "el": r3(look.el), "sunlit": look.sunlit,
            "rate_deg_s": r3(rate), "found": false, "on_image": false});
        let on_image = matches!(pp, Some((u, v)) if d_cam.z > 0.05 && cam.in_image(u, v, -2.0));
        if let Some((u, v)) = pp {
            out["pred_px"] = json!(r3(u));
            out["pred_py"] = json!(r3(v));
        }
        out["on_image"] = json!(on_image);
        if look.el < 0.0 || !on_image {
            if self.state == LockState::Track {
                self.misses += 1;
                if self.misses >= self.cfg.lost_after {
                    self.state = LockState::Lost;
                }
            } else if self.state != LockState::Lost {
                self.state = LockState::Search;
            }
            return out;
        }
        self.stats.frames += 1;
        if !star_att {
            // Without a star fix the attitude is only compass-grade (degrees): don't guess a detection,
            // a wrong pick would poison the lock. Show the prediction and wait for stars.
            out["need_stars"] = json!(true);
            self.misses += 1;
            if self.state == LockState::Track && self.misses >= self.cfg.lost_after {
                self.state = LockState::Lost;
                self.offset = None;
                self.acq.reset();
                self.hits = 0;
            } else if self.state != LockState::Track && self.state != LockState::Lost {
                self.state = LockState::Acquire;
            }
            return out;
        }
        // expected position = prediction + running offset (in the along/cross basis)
        let tracking = self.state == LockState::Track && self.offset.is_some();
        let mut exp_dir = pred_dir;
        if let (true, Some((a, c))) = (tracking, self.offset) {
            exp_dir = (pred_dir + m_hat * (a * D2R) + c_hat * (c * D2R)).normalize();
        }
        // tracking window: the smoothed offset already follows the satellite, so a tight window (4 x gate tol,
        // >= 0.2 deg) keeps a nearby star from being picked up when the satellite fades for a frame
        let track_r = if self.cfg.track_radius_deg > 0.0 { self.cfg.track_radius_deg } else { (2.5 * gate_tol_deg(cam)).max(0.12) };
        let radius_deg = if tracking { track_r } else { self.cfg.search_radius_deg };
        out["search_radius_px"] = json!(r3(radius_deg / cam.pixel_scale_deg()));
        let stars_ref: Vec<V3> = refs.iter().zip(self.mags.iter()).take_while(|(_, m)| **m <= 6.5).map(|(v, _)| *v).collect();
        let fp = FindParams { radius_deg, star_exclusion_deg: self.cfg.star_exclusion_deg };
        // faint streaked satellites: add streak matched-filter candidates around the expected position
        let n_reg = blobs.len();
        let mut blobs_x: Vec<Blob>;
        let blobs: &[Blob] = if self.cfg.streak_filter {
            blobs_x = blobs.to_vec();
            let at = att.transpose();
            if let (Some((pu, pv)), Some((qu, qv))) = (cam.project(&(at * exp_dir)), cam.project(&(at * (exp_dir + m_hat * 1e-3).normalize()))) {
                let (dx, dy) = (qu - pu, qv - pv);
                let dn = dx.hypot(dy);
                if dn > 1e-9 {
                    let sc = cam.pixel_scale_deg();
                    let extra = crate::finder::streak_candidates(luma, f.width, f.height, f.stride, (pu, pv), radius_deg / sc, (dx / dn, dy / dn), rate * f.exposure_s / sc, &blobs_x, 6.0);
                    out["streak_candidates"] = json!(extra.len());
                    blobs_x.extend(extra);
                }
            }
            &blobs_x
        } else {
            blobs
        };
        let best = if tracking {
            // regular detections first; streak-filter candidates only when the detector saw nothing near the track
            find_target(&blobs[..n_reg], cam, att, &exp_dir, &m_hat, matched, &stars_ref, &fp)
                .or_else(|| find_target(blobs, cam, att, &exp_dir, &m_hat, matched, &stars_ref, &fp))
                .map(|bi| (bi, true))
        } else {
            // acquisition: every candidate in the window is a hypothesis; lock only on one that stays at a
            // constant offset from the prediction while the prediction moves (fixed stars/planets drift away)
            let cands = candidates(blobs, cam, att, &exp_dir, matched, &stars_ref, &fp);
            let offs: Vec<(usize, f64, f64, V3)> = cands.iter().map(|&bi| {
                let o = att * cam.ray(blobs[bi].px, blobs[bi].py);
                let dv = o - pred_dir;
                (bi, dv.dot(&m_hat) * R2D, dv.dot(&c_hat) * R2D, o)
            }).collect();
            let tol = if self.cfg.gate_tol_deg > 0.0 { self.cfg.gate_tol_deg } else { gate_tol_deg(cam) };
            out["candidates"] = json!(cands.len());
            let all_dirs: Vec<V3> = blobs.iter().map(|b| att * cam.ray(b.px, b.py)).collect();
            self.acq.cand_px = cands.iter().map(|&bi| (blobs[bi].px, blobs[bi].py)).collect();
            self.acq.cand_seed = cands.iter().map(|&bi| bi < n_reg).collect();
            self.acq.min_px_span = self.cfg.gate_px_span_factor * tol / cam.pixel_scale_deg();
            self.acq.streak_deg = rate * f.exposure_s;
            match self.acq.update(&offs, &all_dirs, &pred_dir, tol, self.cfg.gate_sep_factor, 3) {
                Some((bi, d_off, moved)) => {
                    out["gate"] = json!({"d_off_deg": round_to(d_off, 4), "pred_moved_deg": round_to(moved, 4), "tol_deg": round_to(tol, 4)});
                    Some((bi, true))
                }
                None => {
                    out["acq_hits"] = json!(self.acq.best_hits);
                    out["acq_held_pixel"] = json!(self.acq.held_now);
                    None
                }
            }
        };
        match best {
            Some((bi, _)) => {
                let b = &blobs[bi];
                let o = att * cam.ray(b.px, b.py);
                let dv = o - pred_dir;
                let along = dv.dot(&m_hat) * R2D;
                let cross = dv.dot(&c_hat) * R2D;
                let resid = ang(&o, &pred_dir) * R2D;
                out["found"] = json!(true);
                out["obs_px"] = json!(r3(b.px));
                out["obs_py"] = json!(r3(b.py));
                out["resid_deg"] = json!(round_to(resid, 4));
                out["along_deg"] = json!(round_to(along, 4));
                out["cross_deg"] = json!(round_to(cross, 4));
                out["attitude"] = json!("stars");
                // update running offset (bounded) & state
                let lim = self.cfg.search_radius_deg * 0.6;
                let (along_c, cross_c) = (along.clamp(-lim, lim), cross.clamp(-lim, lim));
                self.misses = 0;
                if self.state == LockState::Track {
                    // drift check: a satellite keeps a near-constant offset from its prediction; a fixed object that
                    // was latched onto slides at the predicted rate -> drop the lock and re-acquire
                    let tol = if self.cfg.gate_tol_deg > 0.0 { self.cfg.gate_tol_deg } else { gate_tol_deg(cam) };
                    self.offset_hist.push_back((t_obs, along, cross));
                    while self.offset_hist.front().map(|x| t_obs - x.0 > 1.5).unwrap_or(false) {
                        self.offset_hist.pop_front();
                    }
                    if let Some(&(_, a0, c0)) = self.offset_hist.iter().rev().find(|x| t_obs - x.0 >= 0.7) {
                        if (along - a0).hypot(cross - c0) > 2.0 * tol {
                            self.drift_drops += 1;
                            self.state = LockState::Acquire;
                            self.offset = None;
                            self.offset_hist.clear();
                            self.acq.reset();
                            self.hits = 0;
                            out["found"] = json!(false);
                            out["drift_drop"] = json!(true);
                            return out;
                        }
                    }
                    self.offset = Some(match self.offset {
                        Some((a0, c0)) => (0.6 * a0 + 0.4 * along_c, 0.6 * c0 + 0.4 * cross_c),
                        None => (along_c, cross_c),
                    });
                    self.hits += 1;
                } else {
                    // passed the multi-frame motion gate in Acquirer
                    self.hits += 1;
                    self.state = LockState::Track;
                    self.offset = Some((along_c, cross_c));
                    self.offset_hist.clear();
                    self.acq.reset();
                }
                if self.state == LockState::Track {
                    self.stats.tracked += 1;
                    self.stats.resid.push(resid);
                    self.stats.cross.push(cross);
                    self.stats.along.push(along);
                    self.stats.first_t.get_or_insert(t_obs);
                    self.stats.last_t = Some(t_obs);
                }
            }
            None => {
                self.misses += 1;
                if self.state == LockState::Track {
                    if self.misses >= self.cfg.lost_after {
                        self.state = LockState::Lost;
                        self.hits = 0;
                        self.offset = None;
                        self.acq.reset();
                    }
                } else {
                    self.hits = 0;
                    if self.state != LockState::Lost {
                        self.state = LockState::Acquire;
                    }
                }
            }
        }
        out
    }

    fn lock_json(&self) -> Value {
        let st = &self.stats;
        let mut r = st.resid.clone();
        let mut c: Vec<f64> = st.cross.iter().map(|x| x.abs()).collect();
        let mut a: Vec<f64> = st.along.iter().map(|x| x.abs()).collect();
        json!({
            "frames": st.frames, "tracked": st.tracked,
            "tracked_pct": if st.frames > 0 { r3(100.0 * st.tracked as f64 / st.frames as f64) } else { 0.0 },
            "median_resid_deg": median(&mut r).map(|x| round_to(x, 4)),
            "median_abs_cross_deg": median(&mut c).map(|x| round_to(x, 4)),
            "median_abs_along_deg": median(&mut a).map(|x| round_to(x, 4)),
            "gate_rejects": self.acq.rejects,
            "held_pixel_fixed": self.acq.held_pixel_fixed,
            "drift_drops": self.drift_drops,
            "track_seconds": match (st.first_t, st.last_t) { (Some(a), Some(b)) => r3(b - a), _ => 0.0 },
        })
    }
}

fn blobs_json(blobs: &[Blob], matched: &[usize]) -> Value {
    Value::Array(blobs.iter().enumerate().take(60).map(|(i, b)| json!({
        "px": r3(b.px), "py": r3(b.py), "flux": r3(b.flux), "fwhm": r3(b.fwhm), "elong": r3(b.elong), "star": matched.contains(&i)
    })).collect())
}
