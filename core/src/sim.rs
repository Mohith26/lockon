//! Synthetic sky renderer for software-in-the-loop tests: stars from the catalog, a satellite streak,
//! sky background, read noise, hot pixels, clouds, lens distortion.
use crate::mathx::*;
use crate::solve::Cam;

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn gauss(&mut self) -> f64 {
        let u1 = self.uniform().max(1e-12);
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

#[derive(Clone)]
pub struct SimCamera {
    pub cam: Cam,
    pub background: f64,
    pub noise: f64,
    /// peak-sum counts of a mag-0 star
    pub flux0: f64,
    pub psf_sigma: f64,
    pub limit_mag: f32,
    pub hot_pixels: usize,
    /// fraction of stars hidden by cloud (0..1)
    pub cloud: f64,
}

impl SimCamera {
    pub fn iphone_main(w: usize, h: usize) -> Self {
        // ~69 deg horizontal FOV, like the 24 mm main camera in 4:3 video
        let fx = (w as f64 / 2.0) / (34.5f64 * D2R).tan();
        SimCamera {
            cam: Cam { fx, fy: fx, cx: w as f64 / 2.0, cy: h as f64 / 2.0, w: w as f64, h: h as f64, k1: -0.03 },
            background: 18.0,
            noise: 2.5,
            flux0: 4000.0,
            psf_sigma: 1.1,
            limit_mag: 5.0,
            hot_pixels: 40,
            cloud: 0.0,
        }
    }
}

fn splat(img: &mut [f64], w: usize, h: usize, u: f64, v: f64, flux: f64, sigma: f64) {
    let r = (3.0 * sigma).ceil() as i64;
    let (ui, vi) = (u.round() as i64, v.round() as i64);
    let norm = flux / (2.0 * std::f64::consts::PI * sigma * sigma);
    for y in (vi - r)..=(vi + r) {
        for x in (ui - r)..=(ui + r) {
            if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                continue;
            }
            let dx = x as f64 - u;
            let dy = y as f64 - v;
            img[y as usize * w + x as usize] += norm * (-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp();
        }
    }
}

/// Render a frame. `refs`/`mags`: catalog ENU vectors at mid-exposure. `att`: true camera->ENU.
/// `sat`: list of (ENU direction samples across the exposure, magnitude).
pub fn render(sc: &SimCamera, refs: &[V3], mags: &[f32], att: &M3, sat: Option<(&[V3], f64)>, rng: &mut Rng) -> Vec<u8> {
    let (w, h) = (sc.cam.w as usize, sc.cam.h as usize);
    let mut img = vec![sc.background; w * h];
    let at = att.transpose();
    for (v, m) in refs.iter().zip(mags.iter()) {
        if *m > sc.limit_mag {
            break;
        }
        if v.z < 0.0 {
            continue;
        }
        if sc.cloud > 0.0 && rng.uniform() < sc.cloud {
            continue;
        }
        let d = at * v;
        if let Some((u, vv)) = sc.cam.project(&d) {
            if d.z > 0.0 && sc.cam.in_image(u, vv, 5.0) {
                splat(&mut img, w, h, u, vv, sc.flux0 * 10f64.powf(-0.4 * *m as f64), sc.psf_sigma);
            }
        }
    }
    if let Some((samples, mag)) = sat {
        let fl = sc.flux0 * 10f64.powf(-0.4 * mag) / samples.len() as f64;
        for s in samples {
            let d = at * s;
            if let Some((u, vv)) = sc.cam.project(&d) {
                if d.z > 0.0 {
                    splat(&mut img, w, h, u, vv, fl, sc.psf_sigma);
                }
            }
        }
    }
    for _ in 0..sc.hot_pixels {
        let i = (rng.next_u64() % (w * h) as u64) as usize;
        img[i] += 60.0 + 100.0 * rng.uniform();
    }
    img.iter().map(|&x| (x + sc.noise * rng.gauss()).round().clamp(0.0, 255.0) as u8).collect()
}

pub fn write_pgm(path: &std::path::Path, w: usize, h: usize, data: &[u8]) -> std::io::Result<()> {
    let mut b = format!("P5\n{} {}\n255\n", w, h).into_bytes();
    b.extend_from_slice(&data[..w * h]);
    std::fs::write(path, b)
}

pub fn read_pgm(path: &std::path::Path) -> Option<(usize, usize, Vec<u8>)> {
    let b = std::fs::read(path).ok()?;
    // parse header tokens
    let mut idx = 0;
    let mut tokens = Vec::new();
    while tokens.len() < 4 && idx < b.len() {
        while idx < b.len() && (b[idx] as char).is_whitespace() {
            idx += 1;
        }
        if idx < b.len() && b[idx] == b'#' {
            while idx < b.len() && b[idx] != b'\n' {
                idx += 1;
            }
            continue;
        }
        let st = idx;
        while idx < b.len() && !(b[idx] as char).is_whitespace() {
            idx += 1;
        }
        tokens.push(String::from_utf8_lossy(&b[st..idx]).to_string());
    }
    idx += 1;
    if tokens.len() < 4 || tokens[0] != "P5" {
        return None;
    }
    let w: usize = tokens[1].parse().ok()?;
    let h: usize = tokens[2].parse().ok()?;
    let maxv: usize = tokens[3].parse().ok()?;
    if maxv < 256 {
        Some((w, h, b.get(idx..idx + w * h)?.to_vec()))
    } else {
        // 16-bit: scale to 8-bit by max
        let raw = b.get(idx..idx + 2 * w * h)?;
        let v16: Vec<u16> = raw.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        let mx = *v16.iter().max().unwrap_or(&1) as f64;
        Some((w, h, v16.iter().map(|&x| (x as f64 / mx * 255.0) as u8).collect()))
    }
}
