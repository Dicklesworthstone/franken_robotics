#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! `frob-surface-diff`: Verb registry conformance harness (`NJL-02`, `GATE-TETHER-02`).
//!
//! Subcommands:
//! - `parity [--cluster <c>] [--milestone Mn] [--frob <path>] [--frob-mcp <path>] [--mcp-url <url>] [--no-mcp] [--no-spot-checks] [--json]`
//! - `e2e-coverage [--cluster <c>] [--milestone Mn] [--scripts-dir <dir>] [--logs-dir <dir>] [--frob <path>] [--json]`
//! - `snapshot --check|--update [--cluster <c>] [--golden-dir <dir>] [--frob <path>] [--json]`
//!
//! Operator binary of `frob-conformance` (BD-025): reads registries and served surfaces only,
//! runs no Gauntlet tier, and writes no gate register row.

use std::collections::BTreeSet;
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use frob_conformance::e2e::json::JsonValue;
use frob_conformance::verbs::{
    coverage::run_live_coverage,
    load_registry,
    parity::{LiveParityConfig, parse_single_envelope_stream, run_live_parity},
    snapshot::run_live_snapshot,
};

const USAGE: &str = "\
usage: frob-surface-diff <subcommand> [options]

Subcommands:
  parity        Diff served CLI (`frob`) and MCP (`frob-mcp` / `--mcp-url`) against registries/verbs.toml (frob.verbs.parity/1)
  e2e-coverage  Verify surface & capability E2E coverage and LATE_ROWS self-check (frob.verbs.coverage/1)
  snapshot      Check or update canonical D0 golden help snapshots under fixtures/golden/verbs/

Common options:
  --repo-root <dir>      Workspace root (default: auto-detected from cwd)
  --registry <path>      Path to registries/verbs.toml
  --refusals <path>      Path to registries/refusals.toml
  --cluster <name>       Restrict check to a single verb cluster
  --milestone <Mn>       Build milestone (default: M0)
  --frob <path>          Path to `frob` CLI binary
  --frob-mcp <path>      Path to `frob-mcp` binary (stdio transport)
  --mcp-url <url>        Loopback HTTP MCP URL (e.g. http://127.0.0.1:8787/mcp)
  --no-mcp               Skip MCP side (e.g. CLI-only fallback)
  --no-spot-checks       Skip per-verb behavioural spot checks
  --scripts-dir <dir>    Path to scripts/e2e/ (e2e-coverage)
  --logs-dir <dir>       Path to target/e2e-logs/ (e2e-coverage)
  --golden-dir <dir>     Path to fixtures/golden/verbs/ (snapshot)
  --check                Verify golden snapshots match (snapshot)
  --update               Update additive golden snapshots; refuses breaking changes without major bump
  --json                 Emit canonical JSON record (always canonical JSON on stdout)
";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(sub) = args.first().map(String::as_str) else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    match sub {
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        "--version" | "-V" => {
            println!("frob-surface-diff {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "parity" => run_parity_cmd(&args[1..]),
        "e2e-coverage" => run_coverage_cmd(&args[1..]),
        "snapshot" => run_snapshot_cmd(&args[1..]),
        other => {
            eprintln!("frob-surface-diff: unknown subcommand `{other}`\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

struct CommonOpts {
    repo_root: PathBuf,
    registry: Option<PathBuf>,
    refusals: Option<PathBuf>,
    cluster: Option<String>,
    milestone: String,
    frob: Option<PathBuf>,
    frob_mcp: Option<PathBuf>,
    mcp_url: Option<String>,
    no_mcp: bool,
    no_spot_checks: bool,
    scripts_dir: Option<PathBuf>,
    logs_dir: Option<PathBuf>,
    golden_dir: Option<PathBuf>,
    check: bool,
    update: bool,
    configuration: String,
}

fn parse_opts(args: &[String]) -> Result<CommonOpts, String> {
    let mut opts = CommonOpts {
        repo_root: find_repo_root(),
        registry: None,
        refusals: None,
        cluster: None,
        milestone: "M0".to_owned(),
        frob: env::var_os("FROB_BIN").map(PathBuf::from),
        frob_mcp: env::var_os("FROB_MCP_BIN").map(PathBuf::from),
        mcp_url: None,
        no_mcp: false,
        no_spot_checks: false,
        scripts_dir: None,
        logs_dir: None,
        golden_dir: None,
        check: false,
        update: false,
        configuration: "in-process".to_owned(),
    };

    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        let next_val = |idx: &mut usize, flag: &str| -> Result<String, String> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| format!("flag `{flag}` requires a value"))
        };
        match arg {
            "--repo-root" => opts.repo_root = PathBuf::from(next_val(&mut i, arg)?),
            "--registry" => opts.registry = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--refusals" => opts.refusals = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--cluster" => opts.cluster = Some(next_val(&mut i, arg)?),
            "--milestone" => opts.milestone = next_val(&mut i, arg)?,
            "--frob" => opts.frob = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--frob-mcp" => opts.frob_mcp = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--mcp-url" => opts.mcp_url = Some(next_val(&mut i, arg)?),
            "--configuration" => opts.configuration = next_val(&mut i, arg)?,
            "--scripts-dir" => opts.scripts_dir = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--logs-dir" => opts.logs_dir = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--golden-dir" => opts.golden_dir = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--no-mcp" => opts.no_mcp = true,
            "--no-spot-checks" => opts.no_spot_checks = true,
            "--check" => opts.check = true,
            "--update" => opts.update = true,
            "--json" => {}
            "-h" | "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option `{other}`")),
        }
        i += 1;
    }
    Ok(opts)
}

fn find_repo_root() -> PathBuf {
    if let Ok(mut cur) = env::current_dir() {
        loop {
            if cur.join("registries/verbs.toml").is_file() {
                return cur;
            }
            if !cur.pop() {
                break;
            }
        }
    }
    PathBuf::from(".")
}

fn resolve_sibling_bin(root: &Path, explicit: Option<PathBuf>, name: &str) -> Option<PathBuf> {
    if let Some(p) = explicit
        && p.is_file()
    {
        return Some(p);
    }
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    for sub in ["target/debug", "target/release"] {
        let cand = root.join(sub).join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn run_parity_cmd(args: &[String]) -> ExitCode {
    let opts = match parse_opts(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("frob-surface-diff parity: {e}");
            return ExitCode::from(2);
        }
    };
    let registry_path = opts
        .registry
        .unwrap_or_else(|| opts.repo_root.join("registries/verbs.toml"));
    let refusals_path = opts
        .refusals
        .unwrap_or_else(|| opts.repo_root.join("registries/refusals.toml"));
    let Some(frob_bin) = resolve_sibling_bin(&opts.repo_root, opts.frob, "frob") else {
        eprintln!(
            "frob-surface-diff parity: `frob` binary not found (pass --frob <path> or set FROB_BIN)"
        );
        return ExitCode::from(2);
    };
    let frob_mcp_bin = if opts.no_mcp {
        None
    } else if opts.mcp_url.is_some() && opts.frob_mcp.is_none() {
        None
    } else {
        resolve_sibling_bin(&opts.repo_root, opts.frob_mcp, "frob-mcp")
    };
    if !opts.no_mcp && frob_mcp_bin.is_none() && opts.mcp_url.is_none() {
        eprintln!(
            "frob-surface-diff parity: `frob-mcp` binary not found and --mcp-url not set (pass --frob-mcp, --mcp-url, or --no-mcp)"
        );
        return ExitCode::from(2);
    }

    let cfg = LiveParityConfig {
        repo_root: opts.repo_root,
        registry_path,
        refusals_path,
        cluster: opts.cluster,
        milestone: opts.milestone,
        frob_bin,
        frob_mcp_bin,
        mcp_url: if opts.no_mcp { None } else { opts.mcp_url },
        bearer_token: env::var("FROB_SESSION_TOKEN").ok(),
        configuration: opts.configuration,
        run_spot_checks: !opts.no_spot_checks,
    };

    match run_live_parity(&cfg) {
        Ok(record) => match record.to_canonical_json() {
            Ok(json) => {
                println!("{json}");
                if record.is_clean() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(3)
                }
            }
            Err(e) => {
                eprintln!("frob-surface-diff parity: encode error: {e}");
                ExitCode::from(9)
            }
        },
        Err(e) => {
            eprintln!("frob-surface-diff parity: {e}");
            ExitCode::from(3)
        }
    }
}

fn run_coverage_cmd(args: &[String]) -> ExitCode {
    let opts = match parse_opts(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("frob-surface-diff e2e-coverage: {e}");
            return ExitCode::from(2);
        }
    };
    let registry_path = opts
        .registry
        .unwrap_or_else(|| opts.repo_root.join("registries/verbs.toml"));
    let scripts_dir = opts
        .scripts_dir
        .unwrap_or_else(|| opts.repo_root.join("scripts/e2e"));
    let logs_dir = opts
        .logs_dir
        .unwrap_or_else(|| opts.repo_root.join("target/e2e-logs"));

    let mut implemented = BTreeSet::new();
    if let Some(frob_bin) = resolve_sibling_bin(&opts.repo_root, opts.frob, "frob")
        && let Ok(out) = std::process::Command::new(&frob_bin)
            .args(["capabilities", "--json"])
            .output()
        && out.status.success()
        && let Ok(stdout) = String::from_utf8(out.stdout)
        && let Ok(env) = parse_single_envelope_stream(&stdout)
        && let Some(caps) = env
            .pointer("/result/capabilities")
            .and_then(JsonValue::as_array)
    {
        for c in caps {
            if c.get("linked").and_then(JsonValue::as_bool) == Some(true)
                && let Some(v) = c.get("verb").and_then(JsonValue::as_str)
            {
                implemented.insert(v.to_owned());
            }
        }
    }

    match run_live_coverage(
        &registry_path,
        &scripts_dir,
        &logs_dir,
        opts.cluster.as_deref(),
        &opts.milestone,
        &implemented,
    ) {
        Ok(record) => match record.to_canonical_json() {
            Ok(json) => {
                println!("{json}");
                if record.is_clean() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(3)
                }
            }
            Err(e) => {
                eprintln!("frob-surface-diff e2e-coverage: encode error: {e}");
                ExitCode::from(9)
            }
        },
        Err(e) => {
            eprintln!("frob-surface-diff e2e-coverage: {e}");
            ExitCode::from(3)
        }
    }
}

fn run_snapshot_cmd(args: &[String]) -> ExitCode {
    let opts = match parse_opts(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("frob-surface-diff snapshot: {e}");
            return ExitCode::from(2);
        }
    };
    if opts.check == opts.update {
        eprintln!("frob-surface-diff snapshot: pass exactly one of `--check` or `--update`");
        return ExitCode::from(2);
    }
    let registry_path = opts
        .registry
        .unwrap_or_else(|| opts.repo_root.join("registries/verbs.toml"));
    let golden_dir = opts
        .golden_dir
        .unwrap_or_else(|| opts.repo_root.join("fixtures/golden/verbs"));
    let Some(frob_bin) = resolve_sibling_bin(&opts.repo_root, opts.frob, "frob") else {
        eprintln!(
            "frob-surface-diff snapshot: `frob` binary not found (pass --frob <path> or set FROB_BIN)"
        );
        return ExitCode::from(2);
    };

    let doc = match load_registry(&registry_path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("frob-surface-diff snapshot: {e}");
            return ExitCode::from(3);
        }
    };

    match run_live_snapshot(
        &doc,
        opts.cluster.as_deref(),
        &golden_dir,
        &frob_bin,
        opts.update,
    ) {
        Ok(report) => match report.to_canonical_json() {
            Ok(json) => {
                println!("{json}");
                if report.is_clean() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(3)
                }
            }
            Err(e) => {
                eprintln!("frob-surface-diff snapshot: encode error: {e}");
                ExitCode::from(9)
            }
        },
        Err(e) => {
            eprintln!("frob-surface-diff snapshot: {e}");
            ExitCode::from(3)
        }
    }
}
