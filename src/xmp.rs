//! The cull in darktable-compatible XMP sidecars (`IMG_0001.CR3.xmp`).
//!
//! - `xmp:Rating`: 0-5 stars, -1 = rejected (what darktable reads on import).
//! - `darktable:colorlabels`: darktable's colour labels (0 red, 1 yellow,
//!   2 green, 3 blue, 4 purple). The culler owns red/yellow/green only and
//!   leaves blue/purple alone.
//! - `xmp:Label`: the same colour as text, for Lightroom-style tools.
//!
//! An existing sidecar (with darktable's history) is edited in place; only
//! those fields change. Writes are atomic (temp file + rename). The raw file
//! is never opened for writing.

use std::fs;
use std::path::{Path, PathBuf};

pub const REJECTED: i32 = -1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    Red,
    Yellow,
    Green,
}

impl Label {
    fn dt(self) -> u8 {
        match self {
            Label::Red => 0,
            Label::Yellow => 1,
            Label::Green => 2,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Label::Red => "Red",
            Label::Yellow => "Yellow",
            Label::Green => "Green",
        }
    }
}

pub fn sidecar_path(image: &Path) -> PathBuf {
    let mut s = image.as_os_str().to_owned();
    s.push(".xmp");
    PathBuf::from(s)
}

fn attr_value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let key = format!("{name}=\"");
    let i = text.find(&key)? + key.len();
    let rest = &text[i..];
    Some(&rest[..rest.find('"')?])
}

/// Rating from XMP text: the `xmp:Rating="n"` attribute or the `<xmp:Rating>n</xmp:Rating>` element.
pub fn parse_rating(text: &str) -> Option<i32> {
    if let Some(v) = attr_value(text, "xmp:Rating") {
        return v.trim().parse().ok();
    }
    if let Some(i) = text.find("<xmp:Rating>") {
        let rest = &text[i + 12..];
        return rest[..rest.find('<')?].trim().parse().ok();
    }
    None
}

pub fn parse_colorlabels(text: &str) -> Vec<u8> {
    let (Some(a), Some(b)) = (text.find("<darktable:colorlabels>"), text.find("</darktable:colorlabels>")) else { return Vec::new() };
    if b < a {
        return Vec::new();
    }
    text[a..b].split("<rdf:li>").skip(1).filter_map(|s| s.split('<').next()?.trim().parse().ok()).collect()
}

pub fn read_rating(image: &Path) -> Option<i32> {
    fs::read_to_string(sidecar_path(image)).ok().and_then(|t| parse_rating(&t))
}

pub fn fresh_xmp() -> String {
    "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"CPL Culler\">\n \
<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
<rdf:Description rdf:about=\"\"\n    xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"/>\n \
</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>\n"
        .to_string()
}

/// Makes sure the rdf:Description declares namespace `prefix`.
fn ensure_ns(text: &str, prefix: &str, uri: &str) -> String {
    if text.contains(&format!("xmlns:{prefix}=\"")) {
        return text.to_string();
    }
    match text.find("<rdf:Description") {
        Some(i) => {
            let at = i + "<rdf:Description".len();
            format!("{}\n    xmlns:{prefix}=\"{uri}\"{}", &text[..at], &text[at..])
        }
        None => text.to_string(),
    }
}

/// Sets (or with `None` removes) an attribute on the rdf:Description.
fn set_attr(text: &str, name: &str, value: Option<&str>) -> String {
    let key = format!("{name}=\"");
    if let Some(i) = text.find(&key) {
        let start = i + key.len();
        if let Some(len) = text[start..].find('"') {
            return match value {
                Some(v) => format!("{}{}{}", &text[..start], v, &text[start + len..]),
                None => {
                    // Drop the attribute with the whitespace before it.
                    let ws = text[..i].len() - text[..i].trim_end().len();
                    format!("{}{}", &text[..i - ws], &text[start + len + 1..])
                }
            };
        }
    }
    let Some(v) = value else { return text.to_string() };
    match text.find("<rdf:Description") {
        Some(i) => {
            let at = i + "<rdf:Description".len();
            format!("{}\n    {name}=\"{v}\"{}", &text[..at], &text[at..])
        }
        None => text.to_string(),
    }
}

/// Returns `text` with its rating set, touching nothing else.
pub fn set_rating(text: &str, rating: i32) -> String {
    if attr_value(text, "xmp:Rating").is_none() {
        if let Some(i) = text.find("<xmp:Rating>") {
            let start = i + 12;
            if let Some(len) = text[start..].find('<') {
                return format!("{}{}{}", &text[..start], rating, &text[start + len..]);
            }
        }
    }
    if !text.contains("<rdf:Description") {
        return set_rating(&fresh_xmp(), rating);
    }
    let t = ensure_ns(text, "xmp", "http://ns.adobe.com/xap/1.0/");
    set_attr(&t, "xmp:Rating", Some(&rating.to_string()))
}

/// Sets the culler's colour label (or clears red/yellow/green with `None`),
/// keeping any blue/purple labels.
pub fn set_label(text: &str, label: Option<Label>) -> String {
    if !text.contains("<rdf:Description") {
        return set_label(&fresh_xmp(), label);
    }
    let mut keep: Vec<u8> = parse_colorlabels(text).into_iter().filter(|&c| c >= 3).collect();
    if let Some(l) = label {
        keep.push(l.dt());
    }
    keep.sort();
    keep.dedup();

    // Remove the old block (with its indentation and line).
    let mut t = text.to_string();
    if let (Some(a), Some(b)) = (t.find("<darktable:colorlabels>"), t.find("</darktable:colorlabels>")) {
        let end = b + "</darktable:colorlabels>".len();
        let line_start = t[..a].rfind('\n').map(|i| i + 1).unwrap_or(a);
        let a = if t[line_start..a].trim().is_empty() { line_start } else { a };
        let end = if t[end..].starts_with('\n') { end + 1 } else { end };
        t.replace_range(a..end, "");
    }
    // xmp:Label follows the culler label; a blue/purple-only file keeps no xmp:Label from us.
    t = set_attr(&t, "xmp:Label", label.map(|l| l.name()));
    if keep.is_empty() {
        return t;
    }
    t = ensure_ns(&t, "darktable", "http://darktable.sf.net/");
    let items: String = keep.iter().map(|c| format!("     <rdf:li>{c}</rdf:li>\n")).collect();
    let block = format!("   <darktable:colorlabels>\n    <rdf:Seq>\n{items}    </rdf:Seq>\n   </darktable:colorlabels>\n");
    let i = t.find("<rdf:Description").unwrap();
    let tag_end = i + t[i..].find('>').unwrap();
    if t[..tag_end].ends_with('/') {
        // Self-closing description: open it up.
        format!("{}>\n{block}  </rdf:Description>{}", &t[..tag_end - 1], &t[tag_end + 1..])
    } else if let Some(close) = t.find("</rdf:Description>") {
        let line_start = t[..close].rfind('\n').map(|j| j + 1).unwrap_or(close);
        let at = if t[line_start..close].trim().is_empty() { line_start } else { close };
        format!("{}{block}{}", &t[..at], &t[at..])
    } else {
        t
    }
}

/// Atomically writes rating + label into the image's sidecar (created if missing).
pub fn write_cull(image: &Path, rating: i32, label: Option<Label>) -> std::io::Result<()> {
    let rating = rating.clamp(REJECTED, 5);
    let side = sidecar_path(image);
    if side == image {
        return Err(std::io::Error::other("refusing to write over the image"));
    }
    let text = match fs::read_to_string(&side) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fresh_xmp(),
        Err(e) => return Err(e),
    };
    let out = set_label(&set_rating(&text, rating), label);
    if out == text && side.is_file() {
        return Ok(());
    }
    let tmp = side.with_extension(format!("xmp.tmp-{}", std::process::id()));
    fs::write(&tmp, out)?;
    fs::rename(&tmp, &side)
}

/// Writes the cull to every file of a frame (CR3 and camera JPG), so darktable
/// shows it whichever of the pair it imported. Stops at the first error.
pub fn write_cull_all(files: &[&Path], rating: i32, label: Option<Label>) -> std::io::Result<()> {
    for f in files {
        write_cull(f, rating, label)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_then_read_without_touching_raw() {
        let t = tempfile::tempdir().unwrap();
        let raw = t.path().join("IMG_0001.CR3");
        fs::write(&raw, b"raw bytes").unwrap();
        let mtime = fs::metadata(&raw).unwrap().modified().unwrap();
        assert_eq!(read_rating(&raw), None);
        write_cull(&raw, 3, Some(Label::Green)).unwrap();
        let s = fs::read_to_string(sidecar_path(&raw)).unwrap();
        assert_eq!(parse_rating(&s), Some(3));
        assert_eq!(parse_colorlabels(&s), vec![2]);
        assert!(s.contains("xmp:Label=\"Green\""));
        write_cull(&raw, REJECTED, Some(Label::Red)).unwrap();
        let s = fs::read_to_string(sidecar_path(&raw)).unwrap();
        assert_eq!((parse_rating(&s), parse_colorlabels(&s)), (Some(-1), vec![0]));
        assert_eq!(s.matches("<darktable:colorlabels>").count(), 1);
        write_cull(&raw, 0, None).unwrap();
        let s = fs::read_to_string(sidecar_path(&raw)).unwrap();
        assert!(parse_colorlabels(&s).is_empty() && !s.contains("xmp:Label"));
        assert_eq!(fs::read(&raw).unwrap(), b"raw bytes");
        assert_eq!(fs::metadata(&raw).unwrap().modified().unwrap(), mtime);
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 2, "no temp files left");
    }

    #[test]
    fn darktable_sidecar_edited_in_place_and_blue_kept() {
        let dt = include_str!("../tests/fixtures/darktable-5.6.2.CR3.xmp");
        let out = set_label(&set_rating(dt, 3), Some(Label::Green));
        assert_eq!(parse_rating(&out), Some(3));
        assert_eq!(parse_colorlabels(&out), vec![2]);
        assert!(out.contains("<darktable:history>") && out.contains("darktable|format|cr3"));
        // Undo our changes: back to the original byte for byte.
        let back = set_label(&set_rating(&out, -1), None);
        assert_eq!(back, dt);

        let blue = set_label(dt, None).replace("   <darktable:masks_history>", "   <darktable:colorlabels>\n    <rdf:Seq>\n     <rdf:li>3</rdf:li>\n    </rdf:Seq>\n   </darktable:colorlabels>\n   <darktable:masks_history>");
        let out = set_label(&blue, Some(Label::Red));
        assert_eq!(parse_colorlabels(&out), vec![0, 3]);
        assert_eq!(parse_colorlabels(&set_label(&out, None)), vec![3]);
    }

    #[test]
    fn exiftool_reads_our_fields() {
        if std::process::Command::new("exiftool").arg("-ver").output().is_err() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let raw = t.path().join("IMG_0002.CR3");
        fs::write(&raw, b"x").unwrap();
        write_cull(&raw, -1, Some(Label::Red)).unwrap();
        let o = std::process::Command::new("exiftool").args(["-s3", "-XMP-xmp:Rating", "-XMP-xmp:Label", "-XMP-darktable:ColorLabels"]).arg(sidecar_path(&raw)).output().unwrap();
        let s = String::from_utf8_lossy(&o.stdout);
        let lines: Vec<&str> = s.lines().collect();
        assert_eq!(lines, ["-1", "Red", "0"], "{s}");
    }
}
