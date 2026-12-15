//! Bursts and duplicates. Frames in capture order join the previous frame's
//! group when they follow it within BURST_GAP seconds and still look like the
//! same scene (perceptual hash), or when they are near-identical within a
//! longer DUP_GAP (a re-take of the same thing).

pub const BURST_GAP: f64 = 2.0;
/// dHash Hamming distance (of 64) above which a fast follow-up is a new scene, not the same burst.
pub const BURST_HASH: u32 = 26;
pub const DUP_GAP: f64 = 10.0;
pub const DUP_HASH: u32 = 8;

#[derive(Debug, Clone)]
pub struct FrameKey {
    pub time: Option<f64>,
    pub hash: u64,
}

/// Order in which frames were shot: by time when known, else input order.
pub fn capture_order(keys: &[FrameKey]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..keys.len()).collect();
    idx.sort_by(|&a, &b| match (keys[a].time, keys[b].time) {
        (Some(x), Some(y)) => x.total_cmp(&y).then(a.cmp(&b)),
        _ => a.cmp(&b),
    });
    idx
}

/// Group id per frame (ids are 0.. in capture order; singletons get their own id).
pub fn group(keys: &[FrameKey]) -> Vec<usize> {
    let order = capture_order(keys);
    let mut gid = vec![0usize; keys.len()];
    let mut next = 0usize;
    for (k, &i) in order.iter().enumerate() {
        let joins = k > 0 && {
            let p = order[k - 1];
            match (keys[p].time, keys[i].time) {
                (Some(a), Some(b)) => {
                    let gap = (b - a).abs();
                    let d = crate::analyze::hamming(keys[p].hash, keys[i].hash);
                    (gap <= BURST_GAP && d <= BURST_HASH) || (gap <= DUP_GAP && d <= DUP_HASH)
                }
                _ => false,
            }
        };
        if !joins {
            next += 1;
        }
        gid[i] = next - 1;
    }
    gid
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(t: f64, h: u64) -> FrameKey {
        FrameKey { time: Some(t), hash: h }
    }

    #[test]
    fn bursts_split_on_time_and_scene() {
        let keys = vec![
            k(0.0, 0),
            k(0.3, 0b1),          // burst
            k(0.6, u64::MAX),     // fast, but a different scene
            k(5.0, u64::MAX),     // 4.4 s later, identical: duplicate
            k(30.0, u64::MAX),    // long gap
            FrameKey { time: None, hash: 0 },
        ];
        assert_eq!(group(&keys), vec![0, 0, 1, 1, 2, 3]);
    }

    #[test]
    fn out_of_order_input_uses_time() {
        let keys = vec![k(30.0, 0), k(0.0, 0), k(30.5, 0)];
        let g = group(&keys);
        assert_eq!(g[0], g[2]);
        assert_ne!(g[0], g[1]);
    }
}
