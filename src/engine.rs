//! Analyse a roll: previews, measurements, subject boxes, bursts, suggestions.
//! A bounded pool (at most MAX_WORKERS threads) pulls frames one at a time; each
//! worker holds one decoded image at once and drops the full-size JPEG as soon
//! as it is downscaled. Results are cached per roll (keyed by file size+mtime).

use crate::analyze::{self, Metrics};
use crate::cull::{self, Suggestion};
use crate::detect::{Det, Detector};
use crate::group::{self, FrameKey};
use crate::meta::{self, Meta};
use crate::preview;
use crate::roll::{self, PhotoRec};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

pub const MAX_WORKERS: usize = 4;
/// Bump when measurements change, so old caches are recomputed.
const CACHE_VERSION: u32 = 6;
const DET_CONF: f32 = 0.35;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Frame {
    pub stem: String,
    pub name: String,
    #[serde(skip)]
    pub rec: PhotoRec,
    pub meta: Meta,
    pub metrics: Metrics,
    pub dets: Vec<Det>,
    pub error: Option<String>,
}

impl Frame {
    pub fn af_confirmed(&self) -> Option<bool> {
        self.meta.af_in_focus.as_ref().map(|v| !v.is_empty())
    }
}

pub struct Analysis {
    pub roll: PathBuf,
    pub frames: Vec<Frame>,
    pub groups: Vec<usize>,
    pub suggestions: Vec<Suggestion>,
    /// Model file used for subject detection, if any.
    pub model: Option<PathBuf>,
}

impl Analysis {
    pub fn group_size(&self, i: usize) -> usize {
        self.groups.iter().filter(|&&g| g == self.groups[i]).count()
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    version: u32,
    with_model: bool,
    frames: BTreeMap<String, CachedFrame>,
}

#[derive(Serialize, Deserialize, Clone)]
struct CachedFrame {
    key: String,
    metrics: Metrics,
    dets: Vec<Det>,
}

fn file_key(rec: &PhotoRec) -> String {
    let p = rec.primary();
    let md = fs::metadata(p).ok();
    let len = md.as_ref().map(|m| m.len()).unwrap_or(0);
    let mt = md.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    format!("{len}:{mt}")
}

fn load_cache(roll: &Path, with_model: bool) -> Cache {
    let p = preview::cache_dir(roll).join("scores.json");
    let c: Cache = fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    if c.version != CACHE_VERSION || c.with_model != with_model {
        return Cache { version: CACHE_VERSION, with_model, ..Default::default() };
    }
    c
}

fn save_cache(roll: &Path, c: &Cache) {
    let dir = preview::cache_dir(roll);
    let _ = fs::create_dir_all(&dir);
    let p = dir.join("scores.json");
    let tmp = p.with_extension(format!("json.tmp-{}", std::process::id()));
    if fs::write(&tmp, serde_json::to_string(c).unwrap_or_default()).is_ok() {
        let _ = fs::rename(tmp, p);
    }
}

/// Measures one frame (fresh, no cache).
pub fn measure_frame(roll: &Path, rec: &PhotoRec, m: &Meta, det: Option<&Detector>) -> Result<(Metrics, Vec<Det>), String> {
    let img = preview::working_image(roll, rec, m.orientation)?;
    let dets = det.map(|d| d.detect(&img, DET_CONF)).unwrap_or_default();
    // Canon AF geometry is not used as a subject region: on the R100 in Face+Tracking
    // the reported point indices don't land on the subject (checked on real frames).
    // AF is used only as "did the camera confirm focus at all".
    let _ = m;
    Ok((analyze::measure(&img, &dets, None), dets))
}

/// Progress: (frames done, total, name of the frame just finished).
pub fn analyze_roll(roll: &Path, workers: usize, detector: Option<(&Detector, &Path)>, cancel: &AtomicBool, mut progress: impl FnMut(usize, usize, &str)) -> Analysis {
    let recs = roll::scan(roll);
    let metas = meta::read_meta(&recs);
    let mut cache = load_cache(roll, detector.is_some());
    let total = recs.len();

    let mut results: Vec<Option<(Metrics, Vec<Det>, Option<String>)>> = vec![None; total];
    let mut todo = Vec::new();
    for (i, r) in recs.iter().enumerate() {
        let fresh = cache.frames.get(&r.stem).filter(|c| c.key == file_key(r) && preview::thumb_path(roll, &r.stem).is_file() && preview::view_path(roll, &r.stem).is_file());
        match fresh {
            Some(c) => results[i] = Some((c.metrics.clone(), c.dets.clone(), None)),
            None => todo.push(i),
        }
    }
    let mut done = total - todo.len();
    progress(done, total, "");

    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, Result<(Metrics, Vec<Det>), String>)>();
    std::thread::scope(|s| {
        for _ in 0..workers.clamp(1, MAX_WORKERS).min(todo.len().max(1)) {
            let tx = tx.clone();
            let (next, todo, recs, metas) = (&next, &todo, &recs, &metas);
            s.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some(&i) = todo.get(k) else { break };
                let m = metas.get(&recs[i].stem).cloned().unwrap_or_default();
                let r = measure_frame(roll, &recs[i], &m, detector.map(|d| d.0));
                if tx.send((i, r)).is_err() {
                    break;
                }
            });
        }
        drop(tx);
        for (i, r) in rx {
            done += 1;
            match r {
                Ok((m, d)) => {
                    cache.frames.insert(recs[i].stem.clone(), CachedFrame { key: file_key(&recs[i]), metrics: m.clone(), dets: d.clone() });
                    results[i] = Some((m, d, None));
                }
                Err(e) => results[i] = Some((Metrics::default(), Vec::new(), Some(e))),
            }
            progress(done, total, &recs[i].display_name());
        }
    });
    save_cache(roll, &cache);

    let frames: Vec<Frame> = recs
        .iter()
        .zip(results)
        .map(|(r, res)| {
            let (metrics, dets, error) = res.unwrap_or_else(|| (Metrics::default(), Vec::new(), Some("cancelled".into())));
            Frame { stem: r.stem.clone(), name: r.display_name(), rec: r.clone(), meta: metas.get(&r.stem).cloned().unwrap_or_default(), metrics, dets, error }
        })
        .collect();
    let keys: Vec<FrameKey> = frames.iter().map(|f| FrameKey { time: f.meta.time, hash: f.metrics.dhash }).collect();
    let groups = group::group(&keys);
    let inputs: Vec<cull::Input> = frames.iter().zip(&groups).map(|(f, &g)| cull::Input { m: &f.metrics, af_confirmed: f.af_confirmed(), group: g }).collect();
    let mut suggestions = cull::suggest(&inputs);
    for (s, f) in suggestions.iter_mut().zip(&frames) {
        if let Some(e) = &f.error {
            s.verdict = cull::Verdict::Maybe;
            s.reasons = vec![format!("could not analyse: {e}")];
        }
    }
    Analysis { roll: roll.to_path_buf(), frames, groups, suggestions, model: detector.map(|d| d.1.to_path_buf()) }
}

// ------------------------------------------------------------------ report

#[derive(Serialize)]
pub struct ReportFrame<'a> {
    pub name: &'a str,
    pub files: Vec<String>,
    pub captured: &'a str,
    pub suggested: &'a str,
    pub reasons: &'a [String],
    /// Final rating if one was written/decided (-1 reject, 0-5 stars).
    pub rating: Option<i32>,
    pub focus: f64,
    pub sharpest_region: f32,
    pub subject: Option<&'a analyze::Subject>,
    pub af_confirmed: Option<bool>,
    pub clip_highlights_pct: f64,
    pub clip_shadows_pct: f64,
    pub burst: usize,
    pub burst_size: usize,
    pub best_of_burst: bool,
    pub exif: &'a str,
}

fn r1(x: f32) -> f64 {
    (x as f64 * 10.0).round() / 10.0
}

/// cull-report.json content. `ratings` = final decision per frame (None = undecided).
pub fn report_json(a: &Analysis, ratings: &[Option<i32>]) -> String {
    let frames: Vec<ReportFrame> = a
        .frames
        .iter()
        .enumerate()
        .map(|(i, f)| ReportFrame {
            name: &f.name,
            files: f.rec.files().iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect(),
            captured: &f.meta.time_text,
            suggested: a.suggestions[i].verdict.as_str(),
            reasons: &a.suggestions[i].reasons,
            rating: ratings.get(i).copied().flatten(),
            focus: r1(a.suggestions[i].focus),
            sharpest_region: f.metrics.tile_max.round(),
            subject: f.metrics.subject.as_ref(),
            af_confirmed: f.af_confirmed(),
            clip_highlights_pct: r1(f.metrics.clip_hi),
            clip_shadows_pct: r1(f.metrics.clip_lo),
            burst: a.groups[i],
            burst_size: a.group_size(i),
            best_of_burst: a.suggestions[i].best_of_burst,
            exif: &f.meta.summary,
        })
        .collect();
    let count = |v: cull::Verdict| a.suggestions.iter().filter(|s| s.verdict == v).count();
    let ngroups = a.groups.iter().copied().max().map(|g| g + 1).unwrap_or(0);
    let bursts = (0..ngroups).filter(|g| a.groups.iter().filter(|x| *x == g).count() > 1).count();
    serde_json::to_string_pretty(&serde_json::json!({
        "tool": "CPL Culler",
        "version": env!("CARGO_PKG_VERSION"),
        "roll": a.roll,
        "photo_dir": roll::photo_dir(&a.roll),
        "generated": chrono::Local::now().to_rfc3339(),
        "subject_model": a.model.as_ref().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()),
        "note": "Technical cull only (focus, exposure, bursts). Suggestions never judge composition or taste.",
        "summary": { "frames": a.frames.len(), "keep": count(cull::Verdict::Keep), "maybe": count(cull::Verdict::Maybe), "reject": count(cull::Verdict::Reject), "bursts": bursts },
        "frames": frames,
    }))
    .unwrap_or_default()
}

pub fn write_report(a: &Analysis, ratings: &[Option<i32>], dest: &Path) -> std::io::Result<()> {
    let tmp = dest.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&tmp, report_json(a, ratings))?;
    fs::rename(tmp, dest)
}
