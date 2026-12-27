#![forbid(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! End-to-end helper exercising `frob-arena`'s `Tested`-claim doorway against a real
//! Chronicle `FsqliteLedger` (`RC2-06`).
//!
//! It runs no episode again, so no claim of it is above `Estimated`.
//!
//! Subcommands:
//! - `claim --ledger <path> --run <run_id> [--verify-ledger <path>] [--battery <name>]`
//! - `tamper --src <path> --dst <path> --run <run_id> --mode <verdict|trace-digest|design-id|unfinished> [--world <n>]`
//! - `record-invented --ledger <path> --design <name> --controller <id> --task <name> --worlds <n> --seed <u64>`:
//!   rows as a forger would write them. They call themselves a referee run, and nothing ran.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use frob_arena::registry::SplitPartition;
use frob_arena::runner::{RunId, issue_tested_scorecard_claim};
use frob_chronicle::m0::{self, TableId};
use frob_chronicle::run_source::{ChronicleRunSource, load_recorded_scorecard};
use frob_core::evidence::{ConditionFlag, DetClass, FlagSet, TierMeet};
use frob_core::id::hash_blob;
use frob_core::json::{self, Limits};

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn flag_val(args: &[String], name: &str) -> Result<String, String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            return args
                .get(i + 1)
                .cloned()
                .ok_or_else(|| format!("missing value for {name}"));
        }
        i += 1;
    }
    Err(format!("missing required flag {name}"))
}

fn opt_flag(args: &[String], name: &str) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            return args.get(i + 1).cloned();
        }
        i += 1;
    }
    None
}

fn cmd_claim(args: &[String]) -> Result<ExitCode, String> {
    let ledger_path = PathBuf::from(flag_val(args, "--ledger")?);
    let verify_path = opt_flag(args, "--verify-ledger")
        .map(PathBuf::from)
        .unwrap_or_else(|| ledger_path.clone());
    let run_raw = flag_val(args, "--run")?;
    let battery = opt_flag(args, "--battery").unwrap_or_else(|| "rc2-06-e2e".to_owned());
    let run_id = RunId::new(&run_raw).ok_or_else(|| format!("invalid run id `{run_raw}`"))?;

    let load_ledger = m0::open(&ledger_path).map_err(|e| format!("open ledger: {e}"))?;
    let recorded = load_recorded_scorecard(
        &load_ledger,
        &battery,
        &run_id,
        SplitPartition::ConfirmHeldOut,
        false,
    )
    .map_err(|e| format!("load recorded scorecard: {e}"))?;

    let design_id = recorded.design_id().to_owned();
    let controller_id = recorded.controller_id().to_owned();
    let trace_digests: Vec<String> = recorded
        .recorded_episodes()
        .map(|(_, _, ep)| ep.trace_digest.to_hex())
        .collect();

    let verify_ledger = if verify_path == ledger_path {
        load_ledger
    } else {
        drop(load_ledger);
        m0::open(&verify_path).map_err(|e| format!("open verify ledger: {e}"))?
    };

    let source = ChronicleRunSource::new(&verify_ledger);
    match issue_tested_scorecard_claim(
        recorded,
        &source,
        None,
        TierMeet::Referee,
        DetClass::D0Exact,
        FlagSet::new(),
    ) {
        Ok(verdict) => {
            let origin_synthetic = verdict
                .claim
                .conditions()
                .contains(ConditionFlag::OriginSynthetic);
            let digests_json: Vec<String> = trace_digests.iter().map(|d| json_escape(d)).collect();
            println!(
                "{{\"ok\":true,\"run_id\":{},\"design_id\":{},\"controller_id\":{},\"episodes\":{},\"passed\":{},\"claim_class\":{},\"origin_synthetic\":{},\"claim_digest\":{},\"trace_digests\":[{}]}}",
                json_escape(run_id.as_str()),
                json_escape(&design_id),
                json_escape(&controller_id),
                verdict.scorecard.total_episodes,
                verdict.scorecard.total_passed,
                json_escape(verdict.claim.class().as_str()),
                origin_synthetic,
                json_escape(&verdict.claim.weakest().digest.to_hex()),
                digests_json.join(","),
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(refusal) => {
            let world_json = refusal
                .world
                .map_or_else(|| "null".to_owned(), |w| w.world.to_string());
            println!(
                "{{\"ok\":false,\"run_id\":{},\"refusal_code\":{},\"task_name\":{},\"row_index\":{},\"world\":{},\"detail\":{}}}",
                json_escape(refusal.run_id.as_deref().unwrap_or(run_id.as_str())),
                json_escape(refusal.code.as_str()),
                json_escape(&refusal.task_name),
                refusal.row_index,
                world_json,
                json_escape(&refusal.detail),
            );
            Ok(ExitCode::from(3))
        }
    }
}

fn replace_first_quoted_field(
    raw: &str,
    key: &str,
    old_val: &str,
    new_val: &str,
) -> Result<String, String> {
    let needle = format!("\"{key}\":\"{old_val}\"");
    let replacement = format!("\"{key}\":\"{new_val}\"");
    if !raw.contains(&needle) {
        return Err(format!("field pattern `{needle}` not found in stored JSON"));
    }
    Ok(raw.replacen(&needle, &replacement, 1))
}

fn cmd_tamper(args: &[String]) -> Result<ExitCode, String> {
    let src_path = PathBuf::from(flag_val(args, "--src")?);
    let dst_path = PathBuf::from(flag_val(args, "--dst")?);
    let run_raw = flag_val(args, "--run")?;
    let mode = flag_val(args, "--mode")?;
    let target_world: u32 = opt_flag(args, "--world")
        .as_deref()
        .unwrap_or("0")
        .parse()
        .map_err(|_| "invalid --world".to_owned())?;

    let src = m0::open(&src_path).map_err(|e| format!("open src ledger: {e}"))?;
    let run_bytes = src
        .get_committed(TableId::Run, run_raw.as_bytes())
        .map_err(|e| format!("read src run: {e}"))?
        .ok_or_else(|| format!("run `{run_raw}` missing in src ledger"))?;

    let admitted = json::admit(&run_bytes, &Limits::default())
        .map_err(|e| format!("parse src run JSON: {e}"))?;
    let manifest = admitted
        .value()
        .get("manifest")
        .ok_or_else(|| "src run missing manifest".to_owned())?;
    let design = manifest
        .get("design")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "src run missing manifest.design".to_owned())?
        .to_owned();
    let worlds = manifest
        .get("worlds")
        .ok_or_else(|| "src run missing manifest.worlds".to_owned())?
        .as_int53()
        .map_err(|e| format!("invalid worlds: {e}"))? as u32;

    let mut episode_rows: Vec<(String, Vec<u8>)> = Vec::with_capacity(worlds as usize);
    for w in 0..worlds {
        let key = format!("{run_raw}/{w}/0");
        let ep_bytes = src
            .get_committed(TableId::Episode, key.as_bytes())
            .map_err(|e| format!("read src episode {key}: {e}"))?
            .ok_or_else(|| format!("episode `{key}` missing in src ledger"))?;
        episode_rows.push((key, ep_bytes));
    }
    drop(src);

    let mut run_json =
        String::from_utf8(run_bytes).map_err(|e| format!("src run not utf8: {e}"))?;

    match mode.as_str() {
        "design-id" => {
            run_json = replace_first_quoted_field(&run_json, "design", &design, "tampered-design")?;
        }
        "unfinished" => {
            run_json = replace_first_quoted_field(&run_json, "state", "completed", "running")?;
        }
        "verdict" => {
            let idx = target_world as usize;
            let (key, bytes) = episode_rows.get(idx).ok_or_else(|| {
                format!("target world {target_world} out of range (worlds={worlds})")
            })?;
            let ep_admitted = json::admit(bytes, &Limits::default())
                .map_err(|e| format!("parse episode {key}: {e}"))?;
            let outcome = ep_admitted
                .value()
                .get("verdict")
                .and_then(|v| v.get("outcome"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("episode {key} missing verdict.outcome"))?
                .to_owned();
            let flipped = if outcome == "satisfied" {
                "violated"
            } else {
                "satisfied"
            };
            let ep_str = String::from_utf8(bytes.clone())
                .map_err(|e| format!("episode {key} not utf8: {e}"))?;
            let edited = replace_first_quoted_field(&ep_str, "outcome", &outcome, flipped)?;
            episode_rows[idx].1 = edited.into_bytes();
        }
        "trace-digest" => {
            let idx = target_world as usize;
            let (key, bytes) = episode_rows.get(idx).ok_or_else(|| {
                format!("target world {target_world} out of range (worlds={worlds})")
            })?;
            let ep_admitted = json::admit(bytes, &Limits::default())
                .map_err(|e| format!("parse episode {key}: {e}"))?;
            let digest = ep_admitted
                .value()
                .get("verdict")
                .and_then(|v| v.get("trace_digest"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("episode {key} missing verdict.trace_digest"))?
                .to_owned();
            let bad_digest = hash_blob(format!("tampered:{key}:{digest}").as_bytes()).to_hex();
            let ep_str = String::from_utf8(bytes.clone())
                .map_err(|e| format!("episode {key} not utf8: {e}"))?;
            let edited = replace_first_quoted_field(&ep_str, "trace_digest", &digest, &bad_digest)?;
            episode_rows[idx].1 = edited.into_bytes();
        }
        other => {
            return Err(format!(
                "unknown --mode `{other}` (expected verdict|trace-digest|design-id|unfinished)"
            ));
        }
    }

    if let Some(parent) = dst_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dst parent: {e}"))?;
    }
    let mut dst = m0::open(&dst_path).map_err(|e| format!("open dst ledger: {e}"))?;
    let mut txn = dst.begin().map_err(|e| format!("begin dst txn: {e}"))?;
    txn.put(TableId::Run, run_raw.as_bytes(), run_json.as_bytes())
        .map_err(|e| format!("put dst run: {e}"))?;
    for (key, bytes) in &episode_rows {
        txn.put(TableId::Episode, key.as_bytes(), bytes)
            .map_err(|e| format!("put dst episode {key}: {e}"))?;
    }
    txn.commit().map_err(|e| format!("commit dst txn: {e}"))?;

    println!(
        "{{\"tampered\":true,\"mode\":{},\"run_id\":{},\"world\":{},\"dst\":{}}}",
        json_escape(&mode),
        json_escape(&run_raw),
        target_world,
        json_escape(&dst_path.display().to_string()),
    );
    Ok(ExitCode::SUCCESS)
}

fn cmd_record_invented(args: &[String]) -> Result<ExitCode, String> {
    let ledger_path = PathBuf::from(flag_val(args, "--ledger")?);
    let design = flag_val(args, "--design")?;
    let controller = flag_val(args, "--controller")?;
    let task = flag_val(args, "--task")?;
    let worlds: u32 = flag_val(args, "--worlds")?
        .parse()
        .map_err(|_| "invalid --worlds".to_owned())?;
    let seed: u64 = flag_val(args, "--seed")?
        .parse()
        .map_err(|_| "invalid --seed".to_owned())?;

    let manifest_json = format!(
        "{{\"controller_id\":{},\"design\":{},\"run_seed\":\"{seed}\",\"schema\":\"frob.run/1\",\"standing\":\"referee\",\"task\":{},\"tier\":\"referee\",\"worlds\":{worlds}}}",
        json_escape(&controller),
        json_escape(&design),
        json_escape(&task),
    );
    let run_digest = hash_blob(manifest_json.as_bytes()).to_hex();
    let run_id = format!("r:{run_digest}");
    let run_row = format!(
        "{{\"manifest\":{manifest_json},\"run_digest\":{},\"run_id\":{},\"state\":\"completed\"}}",
        json_escape(&run_digest),
        json_escape(&run_id),
    );

    if let Some(parent) = ledger_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("create ledger parent: {e}"))?;
    }
    let mut ledger = m0::open(&ledger_path).map_err(|e| format!("open ledger: {e}"))?;
    let mut txn = ledger.begin().map_err(|e| format!("begin txn: {e}"))?;
    txn.put(TableId::Run, run_id.as_bytes(), run_row.as_bytes())
        .map_err(|e| format!("put run: {e}"))?;

    let mut digests = Vec::with_capacity(worlds as usize);
    for w in 0..worlds {
        let state_digest = hash_blob(format!("invented-state:{run_id}:{w}").as_bytes()).to_hex();
        let trace_json = format!(
            "{{\"episode\":0,\"fork\":0,\"namespace\":0,\"run_seed\":\"{seed}\",\"state_digest\":{},\"world\":{w}}}",
            json_escape(&state_digest),
        );
        let trace_digest = hash_blob(trace_json.as_bytes()).to_hex();
        let ep_row = format!(
            "{{\"controller_id\":{},\"run_id\":{},\"trace\":{trace_json},\"verdict\":{{\"episode\":0,\"outcome\":\"satisfied\",\"return\":1,\"schema\":\"frob.verdict/1\",\"trace_digest\":{},\"world\":{w}}}}}",
            json_escape(&controller),
            json_escape(&run_id),
            json_escape(&trace_digest),
        );
        let key = format!("{run_id}/{w}/0");
        txn.put(TableId::Episode, key.as_bytes(), ep_row.as_bytes())
            .map_err(|e| format!("put episode {key}: {e}"))?;
        digests.push(json_escape(&trace_digest));
    }
    txn.commit().map_err(|e| format!("commit txn: {e}"))?;

    println!(
        "{{\"run_id\":{},\"design_id\":{},\"controller_id\":{},\"worlds\":{worlds},\"trace_digests\":[{}]}}",
        json_escape(&run_id),
        json_escape(&design),
        json_escape(&controller),
        digests.join(","),
    );
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let res = match args.first().map(String::as_str) {
        Some("claim") => cmd_claim(&args[1..]),
        Some("tamper") => cmd_tamper(&args[1..]),
        Some("record-invented") => cmd_record_invented(&args[1..]),
        _ => Err("usage: claim_scorecard <claim|tamper|record-invented> [flags]".to_owned()),
    };
    match res {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("claim_scorecard error: {msg}");
            ExitCode::from(2)
        }
    }
}
