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
        let past: Vec<&Vec<V3>> = self.hist.iter().rev().filter(|(p, _)| ang(p, pred_dir) * R2D >= 2.0 * tol).take(8).map(|(_, d)| d).collect();
        let is_static: Vec<bool> = cands.iter().map(|c| past.iter().any(|dirs| dirs.iter().any(|d| ang(d, &c.3) < static_r))).collect();
        // keep detections near the search region only (bounded memory)
        let keep_r = 6.0 * D2R;
        self.hist.push_back((*pred_dir, all_dirs.iter().filter(|d| ang(d, pred_dir) < keep_r).copied().collect()));
        while self.hist.len() > 90 {
            self.hist.pop_front();
        }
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
                let d = (a - h.a).hypot(c - h.c);
                if d <= tol && best.map(|b| d < b.1).unwrap_or(true) {
                    best = Some((k, d));
                }
            }
            let Some((k, _)) = best else { continue };
            let (bi, a, c) = cand_offsets[k];
            used[k] = true;
            let d_anchor = (a - h.a0).hypot(c - h.c0);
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
            let moved = ang(&h.p0, pred_dir) * R2D;
            // baseline: the prediction must have slid >= sep x tol AND >= 0.3 deg, with >= 4 consistent detections;
            // a chance chain of unrelated fixed blobs lining up with the moving prediction gets geometrically rarer
            if moved >= (sep_factor * tol).max(MIN_BASELINE_DEG) && h.hits >= 4 {
                let score = a.hypot(c);
                if passed.map(|p| score < p.3).unwrap_or(true) {
                    passed = Some((bi, d_anchor, moved, score));
                }
            }
        }
        self.hyps.retain(|h| h.last_frame > 0 && f - h.last_frame <= max_miss);
        for (k, &(_, a, c)) in cand_offsets.iter().enumerate() {
            if !used[k] && self.hyps.len() < 400 {
                self.hyps.push(Hyp { a0: a, c0: c, p0: *pred_dir, a, c, hits: 1, last_frame: f });
            }
        }
        passed.map(|p| (p.0, p.1, p.2))
    }
}
