#![deny(unsafe_code)]

//! Standalone CLI entrypoint for `docking_exact` (`BD-041`, `N41-24`).
//!
//! Usage:
//!   docking_exact [--constants <path>] [--plant nonstrict]

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut constants_path: Option<PathBuf> = None;
    let mut plant_nonstrict = false;

    let mut idx = 0usize;
    while idx < args.len() {
        match args[idx].as_str() {
            "--constants" => {
                idx += 1;
                let Some(p) = args.get(idx) else {
                    eprintln!("docking_exact: --constants requires a path");
                    return ExitCode::from(3);
                };
                constants_path = Some(PathBuf::from(p));
            }
            "--plant" => {
                idx += 1;
                match args.get(idx).map(String::as_str) {
                    Some("nonstrict") => plant_nonstrict = true,
                    Some(other) => {
                        eprintln!("docking_exact: unknown plant `{other}`");
                        return ExitCode::from(3);
                    }
                    None => {
                        eprintln!("docking_exact: --plant requires a name");
                        return ExitCode::from(3);
                    }
                }
            }
            other => {
                eprintln!("docking_exact: unknown argument `{other}`");
                return ExitCode::from(3);
            }
        }
        idx += 1;
    }

    let path = constants_path.unwrap_or_else(|| {
        docking_exact::default_repo_root().join(docking_exact::DEFAULT_CART_CONSTANTS_PATH)
    });

    let mut report = match docking_exact::run_all(&path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("docking_exact: {e}");
            return ExitCode::from(101);
        }
    };

    if plant_nonstrict {
        report.grid = docking_exact::classify_grid_with_strictness(false);
    }

    print!("{}", docking_exact::render_json(&report));

    if report.grid.cells != 561
        || report.grid.admitted != 344
        || report.grid.excluded != 217
        || report.grid.boundary_cells.len() != 9
        || report.late_packet_excluded != 561
        || report.nonstrict_changed_cells != 9
    {
        eprintln!(
            "nonstrict: grid count violation cells={} admitted={} excluded={} boundary={} (expected 561, 344, 217, 9)",
            report.grid.cells,
            report.grid.admitted,
            report.grid.excluded,
            report.grid.boundary_cells.len()
        );
        return ExitCode::from(101);
    }

    ExitCode::SUCCESS
}
