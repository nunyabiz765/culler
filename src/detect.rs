//! Subject finder: YOLOX (Megvii, Apache-2.0, COCO classes) run on the CPU by
//! tract, a pure-Rust ONNX engine (no native runtime, no network). Used only
//! to know *where the subject is*, so focus can be measured on it instead of
//! on the sharpest blade of grass. Optional: without the model the culler
//! falls back to Canon's in-focus AF points, then to the whole frame.

use std::path::{Path, PathBuf};
use tract_onnx::prelude::*;

pub const MODEL_FILE: &str = "yolox_tiny.onnx";
/// sha256 of the official YOLOX 0.1.1rc0 release asset.
pub const MODEL_SHA256: &str = "427cc366d34e27ff7a03e2899b5e3671425c262ea2291f88bb942bc1cc70b0f7";
const SIZE: usize = 416;

/// COCO classes that count as a photographic subject (people and animals).
pub fn class_name(c: usize) -> Option<&'static str> {
    Some(match c {
        0 => "person",
        14 => "bird",
        15 => "cat",
        16 => "dog",
        17 => "horse",
        18 => "sheep",
        19 => "cow",
        20 => "elephant",
        21 => "bear",
        22 => "zebra",
        23 => "giraffe",
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Det {
    /// Box in fractions of the upright image: centre x/y, width/height.
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
    pub conf: f32,
    pub class: u16,
}

type Plan = std::sync::Arc<TypedRunnableModel>;

pub struct Detector {
    plan: Plan,
}

/// Where the model is looked for: $CULLER_MODEL, ~/.local/share/cpl-culler/models
/// (and, in debug builds, the source tree's models/).
pub fn model_candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("CULLER_MODEL") {
        v.push(PathBuf::from(p));
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::home().join(".local/share"));
    v.push(data.join("cpl-culler/models").join(MODEL_FILE));
    #[cfg(debug_assertions)]
    v.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models").join(MODEL_FILE));
    v
}

/// True when the file's sha256 is the pinned YOLOX-Tiny release asset.
pub fn model_checksum_ok(path: &Path) -> bool {
    use sha2::{Digest, Sha256};
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let mut h = Sha256::new();
    if std::io::copy(&mut f, &mut h).is_err() {
        return false;
    }
    let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    hex == MODEL_SHA256
}

impl Detector {
    pub fn load(path: &Path) -> Result<Self, String> {
        let plan = tract_onnx::onnx()
            .model_for_path(path)
            .and_then(|m| m.with_input_fact(0, f32::fact([1, 3, SIZE, SIZE]).into()))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self { plan })
    }

    /// First model that loads, with its path.
    pub fn find() -> Option<(Self, PathBuf)> {
        model_candidates()
            .into_iter()
            .filter(|p| p.is_file())
            .filter(|p| {
                let ok = model_checksum_ok(p);
                if !ok {
                    eprintln!("{}: checksum doesn't match the pinned YOLOX-Tiny model; ignored", p.display());
                }
                ok
            })
            .find_map(|p| Self::load(&p).ok().map(|d| (d, p)))
    }

    /// Subject boxes (people/animals), best first, after NMS.
    pub fn detect(&self, img: &image::RgbImage, min_conf: f32) -> Vec<Det> {
        let (w, h) = img.dimensions();
        let r = (SIZE as f32 / w as f32).min(SIZE as f32 / h as f32);
        let (nw, nh) = (((w as f32 * r) as u32).max(1), ((h as f32 * r) as u32).max(1));
        let small = image::imageops::resize(img, nw, nh, image::imageops::FilterType::Triangle);
        // Letterbox with grey 114, BGR, 0..255 (YOLOX's own preprocessing).
        let mut t = tract_ndarray::Array4::<f32>::from_elem((1, 3, SIZE, SIZE), 114.0);
        for (x, y, p) in small.enumerate_pixels() {
            let (x, y) = (x as usize, y as usize);
            t[[0, 0, y, x]] = p[2] as f32;
            t[[0, 1, y, x]] = p[1] as f32;
            t[[0, 2, y, x]] = p[0] as f32;
        }
        let Ok(out) = self.plan.run(tvec!(Tensor::from(t).into())) else { return Vec::new() };
        let Ok(view) = out[0].to_plain_array_view::<f32>() else { return Vec::new() };
        let shape = view.shape().to_vec();
        let Some(flat) = view.as_slice() else { return Vec::new() };
        // [1, anchors, 5 + classes]
        if shape.len() != 3 || shape[2] < 6 {
            return Vec::new();
        }
        let (anchors, stride_row) = (shape[1], shape[2]);
        let mut dets = Vec::new();
        let mut i = 0usize;
        for stride in [8usize, 16, 32] {
            let g = SIZE / stride;
            for gy in 0..g {
                for gx in 0..g {
                    if i >= anchors {
                        break;
                    }
                    let row = &flat[i * stride_row..(i + 1) * stride_row];
                    i += 1;
                    let obj = row[4];
                    if obj < min_conf {
                        continue;
                    }
                    let (mut best, mut bc) = (0.0f32, 0usize);
                    for c in 0..row.len().saturating_sub(5) {
                        if row[5 + c] > best {
                            best = row[5 + c];
                            bc = c;
                        }
                    }
                    let conf = obj * best;
                    if conf < min_conf || class_name(bc).is_none() {
                        continue;
                    }
                    let cx = (row[0] + gx as f32) * stride as f32 / r;
                    let cy = (row[1] + gy as f32) * stride as f32 / r;
                    let bw = row[2].exp() * stride as f32 / r;
                    let bh = row[3].exp() * stride as f32 / r;
                    dets.push(Det { cx: cx / w as f32, cy: cy / h as f32, w: bw / w as f32, h: bh / h as f32, conf, class: bc as u16 });
                }
            }
        }
        nms(dets, 0.45)
    }
}

fn iou(a: &Det, b: &Det) -> f32 {
    let ix = ((a.cx + a.w / 2.0).min(b.cx + b.w / 2.0) - (a.cx - a.w / 2.0).max(b.cx - b.w / 2.0)).max(0.0);
    let iy = ((a.cy + a.h / 2.0).min(b.cy + b.h / 2.0) - (a.cy - a.h / 2.0).max(b.cy - b.h / 2.0)).max(0.0);
    let inter = ix * iy;
    inter / (a.w * a.h + b.w * b.h - inter).max(1e-9)
}

/// Class-agnostic non-maximum suppression (a "cat" and a "bird" box on the same robin are one subject).
pub fn nms(mut d: Vec<Det>, thr: f32) -> Vec<Det> {
    d.sort_by(|a, b| b.conf.total_cmp(&a.conf));
    let mut keep: Vec<Det> = Vec::new();
    for x in d {
        if keep.iter().all(|k| iou(k, &x) < thr) {
            keep.push(x);
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nms_merges_overlaps_across_classes() {
        let a = Det { cx: 0.5, cy: 0.5, w: 0.2, h: 0.2, conf: 0.9, class: 14 };
        let b = Det { conf: 0.5, class: 15, cx: 0.51, ..a };
        let c = Det { cx: 0.1, conf: 0.4, ..a };
        let k = nms(vec![b, c, a], 0.45);
        assert_eq!(k.len(), 2);
        assert_eq!(k[0], a);
    }

    #[test]
    fn real_model_if_present() {
        let Some((d, _)) = Detector::find() else {
            eprintln!("model not installed; skipped");
            return;
        };
        let blank = image::RgbImage::from_pixel(640, 427, image::Rgb([90, 90, 90]));
        assert!(d.detect(&blank, 0.35).is_empty());
    }
}
