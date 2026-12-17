//! Star identification and attitude estimation.
//! - `lost_in_space`: triangle matching against catalog stars inside a prior cone (compass-aided),
//!   chirality check, Wahba solution, verification by reprojection, then refinement incl. radial distortion.
//! - `track`: fast re-match given a good attitude prior (nearest neighbour + Wahba).
//! R (returned) maps camera-frame vectors to the reference frame (ENU in the app).
use crate::detect::Blob;
use crate::mathx::*;

#[derive(Clone, Copy, Debug)]
pub struct Cam {
    pub fx: f64,
    pub fy: f64,
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    /// radial coefficient: undistorted = distorted * (1 + k1 r^2), r in normalized units
    pub k1: f64,
}

impl Cam {
    pub fn ray(&self, u: f64, v: f64) -> V3 {
        let x = (u - self.cx) / self.fx;
        let y = (v - self.cy) / self.fy;
        let s = 1.0 + self.k1 * (x * x + y * y);
        V3::new(x * s, y * s, 1.0).normalize()
    }
    /// Project a camera-frame direction to pixels. Returns None if behind the camera.
    pub fn project(&self, d: &V3) -> Option<(f64, f64)> {
        if d.z <= 1e-6 {
            return None;
        }
        let xu = d.x / d.z;
        let yu = d.y / d.z;
        // invert x_u = x_d (1 + k1 r_d^2)
        let (mut xd, mut yd) = (xu, yu);
        for _ in 0..6 {
            let s = 1.0 + self.k1 * (xd * xd + yd * yd);
            xd = xu / s;
            yd = yu / s;
        }
        Some((xd * self.fx + self.cx, yd * self.fy + self.cy))
    }
    pub fn in_image(&self, u: f64, v: f64, margin: f64) -> bool {
        u >= -margin && v >= -margin && u < self.w + margin && v < self.h + margin
    }
    pub fn half_diag_rad(&self) -> f64 {
        let r = self.ray(0.0, 0.0);
        ang(&r, &V3::new(0.0, 0.0, 1.0))
    }
    pub fn fov_x_deg(&self) -> f64 {
        ang(&self.ray(0.0, self.cy), &self.ray(self.w, self.cy)) * R2D
    }
    pub fn pixel_scale_deg(&self) -> f64 {
        R2D / self.fx
    }
}

#[derive(Clone, Debug)]
pub struct SolveParams {
    pub n_det: usize,
    pub n_cat: usize,
    pub prior_radius_deg: f64,
    pub tol_deg: f64,
    pub tol_frac: f64,
    pub verify_tol_deg: f64,
    pub min_matches: usize,
    pub mag_limit: f32,
    pub min_el_deg: f64,
    pub max_triangles: usize,
    pub fit_k1: bool,
    /// pair-matching tolerance in pixels (+ tol_frac * separation)
    pub tol_px: f64,
    /// verification tolerance in pixels (+ verify_frac * angle from the optical axis)
    pub verify_px: f64,
    pub verify_frac: f64,
}

impl Default for SolveParams {
    fn default() -> Self {
        SolveParams {
            n_det: 12,
            n_cat: 140,
            prior_radius_deg: 30.0,
            tol_deg: 0.12,
            tol_frac: 0.012,
            verify_tol_deg: 0.25,
            min_matches: 6,
            mag_limit: 7.0,
            min_el_deg: 3.0,
            max_triangles: 220,
            fit_k1: true,
            tol_px: 3.0,
            verify_px: 5.0,
            verify_frac: 0.01,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Solution {
    pub r: M3,
    pub k1: f64,
    /// (blob index, catalog index)
    pub matches: Vec<(usize, usize)>,
    pub rms_arcsec: f64,
    pub method: &'static str,
}

/// Match blobs against catalog stars given an attitude, return pairs (blob, star) within tol.
pub fn match_stars(blobs: &[Blob], cam: &Cam, r: &M3, refs: &[V3], cand: &[usize], tol_rad: f64, max_blobs: usize) -> Vec<(usize, usize)> {
    match_stars_r(blobs, cam, r, refs, cand, tol_rad, 0.0, max_blobs)
}

/// Like match_stars, with tolerance tol_rad + tol_frac * (angle from optical axis).
#[allow(clippy::too_many_arguments)]
pub fn match_stars_r(blobs: &[Blob], cam: &Cam, r: &M3, refs: &[V3], cand: &[usize], tol_rad: f64, tol_frac: f64, max_blobs: usize) -> Vec<(usize, usize)> {
    let rt = r.transpose();
    // project candidate stars
    let mut proj: Vec<(usize, V3)> = Vec::new();
    for &ci in cand {
        let d = rt * refs[ci];
        if let Some((u, v)) = cam.project(&d) {
            if cam.in_image(u, v, 10.0) {
                proj.push((ci, d));
            }
        }
    }
    let mut used_star = std::collections::HashSet::new();
    let mut pairs: Vec<(usize, usize, f64)> = Vec::new();
    for (bi, b) in blobs.iter().take(max_blobs).enumerate() {
        let ray = cam.ray(b.px, b.py);
        let off = ray.z.clamp(-1.0, 1.0).acos();
        let mut best = (usize::MAX, tol_rad + tol_frac * off);
        for (ci, d) in &proj {
            let a = ang(&ray, d);
            if a < best.1 {
                best = (*ci, a);
            }
        }
        if best.0 != usize::MAX {
            pairs.push((bi, best.0, best.1));
        }
    }
    // resolve duplicates: keep the closest blob per star
    pairs.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap());
    let mut out = Vec::new();
    for (bi, ci, _) in pairs {
        if used_star.insert(ci) {
            out.push((bi, ci));
        }
    }
    out
}

fn fit(blobs: &[Blob], cam: &Cam, refs: &[V3], m: &[(usize, usize)]) -> (M3, f64) {
    let body: Vec<V3> = m.iter().map(|&(b, _)| cam.ray(blobs[b].px, blobs[b].py)).collect();
    let rv: Vec<V3> = m.iter().map(|&(_, c)| refs[c]).collect();
    let w = vec![1.0; m.len()];
    let r = wahba(&body, &rv, &w);
    let mut ss = 0.0;
    for i in 0..m.len() {
        let e = ang(&(r * body[i]), &rv[i]);
        ss += e * e;
    }
    (r, (ss / m.len().max(1) as f64).sqrt())
}

/// Refine attitude (and optionally k1) from an initial match set.
pub fn refine(blobs: &[Blob], cam0: &Cam, refs: &[V3], cand: &[usize], r0: &M3, p: &SolveParams, fit_k1: bool) -> Option<Solution> {
    let mut cam = *cam0;
    let mut r = *r0;
    let mut matches = Vec::new();
    let base = p.verify_px * cam0.pixel_scale_deg() * D2R;
    let tols = [(base * 1.6, p.verify_frac * 1.6), (base, p.verify_frac), (base * 0.6, p.verify_frac * 0.5)];
    for (it, (tb, tf)) in tols.iter().enumerate() {
        matches = match_stars_r(blobs, &cam, &r, refs, cand, *tb, *tf, 80);
        if matches.len() < 3 {
            return None;
        }
        let (r1, _) = fit(blobs, &cam, refs, &matches);
        r = r1;
        if fit_k1 && it >= 1 && matches.len() >= 8 {
            // 1-D search on k1
            let mut best = (cam.k1, f64::MAX);
            let mut k = -0.12;
            while k <= 0.12001 {
                let mut c2 = cam;
                c2.k1 = k;
                let (_, rms) = fit(blobs, &c2, refs, &matches);
                if rms < best.1 {
                    best = (k, rms);
                }
                k += 0.005;
            }
            cam.k1 = best.0;
            let (r2, _) = fit(blobs, &cam, refs, &matches);
            r = r2;
        }
    }
    let (r, rms) = fit(blobs, &cam, refs, &matches);
    Some(Solution { r, k1: cam.k1, matches, rms_arcsec: rms * R2D * 3600.0, method: "" })
}

/// Candidate catalog indices: above horizon, brighter than mag limit, within `radius` of `center`.
pub fn cone(refs: &[V3], mags: &[f32], center: &V3, radius_rad: f64, mag_limit: f32, min_el_deg: f64, max_n: usize) -> Vec<usize> {
    let cr = radius_rad.cos();
    let min_z = (min_el_deg * D2R).sin();
    let mut out = Vec::new();
    for i in 0..refs.len() {
        // refs are sorted brightest-first by the catalog
        if mags[i] > mag_limit {
            break;
        }
        let v = &refs[i];
        if v.z < min_z {
            continue;
        }
        if v.dot(center) >= cr {
            out.push(i);
            if out.len() >= max_n {
                break;
            }
        }
    }
    out
}

/// Lost-in-space with a prior boresight (camera +z mapped through prior attitude).
pub fn lost_in_space(blobs: &[Blob], cam: &Cam, refs: &[V3], mags: &[f32], prior: &M3, p: &SolveParams) -> Option<Solution> {
    // prefer star-like detections for the pattern stage (drop hot pixels / long streaks)
    let mut fw: Vec<f64> = blobs.iter().take(60).filter(|b| b.area >= 3).map(|b| b.fwhm).collect();
    let med_fw = median(&mut fw).unwrap_or(2.0);
    let pat: Vec<usize> = blobs
        .iter()
        .enumerate()
        .filter(|(_, b)| b.area >= 3 && b.elong < 2.0 && b.fwhm < 2.5 * med_fw + 0.5)
        .map(|(i, _)| i)
        .take(p.n_det)
        .collect();
    let nd = pat.len();
    if std::env::var("LO_DEBUG").is_ok() {
        eprintln!("LIS start: blobs {} pattern {} med_fwhm {:.2}", blobs.len(), nd, med_fw);
    }
    if nd < 4 {
        return None;
    }
    let bore = prior * V3::new(0.0, 0.0, 1.0);
    let half_diag = cam.half_diag_rad();
    let cone_r = (half_diag + p.prior_radius_deg * D2R).min(std::f64::consts::PI * 0.75);
    // adaptive catalog depth: ~3x n_det stars per field-of-view area across the cone
    let fov_area = (1.0 - half_diag.cos()).max(1e-6);
    let cone_area = 1.0 - cone_r.cos();
    let n_cat = ((nd as f64 * 3.0 * cone_area / fov_area) as usize).clamp(60, p.n_cat.max(60) * 6);
    let cat = cone(refs, mags, &bore, cone_r, p.mag_limit, p.min_el_deg, n_cat);
    if cat.len() < 4 {
        return None;
    }
    let n_verify = blobs.len().min(40);
    // verification catalog depth: ~3 stars per verification blob per field area (brightest first),
    // so chance coincidences stay rare no matter how deep the catalog goes
    let n_ver_cat = ((3.0 * n_verify.max(10) as f64 * cone_area / fov_area) as usize).clamp(100, 20000);
    let verify_cand = cone(refs, mags, &bore, cone_r, p.mag_limit, -5.0, n_ver_cat);
    let det: Vec<V3> = pat.iter().map(|&i| cam.ray(blobs[i].px, blobs[i].py)).collect();
    let max_sep = 2.0 * half_diag + 0.02;
    let scale = cam.pixel_scale_deg() * D2R;
    let tol = |d: f64| p.tol_px * scale + p.tol_frac * d;
    // neighbour lists: for each catalog star, (sep, other) sorted by sep
    let nc = cat.len();
    let mut nbr: Vec<Vec<(f64, usize)>> = vec![Vec::new(); nc];
    for a in 0..nc {
        for b in (a + 1)..nc {
            let sp = ang(&refs[cat[a]], &refs[cat[b]]);
            if sp <= max_sep {
                nbr[a].push((sp, b));
                nbr[b].push((sp, a));
            }
        }
    }
    for l in nbr.iter_mut() {
        l.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
    }
    let min_sep = (8.0 * scale).max(0.3 * D2R);
    let vbase = p.verify_px * scale * 1.6;
    let vfrac = p.verify_frac * 1.6;

    let mut best: Option<(usize, M3)> = None;
    let mut tri_count = 0usize;
    let good_enough = ((nd as f64) * 0.75).ceil() as usize;
    'outer: for i in 0..nd {
        for j in (i + 1)..nd {
            for k in (j + 1)..nd {
                tri_count += 1;
                if tri_count > p.max_triangles {
                    break 'outer;
                }
                let dij = ang(&det[i], &det[j]);
                let dik = ang(&det[i], &det[k]);
                let djk = ang(&det[j], &det[k]);
                if dij < min_sep || dik < min_sep || djk < min_sep {
                    continue;
                }
                let chir = det[i].dot(&det[j].cross(&det[k])).signum();
                let (t_ij, t_ik, t_jk) = (tol(dij), tol(dik), tol(djk));
                for a in 0..nc {
                    let la = &nbr[a];
                    let lo = la.partition_point(|x| x.0 < dij - t_ij);
                    let hi = la.partition_point(|x| x.0 <= dij + t_ij);
                    if lo >= hi {
                        continue;
                    }
                    let lo2 = la.partition_point(|x| x.0 < dik - t_ik);
                    let hi2 = la.partition_point(|x| x.0 <= dik + t_ik);
                    if lo2 >= hi2 {
                        continue;
                    }
                    let va = &refs[cat[a]];
                    for &(_, b) in &la[lo..hi] {
                        let vb = &refs[cat[b]];
                        for &(_, c) in &la[lo2..hi2] {
                            if c == b {
                                continue;
                            }
                            let vc = &refs[cat[c]];
                            if (ang(vb, vc) - djk).abs() > t_jk {
                                continue;
                            }
                            if va.dot(&vb.cross(vc)).signum() != chir {
                                continue;
                            }
                            let r = wahba(&[det[i], det[j], det[k]], &[*va, *vb, *vc], &[1.0, 1.0, 1.0]);
                            let b2 = r * V3::new(0.0, 0.0, 1.0);
                            if ang(&b2, &bore) > p.prior_radius_deg * D2R + 0.05 {
                                continue;
                            }
                            let m = match_stars_r(blobs, cam, &r, refs, &verify_cand, vbase, vfrac, n_verify);
                            let score = m.len();
                            if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                                best = Some((score, r));
                                if score >= good_enough.max(10) {
                                    break 'outer;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if std::env::var("LO_DEBUG").is_ok() {
        eprintln!("LIS: nd {} n_cat {} (asked {}) triangles {} best {:?}", nd, cat.len(), n_cat, tri_count, best.as_ref().map(|b| b.0));
    }
    let (score, r0) = best?;
    // false-match guard: expected chance coincidences for this tolerance and star density
    let n_in_img = verify_cand
        .iter()
        .filter(|&&c| {
            let d = r0.transpose() * refs[c];
            d.z > 0.0 && cam.project(&d).map(|(u, v)| cam.in_image(u, v, 0.0)).unwrap_or(false)
        })
        .count() as f64;
    let img_sr = (cam.w * cam.h) * scale * scale;
    let tol_mid = vbase + vfrac * half_diag * 0.5;
    let expected_random = n_verify as f64 * n_in_img / img_sr.max(1e-9) * std::f64::consts::PI * tol_mid * tol_mid;
    let need = p.min_matches.max((2.5 * expected_random + 3.0).ceil() as usize);
    if std::env::var("LO_DEBUG").is_ok() {
        eprintln!("LIS: score {} need {} expected_random {:.2} n_in_img {}", score, need, expected_random, n_in_img);
    }
    if score < need {
        return None;
    }
    let mut s = refine(blobs, cam, refs, &verify_cand, &r0, p, p.fit_k1)?;
    if s.matches.len() < need {
        return None;
    }
    s.method = "lost_in_space";
    Some(s)
}

/// Tracking mode: attitude prior is good to ~1 deg.
pub fn track(blobs: &[Blob], cam: &Cam, refs: &[V3], mags: &[f32], prior: &M3, p: &SolveParams) -> Option<Solution> {
    let bore = prior * V3::new(0.0, 0.0, 1.0);
    let cand = cone(refs, mags, &bore, cam.half_diag_rad() + 2.0 * D2R, p.mag_limit, -5.0, 2000);
    let m = match_stars_r(blobs, cam, prior, refs, &cand, (p.verify_px * 4.0 * cam.pixel_scale_deg()).max(0.3) * D2R, p.verify_frac * 2.0, 40);
    if m.len() < p.min_matches.max(4) {
        return None;
    }
    let (r1, _) = fit(blobs, cam, refs, &m);
    let mut s = refine(blobs, cam, refs, &cand, &r1, p, false)?;
    if s.matches.len() < p.min_matches.max(4) || s.rms_arcsec > (p.verify_px * cam.pixel_scale_deg() + p.verify_frac * cam.half_diag_rad() * R2D) * 3600.0 {
        return None;
    }
    s.method = "tracking";
    Some(s)
}
