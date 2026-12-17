//! Point-source detection on an 8-bit luma plane: local background, k-sigma threshold,
//! connected components, intensity-weighted centroids and second moments.
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Blob {
    pub px: f64,
    pub py: f64,
    pub flux: f64,
    pub peak: f64,
    pub area: u32,
    pub fwhm: f64,
    /// elongation = major/minor axis ratio (1 = round)
    pub elong: f64,
    /// orientation of the major axis (rad, buffer coords)
    pub theta: f64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct DetectStats {
    pub background: f64,
    pub noise: f64,
    pub n_raw: usize,
    pub saturated_px: usize,
}

#[derive(Clone, Debug)]
pub struct DetectParams {
    pub k_sigma: f64,
    pub min_delta: f64,
    pub min_area: u32,
    pub max_area: u32,
    pub max_blobs: usize,
    pub cell: usize,
    pub border: usize,
}

impl Default for DetectParams {
    fn default() -> Self {
        DetectParams { k_sigma: 5.0, min_delta: 5.0, min_area: 2, max_area: 4000, max_blobs: 250, cell: 32, border: 4 }
    }
}

struct Grid {
    nx: usize,
    ny: usize,
    cell: usize,
    bg: Vec<f32>,
    noise: Vec<f32>,
}

fn cell_stats(luma: &[u8], stride: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> (f32, f32) {
    let mut hist = [0u32; 256];
    let mut n = 0u32;
    for y in y0..y1 {
        let row = &luma[y * stride + x0..y * stride + x1];
        for &v in row {
            hist[v as usize] += 1;
        }
        n += (x1 - x0) as u32;
    }
    let pct = |p: f64| -> f32 {
        let target = (p * n as f64) as u32;
        let mut acc = 0u32;
        for (i, &h) in hist.iter().enumerate() {
            acc += h;
            if acc > target {
                return i as f32;
            }
        }
        255.0
    };
    let med = pct(0.5);
    let p16 = pct(0.1587);
    // noise from lower half of the distribution (robust against stars), floor 0.7 for quantization
    let sigma = (med - p16).max(0.7);
    (med, sigma)
}

fn build_grid(luma: &[u8], w: usize, h: usize, stride: usize, cell: usize) -> Grid {
    let nx = w.div_ceil(cell);
    let ny = h.div_ceil(cell);
    let mut bg = vec![0f32; nx * ny];
    let mut noise = vec![0f32; nx * ny];
    for cy in 0..ny {
        for cx in 0..nx {
            let x0 = cx * cell;
            let y0 = cy * cell;
            let x1 = (x0 + cell).min(w);
            let y1 = (y0 + cell).min(h);
            let (m, s) = cell_stats(luma, stride, x0, y0, x1, y1);
            bg[cy * nx + cx] = m;
            noise[cy * nx + cx] = s;
        }
    }
    // 3x3 median-ish smoothing of the background grid (use min of neighbourhood medians to avoid bright-star bias)
    let mut bg2 = bg.clone();
    for cy in 0..ny {
        for cx in 0..nx {
            let mut v = Vec::with_capacity(9);
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let x = cx as i32 + dx;
                    let y = cy as i32 + dy;
                    if x >= 0 && y >= 0 && (x as usize) < nx && (y as usize) < ny {
                        v.push(bg[y as usize * nx + x as usize]);
                    }
                }
            }
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            bg2[cy * nx + cx] = v[v.len() / 2];
        }
    }
    Grid { nx, ny, cell, bg: bg2, noise }
}

impl Grid {
    #[inline]
    fn at(&self, x: usize, y: usize) -> (f32, f32) {
        let cx = (x / self.cell).min(self.nx - 1);
        let cy = (y / self.cell).min(self.ny - 1);
        let i = cy * self.nx + cx;
        (self.bg[i], self.noise[i])
    }
}

pub fn detect(luma: &[u8], w: usize, h: usize, stride: usize, p: &DetectParams) -> (Vec<Blob>, DetectStats) {
    let grid = build_grid(luma, w, h, stride, p.cell);
    let mut stats = DetectStats::default();
    {
        let mut b: Vec<f32> = grid.bg.clone();
        let mut n: Vec<f32> = grid.noise.clone();
        b.sort_by(|a, c| a.partial_cmp(c).unwrap());
        n.sort_by(|a, c| a.partial_cmp(c).unwrap());
        stats.background = b[b.len() / 2] as f64;
        stats.noise = n[n.len() / 2] as f64;
    }
    // threshold mask
    let mut mask = vec![false; w * h];
    for y in p.border..h.saturating_sub(p.border) {
        for x in p.border..w.saturating_sub(p.border) {
            let v = luma[y * stride + x] as f32;
            let (bg, s) = grid.at(x, y);
            let thr = bg + (p.k_sigma as f32 * s).max(p.min_delta as f32);
            if v > thr {
                mask[y * w + x] = true;
            }
            if v >= 254.0 {
                stats.saturated_px += 1;
            }
        }
    }
    let mut blobs = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut pix: Vec<(usize, usize)> = Vec::new();
    let mut n_raw = 0usize;
    for y in 0..h {
        for x in 0..w {
            if !mask[y * w + x] {
                continue;
            }
            mask[y * w + x] = false;
            stack.clear();
            pix.clear();
            stack.push((x, y));
            let mut too_big = false;
            while let Some((cx, cy)) = stack.pop() {
                if pix.len() < p.max_area as usize + 1 {
                    pix.push((cx, cy));
                } else {
                    too_big = true;
                }
                let x0 = cx.saturating_sub(1);
                let y0 = cy.saturating_sub(1);
                for ny in y0..=(cy + 1).min(h - 1) {
                    for nx in x0..=(cx + 1).min(w - 1) {
                        let i = ny * w + nx;
                        if mask[i] {
                            mask[i] = false;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            n_raw += 1;
            if too_big || (pix.len() as u32) < p.min_area {
                continue;
            }
            let (mut sw, mut sx, mut sy, mut peak) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for &(px, py) in &pix {
                let (bg, _) = grid.at(px, py);
                let v = (luma[py * stride + px] as f32 - bg).max(0.0) as f64;
                sw += v;
                sx += v * px as f64;
                sy += v * py as f64;
                if v > peak {
                    peak = v;
                }
            }
            if sw <= 0.0 {
                continue;
            }
            let mx = sx / sw;
            let my = sy / sw;
            let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
            for &(px, py) in &pix {
                let (bg, _) = grid.at(px, py);
                let v = (luma[py * stride + px] as f32 - bg).max(0.0) as f64;
                let dx = px as f64 - mx;
                let dy = py as f64 - my;
                sxx += v * dx * dx;
                syy += v * dy * dy;
                sxy += v * dx * dy;
            }
            sxx /= sw;
            syy /= sw;
            sxy /= sw;
            let tr = sxx + syy;
            let det = sxx * syy - sxy * sxy;
            let disc = (tr * tr / 4.0 - det).max(0.0).sqrt();
            let l1 = (tr / 2.0 + disc).max(0.08);
            let l2 = (tr / 2.0 - disc).max(0.08);
            let theta = 0.5 * (2.0 * sxy).atan2(sxx - syy);
            blobs.push(Blob {
                px: mx + 0.5 - 0.5, // pixel centers at integer coords
                py: my,
                flux: sw,
                peak,
                area: pix.len() as u32,
                fwhm: 2.3548 * ((l1 + l2) / 2.0).sqrt(),
                elong: (l1 / l2).sqrt(),
                theta,
            });
        }
    }
    stats.n_raw = n_raw;
    blobs.sort_by(|a, b| b.flux.partial_cmp(&a.flux).unwrap());
    blobs.truncate(p.max_blobs);
    (blobs, stats)
}
