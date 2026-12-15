mod cli;
mod gui;

const HELP: &str = "\
CPL Culler v0.1: local technical cull for a roll of Canon CR3s (focus, exposure, bursts)

USAGE
  culler [ROLL]                         open the app (on ROLL, or the newest roll)
  culler --score ROLL [--json FILE]     analyse headless: print the table (and write the report JSON)
  culler --apply ROLL                   write suggestions to XMP for frames with no rating yet,
                                        plus ROLL/cull-report.json
  options: --workers N (max 4) · --no-model (skip subject detection)

Library: $CULLER_LIBRARY (colon-separated), else ~/.config/cpl-culler/library.conf
(one folder per line), else CPL Darkroom's sources.conf, else ~/Pictures/r100 and
~/Pictures/rp if they exist, else ~/Pictures. Every subfolder of a library folder is a roll.
Cache: ~/.cache/cpl-culler (or $CULLER_CACHE). Raws are never written.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("culler {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{HELP}");
        return;
    }
    let flag = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let workers = flag("--workers").and_then(|s| s.parse().ok()).unwrap_or(culler::engine::MAX_WORKERS);
    let no_model = args.iter().any(|a| a == "--no-model");

    if let Some(roll) = flag("--score") {
        let a = cli::analyze(std::path::Path::new(&roll), workers, no_model, false);
        cli::print_table(&a);
        if let Some(out) = flag("--json") {
            let ratings: Vec<Option<i32>> = a.frames.iter().map(|f| culler::xmp::read_rating(f.rec.primary())).collect();
            if let Err(e) = culler::engine::write_report(&a, &ratings, std::path::Path::new(&out)) {
                eprintln!("{out}: {e}");
                std::process::exit(1);
            }
            eprintln!("report: {out}");
        }
        return;
    }
    if let Some(roll) = flag("--apply") {
        let roll = std::path::PathBuf::from(roll);
        let a = cli::analyze(&roll, workers, no_model, false);
        let (w, skip, ratings) = cli::apply(&a);
        let rep = roll.join("cull-report.json");
        if let Err(e) = culler::engine::write_report(&a, &ratings, &rep) {
            eprintln!("{}: {e}", rep.display());
        }
        println!("wrote {w} sidecars, kept {skip} existing ratings; report {}", rep.display());
        return;
    }
    gui::run(args.iter().find(|a| !a.starts_with("--")).map(std::path::PathBuf::from), workers, no_model);
}
