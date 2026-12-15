//! EXIF for a whole roll in batched exiftool runs: orientation, capture time,
//! exposure summary and Canon's AF geometry (which AF points confirmed focus,
//! and where they sit in the frame).

use crate::roll::PhotoRec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::process::Command;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Meta {
    /// EXIF orientation of the primary file (1, 3, 6, 8...).
    pub orientation: u32,
    /// Capture time as seconds since an arbitrary epoch (sub-second precision), if known.
    pub time: Option<f64>,
    pub time_text: String,
    pub iso: Option<u32>,
    pub summary: String,
    /// Canon AF: `Some(vec![])` = the camera reported no point in focus;
    /// `None` = the file has no AF record.
    pub af_in_focus: Option<Vec<AfBox>>,
}

/// One AF area, as fractions of the (unrotated) sensor frame: centre x/y, width/height.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct AfBox {
    pub cx: f32,
    pub cy: f32,
    pub w: f32,
    pub h: f32,
}

// `#` = numeric value for that tag. AFPointsInFocus stays print-converted
// ("66,67,68,69" / "(none)"); its raw form is a bitmask.
const TAGS: [&str; 15] = [
    "-Orientation#",
    "-SubSecDateTimeOriginal",
    "-DateTimeOriginal",
    "-ISO#",
    "-ExposureTime#",
    "-FNumber#",
    "-FocalLength#",
    "-AFPointsInFocus",
    "-AFImageWidth#",
    "-AFImageHeight#",
    "-AFAreaXPositions#",
    "-AFAreaYPositions#",
    "-AFAreaWidths#",
    "-AFAreaHeights#",
    "-FileModifyDate",
];

pub fn read_meta(recs: &[PhotoRec]) -> BTreeMap<String, Meta> {
    let mut out = BTreeMap::new();
    for chunk in recs.chunks(150) {
        let mut cmd = Command::new("exiftool");
        cmd.args(["-j", "-q", "-q"]).args(TAGS);
        for r in chunk {
            cmd.arg(r.primary());
        }
        let Ok(o) = cmd.output() else { continue };
        let Ok(v) = serde_json::from_slice::<Vec<serde_json::Value>>(&o.stdout) else { continue };
        for j in &v {
            // Match by SourceFile, so a file exiftool skipped doesn't shift the rest.
            let src = j.get("SourceFile").and_then(|s| s.as_str()).unwrap_or("");
            if let Some(r) = chunk.iter().find(|r| r.primary().to_string_lossy() == src) {
                out.insert(r.stem.clone(), meta_from_json(j));
            }
        }
    }
    out
}

fn nums(j: &serde_json::Value, k: &str) -> Vec<f64> {
    match j.get(k) {
        Some(serde_json::Value::String(s)) => s.split([' ', ',']).filter_map(|t| t.trim().parse().ok()).collect(),
        Some(serde_json::Value::Number(n)) => n.as_f64().into_iter().collect(),
        _ => Vec::new(),
    }
}

/// "2026:12:14 09:11:17.44-06:00" -> seconds (timezone ignored: a roll shares one).
pub fn parse_exif_time(s: &str) -> Option<f64> {
    let s = s.trim();
    let (date, rest) = s.split_once(' ')?;
    let d: Vec<i64> = date.split(':').filter_map(|x| x.parse().ok()).collect();
    if d.len() != 3 {
        return None;
    }
    let clock = rest.split(['+', '-', 'Z']).next()?;
    let mut parts = clock.split(':');
    let hh: f64 = parts.next()?.parse().ok()?;
    let mm: f64 = parts.next()?.parse().ok()?;
    let ss: f64 = parts.next().unwrap_or("0").parse().ok()?;
    let day = chrono::NaiveDate::from_ymd_opt(d[0] as i32, d[1] as u32, d[2] as u32)?;
    let days = day.signed_duration_since(chrono::NaiveDate::from_ymd_opt(2000, 1, 1)?).num_days() as f64;
    Some(days * 86400.0 + hh * 3600.0 + mm * 60.0 + ss)
}

pub fn meta_from_json(j: &serde_json::Value) -> Meta {
    let f = |k: &str| j.get(k).and_then(|x| x.as_f64());
    let mut parts = Vec::new();
    if let Some(t) = f("ExposureTime") {
        parts.push(if t > 0.0 && t < 0.5 { format!("1/{}s", (1.0 / t).round()) } else { format!("{t}s") });
    }
    if let Some(a) = f("FNumber") {
        parts.push(format!("f/{a}"));
    }
    if let Some(i) = f("ISO") {
        parts.push(format!("ISO {i}"));
    }
    if let Some(l) = f("FocalLength") {
        parts.push(format!("{}mm", l.round()));
    }
    let ts = |k: &str| j.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let time_text = ts("SubSecDateTimeOriginal").or_else(|| ts("DateTimeOriginal")).or_else(|| ts("FileModifyDate")).unwrap_or_default();
    let time = parse_exif_time(&time_text);

    let af_in_focus = match j.get("AFPointsInFocus") {
        None => None,
        Some(v) => {
            let idx: Vec<usize> = match v {
                serde_json::Value::String(s) => s.split(',').filter_map(|t| t.trim().parse().ok()).collect(),
                serde_json::Value::Number(n) => n.as_u64().map(|x| x as usize).into_iter().collect(),
                _ => Vec::new(),
            };
            let (iw, ih) = (f("AFImageWidth").unwrap_or(0.0), f("AFImageHeight").unwrap_or(0.0));
            let (xs, ys, ws, hs) = (nums(j, "AFAreaXPositions"), nums(j, "AFAreaYPositions"), nums(j, "AFAreaWidths"), nums(j, "AFAreaHeights"));
            let boxes = if iw > 0.0 && ih > 0.0 {
                idx.iter()
                    .filter(|&&i| i < xs.len() && i < ys.len() && i < ws.len() && i < hs.len() && ws[i] > 0.0)
                    .map(|&i| AfBox {
                        // Canon AF coordinates: origin at the frame centre, y positive up.
                        cx: ((iw / 2.0 + xs[i]) / iw) as f32,
                        cy: ((ih / 2.0 - ys[i]) / ih) as f32,
                        w: (ws[i] / iw) as f32,
                        h: (hs[i] / ih) as f32,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            // Points listed but no geometry: still "focus confirmed" (non-empty marker box).
            if boxes.is_empty() && !idx.is_empty() {
                Some(vec![AfBox { cx: 0.5, cy: 0.5, w: 0.0, h: 0.0 }])
            } else {
                Some(boxes)
            }
        }
    };
    Meta { orientation: f("Orientation").unwrap_or(1.0) as u32, time, time_text, iso: f("ISO").map(|i| i as u32), summary: parts.join(" · "), af_in_focus }
}

/// An AF box (sensor fractions) mapped through the EXIF orientation into upright-image fractions.
pub fn orient_box(b: AfBox, o: u32) -> AfBox {
    match o {
        3 => AfBox { cx: 1.0 - b.cx, cy: 1.0 - b.cy, ..b },
        6 => AfBox { cx: 1.0 - b.cy, cy: b.cx, w: b.h, h: b.w },
        8 => AfBox { cx: b.cy, cy: 1.0 - b.cx, w: b.h, h: b.w },
        _ => b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        let a = parse_exif_time("2026:12:14 09:11:17.44-06:00").unwrap();
        let b = parse_exif_time("2026:12:14 09:11:17.83-06:00").unwrap();
        assert!((b - a - 0.39).abs() < 1e-6);
        let c = parse_exif_time("2026:12:15 00:00:00").unwrap();
        assert!(c > b);
        assert!(parse_exif_time("garbage").is_none());
    }

    #[test]
    fn canon_af_record() {
        let j = serde_json::json!({
            "Orientation": 1, "ISO": 1600, "SubSecDateTimeOriginal": "2026:12:14 09:11:17.44-06:00",
            "AFPointsInFocus": "1,2", "AFImageWidth": 6000, "AFImageHeight": 4000,
            "AFAreaXPositions": "-1950 0 1950", "AFAreaYPositions": "1365 0 -1364",
            "AFAreaWidths": "360 360 360", "AFAreaHeights": "300 300 300"
        });
        let m = meta_from_json(&j);
        let af = m.af_in_focus.unwrap();
        assert_eq!(af.len(), 2);
        assert!((af[0].cx - 0.5).abs() < 1e-6 && (af[0].cy - 0.5).abs() < 1e-6);
        assert!(af[1].cx > 0.8 && af[1].cy > 0.8, "{:?}", af[1]);

        let none = meta_from_json(&serde_json::json!({"AFPointsInFocus": "(none)", "AFImageWidth": 6000, "AFImageHeight": 4000}));
        assert_eq!(none.af_in_focus, Some(vec![]));
        assert_eq!(meta_from_json(&serde_json::json!({})).af_in_focus, None);
    }

    #[test]
    fn af_box_rotation() {
        let b = AfBox { cx: 0.9, cy: 0.2, w: 0.1, h: 0.05 };
        let r = orient_box(b, 6);
        assert!((r.cx - 0.8).abs() < 1e-6 && (r.cy - 0.9).abs() < 1e-6 && r.w == 0.05);
        assert_eq!(orient_box(b, 1), b);
    }
}
