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

/// Standard magnitudes (1000 km range, half illuminated) for a few well-known objects.
fn std_mag(norad: u32, name: &str) -> Option<f64> {
    match norad {
        25544 => Some(-1.8),  // ISS
        48274 => Some(-0.9),  // CSS Tianhe
        20580 => Some(2.2),   // HST
        _ => {
            if name.starts_with("STARLINK") {
                Some(4.5)
            } else {
                None
            }
        }
    }
}

impl Sat {
    pub fn from_elements(e: &sgp4::Elements) -> Option<Sat> {
        let constants = sgp4::Constants::from_elements(e).ok()?;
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

pub fn passes(s: &Sat, obs: &Observer, t0: f64, hours: f64, min_el: f64) -> Vec<Pass> {
    let mut out = Vec::new();
    if s.mean_motion < 6.0 {
        return out; // not a LEO pass-er
    }
    let step = 20.0;
    let t_end = t0 + hours * 3600.0;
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
            if em >= min_el {
                // visibility: sunlit and dark sky
                let (mut vs, mut ve) = (None, None);
                let mut x = rise;
                while x <= set {
                    if let Some(l) = s.look(obs, x) {
                        if l.sunlit && astro::sun_el(obs, x) < -6.0 && l.el >= min_el.min(10.0) {
                            if vs.is_none() {
                                vs = Some(x);
                            }
                            ve = Some(x);
                        }
                    }
                    x += 10.0;
                }
                let la = |tt: f64| s.look(obs, tt).map(|l| l.az).unwrap_or(0.0);
                let mag_t = vs.map(|a| {
                    let b = ve.unwrap_or(a);
                    tm.clamp(a, b)
                });
                out.push(Pass {
                    norad: s.norad,
                    name: s.name.clone(),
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
