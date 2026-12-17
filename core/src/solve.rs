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
            min_matches: 5,
            mag_limit: 6.0,
            min_el_deg: 3.0,
            max_triangles: 220,
            fit_k1: true,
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
        let mut best = (usize::MAX, tol_rad);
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
    let tols = [p.verify_tol_deg * 1.6, p.verify_tol_deg, p.verify_tol_deg * 0.6];
    for (it, tol) in tols.iter().enumerate() {
        matches = match_stars(blobs, &cam, &r, refs, cand, tol * D2R, 80);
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
    let nd = blobs.len().min(p.n_det);
    if nd < 4 {
        return None;
    }
    let bore = prior * V3::new(0.0, 0.0, 1.0);
    let half_diag = cam.half_diag_rad();
    let cone_r = half_diag + p.prior_radius_deg * D2R;
    let cat = cone(refs, mags, &bore, cone_r, p.mag_limit, p.min_el_deg, p.n_cat);
    if cat.len() < 4 {
        return None;
    }
    let verify_cand = cone(refs, mags, &bore, cone_r, p.mag_limit, -5.0, 2000);
    let det: Vec<V3> = blobs.iter().take(nd).map(|b| cam.ray(b.px, b.py)).collect();
    let max_sep = 2.0 * half_diag + 0.02;
    // catalog pairs sorted by separation
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for a in 0..cat.len() {
        for b in (a + 1)..cat.len() {
            let s = ang(&refs[cat[a]], &refs[cat[b]]);
            if s <= max_sep {
                pairs.push((s, a, b));
            }
        }
    }
    pairs.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap());
    let tol = |d: f64| p.tol_deg * D2R + p.tol_frac * d;
    let min_sep = 0.6 * D2R;

    let mut best: Option<(usize, M3)> = None;
    let mut tri_count = 0usize;
    let good_enough = (nd as f64 * 0.7).ceil() as usize;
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
                let t_ij = tol(dij);
                let lo = pairs.partition_point(|x| x.0 < dij - t_ij);
                let hi = pairs.partition_point(|x| x.0 <= dij + t_ij);
                for &(_, a, b) in &pairs[lo..hi] {
                    for &(ca, cb) in &[(a, b), (b, a)] {
                        let va = &refs[cat[ca]];
                        let vb = &refs[cat[cb]];
                        for (cc, &ci) in cat.iter().enumerate() {
                            if cc == ca || cc == cb {
                                continue;
                            }
                            let vc = &refs[ci];
                            if (ang(va, vc) - dik).abs() > tol(dik) {
                                continue;
                            }
                            if (ang(vb, vc) - djk).abs() > tol(djk) {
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
                            let m = match_stars(blobs, cam, &r, refs, &verify_cand, p.verify_tol_deg * 1.6 * D2R, 40);
                            let score = m.len();
                            if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                                best = Some((score, r));
                                if score >= good_enough.max(8) {
                                    break 'outer;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let (score, r0) = best?;
    if score < p.min_matches {
        return None;
    }
    let mut s = refine(blobs, cam, refs, &verify_cand, &r0, p, p.fit_k1)?;
    if s.matches.len() < p.min_matches {
        return None;
    }
    s.method = "lost_in_space";
    Some(s)
}

/// Tracking mode: attitude prior is good to ~1 deg.
pub fn track(blobs: &[Blob], cam: &Cam, refs: &[V3], mags: &[f32], prior: &M3, p: &SolveParams) -> Option<Solution> {
    let bore = prior * V3::new(0.0, 0.0, 1.0);
    let cand = cone(refs, mags, &bore, cam.half_diag_rad() + 2.0 * D2R, p.mag_limit, -5.0, 2000);
    let m = match_stars(blobs, cam, prior, refs, &cand, 1.0 * D2R, 40);
    if m.len() < p.min_matches.max(4) {
        return None;
    }
    let (r1, _) = fit(blobs, cam, refs, &m);
    let mut s = refine(blobs, cam, refs, &cand, &r1, p, false)?;
    if s.matches.len() < p.min_matches.max(4) || s.rms_arcsec > p.verify_tol_deg * 3600.0 {
        return None;
    }
    s.method = "tracking";
    Some(s)
}
