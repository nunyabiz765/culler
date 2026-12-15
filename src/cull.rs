//! Suggested cull: Keep / Maybe / Reject. A technical cull only.
//! Reject = clear technical failure (black or blank frame, nothing sharp
//! anywhere, focus clearly missed the subject, extreme clipping). Everything
//! doubtful is a Maybe with a reason; composition and taste are never judged.

use crate::analyze::{focus_score, Metrics};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Keep,
    Maybe,
    Reject,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Keep => "keep",
            Verdict::Maybe => "maybe",
            Verdict::Reject => "reject",
        }
    }
}

/// Thresholds, on the 1600px working image (|Laplacian| variance units).
pub const BLACK_MEAN: f32 = 6.0;
pub const BLANK_STD: f32 = 4.0;
/// Below this, nothing in the frame is in focus: reject.
pub const NOTHING_SHARP: f32 = 30.0;
/// Below this the whole frame is soft: Maybe (or reject if the camera never confirmed AF).
pub const SOFT: f32 = 110.0;
/// Subject's sharpest patch vs the frame's sharpest tile. Reject only below
/// MISS_RATIO *and* when the subject itself is soft in absolute terms.
pub const MISS_RATIO: f32 = 0.06;
pub const MISS_ABS: f32 = 40.0;
pub const SOFT_RATIO: f32 = 0.25;
/// Detector confidence needed before a subject can cause a reject.
pub const SUBJECT_CONF: f32 = 0.45;
pub const HI_REJECT: f32 = 40.0;
pub const HI_WARN: f32 = 8.0;
pub const LO_REJECT: f32 = 80.0;
pub const LO_WARN: f32 = 40.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Suggestion {
    pub verdict: Verdict,
    /// Why it is a Reject / Maybe (empty for a clean Keep).
    pub reasons: Vec<String>,
    pub best_of_burst: bool,
    pub focus: f32,
}

pub struct Input<'a> {
    pub m: &'a Metrics,
    /// Canon AF: Some(false) = camera reported no point in focus.
    pub af_confirmed: Option<bool>,
    pub group: usize,
}

fn technical(i: &Input) -> (Option<String>, Vec<String>) {
    let m = i.m;
    if m.mean < BLACK_MEAN {
        return (Some("black frame".into()), vec![]);
    }
    if m.std < BLANK_STD {
        return (Some("blank frame (no detail)".into()), vec![]);
    }
    if m.tile_max < NOTHING_SHARP {
        return (Some(format!("nothing in focus anywhere (sharpest region {:.0})", m.tile_max)), vec![]);
    }
    if i.af_confirmed == Some(false) && m.tile_max < SOFT {
        return (Some(format!("camera never confirmed focus and nothing is sharp ({:.0})", m.tile_max)), vec![]);
    }
    if let Some(s) = &m.subject {
        if s.kind != "af-points" && s.judgeable() && s.conf >= SUBJECT_CONF && s.ratio < MISS_RATIO && s.sharp < MISS_ABS && m.tile_max >= SOFT {
            return (Some(format!("focus missed the {}: the frame's sharpest area is {:.0}x sharper", s.kind, 1.0 / s.ratio.max(0.01))), vec![]);
        }
    }
    if m.clip_hi > HI_REJECT {
        return (Some(format!("highlights blown over {:.0}% of the frame", m.clip_hi)), vec![]);
    }
    if m.clip_lo > LO_REJECT {
        return (Some(format!("shadows crushed over {:.0}% of the frame", m.clip_lo)), vec![]);
    }
    let mut warn = Vec::new();
    if m.tile_max < SOFT {
        if m.tile_med > 0.0 && m.tile_max / m.tile_med < 3.0 {
            warn.push("soft everywhere (uniform blur: shake or motion?)".into());
        } else {
            warn.push("soft overall".into());
        }
    }
    if let Some(s) = &m.subject {
        if !s.judgeable() {
            // Silhouette / deep shade: nothing inside the subject to measure; the frame decides.
        } else if s.ratio < SOFT_RATIO && m.tile_max >= SOFT {
            warn.push(format!("{} softer than the sharpest area ({:.0}%)", s.kind, s.ratio * 100.0));
        }
    }
    if i.af_confirmed == Some(false) {
        warn.push("no AF confirmation".into());
    }
    if m.clip_hi > HI_WARN {
        warn.push(format!("highlights clipped {:.0}%", m.clip_hi));
    }
    if m.clip_lo > LO_WARN {
        warn.push(format!("shadows crushed {:.0}%", m.clip_lo));
    }
    (None, warn)
}

pub fn suggest(frames: &[Input]) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = frames
        .iter()
        .map(|i| {
            let (rej, warn) = technical(i);
            match rej {
                Some(r) => Suggestion { verdict: Verdict::Reject, reasons: vec![r], best_of_burst: false, focus: focus_score(i.m) },
                None => Suggestion { verdict: if warn.is_empty() { Verdict::Keep } else { Verdict::Maybe }, reasons: warn, best_of_burst: false, focus: focus_score(i.m) },
            }
        })
        .collect();

    // Best of burst: the sharpest non-reject; the others in the burst become Maybe.
    let ngroups = frames.iter().map(|f| f.group + 1).max().unwrap_or(0);
    for g in 0..ngroups {
        let members: Vec<usize> = (0..frames.len()).filter(|&i| frames[i].group == g).collect();
        if members.len() < 2 {
            continue;
        }
        let best = members.iter().copied().filter(|&i| out[i].verdict != Verdict::Reject).max_by(|&a, &b| out[a].focus.total_cmp(&out[b].focus));
        let Some(best) = best else { continue };
        out[best].best_of_burst = true;
        let n = members.len();
        for &i in &members {
            if i != best && out[i].verdict == Verdict::Keep {
                out[i].verdict = Verdict::Maybe;
                out[i].reasons.push(format!("burst of {n}: not the sharpest"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze::Subject;

    fn m(tile_max: f32) -> Metrics {
        Metrics { mean: 100.0, std: 40.0, tile_max, tile_med: tile_max / 5.0, ..Default::default() }
    }

    #[test]
    fn rules() {
        let black = Metrics { mean: 2.0, ..m(500.0) };
        let mut missed = m(600.0);
        missed.subject = Some(Subject { kind: "bird".into(), conf: 0.8, rect: [0.0; 4], sharp: 18.0, ratio: 0.03, core_range: 20.0 });
        let good = m(600.0);
        let soft = m(60.0);
        let nofocus = m(80.0);
        let f = [
            Input { m: &black, af_confirmed: None, group: 0 },
            Input { m: &missed, af_confirmed: Some(true), group: 1 },
            Input { m: &good, af_confirmed: Some(true), group: 2 },
            Input { m: &soft, af_confirmed: Some(true), group: 3 },
            Input { m: &nofocus, af_confirmed: Some(false), group: 4 },
        ];
        let s = suggest(&f);
        let v: Vec<_> = s.iter().map(|s| s.verdict).collect();
        assert_eq!(v, [Verdict::Reject, Verdict::Reject, Verdict::Keep, Verdict::Maybe, Verdict::Reject]);
        assert!(s[1].reasons[0].contains("missed the bird"));

        // The same numbers on a silhouette (no tone inside the bird) never reject.
        let mut sil = missed.clone();
        sil.subject.as_mut().unwrap().core_range = 3.0;
        let s2 = suggest(&[Input { m: &sil, af_confirmed: Some(true), group: 0 }]);
        assert_eq!(s2[0].verdict, Verdict::Keep);
    }

    #[test]
    fn best_of_burst() {
        let (a, b, c) = (m(300.0), m(900.0), m(10.0));
        let f = [Input { m: &a, af_confirmed: None, group: 0 }, Input { m: &b, af_confirmed: None, group: 0 }, Input { m: &c, af_confirmed: None, group: 0 }];
        let s = suggest(&f);
        assert!(s[1].best_of_burst && s[1].verdict == Verdict::Keep);
        assert_eq!(s[0].verdict, Verdict::Maybe);
        assert_eq!(s[2].verdict, Verdict::Reject);
    }
}
