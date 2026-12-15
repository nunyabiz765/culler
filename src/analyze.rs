//! Per-frame measurements on the ~1600px upright working image.
//!
//! Focus is subject-aware. A whole-frame mean buries shallow depth of field
//! and through-glass frames, so:
//! - `tile_max`: variance of |Laplacian| in the sharpest tile (an 8x8 grid,
//!   half-tile stride), ported from ~/scripts/sharpest_crop.py. "Is anything
//!   in this frame sharp?"
//! - `subject.sharp`: the same measure on the sharpest small sub-tile inside
//!   the core of the subject (detected box, else Canon's in-focus AF points).
//! - `subject.ratio` = subject.sharp / tile_max. Well under 0.1 means
//!   something else in the frame is far sharper than the subject: focus landed
//!   in front of or behind it (the classic sharp-grass, soft-bird miss).

use crate::detect::Det;
use crate::meta::AfBox;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Subject {
    /// "bird", "person"... or "af-points" when it came from the camera's AF record.
    pub kind: String,
    pub conf: f32,
    /// Fractions of the upright frame: x0, y0, x1, y1.
    pub rect: [f32; 4],
    pub sharp: f32,
    pub ratio: f32,
    /// Tonal range (p90 - p10 of luma) inside the core. A silhouette or a subject
    /// in deep shade has almost none, and then its sharpness can't be judged.
    #[serde(default)]
    pub core_range: f32,
}

impl Subject {
    /// Enough tone inside the subject's core for its focus to be measured.
    pub fn judgeable(&self) -> bool {
        self.core_range >= CORE_RANGE_MIN
    }
}

pub const CORE_RANGE_MIN: f32 = 12.0;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Metrics {
    pub width: u32,
    pub height: u32,
    /// Mean / standard deviation of luma, 0..255.
    pub mean: f32,
    pub std: f32,
    /// Percent of pixels blown (luma >= 250) / crushed (luma <= 4).
    pub clip_hi: f32,
    pub clip_lo: f32,
    pub tile_max: f32,
    pub tile_med: f32,
    /// Sharpest tile, fractions x0, y0, x1, y1.
    pub tile_rect: [f32; 4],
    /// Gradient coherence in the sharpest tile (0 = isotropic, 1 = all one direction).
    pub coherence: f32,
    pub subject: Option<Subject>,
    pub dhash: u64,
}

pub fn luma(img: &image::RgbImage) -> Vec<f32> {
    img.pixels().map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).collect()
}

/// |Laplacian| of a w*h luma plane, size (w-2)*(h-2).
fn abs_laplacian(g: &[f32], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let (lw, lh) = (w.saturating_sub(2), h.saturating_sub(2));
    let mut out = vec![0.0f32; lw * lh];
    for y in 1..h - 1 {
        let (r0, r1, r2) = ((y - 1) * w, y * w, (y + 1) * w);
        let o = (y - 1) * lw;
        for x in 1..w - 1 {
            out[o + x - 1] = (4.0 * g[r1 + x] - g[r0 + x] - g[r2 + x] - g[r1 + x - 1] - g[r1 + x + 1]).abs();
        }
    }
    (out, lw, lh)
}

fn var_rect(l: &[f32], lw: usize, x0: usize, y0: usize, tw: usize, th: usize) -> f32 {
    let (mut s, mut s2) = (0.0f64, 0.0f64);
    for y in y0..y0 + th {
        for &v in &l[y * lw + x0..y * lw + x0 + tw] {
            let v = v as f64;
            s += v;
            s2 += v * v;
        }
    }
    let n = (tw * th) as f64;
    if n == 0.0 {
        return 0.0;
    }
    let m = s / n;
    (s2 / n - m * m).max(0.0) as f32
}

/// Sharpest square sub-tile (side t, stride t/2) inside a pixel rect of the Laplacian plane.
fn sharpest_in(l: &[f32], lw: usize, lh: usize, rx0: usize, ry0: usize, rx1: usize, ry1: usize, t: usize) -> f32 {
    let (rx1, ry1) = (rx1.min(lw), ry1.min(lh));
    if rx1 <= rx0 + 2 || ry1 <= ry0 + 2 {
        return 0.0;
    }
    let t = t.min(rx1 - rx0).min(ry1 - ry0).max(2);
    let step = (t / 2).max(1);
    let mut best = 0.0f32;
    let mut y = ry0;
    while y + t <= ry1 {
        let mut x = rx0;
        while x + t <= rx1 {
            best = best.max(var_rect(l, lw, x, y, t, t));
            x += step;
        }
        y += step;
    }
    best
}

/// Core of a subject box: the central `frac` of its width and height (keeps the grass around a bird out).
const CORE_FRAC: f32 = 0.4;

fn core_range(g: &[f32], w: usize, h: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> f32 {
    let mut v: Vec<f32> = Vec::new();
    for y in y0.min(h)..y1.min(h) {
        v.extend_from_slice(&g[y * w + x0.min(w)..y * w + x1.min(w)]);
    }
    if v.len() < 4 {
        return 0.0;
    }
    v.sort_by(f32::total_cmp);
    v[v.len() * 9 / 10] - v[v.len() / 10]
}

#[allow(clippy::too_many_arguments)]
fn subject_from_rect(kind: &str, conf: f32, rect: [f32; 4], core: f32, g: &[f32], w: usize, h: usize, l: &[f32], lw: usize, lh: usize, tile_max: f32) -> Subject {
    let (cx, cy) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
    let (hw, hh) = ((rect[2] - rect[0]) * core / 2.0, (rect[3] - rect[1]) * core / 2.0);
    let px = |f: f32, n: usize| ((f.clamp(0.0, 1.0)) * n as f32) as usize;
    let (x0, x1) = (px(cx - hw, lw), px(cx + hw, lw));
    let (y0, y1) = (px(cy - hh, lh), px(cy + hh, lh));
    let t = ((x1.saturating_sub(x0)).min(y1.saturating_sub(y0)) / 3).max(8);
    let sharp = sharpest_in(l, lw, lh, x0, y0, x1, y1, t);
    // Laplacian pixel (x, y) is luma pixel (x+1, y+1).
    let range = core_range(g, w, h, x0 + 1, y0 + 1, x1 + 1, y1 + 1);
    Subject { kind: kind.into(), conf, rect, sharp, ratio: if tile_max > 0.0 { sharp / tile_max } else { 0.0 }, core_range: range }
}

pub fn dhash(g: &[f32], w: usize, h: usize) -> u64 {
    // 9x8 area-average, then left<right bits.
    let mut cells = [[0.0f32; 9]; 8];
    for (cy, row) in cells.iter_mut().enumerate() {
        for (cx, cell) in row.iter_mut().enumerate() {
            let (x0, x1) = (cx * w / 9, ((cx + 1) * w / 9).max(cx * w / 9 + 1));
            let (y0, y1) = (cy * h / 8, ((cy + 1) * h / 8).max(cy * h / 8 + 1));
            let mut s = 0.0;
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    s += g[y * w + x];
                }
            }
            *cell = s / ((x1 - x0) * (y1 - y0)) as f32;
        }
    }
    let mut bits = 0u64;
    for (y, row) in cells.iter().enumerate() {
        for x in 0..8 {
            if row[x] < row[x + 1] {
                bits |= 1 << (y * 8 + x);
            }
        }
    }
    bits
}

pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Measures one upright working image. `dets` from the subject finder (best
/// first); `af` = Canon in-focus AF boxes already mapped to upright fractions.
pub fn measure(img: &image::RgbImage, dets: &[Det], af: Option<&[AfBox]>) -> Metrics {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let g = luma(img);
    let n = g.len().max(1) as f64;
    let mean = g.iter().map(|&v| v as f64).sum::<f64>() / n;
    let var = g.iter().map(|&v| (v as f64 - mean).powi(2)).sum::<f64>() / n;
    let clip_hi = g.iter().filter(|&&v| v >= 250.0).count() as f64 / n * 100.0;
    let clip_lo = g.iter().filter(|&&v| v <= 4.0).count() as f64 / n * 100.0;
    let hash = dhash(&g, w, h);

    let mut m = Metrics { width: w as u32, height: h as u32, mean: mean as f32, std: var.sqrt() as f32, clip_hi: clip_hi as f32, clip_lo: clip_lo as f32, dhash: hash, ..Default::default() };
    if w < 16 || h < 16 {
        return m;
    }
    let (l, lw, lh) = abs_laplacian(&g, w, h);

    // Tile grid: tile = long edge / 8, stride half a tile.
    let t = (lw.max(lh) / 8).max(8);
    let step = (t / 2).max(1);
    let mut tiles: Vec<(f32, usize, usize)> = Vec::new();
    let mut y = 0;
    while y + t <= lh {
        let mut x = 0;
        while x + t <= lw {
            tiles.push((var_rect(&l, lw, x, y, t, t), x, y));
            x += step;
        }
        y += step;
    }
    if tiles.is_empty() {
        tiles.push((var_rect(&l, lw, 0, 0, lw, lh), 0, 0));
    }
    let (tmax, bx, by) = tiles.iter().copied().fold((-1.0f32, 0, 0), |a, b| if b.0 > a.0 { b } else { a });
    let mut vals: Vec<f32> = tiles.iter().map(|t| t.0).collect();
    vals.sort_by(f32::total_cmp);
    m.tile_max = tmax.max(0.0);
    m.tile_med = vals[vals.len() / 2];
    m.tile_rect = [bx as f32 / lw as f32, by as f32 / lh as f32, (bx + t) as f32 / lw as f32, (by + t) as f32 / lh as f32];

    // Gradient coherence in the sharpest tile (directional blur shows as high coherence).
    {
        let img_g = &g;
        let (mut jxx, mut jyy, mut jxy) = (0.0f64, 0.0f64, 0.0f64);
        for yy in (by + 1).max(1)..(by + t).min(h - 1) {
            for xx in (bx + 1).max(1)..(bx + t).min(w - 1) {
                let gx = (img_g[yy * w + xx + 1] - img_g[yy * w + xx - 1]) as f64;
                let gy = (img_g[(yy + 1) * w + xx] - img_g[(yy - 1) * w + xx]) as f64;
                jxx += gx * gx;
                jyy += gy * gy;
                jxy += gx * gy;
            }
        }
        let tr = jxx + jyy;
        m.coherence = if tr > 0.0 { (((jxx - jyy).powi(2) + 4.0 * jxy * jxy).sqrt() / tr) as f32 } else { 0.0 };
    }

    // Subject: the best detection, else the in-focus AF points.
    if let Some(d) = dets.first() {
        let rect = [d.cx - d.w / 2.0, d.cy - d.h / 2.0, d.cx + d.w / 2.0, d.cy + d.h / 2.0];
        let name = crate::detect::class_name(d.class as usize).unwrap_or("subject");
        m.subject = Some(subject_from_rect(name, d.conf, rect, CORE_FRAC, &g, w, h, &l, lw, lh, m.tile_max));
    } else if let Some(af) = af.filter(|a| a.iter().any(|b| b.w > 0.0)) {
        let mut r = [1.0f32, 1.0, 0.0, 0.0];
        for b in af.iter().filter(|b| b.w > 0.0) {
            r[0] = r[0].min(b.cx - b.w / 2.0);
            r[1] = r[1].min(b.cy - b.h / 2.0);
            r[2] = r[2].max(b.cx + b.w / 2.0);
            r[3] = r[3].max(b.cy + b.h / 2.0);
        }
        m.subject = Some(subject_from_rect("af-points", 0.0, r, 1.0, &g, w, h, &l, lw, lh, m.tile_max));
    }
    m
}

/// 0..100 focus figure for display: the subject's sharpness if there is one, else the sharpest tile.
pub fn focus_score(m: &Metrics) -> f32 {
    let v = m.subject.as_ref().filter(|s| s.judgeable()).map(|s| s.sharp).unwrap_or(m.tile_max);
    (100.0 * (1.0 - (-v / 300.0).exp())).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(w: u32, h: u32, sharp_box: Option<(u32, u32, u32, u32)>) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, y| {
            let inside = sharp_box.is_some_and(|(x0, y0, x1, y1)| x >= x0 && x < x1 && y >= y0 && y < y1);
            // Sharp patch: pseudo-random fine detail (a periodic checker has constant |Laplacian|).
            let noise = ((x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663)).wrapping_mul(2654435761) >> 24) as u8;
            let v = if inside { 20 + noise % 210 } else { 120 + ((x as f32 / 40.0).sin() * 20.0) as u8 };
            image::Rgb([v, v, v])
        })
    }

    #[test]
    fn sharp_region_found_and_subject_ratio() {
        let img = checker(800, 533, Some((560, 300, 700, 440)));
        let m = measure(&img, &[], None);
        assert!(m.tile_max > 1000.0, "{}", m.tile_max);
        assert!(m.tile_rect[2] > 0.6, "{:?}", m.tile_rect);
        // Subject over the soft area: ratio ~0. Over the sharp patch: ratio ~1.
        let soft = Det { cx: 0.2, cy: 0.3, w: 0.2, h: 0.3, conf: 0.9, class: 14 };
        let m2 = measure(&img, &[soft], None);
        assert!(m2.subject.as_ref().unwrap().ratio < 0.05);
        let on = Det { cx: 630.0 / 800.0, cy: 370.0 / 533.0, w: 0.17, h: 0.26, conf: 0.9, class: 14 };
        let m3 = measure(&img, &[on], None);
        assert!(m3.subject.as_ref().unwrap().ratio > 0.5, "{:?}", m3.subject);
    }

    #[test]
    fn exposure_and_hash() {
        let black = image::RgbImage::from_pixel(320, 200, image::Rgb([1, 1, 1]));
        let m = measure(&black, &[], None);
        assert!(m.clip_lo > 99.0 && m.std < 1.0);
        let a = checker(320, 200, None);
        let b = checker(320, 200, Some((10, 10, 30, 30)));
        assert!(hamming(measure(&a, &[], None).dhash, measure(&b, &[], None).dhash) < 10);
        assert_eq!(hamming(0b1011, 0b0001), 2);
    }
}
