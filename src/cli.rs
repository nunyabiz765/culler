//! Headless commands: score a roll and print the table / write the report,
//! or apply the suggestions to XMP sidecars.

use culler::cull::Verdict;
use culler::detect::Detector;
use culler::engine::{self, Analysis};
use culler::xmp;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

pub fn load_detector(no_model: bool) -> Option<(Detector, PathBuf)> {
    if no_model {
        return None;
    }
    let d = Detector::find();
    if d.is_none() {
        eprintln!("note: subject model not found ({}); focus falls back to AF points / sharpest region. Run install.sh to fetch it.", culler::detect::MODEL_FILE);
    }
    d
}

pub fn analyze(roll: &Path, workers: usize, no_model: bool, quiet: bool) -> Analysis {
    let det = load_detector(no_model);
    let cancel = AtomicBool::new(false);
    let t0 = std::time::Instant::now();
    let a = engine::analyze_roll(roll, workers, det.as_ref().map(|(d, p)| (d, p.as_path())), &cancel, |done, total, name| {
        if !quiet && !name.is_empty() {
            eprint!("\r  analysed {done}/{total}  {name}          ");
        }
    });
    if !quiet {
        eprintln!("\r  analysed {} frames in {:.1}s{}", a.frames.len(), t0.elapsed().as_secs_f32(), " ".repeat(20));
    }
    a
}

/// Suggested verdict -> (rating, label) written to XMP.
pub fn verdict_rating(v: Verdict) -> (i32, xmp::Label) {
    match v {
        Verdict::Keep => (3, xmp::Label::Green),
        Verdict::Maybe => (1, xmp::Label::Yellow),
        Verdict::Reject => (xmp::REJECTED, xmp::Label::Red),
    }
}

pub fn print_table(a: &Analysis) {
    println!("{:<14} {:<7} {:>5} {:>6} {:<22} {:>5} {:>5} {:>5} {:<6} {}", "frame", "suggest", "focus", "sharp", "subject (sharp/ratio)", "AF", "hi%", "lo%", "burst", "reasons");
    for (i, f) in a.frames.iter().enumerate() {
        let s = &a.suggestions[i];
        let subj = f.metrics.subject.as_ref().map(|s| format!("{} {:.0}/{:.2}", s.kind, s.sharp, s.ratio)).unwrap_or_else(|| "-".into());
        let af = match f.af_confirmed() {
            Some(true) => "yes",
            Some(false) => "NONE",
            None => "?",
        };
        let n = a.group_size(i);
        let burst = if n > 1 { format!("{}{}/{}", if s.best_of_burst { "*" } else { "" }, a.groups[i], n) } else { "".into() };
        println!(
            "{:<14} {:<7} {:>5.0} {:>6.0} {:<22} {:>5} {:>5.1} {:>5.1} {:<6} {}",
            f.stem,
            s.verdict.as_str(),
            s.focus,
            f.metrics.tile_max,
            subj,
            af,
            f.metrics.clip_hi,
            f.metrics.clip_lo,
            burst,
            s.reasons.join("; ")
        );
    }
    let c = |v: Verdict| a.suggestions.iter().filter(|s| s.verdict == v).count();
    println!("\n{} frames: {} keep, {} maybe, {} reject. Subject model: {}", a.frames.len(), c(Verdict::Keep), c(Verdict::Maybe), c(Verdict::Reject), a.model.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "none".into()));
}

/// Writes suggestions into sidecars for frames that have no rating yet (existing ratings win).
/// Returns (written, skipped-because-rated).
pub fn apply(a: &Analysis) -> (usize, usize, Vec<Option<i32>>) {
    let (mut w, mut skip) = (0, 0);
    let mut ratings = Vec::new();
    for (f, s) in a.frames.iter().zip(&a.suggestions) {
        let p = f.rec.primary();
        match xmp::read_rating(p) {
            Some(r) if r != 0 => {
                skip += 1;
                ratings.push(Some(r));
            }
            _ => {
                let (r, l) = verdict_rating(s.verdict);
                match xmp::write_cull_all(&f.rec.files(), r, Some(l)) {
                    Ok(()) => {
                        w += 1;
                        ratings.push(Some(r));
                    }
                    Err(e) => {
                        eprintln!("{}: {e}", p.display());
                        ratings.push(None);
                    }
                }
            }
        }
    }
    (w, skip, ratings)
}
