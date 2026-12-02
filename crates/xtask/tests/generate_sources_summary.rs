#![deny(unsafe_code)]

//! Unit tests for `xtask::generate::sources_summary` and its `check-generated` row (`NAB-09`).
//!
//! Covers `summary_counts`, `summary_prints_limits`, live `docs/SOURCES.md`
//! determinism, marker-block hand-edit detection, and the six-subcommand invariant.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::registry::sources::{LoadOptions, parse_str};
use xtask::assembly::{COMMANDS, verify_command_table};
use xtask::check_generated::run_check;
use xtask::cli::{self, EXIT_USAGE};
use xtask::generate::sources_summary::{
    SOURCES_MD_REL, SOURCES_SUMMARY_BEGIN, SOURCES_SUMMARY_END, SOURCES_TOML_REL,
    render_summary_block,
};
use xtask::generate::{BUILTIN_GENERATORS, GeneratorRow, RULE_DIFFERS};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn sources_row() -> &'static GeneratorRow {
    BUILTIN_GENERATORS
        .iter()
        .find(|r| r.name == "sources-summary")
        .expect("BUILTIN_GENERATORS must contain row `sources-summary`")
}

fn fresh_scratch(tag: &str, toml_text: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "frob-gen-sources-{}-{}-{tag}",
        std::process::id(),
        n
    ));
    fs::create_dir_all(dir.join("registries")).expect("mkdir registries");
    fs::create_dir_all(dir.join("docs")).expect("mkdir docs");
    fs::write(dir.join(SOURCES_TOML_REL), toml_text).expect("write sources.toml");
    let seed_doc = format!(
        "# Custom Preamble\n\n{SOURCES_SUMMARY_BEGIN}\nplaceholder\n{SOURCES_SUMMARY_END}\n\nFooter prose.\n"
    );
    fs::write(dir.join(SOURCES_MD_REL), seed_doc).expect("write seed SOURCES.md");
    dir
}

const FIVE_RECORD_FIXTURE: &str = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-PUB-001"
kind = "public"
topic = "engines"
title = "Primary Engine Spec"
locator = "https://example.invalid/p1"

  [[source.reading]]
  mark = "P"
  covers = "primary equations"
  supports = ["GATE-SPARK-01"]

[[source]]
id = "SRC-PUB-002"
kind = "public"
topic = "engines"
title = "Summary Benchmark Page"
locator = "https://example.invalid/s1"

  [[source.reading]]
  mark = "S"
  covers = "summary throughput"
  supports = ["GATE-SPARK-03"]

[[source]]
id = "SRC-PUB-003"
kind = "public"
topic = "learning"
title = "Fetched Note"
locator = "https://example.invalid/f1"

  [[source.reading]]
  mark = "F"
  covers = "fetched curve"
  supports = ["GATE-SPARK-04"]

[[source]]
id = "SRC-REF-001"
kind = "reference"
topic = "numerics"
title = "Unlocated Reference From Memory"
locator = ""
unlocated = true
group = "numerics"

  [[source.reading]]
  mark = "M"
  covers = "recalled bound"
  supports = ["GATE-SPARK-05"]

[[source]]
id = "SRC-LOC-001"
kind = "local"
topic = "suite"
title = "Local Sibling Crate"
locator = "frankensim:README.md"
repo = "frankensim"
role = "document"
licence = "owner"

  [[source.reading]]
  mark = "R"
  covers = "search snippet"
  supports = ["GATE-WS-06"]
"#;

#[test]
fn summary_counts() {
    let reg = parse_str(FIVE_RECORD_FIXTURE, "five.toml", &LoadOptions::default())
        .expect("parse 5-record fixture");
    let block1 = render_summary_block(&reg);
    let block2 = render_summary_block(&reg);
    assert_eq!(block1.as_bytes(), block2.as_bytes(), "summary must be D0");

    // Counts per kind.
    assert!(block1.contains("| `local` | 1 |"), "block:\n{block1}");
    assert!(block1.contains("| `public` | 3 |"), "block:\n{block1}");
    assert!(block1.contains("| `reference` | 1 |"), "block:\n{block1}");
    assert!(block1.contains("| **Total** | **5** |"), "block:\n{block1}");

    // Counts per effective mark (S includes 1 raw F -> 2 total S readings & sources).
    assert!(block1.contains("| `P` | 1 | 1 |"), "block:\n{block1}");
    assert!(
        block1.contains("| `S` (incl. 1 raw `F`) | 2 | 2 |"),
        "block:\n{block1}"
    );
    assert!(block1.contains("| `R` | 1 | 1 |"), "block:\n{block1}");
    assert!(block1.contains("| `M` | 1 | 1 |"), "block:\n{block1}");
    assert!(block1.contains("| `U` | 0 | 0 |"), "block:\n{block1}");

    // Unlocated source listed.
    assert!(
        block1.contains("- `SRC-REF-001`: Unlocated Reference From Memory"),
        "block:\n{block1}"
    );

    // Re-read-before-gate readings grouped by supporting gate.
    assert!(block1.contains("### GATE-SPARK-03"), "block:\n{block1}");
    assert!(block1.contains("### GATE-SPARK-04"), "block:\n{block1}");
    assert!(
        !block1.contains("### GATE-SPARK-01"),
        "P reading should not be flagged:\n{block1}"
    );
}

#[test]
fn summary_prints_limits() {
    let fixture = r#"schema = "frob.sources/1"
read_on_default = "2026-11-21"
local_root = "/Users/jemanuel/projects/"

[[source]]
id = "SRC-REC-05"
kind = "planning-record"
topic = "reproduction-archive"
title = "Plan-time check archive"
locator = "archive/plan_checks.tar.zst"
revisions = [
  { commit = "1111111111111111111111111111111111111111", bytes = 1024, sha256 = "aaaa", entries = 5 }
]
cited_revision = "1111111111111111111111111111111111111111"
limits = [
  "LIMIT-LINE-1: synthetic planar 4-link models only.",
  "LIMIT-LINE-2: CPU host without CUDA or Metal execution.",
  "LIMIT-LINE-3: baseline measurements only, never gate passes."
]

  [[source.reading]]
  mark = "P"
  covers = "archive limits"
"#;
    let reg = parse_str(fixture, "limits.toml", &LoadOptions::default()).expect("parse limits");
    let block = render_summary_block(&reg);
    assert!(block.contains("LIMIT-LINE-1: synthetic planar 4-link models only."));
    assert!(block.contains("LIMIT-LINE-2: CPU host without CUDA or Metal execution."));
    assert!(block.contains("LIMIT-LINE-3: baseline measurements only, never gate passes."));
}

#[test]
fn live_sources_summary_is_current_and_hand_edit_is_caught() {
    let row = sources_row();
    let rows = std::slice::from_ref(row);

    // 1. Live repository docs/SOURCES.md passes check-generated cleanly.
    let live = run_check(&repo_root(), rows, false).expect("check live sources-summary");
    assert!(
        live.findings.is_empty(),
        "live docs/SOURCES.md must be current, got {:?}",
        live.findings
    );

    // 2. `--write` rewrites only the marker block, preserves surrounding prose, and is idempotent.
    let dir = fresh_scratch("write-rt", FIVE_RECORD_FIXTURE);
    let w1 = run_check(&dir, rows, true).expect("write 1");
    assert!(w1.findings.is_empty(), "w1: {:?}", w1.findings);
    let text1 = fs::read_to_string(dir.join(SOURCES_MD_REL)).expect("read 1");
    assert!(text1.starts_with("# Custom Preamble\n"));
    assert!(text1.ends_with("Footer prose.\n"));

    let w2 = run_check(&dir, rows, true).expect("write 2");
    assert!(w2.findings.is_empty(), "w2: {:?}", w2.findings);
    let text2 = fs::read_to_string(dir.join(SOURCES_MD_REL)).expect("read 2");
    assert_eq!(text1, text2, "--write twice must be byte-identical");

    // 3. Hand-editing one byte inside the generated block fails with `gen.differs` + line number.
    let mut lines: Vec<String> = text1.split('\n').map(ToOwned::to_owned).collect();
    let edit_idx = lines
        .iter()
        .position(|l| l.starts_with("| `public` |"))
        .expect("find public count row");
    lines[edit_idx].push(' ');
    fs::write(dir.join(SOURCES_MD_REL), lines.join("\n")).expect("write hand edit");
    let expected_line = u32::try_from(edit_idx + 1).expect("line fits u32");

    let caught = run_check(&dir, rows, false).expect("check edited");
    assert!(
        caught.findings.iter().any(|f| {
            f.rule == RULE_DIFFERS && f.path == SOURCES_MD_REL && f.line == Some(expected_line)
        }),
        "expected gen.differs at line {expected_line}, got {:?}",
        caught.findings
    );

    // 4. No new xtask subcommand added (strictly 6 checks, exit 3 with no args).
    verify_command_table(COMMANDS).expect("xtask must remain strictly six checks");
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(
        cli::run(COMMANDS, &[], &mut out, &mut err),
        ExitCode::from(EXIT_USAGE)
    );
}
