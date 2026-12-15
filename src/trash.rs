//! "Move rejects to Trash": the freedesktop.org Trash (~/.local/share/Trash),
//! so files can be restored from the file manager. Rename only: if the Trash
//! is on another filesystem the move is refused rather than copied and deleted.
//! Nothing here ever unlinks a photo.

use std::fs;
use std::path::{Path, PathBuf};

pub fn trash_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("CULLER_TRASH") {
        return PathBuf::from(d);
    }
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| crate::home().join(".local/share")).join("Trash")
}

fn encode(p: &Path) -> String {
    let mut s = String::new();
    for b in p.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// Moves one file into the Trash; returns where it went.
pub fn trash_file(path: &Path) -> Result<PathBuf, String> {
    let abs = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    let root = trash_dir();
    let (files, info) = (root.join("files"), root.join("info"));
    fs::create_dir_all(&files).map_err(|e| e.to_string())?;
    fs::create_dir_all(&info).map_err(|e| e.to_string())?;
    let base = abs.file_name().ok_or("no file name")?.to_string_lossy().into_owned();
    let date = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    for n in 1..10_000 {
        let name = if n == 1 {
            base.clone()
        } else {
            match base.rsplit_once('.') {
                Some((s, e)) => format!("{s} ({n}).{e}"),
                None => format!("{base} ({n})"),
            }
        };
        let info_p = info.join(format!("{name}.trashinfo"));
        let dest = files.join(&name);
        if dest.exists() {
            continue;
        }
        // Claim the name with the info file first (create_new is atomic).
        let f = fs::OpenOptions::new().write(true).create_new(true).open(&info_p);
        let Ok(mut f) = f else { continue };
        use std::io::Write;
        write!(f, "[Trash Info]\nPath={}\nDeletionDate={date}\n", encode(&abs)).map_err(|e| e.to_string())?;
        drop(f);
        return match fs::rename(&abs, &dest) {
            Ok(()) => Ok(dest),
            Err(e) => {
                let _ = fs::remove_file(&info_p); // our own .trashinfo, never the photo
                Err(format!("{}: not moved ({e}); the Trash may be on another drive", abs.display()))
            }
        };
    }
    Err("too many files with that name in the Trash".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_with_trashinfo_and_handles_collisions() {
        let t = tempfile::tempdir().unwrap();
        let tr = t.path().join("Trash");
        std::env::set_var("CULLER_TRASH", &tr);
        let roll = t.path().join("roll a");
        fs::create_dir(&roll).unwrap();
        for _ in 0..2 {
            fs::write(roll.join("IMG_1.CR3"), b"raw").unwrap();
            trash_file(&roll.join("IMG_1.CR3")).unwrap();
        }
        assert!(!roll.join("IMG_1.CR3").exists());
        assert_eq!(fs::read(tr.join("files/IMG_1.CR3")).unwrap(), b"raw");
        assert!(tr.join("files/IMG_1 (2).CR3").is_file());
        let info = fs::read_to_string(tr.join("info/IMG_1.CR3.trashinfo")).unwrap();
        assert!(info.contains("roll%20a/IMG_1.CR3") && info.starts_with("[Trash Info]"));
    }
}
