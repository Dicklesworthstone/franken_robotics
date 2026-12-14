#![deny(unsafe_code)]

//! CLI entry point for `PILOT-HAB-02` (`N19b-07`, `KILL-ADVECT`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use film_tracking_pilot::{
    PROTOCOL_BLAKE3, PROTOCOL_PATH, ParameterBox, blake3_hex, evaluate_box,
    first_differing_grid_tuple, report_to_canonical_json, run_registered_pilot,
};

fn extract_pilot_block(pilots_toml: &str, pilot_id: &str) -> Result<String, String> {
    let needle = format!("id = \"{pilot_id}\"");
    let start = pilots_toml
        .find(&needle)
        .ok_or_else(|| format!("missing {pilot_id} in pilots.toml"))?;
    let rest = &pilots_toml[start..];
    let end = rest.find("\n[[pilot]]").unwrap_or(rest.len());
    Ok(rest[..end].to_owned())
}

fn extract_quoted_field(block: &str, key: &str) -> Result<String, String> {
    let needle = format!("{key} = \"");
    let pos = block
        .find(&needle)
        .ok_or_else(|| format!("missing field `{key}` in PILOT-HAB-02 block"))?;
    let tail = &block[pos + needle.len()..];
    let end = tail
        .find('"')
        .ok_or_else(|| format!("unterminated string for `{key}`"))?;
    Ok(tail[..end].to_owned())
}

fn git_intro_commit(root: &Path, rel_path: &str) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "log",
            "--diff-filter=A",
            "--follow",
            "--format=%H",
            "--",
            rel_path,
        ])
        .output()
        .map_err(|e| format!("failed to run git log for {rel_path}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git log failed for {rel_path}: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let sha = String::from_utf8_lossy(&out.stdout)
        .lines()
        .last()
        .unwrap_or("")
        .trim()
        .to_owned();
    if sha.is_empty() {
        return Err(format!("no introducing commit found for {rel_path}"));
    }
    Ok(sha)
}

fn verify_registered_and_recorded(root: &Path, protocol: &Path) -> Result<String, String> {
    let report = run_registered_pilot(protocol)?;
    if !report.controls_ok {
        return Err("one or more known-answer or planted-box controls failed".to_owned());
    }
    let canonical = report_to_canonical_json(&report);
    let computed_digest = blake3_hex(canonical.as_bytes());
    let expected_receipt_field = format!("blake3:{computed_digest}");

    let register_path = root.join("crates/frob-conformance/registry/pilots.toml");
    let register_text = fs::read_to_string(&register_path)
        .map_err(|e| format!("failed reading {}: {e}", register_path.display()))?;
    let block = extract_pilot_block(&register_text, "PILOT-HAB-02")?;

    let recorded_status = extract_quoted_field(&block, "status")?;
    let recorded_verdict = extract_quoted_field(&block, "verdict")?;
    let recorded_receipt = extract_quoted_field(&block, "receipt")?;
    let recorded_proto_b3 = extract_quoted_field(&block, "protocol_blake3")?;

    let expected_proto_b3 = format!("blake3:{PROTOCOL_BLAKE3}");
    if recorded_proto_b3 != expected_proto_b3 {
        return Err(format!(
            "protocol_blake3 mismatch in pilots.toml: recorded {recorded_proto_b3}, expected {expected_proto_b3}"
        ));
    }
    if recorded_status != report.verdict || recorded_verdict != report.verdict {
        return Err(format!(
            "verdict mismatch: recomputed {}, pilots.toml status={}, verdict={}",
            report.verdict, recorded_status, recorded_verdict
        ));
    }
    if recorded_receipt != expected_receipt_field {
        return Err(format!(
            "receipt digest mismatch: pilots.toml has {recorded_receipt}, recomputed {expected_receipt_field}"
        ));
    }

    let receipt_rel = format!("receipts/pilots/{computed_digest}.json");
    let receipt_abs = root.join(&receipt_rel);
    let committed = fs::read_to_string(&receipt_abs)
        .map_err(|e| format!("missing committed receipt {}: {e}", receipt_abs.display()))?;
    if committed != canonical {
        let diff = first_differing_grid_tuple(&committed, &canonical)
            .unwrap_or_else(|| "non-grid metadata bytes differ".to_owned());
        return Err(format!(
            "committed receipt bytes differ from replay: {diff}"
        ));
    }

    // Verify historical registration commit strictly precedes receipt commit (when receipt is committed).
    let frozen_sha = git_intro_commit(root, PROTOCOL_PATH)?;
    let scored_sha = git_intro_commit(root, &receipt_rel)?;
    if frozen_sha == scored_sha {
        return Err(format!(
            "registration and result share the same commit {frozen_sha}; registration must precede result"
        ));
    }
    let anc = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["merge-base", "--is-ancestor", &frozen_sha, &scored_sha])
        .status()
        .map_err(|e| format!("failed to run git merge-base: {e}"))?;
    if !anc.success() {
        return Err(format!(
            "registration commit {frozen_sha} is not an ancestor of result commit {scored_sha}"
        ));
    }

    Ok(format!(
        "{{\"frozen_commit\":\"{frozen_sha}\",\"protocol_blake3\":\"{expected_proto_b3}\",\"receipt\":\"{expected_receipt_field}\",\"scored_commit\":\"{scored_sha}\",\"verdict\":\"{}\"}}\n",
        report.verdict
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut protocol = PathBuf::from(PROTOCOL_PATH);
    let mut out_json: Option<PathBuf> = None;
    let mut planted: Option<String> = None;
    let mut verify_mode = false;
    let mut repo_root = PathBuf::from(".");

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--protocol" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("film_tracking_pilot: --protocol requires a path");
                    return ExitCode::from(3);
                }
                protocol = PathBuf::from(&args[i]);
            }
            "--out-json" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("film_tracking_pilot: --out-json requires a path");
                    return ExitCode::from(3);
                }
                out_json = Some(PathBuf::from(&args[i]));
            }
            "--planted" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("film_tracking_pilot: --planted requires negative|positive");
                    return ExitCode::from(3);
                }
                planted = Some(args[i].clone());
            }
            "--verify" => {
                verify_mode = true;
            }
            "--root" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("film_tracking_pilot: --root requires a directory");
                    return ExitCode::from(3);
                }
                repo_root = PathBuf::from(&args[i]);
            }
            other => {
                eprintln!("film_tracking_pilot: unknown argument `{other}`");
                return ExitCode::from(3);
            }
        }
        i += 1;
    }

    if verify_mode {
        match verify_registered_and_recorded(&repo_root, &protocol) {
            Ok(out) => {
                print!("{out}");
                return ExitCode::SUCCESS;
            }
            Err(e) => {
                eprintln!("film_tracking_pilot --verify failed: {e}");
                return ExitCode::from(2);
            }
        }
    }

    if let Some(mode) = planted {
        let pbox = match mode.as_str() {
            "negative" => ParameterBox::planted_no_tracking(),
            "positive" => ParameterBox::planted_positive_worked(),
            other => {
                eprintln!("film_tracking_pilot: unknown --planted mode `{other}`");
                return ExitCode::from(3);
            }
        };
        match evaluate_box(&pbox) {
            Ok(s) => {
                println!(
                    "{{\"box\":{:?},\"max_revolutions\":{},\"share_at_least_one\":{:.6},\"verdict\":{:?}}}",
                    s.name, s.max_revolutions, s.share_at_least_one, s.verdict
                );
                return ExitCode::SUCCESS;
            }
            Err(e) => {
                eprintln!("film_tracking_pilot: {e}");
                return ExitCode::from(3);
            }
        }
    }

    let report = match run_registered_pilot(&protocol) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("film_tracking_pilot: {e}");
            return ExitCode::from(3);
        }
    };

    if !report.controls_ok {
        eprintln!(
            "film_tracking_pilot: control failed (worked_ok={}, neg={}, pos={})",
            report.worked_ok, report.ctrl_negative.verdict, report.ctrl_positive.verdict
        );
        return ExitCode::from(2);
    }

    let json = report_to_canonical_json(&report);
    if let Some(path) = out_json {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = fs::create_dir_all(parent)
        {
            eprintln!("film_tracking_pilot: failed creating output dir: {e}");
            return ExitCode::from(3);
        }
        if let Err(e) = fs::write(&path, json.as_bytes()) {
            eprintln!(
                "film_tracking_pilot: failed writing {}: {e}",
                path.display()
            );
            return ExitCode::from(3);
        }
    }
    print!("{json}");
    ExitCode::SUCCESS
}
