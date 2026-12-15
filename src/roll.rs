//! Rolls and the frames in them. A roll is a dated folder under one of the
//! library roots (see [`library_roots`]). Frames are grouped by
//! file stem (CR3 + camera JPG). Some rolls keep the frames in `raw/` with
//! contact sheets beside it; then `raw/` is the photo folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhotoRec {
    pub stem: String,
    pub raw: Option<PathBuf>,
    pub jpg: Option<PathBuf>,
}

impl PhotoRec {
    /// The file ratings apply to first: the RAW if there is one.
    pub fn primary(&self) -> &Path {
        self.raw.as_deref().or(self.jpg.as_deref()).expect("a photo has at least one file")
    }
    pub fn files(&self) -> Vec<&Path> {
        self.raw.iter().chain(self.jpg.iter()).map(|p| p.as_path()).collect()
    }
    pub fn display_name(&self) -> String {
        self.primary().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

fn is_camera_stem(stem: &str) -> bool {
    let s = stem.to_ascii_uppercase();
    ["IMG", "_MG", "DSC", "_DSC", "MVI"].iter().any(|p| s.starts_with(p))
}

fn count_cr3(dir: &Path) -> usize {
    fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".cr3")).count())
        .unwrap_or(0)
}

/// Where a roll's frames live: `<roll>/raw` if that holds CR3s, else the roll itself.
pub fn photo_dir(roll: &Path) -> PathBuf {
    let raw = roll.join("raw");
    if raw.is_dir() && count_cr3(&raw) > 0 {
        raw
    } else {
        roll.to_path_buf()
    }
}

/// Frames in a roll, sorted by stem. CR3s always count; JPG-only stems only
/// when they look like camera files (so contact sheets are skipped).
pub fn scan(roll: &Path) -> Vec<PhotoRec> {
    let dir = photo_dir(roll);
    let mut m: BTreeMap<String, PhotoRec> = BTreeMap::new();
    let Ok(rd) = fs::read_dir(&dir) else { return Vec::new() };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !p.is_file() {
            continue;
        }
        let Some((stem, ext)) = name.rsplit_once('.') else { continue };
        let ext = ext.to_ascii_lowercase();
        if !matches!(ext.as_str(), "cr3" | "jpg" | "jpeg") {
            continue;
        }
        let rec = m.entry(stem.to_string()).or_insert_with(|| PhotoRec { stem: stem.to_string(), ..Default::default() });
        match ext.as_str() {
            "cr3" => rec.raw = Some(p),
            _ => rec.jpg = Some(p),
        }
    }
    m.into_values().filter(|r| r.raw.is_some() || (r.jpg.is_some() && is_camera_stem(&r.stem))).collect()
}

/// Parses a folder list: one folder per line, optionally `label = folder`, `~` = home.
/// (Same format as CPL Darkroom's sources.conf.)
pub fn parse_roots(text: &str) -> Vec<PathBuf> {
    let h = crate::home();
    let mut v: Vec<PathBuf> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let p = match line.split_once('=') {
            Some((n, p)) if !n.contains('/') => p.trim(),
            _ => line,
        };
        let p = if p == "~" { h.clone() } else if let Some(r) = p.strip_prefix("~/") { h.join(r) } else { PathBuf::from(p) };
        if !p.as_os_str().is_empty() && !v.contains(&p) {
            v.push(p);
        }
    }
    v
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::home().join(".config"))
}

/// Library roots, first that applies: `$CULLER_LIBRARY` (colon-separated),
/// `~/.config/cpl-culler/library.conf`, CPL Darkroom's `~/.config/cpl-darkroom/sources.conf`,
/// `~/Pictures/r100` + `~/Pictures/rp` if either exists, else `~/Pictures`.
pub fn library_roots() -> Vec<PathBuf> {
    if let Ok(v) = std::env::var("CULLER_LIBRARY") {
        return v.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    }
    for f in [config_home().join("cpl-culler/library.conf"), config_home().join("cpl-darkroom/sources.conf")] {
        if let Ok(t) = fs::read_to_string(&f) {
            let v = parse_roots(&t);
            if !v.is_empty() {
                return v;
            }
        }
    }
    let h = crate::home();
    let cams: Vec<PathBuf> = ["r100", "rp"].iter().map(|n| h.join("Pictures").join(n)).filter(|p| p.is_dir()).collect();
    if cams.is_empty() {
        vec![h.join("Pictures")]
    } else {
        cams
    }
}

/// "r100 + rp": the root folder names, for the roll list header.
pub fn roots_label(roots: &[PathBuf]) -> String {
    roots.iter().map(|r| r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| r.display().to_string())).collect::<Vec<_>>().join(" + ")
}

#[derive(Debug, Clone)]
pub struct RollEntry {
    pub path: PathBuf,
    pub name: String,
    /// Which library root it came from (the root's folder name).
    pub source: String,
    pub frames: usize,
}

/// Every roll folder (starting with a digit) that holds at least one frame, newest name first.
pub fn list_rolls(roots: &[PathBuf]) -> Vec<RollEntry> {
    let mut v = Vec::new();
    for root in roots {
        let source = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Ok(rd) = fs::read_dir(root) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if !p.is_dir() || !name.as_bytes().first().is_some_and(|b| b.is_ascii_digit()) {
                continue;
            }
            let frames = scan(&p).len();
            if frames > 0 {
                v.push(RollEntry { path: p, name, source: source.clone(), frames });
            }
        }
    }
    v.sort_by(|a, b| b.name.cmp(&a.name).then(a.source.cmp(&b.source)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_root_lists() {
        let h = crate::home();
        let v = parse_roots("# x\nr100 = ~/Pictures/r100\n~/Pictures/rp\n/mnt/old\n/mnt/old\n");
        assert_eq!(v, vec![h.join("Pictures/r100"), h.join("Pictures/rp"), PathBuf::from("/mnt/old")]);
        assert_eq!(roots_label(&v[..2]), "r100 + rp");
    }

    #[test]
    fn scan_pairs_skips_sheets_and_prefers_raw_dir() {
        let t = tempfile::tempdir().unwrap();
        for n in ["IMG_2.CR3", "IMG_1.CR3", "IMG_1.JPG", "IMG_3.JPG", "IMG_1.CR3.xmp", "sheet1.jpg", ".hidden.CR3"] {
            fs::write(t.path().join(n), b"x").unwrap();
        }
        let r = scan(t.path());
        assert_eq!(r.iter().map(|r| r.stem.as_str()).collect::<Vec<_>>(), ["IMG_1", "IMG_2", "IMG_3"]);
        assert!(r[0].raw.is_some() && r[0].jpg.is_some());
        assert_eq!(r[2].primary(), t.path().join("IMG_3.JPG"));

        fs::create_dir(t.path().join("raw")).unwrap();
        fs::write(t.path().join("raw/IMG_9.CR3"), b"x").unwrap();
        assert_eq!(photo_dir(t.path()), t.path().join("raw"));
        assert_eq!(scan(t.path()).len(), 1);
    }

    #[test]
    fn rolls_listed_newest_first() {
        let t = tempfile::tempdir().unwrap();
        for d in ["2026-01-01-a", "2026-02-01-b", "notes", "2026-03-01-empty"] {
            fs::create_dir_all(t.path().join(d)).unwrap();
        }
        fs::write(t.path().join("2026-01-01-a/IMG_1.CR3"), b"x").unwrap();
        fs::write(t.path().join("2026-02-01-b/IMG_2.CR3"), b"x").unwrap();
        let v = list_rolls(&[t.path().to_path_buf()]);
        assert_eq!(v.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["2026-02-01-b", "2026-01-01-a"]);
    }
}
