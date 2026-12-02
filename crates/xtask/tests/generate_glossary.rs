#![deny(unsafe_code)]

//! Unit tests for `xtask::generate::glossary` and its `check-generated` row (`NAB-01`).
//!
//! Covers every named test of the `NAB-01` test plan plus multi-name `printed_term`
//! rendering, `--write` idempotence, and the six-subcommand invariant.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_core::registry::glossary;
use xtask::assembly::{COMMANDS, verify_command_table};
use xtask::check_generated::run_check;
use xtask::cli::{self, EXIT_USAGE};
use xtask::generate::glossary::{
    GLOSSARY_MARKER, GLOSSARY_MD_REL, GLOSSARY_TOML_REL, render_markdown,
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

fn glossary_row() -> &'static GeneratorRow {
    BUILTIN_GENERATORS
        .iter()
        .find(|r| r.name == "glossary")
        .expect("BUILTIN_GENERATORS must contain row `glossary`")
}

fn fresh_scratch(tag: &str, toml_text: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "frob-gen-glossary-{}-{}-{tag}",
        std::process::id(),
        n
    ));
    fs::create_dir_all(dir.join("registries")).expect("mkdir registries");
    fs::create_dir_all(dir.join("docs")).expect("mkdir docs");
    fs::write(dir.join(GLOSSARY_TOML_REL), toml_text).expect("write glossary.toml");
    dir
}

const SAMPLE_GLOSSARY: &str = r#"schema = "frob.glossary/1"

[[term]]
id = "acceptance-predicate"
term = "Acceptance predicate"
kind = "concept"
meaning = "The Boolean predicate A on executions deciding admission."
defined_in = ["§24.5"]
constructs = ["C-17", "C-30"]

[[term]]
id = "adjoint-coadjoint"
term = "Adjoint"
printed_term = "Adjoint, coadjoint"
kind = "concept"
meaning = "Group action transporting twists and wrenches between frames."
defined_in = ["§3.1"]
aliases = ["coadjoint", "Ad", "ad*"]

[[term]]
id = "cell-mission"
term = "Cell"
sense = "mission"
kind = "concept"
meaning = "A box of a design family's parameter space that carries one verdict and one certificate."
defined_in = ["§25.3"]
aliases = ["cells"]
owner_crate = "frob-mission"

[[term]]
id = "provisional"
term = "provisional"
code = true
kind = "label"
meaning = "The label of a fast-tier result that has not been promoted."
defined_in = ["§16.8"]

[[term]]
id = "stratum"
term = "Stratum"
kind = "concept"
meaning = "One layer of a stratified system definition."
structural = true
"#;

#[test]
fn output_is_deterministic() {
    let g1 = glossary::parse_str(SAMPLE_GLOSSARY, "sample.toml").expect("parse 1");
    let g2 = glossary::parse_str(SAMPLE_GLOSSARY, "sample.toml").expect("parse 2");
    let out1 = render_markdown(&g1);
    let out2 = render_markdown(&g2);
    assert_eq!(out1.as_bytes(), out2.as_bytes());
    assert!(
        !out1.contains('\r'),
        "generator must emit LF line endings only"
    );

    // Live repository docs/GLOSSARY.md matches generator byte-for-byte.
    let row = glossary_row();
    let check =
        run_check(&repo_root(), std::slice::from_ref(row), false).expect("check live glossary row");
    assert!(
        check.findings.is_empty(),
        "live docs/GLOSSARY.md must match registries/glossary.toml, got {:?}",
        check.findings
    );
}

#[test]
fn sense_and_code_terms_render() {
    let g = glossary::parse_str(SAMPLE_GLOSSARY, "sample.toml").expect("parse sample");
    let md = render_markdown(&g);

    assert!(
        md.contains("| Acceptance predicate | The Boolean predicate A on executions deciding admission. | C-17, C-30, §24.5 |"),
        "constructs + defined_in row mismatch:\n{md}"
    );
    assert!(
        md.contains("| Adjoint, coadjoint | Group action transporting twists and wrenches between frames. | §3.1 |"),
        "printed_term multi-name row (round-4 note 1) mismatch:\n{md}"
    );
    assert!(
        md.contains("| Cell (mission) | A box of a design family's parameter space that carries one verdict and one certificate. | §25.3 |"),
        "sense row mismatch:\n{md}"
    );
    assert!(
        md.contains("| `provisional` | The label of a fast-tier result that has not been promoted. | §16.8 |"),
        "code literal row mismatch:\n{md}"
    );
    assert!(
        md.contains(
            "| Stratum | One layer of a stratified system definition. | Glossary (structural) |"
        ),
        "structural row mismatch:\n{md}"
    );
}

#[test]
fn marker_line_present() {
    let live_md =
        fs::read_to_string(repo_root().join(GLOSSARY_MD_REL)).expect("read live docs/GLOSSARY.md");
    let first_line = live_md.lines().next().unwrap_or("");
    assert_eq!(first_line, GLOSSARY_MARKER);

    let g = glossary::parse_str(SAMPLE_GLOSSARY, "sample.toml").expect("parse");
    let rendered = render_markdown(&g);
    assert_eq!(rendered.lines().next().unwrap_or(""), GLOSSARY_MARKER);
}

#[test]
fn hand_edit_is_caught() {
    let dir = fresh_scratch("hand-edit", SAMPLE_GLOSSARY);
    let rows = std::slice::from_ref(glossary_row());

    // `--write` twice produces byte-identical output and passes clean check.
    let w1 = run_check(&dir, rows, true).expect("write 1");
    assert!(
        w1.findings.is_empty(),
        "write 1 findings: {:?}",
        w1.findings
    );
    let bytes1 = fs::read(dir.join(GLOSSARY_MD_REL)).expect("read 1");

    let w2 = run_check(&dir, rows, true).expect("write 2");
    assert!(
        w2.findings.is_empty(),
        "write 2 findings: {:?}",
        w2.findings
    );
    let bytes2 = fs::read(dir.join(GLOSSARY_MD_REL)).expect("read 2");
    assert_eq!(bytes1, bytes2, "--write twice must be byte-identical");

    let clean = run_check(&dir, rows, false).expect("clean check");
    assert!(
        clean.findings.is_empty(),
        "clean findings: {:?}",
        clean.findings
    );

    // Flip one byte on line 14 (first data row) -> must report `gen.differs` with line number 14.
    let orig = String::from_utf8(bytes1).expect("utf8");
    let mut lines: Vec<String> = orig.split('\n').map(ToOwned::to_owned).collect();
    let edit_idx = lines
        .iter()
        .position(|l| l.starts_with("| Acceptance predicate |"))
        .expect("find Acceptance predicate row");
    lines[edit_idx].push(' ');
    fs::write(dir.join(GLOSSARY_MD_REL), lines.join("\n")).expect("write hand edit");

    let expected_line = u32::try_from(edit_idx + 1).expect("line fits u32");
    let caught = run_check(&dir, rows, false).expect("check after hand edit");
    assert!(
        caught.findings.iter().any(|f| {
            f.rule == RULE_DIFFERS && f.path == GLOSSARY_MD_REL && f.line == Some(expected_line)
        }),
        "expected gen.differs at line {expected_line}, got {:?}",
        caught.findings
    );
}

#[test]
fn no_extra_xtask_subcommand_added() {
    verify_command_table(COMMANDS).expect("xtask must remain strictly six subcommands");
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = cli::run(COMMANDS, &[], &mut out, &mut err);
    assert_eq!(code, ExitCode::from(EXIT_USAGE));
    let stderr = String::from_utf8(err).expect("utf8 stderr");
    assert!(stderr.contains("check-generated"));
    assert!(!stderr.contains("glossary"));
}
