//! Satellite finder: pick the detection that is the satellite, given the frame attitude and where the
//! orbit says it should be. Pure function so it can be tested on real sky images (injection-recovery).
use crate::detect::Blob;
use crate::mathx::*;
use crate::solve::Cam;

#[derive(Clone, Debug)]
pub struct FindParams {
    /// search radius around the expected direction (deg)
    pub radius_deg: f64,
    /// reject detections closer than this to a catalog star (deg)
    pub star_exclusion_deg: f64,
}

/// `att`: camera -> reference frame. `exp_dir`: expected satellite direction (reference frame).
/// `motion`: unit vector of apparent motion (reference frame, perpendicular to exp_dir) or zero.
/// `matched`: blob indices already identified as stars. `stars_ref`: catalog star directions (reference frame)
/// bright enough to show up. Returns the chosen blob index.
pub fn find_target(blobs: &[Blob], cam: &Cam, att: &M3, exp_dir: &V3, motion: &V3, matched: &[usize], stars_ref: &[V3], p: &FindParams) -> Option<usize> {
    let att_t = att.transpose();
    let r = p.radius_deg * D2R;
    let excl = p.star_exclusion_deg * D2R;
    let exp_cam = att_t * exp_dir;
    // only stars that could be near the search window matter
    let near_stars: Vec<V3> = stars_ref.iter().map(|v| att_t * v).filter(|d| d.z > 0.0 && ang(d, &exp_cam) < r + excl + 0.01).collect();
    let mpx = att_t * motion;
    let th_m = mpx.y.atan2(mpx.x);
    let has_motion = motion.norm() > 0.5;
    let mut best: Option<(usize, f64)> = None;
    for (bi, b) in blobs.iter().enumerate() {
        if matched.contains(&bi) {
            continue;
        }
        let ray = cam.ray(b.px, b.py);
        let dist = ang(&ray, &exp_cam);
        if dist > r {
            continue;
        }
        if near_stars.iter().any(|sd| ang(sd, &ray) < excl) {
            continue;
        }
        let mut score = dist / r - 0.05 * b.flux.max(1.0).ln();
        if has_motion && b.elong > 1.6 {
            let dth = (b.theta - th_m).sin().abs();
            score -= 0.3 * (1.0 - dth);
        }
        if best.map(|(_, s0)| score < s0).unwrap_or(true) {
            best = Some((bi, score));
        }
    }
    best.map(|b| b.0)
}

/// Two-frame motion-consistency gate. A real satellite sits at a (nearly) constant offset from its orbit
/// prediction, because orbit/clock/attitude errors change slowly. A fixed star, planet or hot pixel does not
/// move with the prediction, so its offset changes by (predicted rate x dt). A candidate is promoted only once
/// the prediction has moved >= `sep_factor x tol` on the sky while the candidate's offset stayed within `tol`.
#[derive(Clone, Debug, Default)]
pub struct MotionGate {
    /// (along, cross, predicted direction) of the first consistent observation
    pub anchor: Option<(f64, f64, V3)>,
    pub rejects: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gate {
    /// first observation, or restarted after an inconsistent one
    Pending,
    /// consistent so far but the prediction has not moved far enough to tell a star from a satellite
    Consistent,
    /// offset jumped by more than tol: not co-moving with the prediction
    Rejected,
    /// co-moving over a long enough baseline: lock
    Pass,
}

impl MotionGate {
    pub fn reset(&mut self) {
        self.anchor = None;
    }
    /// `along`, `cross`: candidate offset from the prediction (deg). Returns the gate decision and
    /// (offset change deg, prediction travel deg).
    pub fn update(&mut self, along: f64, cross: f64, pred_dir: &V3, tol_deg: f64, sep_factor: f64) -> (Gate, f64, f64) {
        match self.anchor {
            None => {
                self.anchor = Some((along, cross, *pred_dir));
                (Gate::Pending, 0.0, 0.0)
            }
            Some((a0, c0, p0)) => {
                let d_off = (along - a0).hypot(cross - c0);
                let moved = ang(&p0, pred_dir) * R2D;
                if d_off > tol_deg {
                    self.rejects += 1;
                    self.anchor = Some((along, cross, *pred_dir));
                    (Gate::Rejected, d_off, moved)
                } else if moved >= sep_factor * tol_deg {
                    self.anchor = None;
                    (Gate::Pass, d_off, moved)
                } else {
                    (Gate::Consistent, d_off, moved)
                }
            }
        }
    }
}

/// default gate tolerance for a camera: 3 px or 0.05 deg, whichever is larger
pub fn gate_tol_deg(cam: &Cam) -> f64 {
    (3.0 * cam.pixel_scale_deg()).max(0.05)
}

/// All detections that could be the target: inside the search radius around `exp_dir`, not matched as a
/// star, and not within the exclusion radius of a catalog star.
pub fn candidates(blobs: &[Blob], cam: &Cam, att: &M3, exp_dir: &V3, matched: &[usize], stars_ref: &[V3], p: &FindParams) -> Vec<usize> {
    let att_t = att.transpose();
    let r = p.radius_deg * D2R;
    let excl = p.star_exclusion_deg * D2R;
    let exp_cam = att_t * exp_dir;
    let near_stars: Vec<V3> = stars_ref.iter().map(|v| att_t * v).filter(|d| d.z > 0.0 && ang(d, &exp_cam) < r + excl + 0.01).collect();
    (0..blobs.len())
        .filter(|bi| !matched.contains(bi))
        .filter(|&bi| {
            let ray = cam.ray(blobs[bi].px, blobs[bi].py);
            ang(&ray, &exp_cam) <= r && !near_stars.iter().any(|sd| ang(sd, &ray) < excl)
        })
        .collect()
}

/// minimum prediction travel (deg) before an acquisition hypothesis can lock
pub const MIN_BASELINE_DEG: f64 = 0.3;

#[derive(Clone, Debug)]
struct Hyp {
    a0: f64,
    c0: f64,
    p0: V3,
    a: f64,
    c: f64,
    hits: u32,
    last_frame: u64,
    /// pixel bounding box of the supporting detections (camera-fixed artifact check)
    px_min: (f64, f64),
    px_max: (f64, f64),
}

/// Multi-hypothesis acquisition. Single-frame "nearest blob to the prediction" is ambiguous on real skies
/// (faint uncatalogued stars, noise, nebulae inside a 2.5 deg window). Instead every candidate starts a
/// hypothesis "the satellite is at offset (a, c) from its prediction"; a hypothesis survives only while a
/// detection keeps re-appearing at that same offset (within tol of where it started) as the prediction slides
/// across the sky. Fixed objects drift by (rate x dt) per frame and die; the satellite is the survivor.
#[derive(Clone, Debug, Default)]
pub struct Acquirer {
    hyps: Vec<Hyp>,
    frame: u64,
    pub rejects: u32,
    /// hypotheses that passed the sky-motion gate but were held because their detections never moved in pixel
    /// space (camera-fixed artifact: hot pixel, flare, reflection under steady hand tracking)
    pub held_pixel_fixed: u32,
    /// minimum pixel travel of the supporting detections before a lock (0 = off). A hot pixel held at a constant
    /// offset from the prediction by perfect hand tracking is indistinguishable from the satellite in sky
    /// coordinates; it only separates once the prediction moves in the image, so require that it did.
    pub min_px_span: f64,
    /// pixel positions of this frame's candidates (parallel to `cands` in `update`); empty = check disabled
    pub cand_px: Vec<(f64, f64)>,
    /// satellite streak length on the sky this frame (rate x exposure, deg). A streaked satellite's centroid
    /// wobbles along-track when the faint streak fragments, and the previous frames' streaks reach the current
    /// position; both would otherwise reject the real satellite. 0 = point source.
    pub streak_deg: f64,
    /// debug: per-candidate static flags from the last update
    pub last_static: Vec<bool>,
    /// per-candidate (parallel to `cands`): may this candidate START a hypothesis? Streak-filter candidates may
    /// only extend an existing hypothesis seeded by a regular detection (empty = all may seed)
    pub cand_seed: Vec<bool>,
    /// UI progress: most consistent detections of any live hypothesis (lock needs >= 4 plus baseline)
    pub best_hits: u32,
    /// UI: a hypothesis met the sky-motion gate this frame but is held because it has not moved in the image
    pub held_now: bool,
    /// recent frames: (prediction direction, sky directions of all candidates)
    hist: std::collections::VecDeque<(V3, Vec<V3>)>,
}

impl Acquirer {
    pub fn reset(&mut self) {
        self.hyps.clear();
        self.hist.clear();
    }
    /// `cands`: (blob index, along, cross, sky direction) for this frame's candidates, offsets in deg from the
    /// prediction. Returns the blob index of a hypothesis that passed the motion gate, plus (offset change, travel).
    ///
    /// Static-sky rejection: a candidate that was already detected at the same sky position (within tol/2) in an
    /// earlier frame from which the prediction has since moved >= 2 tol is a fixed object (star, planet, nebula
    /// knot). It can neither start nor support a hypothesis. Without this, a hypothesis can hop between unrelated
    /// fixed blobs that happen to line up with the moving prediction (look-elsewhere effect in dense fields).
    /// `all_dirs`: sky directions of every detection in this frame (not only the candidates), so objects that
    /// were just outside an earlier, shifted search window are still recognised as fixed.
    pub fn update(&mut self, cands: &[(usize, f64, f64, V3)], all_dirs: &[V3], pred_dir: &V3, tol: f64, sep_factor: f64, max_miss: u64) -> Option<(usize, f64, f64)> {
        self.frame += 1;
        let f = self.frame;
        // fixed objects flicker (noise, the detector's blob cap) and centroids jitter (attitude error), so test
        // against the union of up to 8 earlier frames from which the prediction has moved >= 2 tol, radius tol
        let static_r = tol * D2R;
        // only frames far enough back that the satellite's own earlier streak cannot reach its current position
        let min_back = (2.0 * tol).max(0.5 * self.streak_deg + 1.5 * tol);
        let past: Vec<&Vec<V3>> = self.hist.iter().rev().filter(|(p, _)| ang(p, pred_dir) * R2D >= min_back).take(8).map(|(_, d)| d).collect();
        let is_static: Vec<bool> = cands.iter().map(|c| past.iter().any(|dirs| dirs.iter().any(|d| ang(d, &c.3) < static_r))).collect();
        // keep detections near the search region only (bounded memory)
        let keep_r = 6.0 * D2R;
        self.hist.push_back((*pred_dir, all_dirs.iter().filter(|d| ang(d, pred_dir) < keep_r).copied().collect()));
        while self.hist.len() > 90 {
            self.hist.pop_front();
        }
        self.last_static = is_static.clone();
        self.held_now = false;
        // along-track slack: half the streak (fragment centroids move along it)
        let slack = 0.5 * self.streak_deg;
        let cand_offsets: Vec<(usize, f64, f64)> = cands.iter().map(|c| (c.0, c.1, c.2)).collect();
        let mut used: Vec<bool> = is_static.clone();
        let mut passed: Option<(usize, f64, f64, f64)> = None;
        for h in self.hyps.iter_mut() {
            // associate: nearest candidate to the hypothesis' current offset (frame-to-frame step <= tol)
            let mut best: Option<(usize, f64)> = None;
            for (k, &(_, a, c)) in cand_offsets.iter().enumerate() {
                if is_static[k] {
                    continue;
                }
                let d = ((a - h.a).abs() - slack).max(0.0).hypot(c - h.c);
                if d <= tol && best.map(|b| d < b.1).unwrap_or(true) {
                    best = Some((k, d));
                }
            }
            let Some((k, _)) = best else { continue };
            let (bi, a, c) = cand_offsets[k];
            used[k] = true;
            let d_anchor = ((a - h.a0).abs() - slack).max(0.0).hypot(c - h.c0);
            if d_anchor > tol {
                // drifted relative to the prediction: a fixed object; kill (a new hypothesis may restart)
                h.hits = 0;
                h.last_frame = 0;
                self.rejects += 1;
                used[k] = is_static[k];
                continue;
            }
            h.a = a;
            h.c = c;
            h.hits += 1;
            h.last_frame = f;
            if let Some(&(x, y)) = self.cand_px.get(k) {
                h.px_min = (h.px_min.0.min(x), h.px_min.1.min(y));
                h.px_max = (h.px_max.0.max(x), h.px_max.1.max(y));
            }
            let moved = ang(&h.p0, pred_dir) * R2D;
            // baseline: the prediction must have slid >= sep x tol AND >= 0.3 deg, with >= 4 consistent detections;
            // a chance chain of unrelated fixed blobs lining up with the moving prediction gets geometrically rarer
            if moved >= (sep_factor * tol).max(MIN_BASELINE_DEG).max(if sep_factor > 0.0 { slack + 2.0 * tol } else { 0.0 }) && h.hits >= 4 {
                if self.min_px_span > 0.0 && !self.cand_px.is_empty() {
                    let span = (h.px_max.0 - h.px_min.0).hypot(h.px_max.1 - h.px_min.1);
                    if span < self.min_px_span {
                        self.held_pixel_fixed += 1;
                        self.held_now = true;
                        continue;
                    }
                }
                let score = a.hypot(c);
                if passed.map(|p| score < p.3).unwrap_or(true) {
                    passed = Some((bi, d_anchor, moved, score));
                }
            }
        }
        self.hyps.retain(|h| h.last_frame > 0 && f - h.last_frame <= max_miss);
        self.best_hits = self.hyps.iter().map(|h| h.hits).max().unwrap_or(0);
        for (k, &(_, a, c)) in cand_offsets.iter().enumerate() {
            if !used[k] && self.hyps.len() < 400 && self.cand_seed.get(k).copied().unwrap_or(true) {
                let pxy = self.cand_px.get(k).copied().unwrap_or((f64::NAN, f64::NAN));
                self.hyps.push(Hyp { a0: a, c0: c, p0: *pred_dir, a, c, hits: 1, last_frame: f, px_min: pxy, px_max: pxy });
            }
        }
        passed.map(|p| (p.0, p.1, p.2))
    }
}

/// Streak matched filter around the prediction ("track-before-detect lite").
///
/// A satellite moving at `rate` smears its light over `len_px` pixels along the predicted motion direction, so its
/// peak per-pixel signal drops by ~len/FWHM and the generic star detector misses faint ones. Summing pixels along a
/// line of the predicted length and direction (3 px wide) recovers that SNR (~sqrt(n) gain). Peaks above `k_sigma`
/// that are not already detections are returned as extra candidate blobs. Stars under the line kernel also peak,
/// so these candidates still go through the multi-frame motion gate (fixed objects are rejected there).
///
/// `center`, `radius_px`: search window (pixels). `dir`: unit motion direction in pixel coordinates.
pub fn streak_candidates(luma: &[u8], w: usize, h: usize, stride: usize, center: (f64, f64), radius_px: f64, dir: (f64, f64), len_px: f64, existing: &[Blob], k_sigma: f64) -> Vec<Blob> {
    let r = radius_px.min(160.0);
    let n = (len_px.round() as usize + 1).clamp(1, 25);
    let step = if n > 1 { len_px / (n - 1) as f64 } else { 0.0 };
    let (ux, uy) = dir;
    let (nx, ny) = (-uy, ux);
    let reach = (0.5 * len_px + 7.0).ceil() as i64;
    let x0 = ((center.0 - r).floor() as i64).max(reach + 1);
    let x1 = ((center.0 + r).ceil() as i64).min(w as i64 - reach - 2);
    let y0 = ((center.1 - r).floor() as i64).max(reach + 1);
    let y1 = ((center.1 + r).ceil() as i64).min(h as i64 - reach - 2);
    if x1 <= x0 + 4 || y1 <= y0 + 4 {
        return Vec::new();
    }
    // local background and noise: median / MAD of the window (subsampled)
    let mut samp: Vec<f64> = Vec::new();
    let mut y = y0;
    while y <= y1 {
        let mut x = x0;
        while x <= x1 {
            samp.push(luma[y as usize * stride + x as usize] as f64);
            x += 3;
        }
        y += 3;
    }
    samp.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let bg = samp[samp.len() / 2];
    let _ = bg;
    let mut dev: Vec<f64> = samp.iter().map(|v| (v - bg).abs()).collect();
    dev.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let noise = (1.4826 * dev[dev.len() / 2]).max(0.6);
    // kernel offsets (n along x 3 across), nearest pixel
    let mut offs: Vec<(i64, i64)> = Vec::with_capacity(3 * n);
    for k in 0..n {
        let t = k as f64 * step - 0.5 * len_px;
        for c in [-1.0, 0.0, 1.0] {
            offs.push(((t * ux + c * nx).round() as i64, (t * uy + c * ny).round() as i64));
        }
    }
    offs.sort();
    offs.dedup();
    // local background: two parallel side lines 5 px either side of the streak (removes Milky Way / glow
    // gradients that a long line sum would otherwise turn into strong false peaks)
    let mut side: Vec<(i64, i64)> = Vec::with_capacity(2 * n);
    for k in 0..n {
        let t = k as f64 * step - 0.5 * len_px;
        for c in [-5.0, 5.0] {
            side.push(((t * ux + c * nx).round() as i64, (t * uy + c * ny).round() as i64));
        }
    }
    let (m, ms) = (offs.len() as f64, side.len() as f64);
    let sig = noise * (m + m * m / ms).sqrt();
    let (ww, hh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    let mut sres = vec![0f64; ww * hh];
    for yy in 0..hh {
        let py = y0 + yy as i64;
        for xx in 0..ww {
            let px = x0 + xx as i64;
            let mut acc = 0.0;
            for &(dx, dy) in &offs {
                acc += luma[(py + dy) as usize * stride + (px + dx) as usize] as f64;
            }
            let mut sb = 0.0;
            for &(dx, dy) in &side {
                sb += luma[(py + dy) as usize * stride + (px + dx) as usize] as f64;
            }
            sres[yy * ww + xx] = (acc - sb * m / ms) / sig;
        }
    }
    // normalise by the filtered map's own robust spread: JPEG blocking, correlated noise and residual structure
    // make the pixel-noise prediction optimistic, and a too-small sigma floods the window with noise peaks
    let mut sv: Vec<f64> = sres.iter().step_by(7).copied().collect();
    sv.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let med = sv[sv.len() / 2];
    let mut dv: Vec<f64> = sv.iter().map(|v| (v - med).abs()).collect();
    dv.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let emp = (1.4826 * dv[dv.len() / 2]).max(1.0);
    for v in sres.iter_mut() {
        *v = (*v - med) / emp;
    }
    let mut peaks: Vec<(f64, usize, usize)> = Vec::new();
    for yy in 1..hh - 1 {
        for xx in 1..ww - 1 {
            let v = sres[yy * ww + xx];
            if v < k_sigma {
                continue;
            }
            if (center.0 - (x0 + xx as i64) as f64).hypot(center.1 - (y0 + yy as i64) as f64) > r {
                continue;
            }
            let mut is_max = true;
            'n: for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    if (dx, dy) != (0, 0) && sres[(yy as i64 + dy) as usize * ww + (xx as i64 + dx) as usize] > v {
                        is_max = false;
                        break 'n;
                    }
                }
            }
            if is_max {
                peaks.push((v, xx, yy));
            }
        }
    }
    peaks.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let sep = (0.5 * len_px).max(3.0);
    let mut out: Vec<Blob> = Vec::new();
    for (v, xx, yy) in peaks {
        let (px, py) = ((x0 + xx as i64) as f64, (y0 + yy as i64) as f64);
        if out.iter().any(|b| (b.px - px).hypot(b.py - py) < sep) {
            continue;
        }
        // already a regular detection (the detector found it): nothing to add
        if existing.iter().any(|b| (b.px - px).hypot(b.py - py) < sep + 2.0) {
            continue;
        }
        out.push(Blob { px, py, flux: v * sig * emp, peak: v, area: offs.len() as u32, fwhm: 2.0, elong: (len_px / 2.0).max(1.0), theta: uy.atan2(ux) });
        if out.len() >= 20 {
            break;
        }
    }
    out
}
