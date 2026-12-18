//! Time scales, Earth rotation, observer geometry, Sun, precession, refraction.
use crate::mathx::*;

pub const RE_KM: f64 = 6378.137;
const F_WGS84: f64 = 1.0 / 298.257223563;
pub const AU_KM: f64 = 149_597_870.7;

pub fn jd_from_unix(unix: f64) -> f64 {
    unix / 86400.0 + 2440587.5
}

/// Greenwich mean sidereal time (rad), IAU-82, UT1 ~= UTC.
pub fn gmst(jd: f64) -> f64 {
    let t = (jd - 2451545.0) / 36525.0;
    let mut g = 67310.54841 + (876600.0 * 3600.0 + 8640184.812866) * t + 0.093104 * t * t - 6.2e-6 * t * t * t;
    g = (g % 86400.0) / 240.0 * D2R;
    if g < 0.0 {
        g += 2.0 * std::f64::consts::PI;
    }
    g
}

/// UT1 - UTC (s). Earth rotation is driven by UT1, not UTC; ignoring it shifts every satellite by
/// ~|DUT1| x 465 m/s (about 40 m, i.e. 10-30 arcsec at short range). Default is the IERS Bulletin A
/// value for Dec 2026 (+0.089 s, as carried by Skyfield's IERS table); apps should refresh it.
static DUT1_BITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0x3FB6_C8B4_3958_1062); // 0.089

pub fn dut1() -> f64 {
    f64::from_bits(DUT1_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_dut1(seconds: f64) {
    if seconds.is_finite() && seconds.abs() < 1.0 {
        DUT1_BITS.store(seconds.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
}

/// Rotation taking (pseudo-)inertial TEME/true-of-date vectors into Earth-fixed (GMST of UT1).
pub fn r_ecef_inertial(jd: f64) -> M3 {
    let g = gmst(jd + dut1() / 86400.0);
    let (s, c) = g.sin_cos();
    M3::new(c, s, 0.0, -s, c, 0.0, 0.0, 0.0, 1.0)
}

#[derive(Clone, Copy, Debug)]
pub struct Observer {
    pub lat_deg: f64,
    pub lon_deg: f64,
    pub alt_m: f64,
}

impl Observer {
    pub fn ecef_km(&self) -> V3 {
        let (lat, lon) = (self.lat_deg * D2R, self.lon_deg * D2R);
        let e2 = F_WGS84 * (2.0 - F_WGS84);
        let n = RE_KM / (1.0 - e2 * lat.sin().powi(2)).sqrt();
        let h = self.alt_m / 1000.0;
        V3::new((n + h) * lat.cos() * lon.cos(), (n + h) * lat.cos() * lon.sin(), (n * (1.0 - e2) + h) * lat.sin())
    }
    /// Rows = E, N, U expressed in ECEF. v_enu = R * v_ecef.
    pub fn r_enu_ecef(&self) -> M3 {
        let (lat, lon) = (self.lat_deg * D2R, self.lon_deg * D2R);
        let (sl, cl) = lat.sin_cos();
        let (so, co) = lon.sin_cos();
        M3::new(-so, co, 0.0, -sl * co, -sl * so, cl, cl * co, cl * so, sl)
    }
}

/// Precession matrix J2000 -> mean equator/equinox of date (IAU 1976).
pub fn precession(jd: f64) -> M3 {
    let t = (jd - 2451545.0) / 36525.0;
    let as2r = D2R / 3600.0;
    let zeta = (2306.2181 * t + 0.30188 * t * t + 0.017998 * t * t * t) * as2r;
    let z = (2306.2181 * t + 1.09468 * t * t + 0.018203 * t * t * t) * as2r;
    let theta = (2004.3109 * t - 0.42665 * t * t - 0.041833 * t * t * t) * as2r;
    let r3 = |a: f64| {
        let (s, c) = a.sin_cos();
        M3::new(c, s, 0.0, -s, c, 0.0, 0.0, 0.0, 1.0)
    };
    let r2 = |a: f64| {
        let (s, c) = a.sin_cos();
        M3::new(c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c)
    };
    r3(-z) * r2(theta) * r3(-zeta)
}

/// Low-precision Sun position, inertial of date (km). Good to ~0.01 deg.
pub fn sun_inertial_km(jd: f64) -> V3 {
    let n = jd - 2451545.0;
    let l = (280.460 + 0.9856474 * n) * D2R;
    let g = (357.528 + 0.9856003 * n) * D2R;
    let lam = l + (1.915 * g.sin() + 0.020 * (2.0 * g).sin()) * D2R;
    let eps = (23.439 - 0.0000004 * n) * D2R;
    let r = (1.00014 - 0.01671 * g.cos() - 0.00014 * (2.0 * g).cos()) * AU_KM;
    V3::new(r * lam.cos(), r * eps.cos() * lam.sin(), r * eps.sin() * lam.sin())
}

/// Azimuth (deg, from North clockwise) and elevation (deg) of an ENU vector.
pub fn az_el(v: &V3) -> (f64, f64) {
    let n = v.norm();
    let el = (v.z / n).asin() * R2D;
    let mut az = v.x.atan2(v.y) * R2D;
    if az < 0.0 {
        az += 360.0;
    }
    (az, el)
}

pub fn enu_from_az_el(az: f64, el: f64) -> V3 {
    let (a, e) = (az * D2R, el * D2R);
    V3::new(e.cos() * a.sin(), e.cos() * a.cos(), e.sin())
}

/// Atmospheric refraction (deg) to add to a geometric elevation (deg). Saemundsson, standard atmosphere.
pub fn refraction_deg(el_geo: f64) -> f64 {
    if el_geo < -1.0 {
        return 0.0;
    }
    let h = el_geo.max(-0.9);
    1.02 / ((h + 10.3 / (h + 5.11)) * D2R).tan() / 60.0
}

/// Apply refraction to an ENU unit direction.
pub fn refract(v: &V3) -> V3 {
    let (az, el) = az_el(v);
    enu_from_az_el(az, el + refraction_deg(el))
}

/// Sun elevation (deg) at the observer.
pub fn sun_el(obs: &Observer, unix: f64) -> f64 {
    let jd = jd_from_unix(unix);
    let s = obs.r_enu_ecef() * r_ecef_inertial(jd) * sun_inertial_km(jd);
    az_el(&s).1
}

/// Nutation in longitude and obliquity (rad), IAU 1980 dominant four terms (~0.5 arcsec), plus mean obliquity.
pub fn nutation(jd: f64) -> (f64, f64, f64) {
    let t = (jd - 2451545.0) / 36525.0;
    let om = (125.04452 - 1934.136261 * t) * D2R;
    let l = (280.4665 + 36000.7698 * t) * D2R;
    let lp = (218.3165 + 481267.8813 * t) * D2R;
    let as2r = D2R / 3600.0;
    let dpsi = (-17.20 * om.sin() - 1.32 * (2.0 * l).sin() - 0.23 * (2.0 * lp).sin() + 0.21 * (2.0 * om).sin()) * as2r;
    let deps = (9.20 * om.cos() + 0.57 * (2.0 * l).cos() + 0.10 * (2.0 * lp).cos() - 0.09 * (2.0 * om).cos()) * as2r;
    let eps0 = (23.439291 - 0.0130042 * t) * D2R;
    (dpsi, deps, eps0)
}

/// J2000 (mean equator/equinox) -> Earth-fixed: R3(GAST of UT1) * N * P. Use this for stars; satellites
/// (TEME) keep using `r_ecef_inertial` (GMST), which is the SGP4 convention.
pub fn r_ecef_j2000(jd: f64) -> M3 {
    let (dpsi, deps, eps0) = nutation(jd);
    let r1 = |a: f64| {
        let (s, c) = a.sin_cos();
        M3::new(1.0, 0.0, 0.0, 0.0, c, s, 0.0, -s, c)
    };
    let r3 = |a: f64| {
        let (s, c) = a.sin_cos();
        M3::new(c, s, 0.0, -s, c, 0.0, 0.0, 0.0, 1.0)
    };
    let n = r1(-(eps0 + deps)) * r3(-dpsi) * r1(eps0);
    let gast = gmst(jd + dut1() / 86400.0) + dpsi * (eps0 + deps).cos();
    r3(gast) * n * precession(jd)
}

/// Earth's barycentric-ish velocity (km/s) from the Sun ephemeris, used for annual aberration.
pub fn earth_velocity_kms(jd: f64) -> V3 {
    let h = 1.0 / 24.0;
    -(sun_inertial_km(jd + h) - sun_inertial_km(jd - h)) / (2.0 * h * 86400.0)
}

/// Annual aberration of a unit direction (first order, ~20 arcsec). `vel` from `earth_velocity_kms`.
pub fn aberrate(v: &V3, vel: &V3) -> V3 {
    (v + vel / 299_792.458).normalize()
}

/// Apparent ENU direction of a J2000 unit vector: aberration, precession, nutation, sidereal time (UT1).
pub fn star_enu(obs: &Observer, jd: f64, v_j2000: &V3) -> V3 {
    let vel = earth_velocity_kms(jd);
    obs.r_enu_ecef() * r_ecef_j2000(jd) * aberrate(v_j2000, &vel)
}
