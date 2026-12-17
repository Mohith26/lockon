//! Small linear-algebra helpers on top of nalgebra.
pub use nalgebra::{Matrix3, Vector3};
pub type V3 = Vector3<f64>;
pub type M3 = Matrix3<f64>;

pub const D2R: f64 = std::f64::consts::PI / 180.0;
pub const R2D: f64 = 180.0 / std::f64::consts::PI;

pub fn m3_from_rows(a: &[f64; 9]) -> M3 {
    M3::new(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8])
}

pub fn m3_to_rows(m: &M3) -> [f64; 9] {
    [m[(0, 0)], m[(0, 1)], m[(0, 2)], m[(1, 0)], m[(1, 1)], m[(1, 2)], m[(2, 0)], m[(2, 1)], m[(2, 2)]]
}

/// Angle between two vectors in radians (numerically robust).
pub fn ang(a: &V3, b: &V3) -> f64 {
    let c = a.cross(b).norm();
    let d = a.dot(b);
    c.atan2(d)
}

/// Rotation angle of a rotation matrix (radians).
pub fn rot_angle(m: &M3) -> f64 {
    let c = ((m.trace() - 1.0) / 2.0).clamp(-1.0, 1.0);
    c.acos()
}

/// Re-orthonormalize a near-rotation matrix (SVD projection).
pub fn orthonormalize(m: &M3) -> M3 {
    let svd = m.svd(true, true);
    let u = svd.u.unwrap();
    let vt = svd.v_t.unwrap();
    let mut d = M3::identity();
    if (u * vt).determinant() < 0.0 {
        d[(2, 2)] = -1.0;
    }
    u * d * vt
}

/// Wahba's problem: find rotation R minimizing sum w_i |r_i - R b_i|^2 (R maps body -> reference).
pub fn wahba(body: &[V3], refv: &[V3], w: &[f64]) -> M3 {
    let mut b = M3::zeros();
    for i in 0..body.len() {
        b += w[i] * refv[i] * body[i].transpose();
    }
    let svd = b.svd(true, true);
    let u = svd.u.unwrap();
    let vt = svd.v_t.unwrap();
    let mut d = M3::identity();
    d[(2, 2)] = (u.determinant() * vt.determinant()).signum();
    u * d * vt
}

/// All 24 proper rotations that permute/sign-flip the coordinate axes.
pub fn axis_rotations() -> Vec<M3> {
    let mut out = Vec::new();
    let perms = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    for p in perms.iter() {
        for s in 0..8 {
            let mut m = M3::zeros();
            for r in 0..3 {
                let sign = if (s >> r) & 1 == 1 { -1.0 } else { 1.0 };
                m[(r, p[r])] = sign;
            }
            if m.determinant() > 0.5 {
                out.push(m);
            }
        }
    }
    out
}

/// Nearest axis-aligned rotation to m, and the angle (rad) between them.
pub fn snap_axis(m: &M3) -> (M3, f64) {
    let mut best = M3::identity();
    let mut bd = f64::MAX;
    for r in axis_rotations() {
        let d = rot_angle(&(r.transpose() * m));
        if d < bd {
            bd = d;
            best = r;
        }
    }
    (best, bd)
}

/// Rotation about axis by angle (rad), Rodrigues.
pub fn axis_angle(axis: &V3, a: f64) -> M3 {
    let k = axis.normalize();
    let kx = M3::new(0.0, -k.z, k.y, k.z, 0.0, -k.x, -k.y, k.x, 0.0);
    M3::identity() + a.sin() * kx + (1.0 - a.cos()) * kx * kx
}

pub fn median(v: &mut [f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    Some(if n % 2 == 1 { v[n / 2] } else { 0.5 * (v[n / 2 - 1] + v[n / 2]) })
}

pub fn wrap180(mut d: f64) -> f64 {
    while d > 180.0 {
        d -= 360.0;
    }
    while d < -180.0 {
        d += 360.0;
    }
    d
}

pub fn round_to(x: f64, n: i32) -> f64 {
    let p = 10f64.powi(n);
    (x * p).round() / p
}
