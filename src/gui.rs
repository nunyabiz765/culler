//! The review window: roll list, badge grid with stacked bursts, loupe.
//! Keyboard ratings are written to the XMP sidecar at once (like CPL
//! Darkroom); "Accept suggestions" fills in every frame that has no rating yet
//! and writes cull-report.json into the roll.

use crate::cli::verdict_rating;
use culler::cull::Verdict;
use culler::detect::Detector;
use culler::engine::{self, Analysis};
use culler::{preview, roll, trash, xmp};
use slint::{ComponentHandle, Image, Model, Rgb8Pixel, SharedPixelBuffer, VecModel, Weak};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

slint::include_modules!();

static DETECTOR: OnceLock<Option<(Detector, PathBuf)>> = OnceLock::new();

fn detector(no_model: bool) -> Option<&'static (Detector, PathBuf)> {
    if no_model {
        return None;
    }
    DETECTOR.get_or_init(Detector::find).as_ref()
}

struct State {
    rolls: Vec<roll::RollEntry>,
    analysis: Option<Analysis>,
    ratings: Vec<Option<i32>>,
    /// Display row -> frame index.
    shown: Vec<usize>,
    expanded: BTreeSet<usize>,
    thumbs: Vec<Option<Image>>,
    photos: Rc<VecModel<Photo>>,
    gen: u64,
    workers: usize,
    no_model: bool,
}

thread_local! {
    static ST: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn st<R>(f: impl FnOnce(&mut State) -> R) -> R {
    ST.with(|s| f(s.borrow_mut().as_mut().expect("state")))
}

fn ui_do(w: &Weak<MainWindow>, f: impl FnOnce(&MainWindow) + Send + 'static) {
    let w = w.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = w.upgrade() {
            f(&ui)
        }
    });
}

fn to_image(img: &image::RgbImage) -> Image {
    let buf = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(img.as_raw(), img.width(), img.height());
    Image::from_rgb8(buf)
}

fn verdict_int(v: Verdict) -> i32 {
    match v {
        Verdict::Keep => 0,
        Verdict::Maybe => 1,
        Verdict::Reject => 2,
    }
}

fn label_for(r: i32) -> Option<xmp::Label> {
    match r {
        r if r < 0 => Some(xmp::Label::Red),
        0 => None,
        1 | 2 => Some(xmp::Label::Yellow),
        _ => Some(xmp::Label::Green),
    }
}

fn photo_row(s: &State, i: usize, hidden: usize) -> Photo {
    let a = s.analysis.as_ref().unwrap();
    let f = &a.frames[i];
    let sug = &a.suggestions[i];
    let r = s.ratings[i].unwrap_or(0);
    Photo {
        idx: i as i32,
        name: f.stem.clone().into(),
        thumb: s.thumbs[i].clone().unwrap_or_default(),
        has_thumb: s.thumbs[i].is_some(),
        verdict: verdict_int(sug.verdict),
        rating: r,
        decided: r != 0,
        focus: sug.focus.round() as i32,
        burst_size: a.group_size(i) as i32,
        burst_hidden: hidden as i32,
        best: sug.best_of_burst,
        reasons: sug.reasons.join("; ").into(),
    }
}

/// Rebuilds the grid (after load, stacking or a burst toggle).
fn rebuild(ui: &MainWindow, keep_frame: Option<usize>) {
    let (rows, cur) = st(|s| {
        let Some(a) = s.analysis.as_ref() else { return (Vec::new(), 0) };
        let stack = ui.global::<App>().get_stack();
        let mut shown = Vec::new();
        let mut hidden = Vec::new();
        for i in 0..a.frames.len() {
            let g = a.groups[i];
            let n = a.group_size(i);
            if n > 1 && stack && !s.expanded.contains(&g) {
                let members: Vec<usize> = (0..a.frames.len()).filter(|&j| a.groups[j] == g).collect();
                let rep = members.iter().copied().find(|&j| a.suggestions[j].best_of_burst).unwrap_or(members[0]);
                if i == rep {
                    shown.push(i);
                    hidden.push(n - 1);
                }
            } else {
                shown.push(i);
                hidden.push(0);
            }
        }
        let rows: Vec<Photo> = shown.iter().zip(&hidden).map(|(&i, &h)| photo_row(s, i, h)).collect();
        // Keep the selection on the same frame, or on its burst's representative.
        let cur = keep_frame
            .and_then(|k| shown.iter().position(|&i| i == k).or_else(|| shown.iter().position(|&i| a.groups[i] == a.groups[k])))
            .unwrap_or(0);
        s.shown = shown;
        (rows, cur)
    });
    st(|s| s.photos.set_vec(rows));
    let app = ui.global::<App>();
    app.set_current(cur as i32);
    show_detail(ui, cur);
    update_summary(ui);
}

fn update_summary(ui: &MainWindow) {
    let text = st(|s| {
        let Some(a) = s.analysis.as_ref() else { return String::new() };
        let c = |v: Verdict| a.suggestions.iter().filter(|x| x.verdict == v).count();
        let rated = s.ratings.iter().filter(|r| r.is_some_and(|r| r != 0)).count();
        format!("{} frames · suggested {} keep · {} maybe · {} reject · {} rated in XMP", a.frames.len(), c(Verdict::Keep), c(Verdict::Maybe), c(Verdict::Reject), rated)
    });
    ui.global::<App>().set_summary(text.into());
}

fn show_detail(ui: &MainWindow, row: usize) {
    let app = ui.global::<App>();
    let info = st(|s| {
        let a = s.analysis.as_ref()?;
        let &i = s.shown.get(row)?;
        Some((a.roll.clone(), a.frames[i].clone(), a.suggestions[i].clone(), a.group_size(i), a.groups[i]))
    });
    let Some((roll, f, sug, n, _g)) = info else {
        app.set_detail_title("".into());
        app.set_view_image(Image::default());
        return;
    };
    if let Ok(img) = image::open(preview::view_path(&roll, &f.stem)) {
        let rgb = img.to_rgb8();
        app.set_view_aspect(rgb.width() as f32 / rgb.height().max(1) as f32);
        app.set_view_image(to_image(&rgb));
    } else {
        app.set_view_image(Image::default());
    }
    let m = &f.metrics;
    app.set_tx0(m.tile_rect[0]);
    app.set_ty0(m.tile_rect[1]);
    app.set_tx1(m.tile_rect[2]);
    app.set_ty1(m.tile_rect[3]);
    app.set_has_subject(m.subject.is_some());
    if let Some(sb) = &m.subject {
        app.set_sx0(sb.rect[0].clamp(0.0, 1.0));
        app.set_sy0(sb.rect[1].clamp(0.0, 1.0));
        app.set_sx1(sb.rect[2].clamp(0.0, 1.0));
        app.set_sy1(sb.rect[3].clamp(0.0, 1.0));
    }
    app.set_detail_title(f.name.clone().into());
    app.set_detail_focus(sug.focus);
    let subj = match &m.subject {
        Some(s) if s.judgeable() => format!("subject {} {:.0} ({:.0}% of sharpest, conf {:.2})", s.kind, s.sharp, s.ratio * 100.0, s.conf),
        Some(s) => format!("subject {} in silhouette/shade: judged on the frame", s.kind),
        None => "no subject found: judged on the sharpest area".into(),
    };
    let af = match f.af_confirmed() {
        Some(true) => "AF confirmed",
        Some(false) => "AF NOT confirmed",
        None => "AF unknown",
    };
    app.set_detail_scores(format!("sharpest area {:.0} · {subj}\nhighlights {:.1}% · shadows {:.1}% · {af}", m.tile_max, m.clip_hi, m.clip_lo).into());
    app.set_detail_reasons(sug.reasons.join(" · ").into());
    app.set_detail_exif(format!("{}   {}", f.meta.summary, f.meta.time_text).into());
    app.set_detail_burst(if n > 1 { format!("{}burst of {n}", if sug.best_of_burst { "★ best of " } else { "" }) } else { String::new() }.into());
}

fn refresh_rolls(ui: &MainWindow, current: Option<&Path>) {
    let roots = roll::library_roots();
    ui.global::<App>().set_roots_label(roll::roots_label(&roots).into());
    let rolls = st(|s| {
        s.rolls = roll::list_rolls(&roots);
        s.rolls.clone()
    });
    let rows: Vec<RollRow> = rolls
        .iter()
        .map(|r| RollRow {
            path: r.path.to_string_lossy().into_owned().into(),
            name: r.name.clone().into(),
            sub: format!("{} · {} frames", r.source, r.frames).into(),
            current: current.is_some_and(|c| c == r.path),
        })
        .collect();
    ui.global::<App>().set_rolls(Rc::new(VecModel::from(rows)).into());
}

fn open_roll(ui: &MainWindow, path: PathBuf) {
    let app = ui.global::<App>();
    let (gen, workers, no_model) = st(|s| {
        s.gen += 1;
        s.analysis = None;
        s.shown.clear();
        s.expanded.clear();
        s.photos.set_vec(Vec::new());
        (s.gen, s.workers, s.no_model)
    });
    refresh_rolls(ui, Some(&path));
    app.set_roll_name(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().into());
    app.set_roll_path(roll::photo_dir(&path).to_string_lossy().into_owned().into());
    app.set_busy(true);
    app.set_progress(0.0);
    app.set_summary("".into());
    app.set_status("Reading EXIF…".into());
    show_detail(ui, usize::MAX);
    let w = ui.as_weak();
    std::thread::spawn(move || {
        let det = detector(no_model);
        let cancel = AtomicBool::new(false);
        let w2 = w.clone();
        let a = engine::analyze_roll(&path, workers, det.map(|(d, p)| (d, p.as_path())), &cancel, move |done, total, name| {
            let msg = if name.is_empty() { format!("{done}/{total} cached") } else { format!("Analysing {done}/{total} · {name}") };
            let p = if total > 0 { done as f32 / total as f32 } else { 1.0 };
            ui_do(&w2, move |ui| {
                let app = ui.global::<App>();
                app.set_status(msg.into());
                app.set_progress(p);
            });
        });
        let ratings: Vec<Option<i32>> = a.frames.iter().map(|f| xmp::read_rating(f.rec.primary())).collect();
        let thumbs: Vec<Option<image::RgbImage>> = a.frames.iter().map(|f| image::open(preview::thumb_path(&a.roll, &f.stem)).ok().map(|i| i.to_rgb8())).collect();
        let model = a.model.as_ref().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned());
        let errors = a.frames.iter().filter(|f| f.error.is_some()).count();
        let a = Arc::new(std::sync::Mutex::new(Some(a)));
        ui_do(&w, move |ui| {
            let still_current = st(|s| s.gen == gen);
            if !still_current {
                return;
            }
            let a = a.lock().unwrap().take().unwrap();
            st(|s| {
                s.thumbs = thumbs.iter().map(|t| t.as_ref().map(to_image)).collect();
                s.ratings = ratings;
                s.analysis = Some(a);
            });
            let app = ui.global::<App>();
            app.set_busy(false);
            app.set_progress(1.0);
            let mut status = match model {
                Some(m) => format!("Subject finder: {m} (CPU)."),
                None => "No subject model: focus judged on the sharpest area.".into(),
            };
            if errors > 0 {
                status.push_str(&format!(" {errors} frame(s) could not be read."));
            }
            app.set_status(status.into());
            rebuild(ui, None);
        });
    });
}

fn rate(ui: &MainWindow, row: usize, rating: i32) {
    let res = st(|s| {
        let &i = s.shown.get(row)?;
        let a = s.analysis.as_ref()?;
        let p = a.frames[i].rec.primary().to_path_buf();
        let r = xmp::write_cull_all(&a.frames[i].rec.files(), rating, label_for(rating));
        if r.is_ok() {
            s.ratings[i] = Some(rating);
        }
        Some((i, r, p))
    });
    let Some((i, r, p)) = res else { return };
    if let Err(e) = r {
        ui.global::<App>().set_status(format!("Could not write {}: {e}", xmp::sidecar_path(&p).display()).into());
        return;
    }
    let row_data = st(|s| {
        let hidden = s.photos.row_data(row).map(|p| p.burst_hidden as usize).unwrap_or(0);
        photo_row(s, i, hidden)
    });
    st(|s| s.photos.set_row_data(row, row_data));
    update_summary(ui);
}

fn accept_suggestions(ui: &MainWindow) {
    let out = st(|s| {
        let a = s.analysis.as_ref()?;
        let (mut wrote, mut kept, mut errs) = (0, 0, Vec::new());
        for (i, f) in a.frames.iter().enumerate() {
            if s.ratings[i].is_some_and(|r| r != 0) {
                kept += 1;
                continue;
            }
            let (r, l) = verdict_rating(a.suggestions[i].verdict);
            match xmp::write_cull_all(&f.rec.files(), r, Some(l)) {
                Ok(()) => {
                    s.ratings[i] = Some(r);
                    wrote += 1;
                }
                Err(e) => errs.push(format!("{}: {e}", f.name)),
            }
        }
        let rep = a.roll.join("cull-report.json");
        let rep_res = engine::write_report(a, &s.ratings, &rep);
        Some((wrote, kept, errs, rep, rep_res))
    });
    let Some((wrote, kept, errs, rep, rep_res)) = out else { return };
    let mut msg = format!("Wrote {wrote} sidecars (Keep 3★ green · Maybe 1★ yellow · Reject red); kept {kept} existing ratings.");
    match rep_res {
        Ok(()) => msg.push_str(&format!(" Report: {}", rep.display())),
        Err(e) => msg.push_str(&format!(" Report failed: {e}")),
    }
    if !errs.is_empty() {
        msg.push_str(&format!(" {} errors: {}", errs.len(), errs.join("; ")));
    }
    ui.global::<App>().set_status(msg.into());
    let cur = st(|s| s.shown.get(ui.global::<App>().get_current() as usize).copied());
    rebuild(ui, cur);
}

fn reject_files(s: &State) -> Vec<(usize, Vec<PathBuf>)> {
    let Some(a) = s.analysis.as_ref() else { return Vec::new() };
    a.frames
        .iter()
        .enumerate()
        .filter(|(i, _)| s.ratings[*i] == Some(xmp::REJECTED))
        .map(|(i, f)| {
            let mut v: Vec<PathBuf> = Vec::new();
            for p in f.rec.files() {
                v.push(p.to_path_buf());
                let side = xmp::sidecar_path(p);
                if side.is_file() {
                    v.push(side);
                }
            }
            (i, v)
        })
        .collect()
}

pub fn run(roll_arg: Option<PathBuf>, workers: usize, no_model: bool) {
    let ui = MainWindow::new().expect("window");
    let photos = Rc::new(VecModel::<Photo>::default());
    ui.global::<App>().set_photos(photos.clone().into());
    ST.with(|s| {
        *s.borrow_mut() = Some(State { rolls: Vec::new(), analysis: None, ratings: Vec::new(), shown: Vec::new(), expanded: BTreeSet::new(), thumbs: Vec::new(), photos, gen: 0, workers, no_model })
    });
    let app = ui.global::<App>();

    let w = ui.as_weak();
    app.on_open_roll(move |p| {
        if let Some(ui) = w.upgrade() {
            open_roll(&ui, PathBuf::from(p.as_str()));
        }
    });
    let w = ui.as_weak();
    app.on_select(move |i| {
        if let Some(ui) = w.upgrade() {
            show_detail(&ui, i.max(0) as usize);
        }
    });
    let w = ui.as_weak();
    app.on_rate(move |row, r| {
        if let Some(ui) = w.upgrade() {
            rate(&ui, row.max(0) as usize, r);
        }
    });
    let w = ui.as_weak();
    app.on_toggle_burst(move |row| {
        let Some(ui) = w.upgrade() else { return };
        let frame = st(|s| {
            let &i = s.shown.get(row.max(0) as usize)?;
            let a = s.analysis.as_ref()?;
            if a.group_size(i) < 2 {
                return None;
            }
            let g = a.groups[i];
            if !s.expanded.remove(&g) {
                s.expanded.insert(g);
            }
            Some(i)
        });
        if frame.is_some() {
            rebuild(&ui, frame);
        }
    });
    let w = ui.as_weak();
    app.on_set_stack(move |_| {
        let Some(ui) = w.upgrade() else { return };
        let cur = st(|s| {
            s.expanded.clear();
            s.shown.get(ui.global::<App>().get_current() as usize).copied()
        });
        rebuild(&ui, cur);
    });
    let w = ui.as_weak();
    app.on_accept_suggestions(move || {
        if let Some(ui) = w.upgrade() {
            accept_suggestions(&ui);
        }
    });
    let w = ui.as_weak();
    app.on_ask_trash(move || {
        let Some(ui) = w.upgrade() else { return };
        let v = st(|s| reject_files(s));
        let app = ui.global::<App>();
        if v.is_empty() {
            app.set_status("No frames are rated Reject in XMP yet. Press X on a frame, or Accept suggestions first.".into());
            return;
        }
        let nfiles: usize = v.iter().map(|x| x.1.len()).sum();
        app.set_confirm_text(
            format!(
                "{} frames rated Reject ({nfiles} files: raws, camera JPGs, sidecars) will move to {}. Nothing is deleted: restore them from the file manager's Trash.",
                v.len(),
                trash::trash_dir().display()
            )
            .into(),
        );
        app.set_confirm_open(true);
    });
    let w = ui.as_weak();
    app.on_do_trash(move || {
        let Some(ui) = w.upgrade() else { return };
        let (v, roll) = st(|s| (reject_files(s), s.analysis.as_ref().map(|a| a.roll.clone())));
        let Some(roll) = roll else { return };
        // Report first (it lists the rejects), then move.
        st(|s| {
            if let Some(a) = s.analysis.as_ref() {
                let _ = engine::write_report(a, &s.ratings, &a.roll.join("cull-report.json"));
            }
        });
        let (mut moved, mut errs) = (0, Vec::new());
        for (_, files) in &v {
            for f in files {
                match trash::trash_file(f) {
                    Ok(_) => moved += 1,
                    Err(e) => errs.push(e),
                }
            }
        }
        open_roll(&ui, roll);
        let msg = if errs.is_empty() { format!("Moved {moved} files to the Trash.") } else { format!("Moved {moved} files; {} failed: {}", errs.len(), errs.join("; ")) };
        ui.global::<App>().set_status(msg.into());
    });
    let w = ui.as_weak();
    app.on_rescan(move || {
        if let Some(ui) = w.upgrade() {
            refresh_rolls(&ui, None);
        }
    });

    refresh_rolls(&ui, None);
    let first = roll_arg.or_else(|| st(|s| s.rolls.first().map(|r| r.path.clone())));
    if let Some(p) = first {
        open_roll(&ui, p);
    } else {
        let roots = roll::library_roots();
        let list = roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join(", ");
        app.set_status(format!("No rolls found under {list}. List your photo folders in ~/.config/cpl-culler/library.conf (one per line), or run: culler ROLL").into());
    }
    ui.run().expect("event loop");
}
