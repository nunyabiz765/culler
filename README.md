# CPL Culler v0.1

A free, local, Aftershoot-style **technical** first-pass cull for a roll of Canon CR3s:
it finds the subject, flags missed focus, blown or crushed frames and blur, and groups
bursts with a best-of-burst pick. It never makes taste calls and never deletes anything.
Rust + Slint. 100% local: no cloud, no paid API, no network at run time. It writes
darktable XMP sidecars, so darktable and [CPL Darkroom](https://github.com/nunyabiz765/darkroom)
see the cull. From [Center Point Labs](https://centerpointlabs.dev/services/darkroom/).

![Culler](docs/shots/grid.png)

## Download and install (Linux x86_64)

Get `culler-<version>-x86_64-linux.tar.gz` from
[Releases](https://github.com/nunyabiz765/culler/releases/latest), check it against its
`.sha256`, unpack, and run `./install.sh`. It installs `~/.local/bin/culler`, a menu entry
and an icon, then downloads the subject model (YOLOX-Tiny, 20 MB, from Megvii's official
GitHub release) and checks its SHA-256 before keeping it. Without the model the culler
still runs, judging focus on the sharpest area of each frame. The app checks the model's
SHA-256 again every time it loads it. Built on Debian 12, so it runs on glibc 2.35 or newer.
`./uninstall.sh` (in the source tree) removes it again.

**Dependencies.**
- **exiftool** (required): reads the CR3's embedded JPEG and EXIF. Debian/Ubuntu
  `libimage-exiftool-perl`, Fedora `perl-Image-ExifTool`, Arch `perl-image-exiftool`.
- **curl** and **sha256sum**: only for fetching the model at install.
- **darktable** (optional): reads the ratings and colour labels the culler writes.

```
culler [ROLL]                       open the app (on ROLL, or the newest roll)
culler --score ROLL [--json FILE]   headless: print the per-frame table (+ report JSON)
culler --apply ROLL                 headless: suggestions -> XMP for unrated frames + ROLL/cull-report.json
        --workers N (max 4) · --no-model
```

Library: every subfolder (starting with a digit, e.g. `2026-12-14-robin`) of the library
folders, which come from the first of: `$CULLER_LIBRARY` (colon-separated),
`~/.config/cpl-culler/library.conf` (one folder per line, `~` allowed), CPL Darkroom's
`~/.config/cpl-darkroom/sources.conf`, `~/Pictures/r100` + `~/Pictures/rp` if they exist,
else `~/Pictures`. Or open any roll directly: `culler ROLL`. Rolls that keep frames in
`raw/` (with contact sheets beside it) are handled.

## What it measures (per frame)

Input: the CR3's embedded full-size JPEG (`exiftool -b -JpgFromRaw`, falling back to
`-PreviewImage`, then the camera JPG), rotated by the RAW's Orientation (6 = 90° CW, 8 = 90° CCW,
3 = 180°), downscaled to 1600 px. The raw is only ever read.

- **Focus: subject-aware.**
  - *Sharpest region*: variance of |Laplacian| in the sharpest tile (8×8 grid, half-tile stride),
    ported from the author's earlier sharpest-crop script. A whole-frame mean would bury shallow-DOF and
    through-glass frames.
  - *Subject*: YOLOX-Tiny (COCO people and animals) finds the subject, running on the CPU in pure Rust
    via `tract`. Focus is measured on the sharpest small patch in the **core** of the subject box
    (central 40%, which keeps the grass around a bird out).
  - *Ratio* = subject ÷ sharpest region. When something else in the frame is 15-100× sharper than the
    subject, focus landed in front of or behind it.
  - Silhouettes and subjects in deep shade have no tone inside to measure (core p90-p10 < 12). They
    are judged on the frame instead, and the subject never causes a reject.
- **Exposure**: % blown (luma ≥ 250) and % crushed (luma ≤ 4).
- **Soft/motion flag**: sharpest region low. If the sharpest tile is barely sharper than the median
  tile (uniform blur), it is flagged as "shake or motion?".
- **AF confirmation**: Canon `AFPointsInFocus`. "(none)" means the camera never confirmed focus.
  (The AF-point *positions* are not used: on the R100 in Face+Tracking the reported indices don't
  land on the subject. Checked on real frames.)
- **Bursts and duplicates**: frames within 2 s of each other that still look alike (dHash distance
  ≤ 26/64), or near-identical frames (≤ 8) within 10 s. Best of burst = the sharpest non-reject.

## Suggestions (technical only, never taste)

- **Reject**: black or blank frame · nothing sharp anywhere (sharpest region < 30) · no AF
  confirmation *and* nothing sharp · subject clearly missed (ratio < 0.06, subject < 40, the subject
  has tone, detector confidence ≥ 0.45) · > 40% blown · > 80% crushed.
- **Maybe**: soft overall, subject softer than the background (< 25%), clipping warnings, no AF
  confirmation, or a non-best frame in a burst.
- **Keep**: everything else, plus the best of each burst.

## Review UI

A roll list, a badge grid (KEEP / MAYBE / REJECT, focus score, ★ best of burst) with
**bursts stacked** (S toggles; B or a click on the badge opens one burst), and a loupe that draws the
**subject box** (gold) and the **sharpest area** (blue).

Keys: **P** pick (3★) · **X** reject · **1-5** stars · **U/0** clear · arrows · **Space** full
view · **O** boxes on/off.

## What it writes

- Keyboard ratings go straight into the sidecar (as in CPL Darkroom).
- **Accept suggestions** fills in every frame with *no rating yet* (existing ratings always win) and
  writes `ROLL/cull-report.json`.
- Sidecar fields, for both the CR3 and the camera JPG:
  - `xmp:Rating`: Keep 3★, Maybe 1★, Reject −1 (darktable's reject).
  - `darktable:colorlabels`: green / yellow / red. Your blue and purple labels are preserved.
  - `xmp:Label`: the same colour as text.
  - Existing darktable sidecars are edited in place, atomically; nothing else in them changes.
  - darktable 5.6.2 imports this correctly (rejected flag, stars, colour labels), verified in a
    throwaway library.
- **Move rejects to Trash…** (confirmed first): frames rated −1 go to `~/.local/share/Trash`
  (freedesktop `.trashinfo`, restorable). It renames only and never deletes. If the Trash is on
  another filesystem, the move is refused.
- Cache (previews + scores): `~/.cache/cpl-culler/<roll>-<hash>/`, never inside the roll.

## Resource limits

At most 4 worker threads; each holds one decoded image and drops the 24 MP JPEG right after
downscaling. Measured peak RSS: 405 MB on a 118-frame roll (≈1 s/frame wall time with 4 workers).
CPU only; the GPU isn't needed.

## Validation (2026-12-14)

`2026-12-14-robin` (18 frames), against known truth:

| frames | truth | result |
|---|---|---|
| 6974-6976 | junk / bokeh | **Reject**: nothing in focus (sharpest region 16-17; 6975/76 also had no AF confirmation) |
| 6986, 6987, 6988 | missed focus | **Reject**: bird core 2% / 1% / 4% of the sharpest area (the grass behind is sharp) |
| 6991 | keeper | **Keep**: bird 55% of the sharpest area, focus 56 |

Whole-frame tile max alone *cannot* separate these: 6986 scores 400 vs 6991's 444.

On `2026-11-30-drive` (118 frames), there are 3 rejects (6413, 6457, 6508), each confirmed soft at 1:1.
Nick's own 31 hand-rejects from that day (`_rejects/`): 10 are flagged technical failures (blank,
nothing sharp, 83% blown, missed bird). The other 21 are sharp, well-exposed frames he cut for
taste, which this tool deliberately leaves alone.

## Known gaps

- **No eyes-closed / face check.** YOLOX finds people but not eyes. A face-landmark ONNX model
  could run the same way (tract, CPU); that is not built yet.
- The subject finder is COCO (person, bird, cat, dog, horse…). Other subjects (insects, flowers,
  landscapes) fall back to the sharpest region of the frame.
- A burst shot while panning across different backgrounds can split into several groups (the hash
  gate).
- Thresholds were calibrated on two R100 rolls; other bodies and lenses may need tuning
  (`src/cull.rs`).

## Install

```
./install.sh      # from source: builds, installs ~/.local/bin/culler + menu entry + icon, fetches the model (sha256-pinned)
./uninstall.sh    # removes those; photos, sidecars, reports and ~/.cache/cpl-culler stay
```

Building needs Rust (stable), pkg-config and the fontconfig, freetype and xkbcommon
development packages. `tools/build-release.sh OUT` builds the release tarball in a
Debian 12 container (podman).

Screenshots: `docs/shots/` (made with `tools/shotlib.sh`: Xvfb + Slint's software renderer).

## License

© 2026 nicksosa.tech LLC (Center Point Labs), MIT (LICENSE). The YOLOX-Tiny model is
Apache-2.0 (Megvii) and is downloaded, not bundled. Slint, fonts and crates: see NOTICE and,
in release downloads, THIRD-PARTY-LICENSES.txt.
