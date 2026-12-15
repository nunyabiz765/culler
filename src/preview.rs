//! Working images. Source: the CR3's embedded full-size JPEG (JpgFromRaw,
//! falling back to PreviewImage), else the camera JPG. The RAW's orientation is
//! applied once (the embedded previews carry none). Analysis runs on a ~1600px
//! copy. The cache lives under ~/.cache/cpl-culler/<roll>-<hash>/, never in the
//! roll folder; the raw file is only ever read.

use crate::roll::PhotoRec;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const WORK_EDGE: u32 = 1600;
pub const THUMB_EDGE: u32 = 360;

pub fn cache_root() -> PathBuf {
    if let Some(d) = std::env::var_os("CULLER_CACHE") {
        return PathBuf::from(d);
    }
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::home().join(".cache")).join("cpl-culler")
}

/// Per-roll cache folder: `<name>-<first 10 hex of sha256(path)>`.
pub fn cache_dir(roll: &Path) -> PathBuf {
    let abs = roll.canonicalize().unwrap_or_else(|_| roll.to_path_buf());
    let h = Sha256::digest(abs.to_string_lossy().as_bytes());
    let hex: String = h.iter().take(5).map(|b| format!("{b:02x}")).collect();
    let name = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "roll".into());
    cache_root().join(format!("{name}-{hex}"))
}
pub fn thumb_path(roll: &Path, stem: &str) -> PathBuf {
    cache_dir(roll).join("thumbs").join(format!("{stem}.jpg"))
}
pub fn view_path(roll: &Path, stem: &str) -> PathBuf {
    cache_dir(roll).join("view").join(format!("{stem}.jpg"))
}

/// Applies EXIF orientation once, giving upright pixels (6 = 90° CW, 8 = 90° CCW, 3 = 180°).
pub fn orient(img: image::DynamicImage, o: u32) -> image::DynamicImage {
    match o {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// The CR3's embedded JPEG: JpgFromRaw (full size), else PreviewImage.
pub fn embedded_jpeg(raw: &Path) -> Option<Vec<u8>> {
    for tag in ["-JpgFromRaw", "-PreviewImage"] {
        let o = Command::new("exiftool").args(["-b", tag]).arg(raw).output().ok()?;
        if o.status.success() && o.stdout.len() > 1000 && o.stdout.starts_with(&[0xFF, 0xD8]) {
            return Some(o.stdout);
        }
    }
    None
}

pub fn save_jpeg(img: &image::RgbImage, p: &Path, q: u8) -> Result<(), String> {
    fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = p.with_extension(format!("jpg.tmp-{}", std::process::id()));
    let f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut w = std::io::BufWriter::new(f);
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w, q);
    img.write_with_encoder(enc).map_err(|e| e.to_string())?;
    drop(w);
    fs::rename(&tmp, p).map_err(|e| e.to_string())
}

/// Upright working image (long edge WORK_EDGE). Decodes the full-size embedded
/// JPEG, which is dropped as soon as it is downscaled. Also writes the cached
/// loupe view and thumbnail.
pub fn working_image(roll: &Path, rec: &PhotoRec, orientation: u32) -> Result<image::RgbImage, String> {
    let bytes = match rec.raw.as_deref().and_then(embedded_jpeg) {
        Some(b) => b,
        None => fs::read(rec.jpg.as_deref().ok_or("no preview in the RAW and no camera JPG")?).map_err(|e| e.to_string())?,
    };
    let full = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).map_err(|e| e.to_string())?;
    drop(bytes);
    let small = if full.width().max(full.height()) > WORK_EDGE {
        full.resize(WORK_EDGE, WORK_EDGE, image::imageops::FilterType::Triangle)
    } else {
        full
    };
    let work = orient(small, orientation).to_rgb8();
    save_jpeg(&work, &view_path(roll, &rec.stem), 86)?;
    let thumb = image::imageops::resize(&work, thumb_dims(&work).0, thumb_dims(&work).1, image::imageops::FilterType::Triangle);
    save_jpeg(&thumb, &thumb_path(roll, &rec.stem), 84)?;
    Ok(work)
}

fn thumb_dims(img: &image::RgbImage) -> (u32, u32) {
    let (w, h) = img.dimensions();
    let s = THUMB_EDGE as f32 / w.max(h) as f32;
    (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_jpg_fallback_is_upright_and_cached_outside_roll() {
        let t = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        std::env::set_var("CULLER_CACHE", cache.path());
        let jpg = t.path().join("IMG_5.JPG");
        image::DynamicImage::new_rgb8(3000, 2000).save(&jpg).unwrap();
        let rec = PhotoRec { stem: "IMG_5".into(), raw: None, jpg: Some(jpg) };
        let w = working_image(t.path(), &rec, 6).unwrap();
        assert_eq!(w.dimensions(), (1067, 1600));
        assert!(thumb_path(t.path(), "IMG_5").is_file());
        assert!(thumb_path(t.path(), "IMG_5").starts_with(cache.path()));
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1, "nothing written into the roll");
    }
}
