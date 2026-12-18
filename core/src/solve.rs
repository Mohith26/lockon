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
    /// tracking: how far (deg) the prior may be off before tracking gives up and lost-in-space is needed
    pub track_search_deg: f64,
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
    /// relative focal-length uncertainty tolerated by lost-in-space (triangle matching is scale-tolerant by this
    /// fraction and the focal scale is fitted); 0 = trust the intrinsics exactly
    pub f_tol: f64,
    /// fit focal scale in refinement (lost-in-space only, needs >= 8 matches)
    pub fit_f: bool,
    /// lost-in-space acceptance floor on matched stars (independent of the chance-match estimate)
    pub lis_min_matches: usize,
}

impl Default for SolveParams {
    fn default() -> Self {
        SolveParams {
            track_search_deg: 2.0,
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
            f_tol: 0.03,
            fit_f: true,
            lis_min_matches: 8,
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
    /// fitted focal length / supplied focal length (1.0 when not fitted)
    pub f_scale: f64,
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

fn axis_angle_vec(v: &V3) -> M3 {
    let a = v.norm();
    if a < 1e-15 {
        return M3::identity();
    }
    axis_angle(&(v / a), a)
}

/// Joint robust least squares in pixel space: rotation (3) + optional focal scale + optional k1.
/// Levenberg-Marquardt with a Huber loss (huber_px); k1 is bounded to +/-12% distortion at the image corner.
fn lm_fit(blobs: &[Blob], cam0: &Cam, refs: &[V3], m: &[(usize, usize)], r0: &M3, fit_f: bool, fit_k1: bool, huber_px: f64) -> (M3, Cam) {
    let mut r = *r0;
    let mut cam = *cam0;
    let rmax2 = {
        let x = cam.w.max(cam.cx) / cam.fx;
        let y = cam.h.max(cam.cy) / cam.fy;
        (x * x + y * y).max(1e-4)
    };
    let k1_lim = 0.12 / rmax2;
    let resid = |r: &M3, c: &Cam, out: &mut Vec<f64>| {
        out.clear();
        let rt = r.transpose();
        for &(b, ci) in m {
            match c.project(&(rt * refs[ci])) {
                Some((u, v)) => {
                    out.push(u - blobs[b].px);
                    out.push(v - blobs[b].py);
                }
                None => {
                    out.push(1e3);
                    out.push(1e3);
                }
            }
        }
    };
    let cost = |e: &[f64]| -> f64 {
        e.iter()
            .map(|x| {
                let a = x.abs();
                if a < huber_px { a * a } else { 2.0 * huber_px * a - huber_px * huber_px }
            })
            .sum()
    };
    let mut pidx: Vec<usize> = vec![0, 1, 2];
    if fit_f {
        pidx.push(3);
    }
    if fit_k1 {
        pidx.push(4);
    }
    let np = pidx.len();
    let apply = |r: &M3, c: &Cam, d: &[f64; 5]| -> (M3, Cam) {
        let r2 = axis_angle_vec(&V3::new(d[0], d[1], d[2])) * r;
        let mut c2 = *c;
        c2.fx *= 1.0 + d[3];
        c2.fy *= 1.0 + d[3];
        c2.k1 = (c.k1 + d[4]).clamp(-k1_lim, k1_lim);
        (r2, c2)
    };
    let steps = [1e-6, 1e-6, 1e-6, 1e-5, 1e-4 * k1_lim];
    let mut e = Vec::new();
    resid(&r, &cam, &mut e);
    let mut c = cost(&e);
    let mut lam = 1e-3;
    let mut e2 = Vec::new();
    for _ in 0..15 {
        let n = e.len();
        let mut jac = vec![0.0f64; n * np];
        for (k, &pi) in pidx.iter().enumerate() {
            let mut d = [0.0; 5];
            d[pi] = steps[pi];
            let (r2, c2) = apply(&r, &cam, &d);
            resid(&r2, &c2, &mut e2);
            for i in 0..n {
                jac[i * np + k] = (e2[i] - e[i]) / steps[pi];
            }
        }
        let mut jtj = nalgebra::DMatrix::<f64>::zeros(np, np);
        let mut jte = nalgebra::DVector::<f64>::zeros(np);
        for i in 0..n {
            let wt = if e[i].abs() < huber_px { 1.0 } else { huber_px / e[i].abs() };
            for a in 0..np {
                let ja = jac[i * np + a];
                jte[a] += wt * ja * e[i];
                for b in 0..np {
                    jtj[(a, b)] += wt * ja * jac[i * np + b];
                }
            }
        }
        let mut improved = false;
        for _ in 0..6 {
            let mut mm = jtj.clone();
            for a in 0..np {
                mm[(a, a)] = mm[(a, a)] * (1.0 + lam) + 1e-12;
            }
            let Some(dx) = mm.lu().solve(&(-&jte)) else {
                lam *= 10.0;
                continue;
            };
            let mut d = [0.0; 5];
            for (k, &pi) in pidx.iter().enumerate() {
                d[pi] = dx[k];
            }
            let (r2, c2) = apply(&r, &cam, &d);
            resid(&r2, &c2, &mut e2);
            let cc = cost(&e2);
            if cc < c {
                let rel = (c - cc) / c.max(1e-12);
                r = r2;
                cam = c2;
                std::mem::swap(&mut e, &mut e2);
                c = cc;
                lam = (lam * 0.3).max(1e-9);
                improved = rel > 1e-6;
                break;
            }
            lam *= 10.0;
        }
        if !improved {
            break;
        }
    }
    // keep the focal scale physically plausible
    let fs = (cam.fx / cam0.fx).clamp(0.8, 1.25);
    cam.fx = cam0.fx * fs;
    cam.fy = cam0.fy * fs;
    (orthonormalize(&r), cam)
}

/// Refine attitude (and optionally k1 / focal scale) from an initial match set.
pub fn refine(blobs: &[Blob], cam0: &Cam, refs: &[V3], cand: &[usize], r0: &M3, p: &SolveParams, fit_k1: bool) -> Option<Solution> {
    refine_f(blobs, cam0, refs, cand, r0, p, fit_k1, false)
}

#[allow(clippy::too_many_arguments)]
fn refine_f(blobs: &[Blob], cam0: &Cam, refs: &[V3], cand: &[usize], r0: &M3, p: &SolveParams, fit_k1: bool, fit_f: bool) -> Option<Solution> {
    let mut cam = *cam0;
    let mut r = *r0;
    let base = p.verify_px * cam0.pixel_scale_deg() * D2R;
    let tols = [(base * 1.6, p.verify_frac * 1.6), (base, p.verify_frac), (base * 0.6, p.verify_frac * 0.5)];
    for (it, (tb, tf)) in tols.iter().enumerate() {
        let matches = match_stars_r(blobs, &cam, &r, refs, cand, *tb, *tf, 80);
        if matches.len() < 3 {
            return None;
        }
        let k1_on = fit_k1 && it >= 1 && matches.len() >= 8;
        let f_on = fit_f && matches.len() >= 8;
        if k1_on || f_on {
            let (r2, c2) = lm_fit(blobs, &cam, refs, &matches, &r, f_on, k1_on, 2.0);
            r = r2;
            cam = c2;
        } else {
            let (r1, _) = fit(blobs, &cam, refs, &matches);
            r = r1;
        }
    }
    // final pass at the tightest tolerance with the fitted camera
    let matches = match_stars_r(blobs, &cam, &r, refs, cand, tols[2].0, tols[2].1, 80);
    if matches.len() < 3 {
        return None;
    }
    if (fit_k1 || fit_f) && matches.len() >= 8 {
        let (r2, c2) = lm_fit(blobs, &cam, refs, &matches, &r, fit_f, fit_k1, 2.0);
        r = r2;
        cam = c2;
    }
    // rms of angular residuals under the final model
    let rt = r.transpose();
    let mut ss = 0.0;
    for &(b, c) in &matches {
        let e = ang(&cam.ray(blobs[b].px, blobs[b].py), &(rt * refs[c]));
        ss += e * e;
    }
    let rms = (ss / matches.len().max(1) as f64).sqrt();
    Some(Solution { r, k1: cam.k1, matches, rms_arcsec: rms * R2D * 3600.0, method: "", f_scale: cam.fx / cam0.fx })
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

/// Indices of star-like blobs, brightest first.
pub fn star_like_indices(blobs: &[Blob]) -> Vec<usize> {
    let n = blobs.len();
    let lo = (n / 8).min(20);
    let hi = n.min(150);
    let mut fw: Vec<f64> = blobs[lo..hi.max(lo)].iter().filter(|b| b.area >= 3).map(|b| b.fwhm).collect();
    if fw.len() < 5 {
        fw = blobs.iter().take(60).filter(|b| b.area >= 3).map(|b| b.fwhm).collect();
    }
    let psf = median(&mut fw).unwrap_or(2.0).max(1.0);
    blobs
        .iter()
        .enumerate()
        .filter(|(_, b)| b.area >= 3 && b.elong < 2.0 && b.fwhm < 3.0 * psf + 2.0)
        .map(|(i, _)| i)
        .collect()
}

/// Lost-in-space with a prior boresight (camera +z mapped through prior attitude).
pub fn lost_in_space(blobs: &[Blob], cam: &Cam, refs: &[V3], mags: &[f32], prior: &M3, p: &SolveParams) -> Option<Solution> {
    // pass 1: strictly star-like detections; pass 2 (only if 1 fails): permissive selection, which keeps bright stars
    // embedded in nebulosity / bloated by glare that pass 1 drops
    let strict = star_like_indices(blobs);
    if let Some(s) = lis_with(blobs, cam, refs, mags, prior, p, &strict) {
        return Some(s);
    }
    let loose: Vec<usize> = blobs.iter().enumerate().filter(|(_, b)| b.area >= 3 && b.elong < 2.5).map(|(i, _)| i).collect();
    if loose.iter().take(p.n_det).eq(strict.iter().take(p.n_det)) {
        return None;
    }
    lis_with(blobs, cam, refs, mags, prior, p, &loose)
}

#[allow(clippy::too_many_arguments)]
fn lis_with(blobs: &[Blob], cam: &Cam, refs: &[V3], mags: &[f32], prior: &M3, p: &SolveParams, star_like: &[usize]) -> Option<Solution> {
    // star-like detections only (drop hot pixels, streaks, glows, lit foreground): the reference PSF width is the median
    // FWHM of moderately faint compact blobs (flux ranks ~20-150, almost all stars), so a few huge bright blobs cannot
    // inflate it; bright (saturated) stars are allowed to be wider.
    let pat: Vec<usize> = star_like.iter().copied().take(p.n_det).collect();
    let med_fw = 0.0;
    let nd = pat.len();
    if std::env::var("LO_TRACE").is_ok() {
        eprintln!("LIS pattern blobs {:?}", pat);
    }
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
    let n_verify = star_like.len().min(40);
    let vblobs: Vec<Blob> = star_like.iter().take(n_verify).map(|&i| blobs[i].clone()).collect();
    // verification catalog depth: ~3 stars per verification blob per field area (brightest first),
    // so chance coincidences stay rare no matter how deep the catalog goes
    let n_ver_cat = ((3.0 * n_verify.max(10) as f64 * cone_area / fov_area) as usize).clamp(100, 20000);
    let verify_cand = cone(refs, mags, &bore, cone_r, p.mag_limit, p.min_el_deg.min(-5.0), n_ver_cat);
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
    let vtight = p.verify_px * scale * 0.6;
    let vtight_frac = p.verify_frac * 0.5;

    let mut best: Option<(usize, M3, Cam)> = None;
    // best competing hypothesis whose boresight differs from the best by more than ~4 px-equivalent: ambiguity guard
    let mut second: usize = 0;
    let mut best_m: Option<Vec<(usize, usize)>> = None;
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
                // first two sides: widened by the focal-length uncertainty; the shape (side ratios) is checked tightly below
                let (t_ij, t_ik) = (tol(dij) + p.f_tol * dij, tol(dik) + p.f_tol * dik);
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
                            let (cab, cac, cbc) = (ang(va, vb), ang(va, vc), ang(vb, vc));
                            if (cbc - djk).abs() > tol(djk) + p.f_tol * djk {
                                continue;
                            }
                            // common scale (catalog / detected angle) and shape consistency at that scale
                            let sc = (cab + cac + cbc) / (dij + dik + djk);
                            if (cab - sc * dij).abs() > tol(dij) || (cac - sc * dik).abs() > tol(dik) || (cbc - sc * djk).abs() > tol(djk) {
                                continue;
                            }
                            if va.dot(&vb.cross(vc)).signum() != chir {
                                continue;
                            }
                            let cam_s = if p.f_tol > 0.0 { Cam { fx: cam.fx / sc, fy: cam.fy / sc, ..*cam } } else { *cam };
                            let ds = if p.f_tol > 0.0 {
                                [cam_s.ray(blobs[pat[i]].px, blobs[pat[i]].py), cam_s.ray(blobs[pat[j]].px, blobs[pat[j]].py), cam_s.ray(blobs[pat[k]].px, blobs[pat[k]].py)]
                            } else {
                                [det[i], det[j], det[k]]
                            };
                            let r = wahba(&ds, &[*va, *vb, *vc], &[1.0, 1.0, 1.0]);
                            let b2 = r * V3::new(0.0, 0.0, 1.0);
                            if ang(&b2, &bore) > p.prior_radius_deg * D2R + 0.05 {
                                continue;
                            }
                            let mut m = match_stars_r(&vblobs, &cam_s, &r, refs, &verify_cand, vbase, vfrac, n_verify);
                            // polish: a 3-star attitude is coarse at the field edges; refit on all verified pairs and re-verify
                            let mut r = r;
                            for _ in 0..2 {
                                if m.len() < 5 {
                                    break;
                                }
                                let (r2, _) = fit(&vblobs, &cam_s, refs, &m);
                                let m2 = match_stars_r(&vblobs, &cam_s, &r2, refs, &verify_cand, vbase, vfrac, n_verify);
                                if m2.len() <= m.len() {
                                    break;
                                }
                                r = r2;
                                m = m2;
                            }
                            let b2 = r * V3::new(0.0, 0.0, 1.0);
                            // score at the tight tolerance (after polishing a correct hypothesis fits to ~1-2 px; chance
                            // coincidences in dense star fields scale with the tolerance area)
                            if m.len() >= 5 {
                                let (r2, _) = fit(&vblobs, &cam_s, refs, &m);
                                r = r2;
                                m = match_stars_r(&vblobs, &cam_s, &r, refs, &verify_cand, vtight, vtight_frac, n_verify);
                            }
                            let score = m.len();
                            if std::env::var("LO_TRACE").is_ok() && score >= 5 {
                                eprintln!("  tri ({},{},{}) blobs ({},{},{}) cat ({},{},{}) score {} bore ra {:.2} dec {:.2} sc {:.3}", i, j, k, pat[i], pat[j], pat[k], cat[a], cat[b], cat[c], score, b2.y.atan2(b2.x) * R2D, b2.z.asin() * R2D, sc);
                            }
                            // a hypothesis is "distinct" from the best if it shares under half of its star pairs with it
                            let distinct = |bm: &Vec<(usize, usize)>| {
                                let shared = m.iter().filter(|x| bm.contains(x)).count();
                                2 * shared < m.len().min(bm.len()).max(1)
                            };
                            if let Some(bm) = best_m.as_ref() {
                                if score <= best.as_ref().unwrap().0 && distinct(bm) && score > second {
                                    second = score;
                                }
                            }
                            if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
                                if let Some(bm) = best_m.as_ref() {
                                    if distinct(bm) {
                                        second = second.max(best.as_ref().unwrap().0);
                                    }
                                }
                                best_m = Some(m.clone());
                                best = Some((score, r, cam_s));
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
    let (score, r0, cam_b) = best?;
    // false-match guard: expected chance coincidences for this tolerance and star density
    let n_in_img = verify_cand
        .iter()
        .filter(|&&c| {
            let d = r0.transpose() * refs[c];
            d.z > 0.0 && cam.project(&d).map(|(u, v)| cam.in_image(u, v, 0.0)).unwrap_or(false)
        })
        .count() as f64;
    let img_sr = (cam.w * cam.h) * scale * scale;
    let tol_mid = vtight + vtight_frac * half_diag * 0.5;
    let expected_random = n_verify as f64 * n_in_img / img_sr.max(1e-9) * std::f64::consts::PI * tol_mid * tol_mid;
    let need = p.min_matches.max(p.lis_min_matches).max((2.5 * expected_random + 3.0).ceil() as usize);
    // ambiguity: a different attitude explaining nearly as many stars means the pattern is not unique
    if second > 0 && (score < second + 3 || 4 * second >= 3 * score) {
        if std::env::var("LO_DEBUG").is_ok() {
            eprintln!("LIS: ambiguous best {} second {}", score, second);
        }
        return None;
    }
    if std::env::var("LO_DEBUG").is_ok() {
        eprintln!("LIS: score {} need {} expected_random {:.2} n_in_img {}", score, need, expected_random, n_in_img);
    }
    if score < need {
        return None;
    }
    let mut s = refine_f(blobs, &cam_b, refs, &verify_cand, &r0, p, p.fit_k1, p.fit_f && p.f_tol > 0.0)?;
    if s.matches.len() < need {
        return None;
    }
    s.f_scale *= cam_b.fx / cam.fx;
    s.method = "lost_in_space";
    Some(s)
}

/// Tracking mode: attitude prior is good to ~1 deg.
pub fn track(blobs: &[Blob], cam: &Cam, refs: &[V3], mags: &[f32], prior: &M3, p: &SolveParams) -> Option<Solution> {
    let bore = prior * V3::new(0.0, 0.0, 1.0);
    let cand = cone(refs, mags, &bore, cam.half_diag_rad() + 2.0 * D2R, p.mag_limit, p.min_el_deg.min(-5.0), 2000);
    let base = (p.verify_px * 4.0 * cam.pixel_scale_deg()).max(0.3);
    let max_rms = (p.verify_px * cam.pixel_scale_deg() + p.verify_frac * cam.half_diag_rad() * R2D) * 3600.0;
    // 1) normal window around the prior (covers ordinary frame-to-frame motion)
    // 2) if that fails, the prior is off by more than the window (narrow lens, dropped frames, fast slew):
    //    vote on the image-plane shift between predicted and detected stars, apply the winning shift to the
    //    prior, then match at the normal window again. Voting needs no correspondences, so it does not
    //    confuse neighbours the way a blindly widened nearest-neighbour window does on dense/narrow fields.
    let attempt = |pr: &M3, need: usize| -> Option<Solution> {
        let m = match_stars_r(blobs, cam, pr, refs, &cand, base * D2R, p.verify_frac * 2.0, 40);
        if m.len() < need {
            return None;
        }
        let (r1, _) = fit(blobs, cam, refs, &m);
        let mut s = refine(blobs, cam, refs, &cand, &r1, p, p.fit_k1)?;
        if s.matches.len() < need || s.rms_arcsec > max_rms {
            return None;
        }
        s.method = "tracking";
        Some(s)
    };
    let need = p.min_matches.max(4);
    if let Some(s) = attempt(prior, need) {
        return Some(s);
    }
    let search_deg = p.track_search_deg.max(base);
    if search_deg <= base {
        return None;
    }
    let scale = cam.pixel_scale_deg();
    let rad_px = search_deg / scale;
    let bin = (0.5 * base / scale).max(4.0);
    let rt = prior.transpose();
    let mut pred: Vec<(f64, f64)> = Vec::new();
    for &i in cand.iter() {
        if let Some((u, v)) = cam.project(&(rt * refs[i])) {
            if cam.in_image(u, v, rad_px) {
                pred.push((u, v));
            }
        }
        if pred.len() >= 150 {
            break;
        }
    }
    let nb = blobs.len().min(60);
    let nbin = (2.0 * rad_px / bin).ceil() as usize + 1;
    if nbin > 2000 || pred.is_empty() || nb < need {
        return None;
    }
    let mut votes: std::collections::HashMap<(i64, i64), u32> = std::collections::HashMap::new();
    for b in &blobs[..nb] {
        for &(u, v) in &pred {
            let (du, dv) = (b.px - u, b.py - v);
            if du.abs() > rad_px || dv.abs() > rad_px {
                continue;
            }
            *votes.entry(((du / bin).floor() as i64, (dv / bin).floor() as i64)).or_insert(0) += 1;
        }
    }
    // score each bin with its 3x3 neighbourhood; try the best few shifts
    let mut scored: Vec<((i64, i64), u32)> = votes.keys().map(|&(i, j)| {
        let mut c = 0;
        for di in -1..=1 { for dj in -1..=1 { c += votes.get(&(i + di, j + dj)).copied().unwrap_or(0); } }
        ((i, j), c)
    }).collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    for &((i, j), c) in scored.iter().take(3) {
        if (c as usize) < need {
            break;
        }
        let (du, dv) = ((i as f64 + 0.5) * bin, (j as f64 + 0.5) * bin);
        let a0 = cam.ray(cam.cx, cam.cy);
        let b0 = cam.ray(cam.cx + du, cam.cy + dv);
        let ax = a0.cross(&b0);
        if ax.norm() < 1e-12 {
            continue;
        }
        let q = axis_angle(&ax.normalize(), ang(&a0, &b0));
        let pr = prior * q.transpose();
        // a recovered fix from a shifted prior must be clearly supported
        if let Some(s) = attempt(&pr, need + 2) {
            return Some(s);
        }
    }
    None
}
