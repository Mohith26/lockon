//! Satellites: SGP4 propagation, look angles, illumination, pass prediction.
use crate::astro::{self, Observer};
use crate::mathx::*;
use serde::Serialize;

pub struct Sat {
    pub norad: u32,
    pub name: String,
    pub epoch_unix: f64,
    pub epoch_str: String,
    pub mean_motion: f64,
    pub constants: sgp4::Constants,
    pub std_mag: Option<f64>,
    /// CelesTrak groups this object was loaded from (e.g. "visual", "starlink")
    pub groups: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub enu: V3,       // topocentric vector (km), geometric
    pub az: f64,
    pub el: f64,       // geometric elevation
    pub range_km: f64,
    pub sunlit: bool,
    pub teme: V3,
}

/// ROUGH standard magnitudes (1000 km range, half illuminated). Category defaults, not measurements:
/// real brightness varies a lot with attitude and solar panels. Unknown objects stay None.
pub fn std_mag(norad: u32, name: &str) -> Option<f64> {
    let n = name.to_ascii_uppercase();
    match norad {
        25544 => Some(-1.8), // ISS
        48274 => Some(-0.9), // CSS Tianhe
        20580 => Some(2.2),  // HST
        _ => {
            if n.starts_with("BLUEBIRD") || n.starts_with("SPACEMOBILE") {
                Some(1.0)
            } else if n.starts_with("STARLINK") {
                Some(5.0)
            } else if n.starts_with("ONEWEB") {
                Some(8.0)
            } else if n.starts_with("IRIDIUM") {
                Some(6.0)
            } else if n.contains("R/B") {
                Some(4.0)
            } else {
                None
            }
        }
    }
}

impl Sat {
    pub fn from_elements(e: &sgp4::Elements) -> Option<Sat> {
        // WGS72 geopotential: NORAD/CelesTrak element sets are fit with WGS72 (Vallado 2006, Skyfield, CelesTrak).
        // sgp4::Constants::from_elements uses WGS84, which put positions 10-110 m off the reference propagator.
        let d2r = std::f64::consts::PI / 180.0;
        let orbit0 = sgp4::Orbit::from_kozai_elements(&sgp4::WGS72, e.inclination * d2r, e.right_ascension * d2r, e.eccentricity,
            e.argument_of_perigee * d2r, e.mean_anomaly * d2r, e.mean_motion * (std::f64::consts::PI / 720.0)).ok()?;
        let constants = sgp4::Constants::new(sgp4::WGS72, sgp4::iau_epoch_to_sidereal_time, e.epoch(), e.drag_term, orbit0).ok()?;
        let dt = e.datetime.and_utc();
        let epoch_unix = dt.timestamp() as f64 + dt.timestamp_subsec_nanos() as f64 * 1e-9;
        let name = e.object_name.clone().unwrap_or_else(|| format!("NORAD {}", e.norad_id)).trim().to_string();
        let norad = e.norad_id as u32;
        Some(Sat {
            norad,
            std_mag: std_mag(norad, &name),
            name,
            epoch_unix,
            epoch_str: e.datetime.format("%Y-%m-%dT%H:%M:%S").to_string(),
            mean_motion: e.mean_motion,
            constants,
            groups: Vec::new(),
        })
    }

    pub fn teme(&self, unix: f64) -> Option<V3> {
        let p = self.constants.propagate(sgp4::MinutesSinceEpoch((unix - self.epoch_unix) / 60.0)).ok()?;
        Some(V3::new(p.position[0], p.position[1], p.position[2]))
    }

    pub fn look(&self, obs: &Observer, unix: f64) -> Option<Look> {
        let r = self.teme(unix)?;
        let jd = astro::jd_from_unix(unix);
        let ecef = astro::r_ecef_inertial(jd) * r;
        let enu = obs.r_enu_ecef() * (ecef - obs.ecef_km());
        let (az, el) = astro::az_el(&enu);
        let sun = astro::sun_inertial_km(jd);
        Some(Look { enu, az, el, range_km: enu.norm(), sunlit: sunlit(&r, &sun), teme: r })
    }

    /// Apparent (refracted) unit ENU direction.
    pub fn apparent_dir(&self, obs: &Observer, unix: f64, refraction: bool) -> Option<V3> {
        let l = self.look(obs, unix)?;
        let u = l.enu.normalize();
        Some(if refraction { astro::refract(&u) } else { u })
    }

    pub fn est_mag(&self, obs: &Observer, unix: f64) -> Option<f64> {
        let m0 = self.std_mag?;
        let l = self.look(obs, unix)?;
        let jd = astro::jd_from_unix(unix);
        let sun = astro::sun_inertial_km(jd);
        // phase angle at satellite between Sun and observer
        let obs_inertial = astro::r_ecef_inertial(jd).transpose() * obs.ecef_km();
        let to_sun = sun - l.teme;
        let to_obs = obs_inertial - l.teme;
        let phi = ang(&to_sun, &to_obs);
        let f = ((std::f64::consts::PI - phi) * phi.cos() + phi.sin()) / std::f64::consts::PI;
        let f90 = 1.0 / std::f64::consts::PI;
        if f <= 1e-6 {
            return None;
        }
        Some(m0 - 2.5 * (f / f90).log10() + 5.0 * (l.range_km / 1000.0).log10())
    }
}

/// Cylindrical Earth-shadow model.
pub fn sunlit(r_sat: &V3, sun: &V3) -> bool {
    let s = sun.normalize();
    let along = r_sat.dot(&s);
    if along > 0.0 {
        return true;
    }
    let perp = (r_sat - along * s).norm();
    perp > astro::RE_KM
}

#[derive(Serialize, Clone, Debug)]
pub struct Pass {
    pub norad: u32,
    pub name: String,
    pub groups: Vec<String>,
    pub rise_unix: f64,
    pub rise_az: f64,
    pub max_unix: f64,
    pub max_el: f64,
    pub max_az: f64,
    pub set_unix: f64,
    pub set_az: f64,
    pub visible: bool,
    pub vis_start_unix: Option<f64>,
    pub vis_end_unix: Option<f64>,
    pub est_mag: Option<f64>,
}

fn el_at(s: &Sat, obs: &Observer, t: f64) -> f64 {
    s.look(obs, t).map(|l| l.el).unwrap_or(-90.0)
}

fn bisect(s: &Sat, obs: &Observer, mut a: f64, mut b: f64, thr: f64, rising: bool) -> f64 {
    for _ in 0..20 {
        let m = 0.5 * (a + b);
        let above = el_at(s, obs, m) >= thr;
        if above == rising {
            b = m;
        } else {
            a = m;
        }
        if b - a < 0.5 {
            break;
        }
    }
    0.5 * (a + b)
}

/// Golden-section search for the elevation maximum in [a, b] (to ~0.02 s).
fn refine_max(s: &Sat, obs: &Observer, mut a: f64, mut b: f64) -> (f64, f64) {
    let g = 0.5 * (5f64.sqrt() - 1.0);
    let mut c = b - g * (b - a);
    let mut d = a + g * (b - a);
    let (mut fc, mut fd) = (el_at(s, obs, c), el_at(s, obs, d));
    while b - a > 0.02 {
        if fc > fd {
            b = d;
            d = c;
            fd = fc;
            c = b - g * (b - a);
            fc = el_at(s, obs, c);
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + g * (b - a);
            fd = el_at(s, obs, d);
        }
    }
    let t = 0.5 * (a + b);
    (t, el_at(s, obs, t))
}

pub fn passes(s: &Sat, obs: &Observer, t0: f64, hours: f64, min_el: f64) -> Vec<Pass> {
    passes_in(s, obs, t0, hours, min_el, None)
}

/// Dark-sky intervals (sun below -6 deg) in [t0, t0 + hours], 60 s resolution.
pub fn dark_intervals(obs: &Observer, t0: f64, hours: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let t_end = t0 + hours * 3600.0;
    let mut t = t0;
    let mut start: Option<f64> = None;
    while t <= t_end + 60.0 {
        let dark = astro::sun_el(obs, t.min(t_end)) < -6.0;
        match (dark, start) {
            (true, None) => start = Some(t - 60.0),
            (false, Some(a)) => {
                out.push((a.max(t0), t));
                start = None;
            }
            _ => {}
        }
        t += 60.0;
    }
    if let Some(a) = start {
        out.push((a.max(t0), t_end));
    }
    out
}

/// Pass search. If `windows` is given, only passes that overlap one of the windows are searched
/// (used to skip daytime when only visible passes are wanted).
pub fn passes_in(s: &Sat, obs: &Observer, t0: f64, hours: f64, min_el: f64, windows: Option<&[(f64, f64)]>) -> Vec<Pass> {
    let mut out = Vec::new();
    if s.mean_motion < 6.0 {
        return out; // not a LEO pass-er
    }
    // quick reachability: a satellite whose inclination keeps it far from the observer's latitude never rises high
    match windows {
        Some(ws) => {
            for &(a, b) in ws {
                let mut ps = passes_raw(s, obs, a - 900.0, (b - a + 900.0) / 3600.0, min_el);
                ps.retain(|p| p.set_unix >= a && p.rise_unix <= b && p.set_unix >= t0);
                for p in ps {
                    if !out.iter().any(|q: &Pass| (q.rise_unix - p.rise_unix).abs() < 30.0) {
                        out.push(p);
                    }
                }
            }
            out
        }
        None => passes_raw(s, obs, t0, hours, min_el),
    }
}

/// Coarse geometric pre-filter: sample every 120 s and keep only windows where the sub-satellite point
/// is close enough to the observer that the satellite could be above the horizon. Then run the fine search there.
fn passes_raw(s: &Sat, obs: &Observer, t0: f64, hours: f64, min_el: f64) -> Vec<Pass> {
    let t_end = t0 + hours * 3600.0;
    let o = obs.ecef_km().normalize();
    let coarse = 120.0;
    let rate_deg_s = s.mean_motion * 360.0 / 86400.0 + 0.0042; // orbital + Earth rotation
    let margin = (0.5 * coarse * rate_deg_s + 1.5) * D2R;
    let mut wins: Vec<(f64, f64)> = Vec::new();
    let mut t = t0 - coarse;
    while t <= t_end + coarse {
        if let Some(r) = s.teme(t) {
            let rn = r.norm();
            let ecef = astro::r_ecef_inertial(astro::jd_from_unix(t)) * r;
            let lam = (astro::RE_KM / rn).clamp(-1.0, 1.0).acos();
            if ang(&ecef, &o) < lam + margin {
                let (a, b) = (t - coarse, t + coarse);
                match wins.last_mut() {
                    Some(w) if a <= w.1 => w.1 = b,
                    _ => wins.push((a, b)),
                }
            }
        }
        t += coarse;
    }
    let mut out: Vec<Pass> = Vec::new();
    for (a, b) in wins {
        let a = a.max(t0 - 1800.0);
        for p in passes_fine(s, obs, a, b.min(t_end + 1800.0), min_el) {
            if p.set_unix < t0 || p.rise_unix > t_end {
                continue;
            }
            if !out.iter().any(|q| (q.rise_unix - p.rise_unix).abs() < 30.0) {
                out.push(p);
            }
        }
    }
    out.sort_by(|a, b| a.rise_unix.partial_cmp(&b.rise_unix).unwrap());
    out
}

fn passes_fine(s: &Sat, obs: &Observer, t0: f64, t_end: f64, min_el: f64) -> Vec<Pass> {
    let mut out = Vec::new();
    let step = if min_el >= 10.0 { 30.0 } else { 20.0 };
    let horizon = 0.0;
    let mut t = t0;
    let mut prev = el_at(s, obs, t);
    // if already up, back up to find the rise
    if prev >= horizon {
        let mut tb = t0;
        for _ in 0..90 {
            tb -= step;
            if el_at(s, obs, tb) < horizon {
                break;
            }
        }
        t = tb;
        prev = el_at(s, obs, t);
    }
    while t < t_end {
        let tn = t + step;
        let en = el_at(s, obs, tn);
        if prev < horizon && en >= horizon {
            let rise = bisect(s, obs, t, tn, horizon, true);
            // walk until set
            let mut tt = tn;
            let mut e = en;
            while e >= horizon && tt < rise + 3.0 * 3600.0 {
                tt += step;
                e = el_at(s, obs, tt);
            }
            let set = bisect(s, obs, tt - step, tt, horizon, false);
            // max elevation by scan + golden refine
            let (mut tm, mut em) = (rise, -90.0);
            let mut x = rise;
            while x <= set {
                let ex = el_at(s, obs, x);
                if ex > em {
                    em = ex;
                    tm = x;
                }
                x += 5.0;
            }
            // golden-section refinement of the culmination (the 5 s scan alone is off by up to 2.5 s / 2.5 deg)
            let (tm2, em2) = refine_max(s, obs, (tm - 5.0).max(rise), (tm + 5.0).min(set));
            if em2 > em {
                tm = tm2;
                em = em2;
            }
            if em >= min_el {
                // visibility: sunlit and dark sky
                let (mut vs, mut ve) = (None, None);
                let vthr = min_el.min(10.0);
                let cond = |x: f64| -> (bool, bool, bool) {
                    match s.look(obs, x) {
                        Some(l) => (l.sunlit, astro::sun_el(obs, x) < -6.0, l.el >= vthr),
                        None => (false, false, false),
                    }
                };
                let mut mark = |x: f64, c: (bool, bool, bool)| {
                    if c.0 && c.1 && c.2 {
                        if vs.is_none() {
                            vs = Some(x);
                        }
                        ve = Some(x);
                    }
                };
                // 10 s scan; wherever any condition flips between samples, rescan that gap at 1 s so short
                // windows (a few seconds of sunlight above the threshold before eclipse) are not stepped over.
                let mut x = rise;
                let mut c = cond(x);
                mark(x, c);
                while x < set {
                    let xn = (x + 10.0).min(set);
                    let cn = cond(xn);
                    if cn != c {
                        let mut y = x + 1.0;
                        while y < xn {
                            mark(y, cond(y));
                            y += 1.0;
                        }
                    }
                    mark(xn, cn);
                    x = xn;
                    c = cn;
                }
                let la = |tt: f64| s.look(obs, tt).map(|l| l.az).unwrap_or(0.0);
                let mag_t = vs.map(|a| {
                    let b = ve.unwrap_or(a);
                    tm.clamp(a, b)
                });
                out.push(Pass {
                    norad: s.norad,
                    name: s.name.clone(),
                    groups: s.groups.clone(),
                    rise_unix: rise,
                    rise_az: la(rise),
                    max_unix: tm,
                    max_el: em,
                    max_az: la(tm),
                    set_unix: set,
                    set_az: la(set),
                    visible: vs.is_some(),
                    vis_start_unix: vs,
                    vis_end_unix: ve,
                    est_mag: mag_t.and_then(|t| s.est_mag(obs, t)),
                });
            }
            t = set + step;
            prev = el_at(s, obs, t);
            continue;
        }
        prev = en;
        t = tn;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load() -> Vec<Sat> {
        let s = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../data/gp.json")).unwrap();
        let v: Vec<serde_json::Value> = serde_json::from_str(&s).unwrap();
        v.into_iter()
            .step_by(37)
            .filter_map(|x| serde_json::from_value::<sgp4::Elements>(x).ok())
            .filter_map(|e| Sat::from_elements(&e))
            .collect()
    }

    /// The coarse geometric pre-filter must not drop passes found by the brute-force scan.
    #[test]
    fn prefilter_matches_bruteforce() {
        let sats = load();
        let mut n_brute = 0;
        let mut missed = Vec::new();
        for obs in [
            Observer { lat_deg: 35.994, lon_deg: -78.899, alt_m: 100.0 },
            Observer { lat_deg: 64.8, lon_deg: -147.7, alt_m: 100.0 },
            Observer { lat_deg: -33.9, lon_deg: 151.2, alt_m: 0.0 },
        ] {
            for s in &sats {
                let t0 = s.epoch_unix + 3600.0;
                let fast = passes_raw(s, &obs, t0, 12.0, 10.0);
                let brute: Vec<Pass> = passes_fine(s, &obs, t0, t0 + 12.0 * 3600.0, 10.0);
                for b in &brute {
                    if b.set_unix < t0 + 600.0 || b.rise_unix > t0 + 12.0 * 3600.0 - 600.0 {
                        continue; // edge passes: windows differ by design
                    }
                    n_brute += 1;
                    if !fast.iter().any(|f| (f.max_unix - b.max_unix).abs() < 60.0 && (f.max_el - b.max_el).abs() < 0.5) {
                        missed.push((s.name.clone(), b.max_el));
                    }
                }
            }
        }
        println!("brute-force passes {n_brute}, missed by fast search {}", missed.len());
        assert!(n_brute > 100);
        assert!(missed.is_empty(), "missed: {:?}", &missed[..missed.len().min(10)]);
    }

    #[test]
    fn std_mag_categories() {
        assert_eq!(std_mag(25544, "ISS (ZARYA)"), Some(-1.8));
        assert_eq!(std_mag(1, "STARLINK-1234"), Some(5.0));
        assert_eq!(std_mag(1, "CZ-4B R/B"), Some(4.0));
        assert_eq!(std_mag(1, "SOME CUBESAT"), None);
    }
}
