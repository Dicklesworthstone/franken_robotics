#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Standalone CLI runner for `PILOT-COUPLING-01` (`N25e-01`, `GATE-AUGUR-25`, `KILL-COUPLING`).
//!
//! Usage:
//!   cargo run -p frob-conformance --bin pilot-coupling-budget -- \
//!     [--seeds 0..200] [--out-json <path>] [--out-report <path>] [--ndjson <path>] \
//!     [--dump-dir <dir>] [--mutant none|mean-instead-of-max|universal-label|unpreserved-feature] \
//!     [--assert-sound] [--print-json | --print-report | --print-bundle] [--no-write]
//!
//! For clean (`--mutant none`) runs without `--no-write`, `--out-json` defaults to
//! `pilot_coupling_budget.json` and `--out-report` defaults to `docs/pilots/coupling_budget.md`
//! (relative to the current working directory), matching N25e-01 AC1. Under `--mutant <name>`,
//! file outputs remain opt-in so negative-control runs never overwrite tracked pilot docs.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;

use frob_conformance::coupling_budget::{
    BEAD_ID, BudgetMode, INTEGRATED_GATE, KILL_GATE, PILOT_ID, PROTOCOL_PATH, render_pilot_json,
    render_pilot_report_markdown, run_pilot,
};
use frob_core::canon::{self, CanonError, Canonical, Value};
use frob_core::id::hash_blob;
use frob_core::testkit::registry as testkit_registry;

const DEFAULT_OUT_JSON: &str = "pilot_coupling_budget.json";
const DEFAULT_OUT_REPORT: &str = "docs/pilots/coupling_budget.md";

fn resolve_workspace_root() -> PathBuf {
    for var in ["FROB_REGISTRY_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    if let Ok(root) = testkit_registry::root() {
        return root;
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct CliSummary<'a> {
    ok: bool,
    pilot_id: &'a str,
    bead: &'a str,
    integrated_gate: &'a str,
    kill_gate: &'a str,
    mode: &'a str,
    mutant: &'a str,
    protocol_blake3: &'a str,
    receipt_blake3: &'a str,
    fixture_count: usize,
    chance_violations: usize,
    expectation_violations: usize,
    total_violations: usize,
    first_violating_seed: Option<u64>,
    all_controls_caught: bool,
    falsifier_holds: bool,
    verdict: &'a str,
    fixture0_sum_eps: String,
    fixture0_chance_lb: String,
    fixture0_p_b: String,
    fixture0_claim_transported: bool,
    fixture1_sum_eps: String,
    fixture1_chance_lb: String,
    fixture1_p_a: String,
    fixture1_holds: bool,
    budget_below_0_01_count: usize,
    budget_below_0_02_count: usize,
    budget_below_0_05_count: usize,
    budget_below_0_01_share: String,
    budget_below_0_02_share: String,
    budget_below_0_05_share: String,
}

impl Canonical for CliSummary<'_> {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("all_controls_caught", self.all_controls_caught)?;
            o.str("bead", self.bead)?;
            o.int53(
                "budget_below_0_01_count",
                self.budget_below_0_01_count as i64,
            )?;
            o.str("budget_below_0_01_share", &self.budget_below_0_01_share)?;
            o.int53(
                "budget_below_0_02_count",
                self.budget_below_0_02_count as i64,
            )?;
            o.str("budget_below_0_02_share", &self.budget_below_0_02_share)?;
            o.int53(
                "budget_below_0_05_count",
                self.budget_below_0_05_count as i64,
            )?;
            o.str("budget_below_0_05_share", &self.budget_below_0_05_share)?;
            o.int53("chance_violations", self.chance_violations as i64)?;
            o.int53("expectation_violations", self.expectation_violations as i64)?;
            o.bool("falsifier_holds", self.falsifier_holds)?;
            match self.first_violating_seed {
                Some(s) => o.int53("first_violating_seed", s as i64)?,
                None => o.null("first_violating_seed")?,
            }
            o.str("fixture0_chance_lb", &self.fixture0_chance_lb)?;
            o.bool(
                "fixture0_claim_transported",
                self.fixture0_claim_transported,
            )?;
            o.str("fixture0_p_b", &self.fixture0_p_b)?;
            o.str("fixture0_sum_eps", &self.fixture0_sum_eps)?;
            o.str("fixture1_chance_lb", &self.fixture1_chance_lb)?;
            o.bool("fixture1_holds", self.fixture1_holds)?;
            o.str("fixture1_p_a", &self.fixture1_p_a)?;
            o.str("fixture1_sum_eps", &self.fixture1_sum_eps)?;
            o.int53("fixture_count", self.fixture_count as i64)?;
            o.str("integrated_gate", self.integrated_gate)?;
            o.str("kill_gate", self.kill_gate)?;
            o.str("mode", self.mode)?;
            o.str("mutant", self.mutant)?;
            o.bool("ok", self.ok)?;
            o.str("pilot_id", self.pilot_id)?;
            o.str("protocol_blake3", self.protocol_blake3)?;
            o.str("receipt_blake3", self.receipt_blake3)?;
            o.int53("total_violations", self.total_violations as i64)?;
            o.str("verdict", self.verdict)?;
            Ok(())
        })
    }
}

fn parse_seed_range(spec: &str) -> Result<(u64, u64), String> {
    let Some((lhs, rhs)) = spec.split_once("..") else {
        return Err(format!(
            "invalid --seeds `{spec}` (expected `<start>..<end>`)"
        ));
    };
    let start: u64 = lhs
        .parse()
        .map_err(|_| format!("invalid seed range start `{lhs}`"))?;
    let end: u64 = rhs
        .parse()
        .map_err(|_| format!("invalid seed range end `{rhs}`"))?;
    if end <= start {
        return Err(format!(
            "seed range `{spec}` must be non-empty (end > start)"
        ));
    }
    Ok((start, end))
}

fn write_file_creating_parents(path: &PathBuf, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed creating {}: {e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("failed writing {}: {e}", path.display()))
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut seed_start: u64 = 0;
    let mut seed_end: u64 = 200;
    let mut out_json: Option<PathBuf> = None;
    let mut out_report: Option<PathBuf> = None;
    let mut out_ndjson: Option<PathBuf> = None;
    let mut dump_dir: Option<PathBuf> = None;
    let mut mutant = "none".to_owned();
    let mut assert_sound = false;
    let mut print_json = false;
    let mut print_report = false;
    let mut print_bundle = false;
    let mut no_write = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--seeds" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("pilot-coupling-budget: --seeds requires <start>..<end>");
                    process::exit(2);
                };
                match parse_seed_range(val) {
                    Ok((s, e)) => {
                        seed_start = s;
                        seed_end = e;
                    }
                    Err(msg) => {
                        eprintln!("pilot-coupling-budget: {msg}");
                        process::exit(2);
                    }
                }
            }
            "--out-json" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("pilot-coupling-budget: --out-json requires a path");
                    process::exit(2);
                };
                out_json = Some(PathBuf::from(val));
            }
            "--out-report" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("pilot-coupling-budget: --out-report requires a path");
                    process::exit(2);
                };
                out_report = Some(PathBuf::from(val));
            }
            "--ndjson" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("pilot-coupling-budget: --ndjson requires a path");
                    process::exit(2);
                };
                out_ndjson = Some(PathBuf::from(val));
            }
            "--dump-dir" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("pilot-coupling-budget: --dump-dir requires a directory");
                    process::exit(2);
                };
                dump_dir = Some(PathBuf::from(val));
            }
            "--mutant" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("pilot-coupling-budget: --mutant requires a value");
                    process::exit(2);
                };
                mutant = val.clone();
            }
            "--assert-sound" => {
                assert_sound = true;
            }
            "--print-json" => {
                print_json = true;
            }
            "--print-report" => {
                print_report = true;
            }
            "--print-bundle" => {
                print_bundle = true;
            }
            "--no-write" => {
                no_write = true;
            }
            "-h" | "--help" => {
                eprintln!(
                    "Usage: pilot-coupling-budget [--seeds 0..200] \
                     [--out-json <path> (default: {DEFAULT_OUT_JSON} for clean runs)] \
                     [--out-report <path> (default: {DEFAULT_OUT_REPORT} for clean runs)] \
                     [--ndjson <path>] [--dump-dir <dir>] \
                     [--mutant none|mean-instead-of-max|universal-label|unpreserved-feature] \
                     [--assert-sound] [--print-json | --print-report | --print-bundle] [--no-write]"
                );
                process::exit(0);
            }
            other => {
                eprintln!("pilot-coupling-budget: unknown option `{other}`");
                process::exit(2);
            }
        }
        i += 1;
    }

    let (mode, include_unpreserved) = match mutant.as_str() {
        "none" => (BudgetMode::ExactMax, false),
        "mean-instead-of-max" => (BudgetMode::MutantMeanOverRelated, false),
        "universal-label" => (BudgetMode::MutantUniversalZero, false),
        "unpreserved-feature" => (BudgetMode::ExactMax, true),
        other => {
            eprintln!(
                "pilot-coupling-budget: unknown --mutant `{other}` \
                 (expected none|mean-instead-of-max|universal-label|unpreserved-feature)"
            );
            process::exit(2);
        }
    };

    let root = resolve_workspace_root();
    let proto_path = root.join(PROTOCOL_PATH);
    let proto_bytes = match fs::read(&proto_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!(
                "pilot-coupling-budget: failed reading frozen protocol {}: {e}",
                proto_path.display()
            );
            process::exit(2);
        }
    };
    let protocol_blake3 = format!("blake3:{}", hash_blob(&proto_bytes).to_hex());

    let report = run_pilot(
        seed_start,
        seed_end,
        mode,
        include_unpreserved,
        &protocol_blake3,
    );
    let (json_body, receipt_hex) = render_pilot_json(&report);
    let report_md = render_pilot_report_markdown(&report, &receipt_hex);

    let effective_json = if mutant == "none" {
        Some(out_json.unwrap_or_else(|| PathBuf::from(DEFAULT_OUT_JSON)))
    } else {
        out_json
    };
    let effective_report = if mutant == "none" {
        Some(out_report.unwrap_or_else(|| PathBuf::from(DEFAULT_OUT_REPORT)))
    } else {
        out_report
    };

    if !no_write {
        if let Some(json_path) = &effective_json
            && let Err(e) = write_file_creating_parents(json_path, &json_body)
        {
            eprintln!("pilot-coupling-budget: {e}");
            process::exit(2);
        }
        if let Some(report_path) = &effective_report
            && let Err(e) = write_file_creating_parents(report_path, &report_md)
        {
            eprintln!("pilot-coupling-budget: {e}");
            process::exit(2);
        }
    }

    // Write violating fixture dumps whenever --dump-dir is requested (unless --no-write).
    let mut dump_paths: Vec<Option<String>> = vec![None; report.fixtures.len()];
    if !no_write && let Some(dir) = &dump_dir {
        for (idx, fx) in report.fixtures.iter().enumerate() {
            if fx.chance_violated || fx.exp_violated {
                let dp = dir.join(format!("violation_seed_{}.json", fx.seed));
                let dump_body = canon::to_canonical(fx)
                    .expect("canonical fixture dump")
                    .as_str()
                    .to_owned();
                if let Err(e) = write_file_creating_parents(&dp, &format!("{dump_body}\n")) {
                    eprintln!("pilot-coupling-budget: {e}");
                    process::exit(2);
                }
                dump_paths[idx] = Some(dp.display().to_string());
            }
        }
    }

    // Optional per-fixture NDJSON stream (suppressed under --no-write).
    if !no_write && let Some(ndjson_path) = &out_ndjson {
        let mut lines = Vec::with_capacity(report.fixtures.len() + 1);
        for (idx, fx) in report.fixtures.iter().enumerate() {
            let violated = fx.chance_violated || fx.exp_violated;
            let dump_path_str = dump_paths[idx].as_deref();
            struct NdjsonRow<'a> {
                fx: &'a frob_conformance::coupling_budget::FixtureEval,
                violated: bool,
                dump_path: Option<&'a str>,
            }
            impl Canonical for NdjsonRow<'_> {
                fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
                    w.object(|o| {
                        o.str("bead", BEAD_ID)?;
                        o.str("chance_lb", &self.fx.chance_lb.to_slash_string())?;
                        o.str("chance_slack", &self.fx.chance_slack.to_slash_string())?;
                        if let Some(dp) = self.dump_path {
                            o.str("dump_path", dp)?;
                        }
                        o.str("event", if self.violated { "violation" } else { "metric" })?;
                        o.str("exp_abs_diff", &self.fx.exp_abs_diff.to_slash_string())?;
                        o.str("exp_bound", &self.fx.exp_bound.to_slash_string())?;
                        o.str("exp_slack", &self.fx.exp_slack.to_slash_string())?;
                        o.str("p_b", &self.fx.p_b.to_slash_string())?;
                        o.int53("seed", self.fx.seed as i64)?;
                        o.str("sum_eps", &self.fx.sum_eps.to_slash_string())?;
                        o.bool("violated", self.violated)?;
                        Ok(())
                    })
                }
            }
            let row_line = canon::to_canonical(&NdjsonRow {
                fx,
                violated,
                dump_path: dump_path_str,
            })
            .expect("canonical ndjson row")
            .as_str()
            .to_owned();
            lines.push(row_line);
        }
        let body = format!("{}\n", lines.join("\n"));
        if let Err(e) = write_file_creating_parents(ndjson_path, &body) {
            eprintln!("pilot-coupling-budget: {e}");
            process::exit(2);
        }
    }

    let s = &report.summary;
    let f0 = report.fixtures.iter().find(|f| f.seed == 0);
    let f1 = report.fixtures.iter().find(|f| f.seed == 1);
    let sound_ok = !s.falsifier_holds && s.all_controls_caught;
    let receipt_blake3 = format!("blake3:{receipt_hex}");

    let cli_summary = CliSummary {
        ok: sound_ok,
        pilot_id: PILOT_ID,
        bead: BEAD_ID,
        integrated_gate: INTEGRATED_GATE,
        kill_gate: KILL_GATE,
        mode: s.mode.as_str(),
        mutant: &mutant,
        protocol_blake3: &protocol_blake3,
        receipt_blake3: &receipt_blake3,
        fixture_count: s.fixture_count,
        chance_violations: s.chance_violations,
        expectation_violations: s.expectation_violations,
        total_violations: s.total_violations,
        first_violating_seed: s.first_violating_seed,
        all_controls_caught: s.all_controls_caught,
        falsifier_holds: s.falsifier_holds,
        verdict: &s.verdict,
        fixture0_sum_eps: f0.map(|f| f.sum_eps.to_slash_string()).unwrap_or_default(),
        fixture0_chance_lb: f0
            .map(|f| f.chance_lb.to_slash_string())
            .unwrap_or_default(),
        fixture0_p_b: f0.map(|f| f.p_b.to_slash_string()).unwrap_or_default(),
        fixture0_claim_transported: f0.and_then(|f| f.claim_transported).unwrap_or(false),
        fixture1_sum_eps: f1.map(|f| f.sum_eps.to_slash_string()).unwrap_or_default(),
        fixture1_chance_lb: f1
            .map(|f| f.chance_lb.to_slash_string())
            .unwrap_or_default(),
        fixture1_p_a: f1.map(|f| f.p_a.to_slash_string()).unwrap_or_default(),
        fixture1_holds: f1.is_some_and(|f| !f.chance_violated && !f.exp_violated),
        budget_below_0_01_count: s.budget_below_0_01_count,
        budget_below_0_02_count: s.budget_below_0_02_count,
        budget_below_0_05_count: s.budget_below_0_05_count,
        budget_below_0_01_share: s.budget_below_0_01_share.to_slash_string(),
        budget_below_0_02_share: s.budget_below_0_02_share.to_slash_string(),
        budget_below_0_05_share: s.budget_below_0_05_share.to_slash_string(),
    };

    let summary_json = canon::to_canonical(&cli_summary)
        .expect("canonical summary")
        .as_str()
        .to_owned();
    if print_bundle {
        println!("<<<SUMMARY>>>");
        println!("{summary_json}");
        println!("<<<JSON>>>");
        print!("{json_body}");
        println!("<<<REPORT>>>");
        print!("{report_md}");
        println!("<<<END>>>");
    } else if print_json {
        print!("{json_body}");
    } else if print_report {
        print!("{report_md}");
    } else {
        println!("{summary_json}");
    }

    if assert_sound && !sound_ok {
        eprintln!(
            "pilot-coupling-budget: FALSIFIER HELD (mutant={mutant}, violations={}, first_seed={:?})",
            s.total_violations, s.first_violating_seed
        );
        process::exit(3);
    }
}
