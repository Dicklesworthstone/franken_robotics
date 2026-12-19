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

fn extract_ledger_seqs(block: &str) -> Result<(String, String), String> {
    let (header, result_sec) = block
        .split_once("[[pilot.result]]")
        .ok_or_else(|| "missing [[pilot.result]] section in PILOT-HAB-02 block".to_owned())?;
    let proto_line = header
        .lines()
        .find(|line| line.trim_start().starts_with("protocol ="))
        .ok_or_else(|| "missing `protocol =` line in PILOT-HAB-02 block".to_owned())?;
    let proto_seq = extract_quoted_field(proto_line, "ledger_seq")?;
    let result_seq = extract_quoted_field(result_sec, "ledger_seq")?;
    let p_num: u64 = proto_seq
        .parse()
        .map_err(|e| format!("invalid protocol ledger_seq `{proto_seq}`: {e}"))?;
    let r_num: u64 = result_seq
        .parse()
        .map_err(|e| format!("invalid result ledger_seq `{result_seq}`: {e}"))?;
    if p_num >= r_num {
        return Err(format!(
            "registration protocol ledger_seq `{proto_seq}` must strictly precede result ledger_seq `{result_seq}`"
        ));
    }
    Ok((proto_seq, result_seq))
}

fn is_git_checkout_root(root: &Path) -> bool {
    let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--show-toplevel"])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let toplevel = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if toplevel.is_empty() {
        return false;
    }
    match (Path::new(&toplevel).canonicalize(), root.canonicalize()) {
        (Ok(top), Ok(r)) => top == r,
        _ => false,
    }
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

    let (proto_seq, result_seq) = extract_ledger_seqs(&block)?;

    // Verify historical registration commit strictly precedes receipt commit when `root`
    // is a real git checkout; in a clean git-archive export (no `.git` at `root`), enforce
    // strict `protocol.ledger_seq < result.ledger_seq` ordering and report the archive mode.
    if is_git_checkout_root(root) {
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

        return Ok(format!(
            "{{\"commit_order_source\":\"git_ancestry\",\"frozen_commit\":\"{frozen_sha}\",\"protocol_blake3\":\"{expected_proto_b3}\",\"protocol_ledger_seq\":\"{proto_seq}\",\"receipt\":\"{expected_receipt_field}\",\"result_ledger_seq\":\"{result_seq}\",\"scored_commit\":\"{scored_sha}\",\"verdict\":\"{}\"}}\n",
            report.verdict
        ));
    }

    Ok(format!(
        "{{\"commit_order_source\":\"ledger_seq_only_no_git\",\"protocol_blake3\":\"{expected_proto_b3}\",\"protocol_ledger_seq\":\"{proto_seq}\",\"receipt\":\"{expected_receipt_field}\",\"result_ledger_seq\":\"{result_seq}\",\"verdict\":\"{}\"}}\n",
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .expect("workspace root")
    }

    fn scratch_archive(tag: &str) -> (PathBuf, String) {
        let root = repo_root();
        let report = run_registered_pilot(&root.join(PROTOCOL_PATH)).expect("run pilot");
        let canonical = report_to_canonical_json(&report);
        let digest = blake3_hex(canonical.as_bytes());
        let receipt_rel = format!("receipts/pilots/{digest}.json");

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dst = env::temp_dir().join(format!(
            "frob_n19b07_verify_{tag}_{}_{seq}_{nanos}",
            std::process::id()
        ));
        for rel in [
            "crates/frob-conformance/registry/pilots.toml",
            PROTOCOL_PATH,
            receipt_rel.as_str(),
        ] {
            let to = dst.join(rel);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(root.join(rel), &to).expect("copy archive fixture");
        }
        (dst, receipt_rel)
    }

    #[test]
    fn verify_succeeds_in_non_git_archive_tree() {
        let (archive, _receipt_rel) = scratch_archive("clean");
        assert!(!is_git_checkout_root(&archive));
        let out = verify_registered_and_recorded(&archive, &archive.join(PROTOCOL_PATH))
            .expect("verify must succeed in non-git archive export");
        assert!(out.contains("\"commit_order_source\":\"ledger_seq_only_no_git\""));
        assert!(out.contains("\"protocol_ledger_seq\":\"0001\""));
        assert!(out.contains("\"result_ledger_seq\":\"0002\""));
        assert!(out.contains("\"verdict\":\"falsifier-rejected\""));
    }

    #[test]
    fn verify_rejects_non_increasing_ledger_seq_without_git() {
        let (archive, _receipt_rel) = scratch_archive("bad_seq");
        let pilots_path = archive.join("crates/frob-conformance/registry/pilots.toml");
        let raw = fs::read_to_string(&pilots_path).expect("read pilots.toml");
        let start = raw.find("id = \"PILOT-HAB-02\"").expect("PILOT-HAB-02");
        let res_pos = raw[start..].find("[[pilot.result]]").expect("result") + start;
        let seq_pos = raw[res_pos..]
            .find("ledger_seq = \"0002\"")
            .expect("result ledger_seq")
            + res_pos;
        let mut mutated = String::with_capacity(raw.len());
        mutated.push_str(&raw[..seq_pos]);
        mutated.push_str("ledger_seq = \"0001\"");
        mutated.push_str(&raw[seq_pos + "ledger_seq = \"0002\"".len()..]);
        fs::write(&pilots_path, mutated).expect("write mutated pilots.toml");

        let err = verify_registered_and_recorded(&archive, &archive.join(PROTOCOL_PATH))
            .expect_err("non-increasing ledger_seq must fail closed");
        assert!(err.contains("ledger_seq"), "unexpected error: {err}");
    }

    #[test]
    fn verify_rejects_tampered_receipt_in_non_git_archive() {
        let (archive, receipt_rel) = scratch_archive("tampered_receipt");
        let receipt_path = archive.join(&receipt_rel);
        let mut bytes = fs::read(&receipt_path).expect("read receipt");
        bytes.push(b' ');
        fs::write(&receipt_path, bytes).expect("write tampered receipt");

        let err = verify_registered_and_recorded(&archive, &archive.join(PROTOCOL_PATH))
            .expect_err("tampered receipt must fail closed");
        assert!(err.contains("differ"), "unexpected error: {err}");
    }

    #[test]
    fn verify_checks_git_ancestry_when_root_is_git_repo() {
        let root = repo_root();
        if is_git_checkout_root(&root) {
            let out = verify_registered_and_recorded(&root, &root.join(PROTOCOL_PATH))
                .expect("verify must pass on real git checkout");
            assert!(out.contains("\"commit_order_source\":\"git_ancestry\""));
            assert!(out.contains("\"verdict\":\"falsifier-rejected\""));
        }
    }
}
