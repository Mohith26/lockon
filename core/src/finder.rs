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
