//! CPL Culler: a local, technical first-pass cull for a roll of Canon CR3s.
//!
//! Per frame: subject-aware focus (sharpest region of the detected subject vs
//! the sharpest region of the frame), exposure clipping, a soft/shake flag,
//! burst grouping (capture time + perceptual hash) with a best-of-burst pick,
//! and a Keep / Maybe / Reject suggestion. Rejects are only for clear
//! technical failure; nothing here judges a picture artistically.
//!
//! Rules: raws are never opened for writing; ratings go to darktable XMP
//! sidecars; "delete" means the freedesktop Trash, never unlink; nothing goes
//! to the network.

pub mod analyze;
pub mod cull;
pub mod detect;
pub mod engine;
pub mod group;
pub mod meta;
pub mod preview;
pub mod roll;
pub mod trash;
pub mod xmp;

pub fn home() -> std::path::PathBuf {
    std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| "/tmp".into())
}
