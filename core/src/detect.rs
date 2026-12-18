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
    /// blobs larger than this are re-segmented into compact cores (saturated stars, stars merged with glow)
    pub deblend_area: u32,
    /// hard cap on pixels collected for one connected region before it is deblended
    pub hard_area: u32,
}

impl Default for DetectParams {
    fn default() -> Self {
        DetectParams { k_sigma: 5.0, min_delta: 5.0, min_area: 2, max_area: 4000, max_blobs: 400, cell: 32, border: 4, deblend_area: 200, hard_area: 200_000 }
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
                if pix.len() < p.hard_area as usize {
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
            if pix.len() as u32 > p.deblend_area {
                deblend(luma, stride, &grid, &pix, p, &mut blobs);
                continue;
            }
            if let Some(b) = measure(luma, stride, &grid, &pix, None) {
                blobs.push(b);
            }
        }
    }
    stats.n_raw = n_raw;
    // deterministic order (flux, then position) so the kept set is stable frame to frame
    blobs.sort_by(|a, b| b.flux.partial_cmp(&a.flux).unwrap().then(a.py.partial_cmp(&b.py).unwrap()).then(a.px.partial_cmp(&b.px).unwrap()));
    blobs.truncate(p.max_blobs);
    (blobs, stats)
}

/// Intensity-weighted centroid and second moments of a pixel set. `uniform_above`: weight every pixel equally
/// (used for saturated cores, whose clipped profile carries no centroid information beyond its shape).
fn measure(luma: &[u8], stride: usize, grid: &Grid, pix: &[(usize, usize)], uniform_above: Option<f32>) -> Option<Blob> {
    let wgt = |px: usize, py: usize| -> (f64, f64) {
        let (bg, _) = grid.at(px, py);
        let raw = luma[py * stride + px] as f32;
        let v = (raw - bg).max(0.0) as f64;
        (if uniform_above.is_some() { 1.0 } else { v }, v)
    };
    let (mut sw, mut sx, mut sy, mut peak, mut flux) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for &(px, py) in pix {
        let (w, v) = wgt(px, py);
        sw += w;
        sx += w * px as f64;
        sy += w * py as f64;
        flux += v;
        peak = peak.max(v);
    }
    if sw <= 0.0 || flux <= 0.0 {
        return None;
    }
    let (mx, my) = (sx / sw, sy / sw);
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for &(px, py) in pix {
        let (w, _) = wgt(px, py);
        let (dx, dy) = (px as f64 - mx, py as f64 - my);
        sxx += w * dx * dx;
        syy += w * dy * dy;
        sxy += w * dx * dy;
    }
    sxx /= sw;
    syy /= sw;
    sxy /= sw;
    let tr = sxx + syy;
    let det = sxx * syy - sxy * sxy;
    let disc = (tr * tr / 4.0 - det).max(0.0).sqrt();
    let l1 = (tr / 2.0 + disc).max(0.08);
    let l2 = (tr / 2.0 - disc).max(0.08);
    Some(Blob { px: mx, py: my, flux, peak, area: pix.len() as u32, fwhm: 2.3548 * ((l1 + l2) / 2.0).sqrt(), elong: (l1 / l2).sqrt(), theta: 0.5 * (2.0 * sxy).atan2(sxx - syy) })
}

/// Re-segment a large region into compact cores: pixels above a raised level (saturation, or halfway
/// between background and peak), connected, each core becoming one blob that carries a share of the
/// region's flux. Handles bloated saturated stars and stars sitting inside glow/nebulosity.
fn deblend(luma: &[u8], stride: usize, grid: &Grid, pix: &[(usize, usize)], p: &DetectParams, out: &mut Vec<Blob>) {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    let mut peak_raw = 0u8;
    let mut total = 0.0f64;
    for &(x, y) in pix {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
        let raw = luma[y * stride + x];
        peak_raw = peak_raw.max(raw);
        let (bg, _) = grid.at(x, y);
        total += (raw as f32 - bg).max(0.0) as f64;
    }
    let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
    let saturated = peak_raw >= 250;
    let mut inreg = vec![false; bw * bh];
    for &(x, y) in pix {
        inreg[(y - y0) * bw + (x - x0)] = true;
    }
    let level = |x: usize, y: usize| -> bool {
        let raw = luma[y * stride + x] as f32;
        if saturated {
            raw >= 250.0
        } else {
            let (bg, _) = grid.at(x, y);
            raw >= bg + 0.5 * (peak_raw as f32 - bg)
        }
    };
    let mut cores: Vec<(Blob, f64)> = Vec::new();
    let mut stack = Vec::new();
    let mut cp: Vec<(usize, usize)> = Vec::new();
    for yy in 0..bh {
        for xx in 0..bw {
            let i = yy * bw + xx;
            if !inreg[i] || !level(xx + x0, yy + y0) {
                continue;
            }
            inreg[i] = false;
            stack.clear();
            cp.clear();
            stack.push((xx, yy));
            while let Some((cx, cy)) = stack.pop() {
                cp.push((cx + x0, cy + y0));
                for ny in cy.saturating_sub(1)..=(cy + 1).min(bh - 1) {
                    for nx in cx.saturating_sub(1)..=(cx + 1).min(bw - 1) {
                        let j = ny * bw + nx;
                        if inreg[j] && level(nx + x0, ny + y0) {
                            inreg[j] = false;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            if (cp.len() as u32) < p.min_area || cp.len() as u32 > p.max_area {
                continue;
            }
            if let Some(b) = measure(luma, stride, grid, &cp, if saturated { Some(250.0) } else { None }) {
                // compact cores only: a long thin core is a trail/edge, keep it as-is (finder handles streaks)
                let w = b.flux;
                cores.push((b, w));
            }
        }
    }
    let wsum: f64 = cores.iter().map(|c| c.1).sum();
    for (mut b, w) in cores {
        b.flux = total * w / wsum.max(1e-9);
        out.push(b);
    }
}
