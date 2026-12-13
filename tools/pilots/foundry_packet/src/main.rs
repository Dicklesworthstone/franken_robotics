#![deny(unsafe_code)]

//! CLI entry point for `PILOT-FOUNDRY-02` (`N31b-09`).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use foundry_packet_pilot::{execute_pilot_export, report_to_json, write_millimetre_control_stl};

fn usage() -> ! {
    eprintln!(
        "usage: foundry_packet_pilot --protocol <path> --packet-dir <dir> [--out-json <path>] [--emit-mm-stl <path>]"
    );
    std::process::exit(2);
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut protocol: Option<PathBuf> = None;
    let mut packet_dir: Option<PathBuf> = None;
    let mut out_json: Option<PathBuf> = None;
    let mut emit_mm_stl: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--protocol" => {
                i += 1;
                protocol = args.get(i).map(PathBuf::from);
            }
            "--packet-dir" => {
                i += 1;
                packet_dir = args.get(i).map(PathBuf::from);
            }
            "--out-json" => {
                i += 1;
                out_json = args.get(i).map(PathBuf::from);
            }
            "--emit-mm-stl" => {
                i += 1;
                emit_mm_stl = args.get(i).map(PathBuf::from);
            }
            "--help" | "-h" => usage(),
            other => {
                eprintln!("unknown argument: {other}");
                usage();
            }
        }
        i += 1;
    }

    if let Some(mm_path) = emit_mm_stl {
        if protocol.is_none() && packet_dir.is_none() {
            match write_millimetre_control_stl(&mm_path) {
                Ok(hash) => {
                    println!("{{\"mm_stl_blake3\":\"{hash}\"}}");
                    return ExitCode::SUCCESS;
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(1);
                }
            }
        } else if let Err(e) = write_millimetre_control_stl(&mm_path) {
            eprintln!("error: {e}");
            return ExitCode::from(1);
        }
    }

    let Some(protocol_path) = protocol else {
        usage();
    };
    let Some(packet_path) = packet_dir else {
        usage();
    };

    match execute_pilot_export(&protocol_path, &packet_path) {
        Ok(report) => {
            let json = report_to_json(&report);
            if let Some(out) = out_json {
                if let Some(parent) = out.parent()
                    && !parent.as_os_str().is_empty()
                    && let Err(e) = fs::create_dir_all(parent)
                {
                    eprintln!("error creating parent dir for {}: {e}", out.display());
                    return ExitCode::from(1);
                }
                if let Err(e) = fs::write(&out, format!("{json}\n")) {
                    eprintln!("error writing {}: {e}", out.display());
                    return ExitCode::from(1);
                }
            }
            println!("{json}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::from(1)
        }
    }
}
