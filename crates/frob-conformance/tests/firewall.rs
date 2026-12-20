//! Dependency firewall consistency test suite (`N33b-01`, §33.7, §43.2).
//!
//! Reads only tracked files (`franken-stack.lock`, `registries/gates.toml`,
//! and `receipts/admissions/` via `xtask check-stack --report firewall`) and
//! runs no physics or build graph. Determinism class D0, zero `unsafe`.

#![deny(unsafe_code)]

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::admission::{
    ADMISSION_SCHEMA, AdmissionCovers, AdmissionRecord, AdmissionStatus, ControlResult, FactReread,
    HostInfo, MeasureNum, MeasureRelation, MeasuredEntry, RecordedBy,
};
use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, Spanned, admit};
use frob_core::registry::toml::{self, Value as TomlValue};

static COUNTER: AtomicU64 = AtomicU64::new(0);
static XTASK_BIN: OnceLock<PathBuf> = OnceLock::new();

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("canonicalize repo root")
}

fn fresh_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let base = env::temp_dir().join(format!("frob-n33b01-{tag}-{}-{n}", std::process::id()));
    fs::create_dir_all(&base).expect("create temp test dir");
    base
}

fn jget<'a>(val: &'a Json<'a>, key: &str) -> Option<&'a Json<'a>> {
    val.get(key).map(|sp| &sp.value)
}

fn jstr<'a>(val: &'a Json<'a>, key: &str) -> Option<&'a str> {
    jget(val, key).and_then(Json::as_str)
}

fn jarr<'a>(val: &'a Json<'a>, key: &str) -> Option<&'a [Spanned<'a>]> {
    jget(val, key).and_then(Json::as_array)
}

fn jint(val: &Json<'_>, key: &str) -> Option<i64> {
    jget(val, key).and_then(|v| v.as_int53().ok())
}

fn find_existing_xtask(test_exe: &Path, bin_name: &str) -> Option<PathBuf> {
    if let Ok(explicit) = env::var("FROB_XTASK_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut cur = test_exe.parent();
    for _ in 0..6 {
        let Some(dir) = cur else { break };
        let cand = dir.join(bin_name);
        if cand.is_file() {
            return Some(cand);
        }
        cur = dir.parent();
    }
    None
}

fn xtask_binary() -> &'static Path {
    XTASK_BIN
        .get_or_init(|| {
            let bin_name = if cfg!(windows) { "xtask.exe" } else { "xtask" };
            let exe = env::current_exe().expect("current test exe");
            if let Some(found) = find_existing_xtask(&exe, bin_name) {
                return found;
            }
            let manifest = repo_root().join("Cargo.toml");
            let output = Command::new("cargo")
                .args([
                    "build",
                    "--offline",
                    "--quiet",
                    "--message-format=json",
                    "--manifest-path",
                    &manifest.to_string_lossy(),
                    "-p",
                    "xtask",
                    "--bin",
                    "xtask",
                ])
                .output()
                .expect("invoke cargo build for xtask binary");
            assert!(
                output.status.success(),
                "building xtask binary failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            for line in output.stdout.split(|&b| b == b'\n') {
                if line.is_empty() {
                    continue;
                }
                let Ok(adm) = admit(line, &Limits::default()) else {
                    continue;
                };
                let doc = &adm.root().value;
                if jstr(doc, "reason") == Some("compiler-artifact")
                    && jget(doc, "target").and_then(|t| jstr(t, "name")) == Some("xtask")
                    && let Some(path) = jstr(doc, "executable")
                {
                    return PathBuf::from(path);
                }
            }
            panic!("cargo build did not report xtask executable path");
        })
        .as_path()
}

fn run_firewall_raw(root: &Path, milestone: Option<&str>) -> (i32, Vec<u8>, String) {
    let mut cmd = Command::new(xtask_binary());
    cmd.args([
        "check-stack",
        "--root",
        &root.to_string_lossy(),
        "--report",
        "firewall",
        "--json",
    ]);
    if let Some(m) = milestone {
        cmd.args(["--milestone", m]);
    }
    cmd.env_remove("FROB_MILESTONE");
    let out = cmd
        .output()
        .expect("run xtask check-stack --report firewall");
    (
        out.status.code().unwrap_or(-1),
        out.stdout,
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn parse_report<'a>(code: i32, raw: &'a [u8], stderr: &str) -> frob_core::json::Admitted<'a> {
    admit(raw, &Limits::default()).unwrap_or_else(|e| {
        panic!(
            "xtask output was not valid JSON (exit={code}): {e}\nstdout={}\nstderr={stderr}",
            String::from_utf8_lossy(raw)
        )
    })
}

fn run_firewall_human(root: &Path, milestone: Option<&str>) -> (i32, String, String) {
    let mut cmd = Command::new(xtask_binary());
    cmd.args([
        "check-stack",
        "--root",
        &root.to_string_lossy(),
        "--report",
        "firewall",
    ]);
    if let Some(m) = milestone {
        cmd.args(["--milestone", m]);
    }
    cmd.env_remove("FROB_MILESTONE");
    let out = cmd.output().expect("run xtask human firewall report");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn copy_real_inputs(tag: &str) -> PathBuf {
    let src = repo_root();
    let dst = fresh_dir(tag);
    fs::create_dir_all(dst.join("registries")).expect("mkdir registries");
    fs::copy(
        src.join("franken-stack.lock"),
        dst.join("franken-stack.lock"),
    )
    .expect("copy franken-stack.lock");
    fs::copy(
        src.join("registries/gates.toml"),
        dst.join("registries/gates.toml"),
    )
    .expect("copy registries/gates.toml");
    dst
}

fn find_findings<'a>(doc: &'a Json<'a>) -> Vec<(&'a str, &'a str, &'a str)> {
    jarr(doc, "findings")
        .map(|arr| {
            arr.iter()
                .map(|sp| {
                    let f = &sp.value;
                    (
                        jstr(f, "rule").unwrap_or(""),
                        jstr(f, "subject").unwrap_or(""),
                        jstr(f, "message").unwrap_or(""),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn find_kinds<'a>(doc: &'a Json<'a>) -> Vec<&'a str> {
    jget(doc, "facts")
        .and_then(|f| jarr(f, "kinds"))
        .map(|arr| {
            arr.iter()
                .filter_map(|sp| jstr(&sp.value, "kind"))
                .collect()
        })
        .unwrap_or_default()
}

fn replace_in_block(lock_text: &str, fd_id: &str, old_line: &str, new_line: &str) -> String {
    let marker = format!("id = \"{fd_id}\"");
    let start = lock_text
        .find(&marker)
        .unwrap_or_else(|| panic!("missing block for {fd_id}"));
    let rest = &lock_text[start..];
    let block_end = rest[1..]
        .find("\n[[foundation]]")
        .map_or(lock_text.len(), |off| start + 1 + off);
    let block = &lock_text[start..block_end];
    assert!(
        block.contains(old_line),
        "block for {fd_id} does not contain `{old_line}`:\n{block}"
    );
    let updated = block.replacen(old_line, new_line, 1);
    format!(
        "{}{}{}",
        &lock_text[..start],
        updated,
        &lock_text[block_end..]
    )
}

fn synthetic_gate(
    id: &str,
    milestone: &str,
    status: &str,
    kill_gate: Option<&str>,
    fallback: Option<&str>,
) -> String {
    let mut s = format!(
        "[[gate]]\n\
         id = \"{id}\"\n\
         kind = \"admission\"\n\
         claim = \"known-answer\"\n\
         claim_id = \"{id}\"\n\
         section = \"33.6\"\n\
         threshold = \"synthetic threshold\"\n\
         milestone = \"{milestone}\"\n\
         tier = [\"G0:host\"]\n\
         controls = [\"NC-0001\"]\n\n\
         [[gate.part]]\n\
         milestone = \"{milestone}\"\n\
         status = \"{status}\"\n\
         measured = \"{}\"\n\
         evidence = []\n\
         recorded = {{ date = \"2026-11-24\", session = \"session:reviewer\", implemented_by = \"session:author\" }}\n",
        if status == "pass" { "synthetic ok" } else { "" }
    );
    if let Some(kg) = kill_gate {
        s.push_str(&format!("kill_gate = \"{kg}\"\n"));
    }
    if let Some(fb) = fallback {
        s.push_str(&format!("fallback = \"{fb}\"\n"));
    }
    s.push('\n');
    s
}

type GateOverride<'a> = (&'a str, &'a str, &'a str, Option<&'a str>, Option<&'a str>);

/// Build a complete synthetic `registries/gates.toml` covering every required
/// gate in `franken-stack.lock`, with caller-specified overrides per gate ID.
fn write_synthetic_gates(dst: &Path, overrides: &[GateOverride<'_>]) {
    let mut out = String::from(
        "# synthetic gate registry for N33b-01 classification tests\n\
         schema = \"frob.gates/1\"\n\
         retired_ids = [\"INT-FSIM-12\"]\n\n",
    );
    let all_ids = [
        "INT-TOOLCHAIN-01",
        "INT-FSIM-01",
        "INT-FSIM-02",
        "INT-FSIM-03",
        "INT-FSIM-04",
        "INT-FSIM-05",
        "INT-FSIM-06",
        "INT-FSIM-07",
        "INT-FSIM-08",
        "INT-FSIM-09",
        "INT-FSIM-10",
        "INT-FSIM-11",
        "INT-FSIM-13",
        "INT-FSIM-14",
        "INT-FSIM-15",
        "INT-FSIM-16",
        "INT-FSIM-17",
        "INT-FSIM-18",
        "INT-ASUP-01",
        "INT-ASUP-02",
        "INT-FSQL-01",
        "INT-FSQL-02",
        "INT-FT-01",
        "INT-FT-02",
        "INT-CUDA-01",
        "INT-FNP-01",
        "INT-FNP-02",
        "INT-FSYM-01",
        "INT-FSYM-02",
        "INT-FLN-01",
        "INT-FLN-02",
        "INT-FMCP-01",
        "INT-FTUI-01",
        "INT-F3D-01",
        "INT-FDGR-01",
        "INT-FJAX-01",
        "INT-FTX-01",
    ];
    for id in all_ids {
        if let Some(&(_, ms, st, kg, fb)) = overrides.iter().find(|&&(oid, ..)| oid == id) {
            out.push_str(&synthetic_gate(id, ms, st, kg, fb));
        } else {
            out.push_str(&synthetic_gate(id, "M0", "not-run", None, None));
        }
    }
    fs::write(dst.join("registries/gates.toml"), out).expect("write synthetic gates.toml");
}

#[test]
fn firewall_rows_complete() {
    let root = repo_root();
    let raw = fs::read(root.join("franken-stack.lock")).expect("read franken-stack.lock");
    let parsed = toml::parse(&raw).expect("parse franken-stack.lock");
    let rows = parsed
        .get("foundation")
        .and_then(TomlValue::as_array)
        .expect("foundation array");
    assert_eq!(rows.len(), 18, "all 18 foundation rows must be present");

    for sp in rows {
        let tbl = sp.value.as_table().expect("foundation table");
        let id = tbl.get("id").and_then(TomlValue::as_str).expect("id");
        let req = tbl
            .get("required_at")
            .and_then(TomlValue::as_array)
            .unwrap_or_else(|| panic!("{id} missing required_at"));
        let opt = tbl
            .get("optional_at")
            .and_then(TomlValue::as_array)
            .unwrap_or_else(|| panic!("{id} missing optional_at"));
        let cells = tbl
            .get("firewall_cells")
            .and_then(TomlValue::as_table)
            .unwrap_or_else(|| panic!("{id} missing firewall_cells"));

        match id {
            "FD-FJAX" => {
                assert!(req.is_empty(), "FD-FJAX required_at must be empty");
                let opt_s: Vec<&str> = opt.iter().filter_map(|v| v.value.as_str()).collect();
                assert_eq!(opt_s, vec!["M2"]);
                assert!(cells.is_empty(), "FD-FJAX firewall_cells must be empty");
            }
            "FD-FKER" | "FD-FSS" => {
                assert!(req.is_empty(), "{id} required_at must be empty");
                assert!(opt.is_empty(), "{id} optional_at must be empty");
                assert!(cells.is_empty(), "{id} firewall_cells must be empty");
            }
            _ => {}
        }
    }

    // Clean committed tree passes at M0.
    let (code, bytes, stderr) = run_firewall_raw(&root, Some("M0"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(
        code, 0,
        "clean M0 firewall failed: {doc:?}\nstderr={stderr}"
    );
    assert!(find_findings(doc).is_empty());

    // Negative control 1: unknown milestone name is rejected.
    let scratch_bad_m = copy_real_inputs("bad_milestone");
    let orig = fs::read_to_string(scratch_bad_m.join("franken-stack.lock")).expect("read lock");
    let mutated = replace_in_block(
        &orig,
        "FD-CUDA",
        "required_at = [\"M2\"]",
        "required_at = [\"M2\", \"M9\"]",
    );
    fs::write(scratch_bad_m.join("franken-stack.lock"), mutated).expect("write bad lock");
    let (code, bytes, stderr) = run_firewall_raw(&scratch_bad_m, Some("M0"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 2, "unknown milestone must fail: {doc:?}");
    assert!(
        find_kinds(doc).contains(&"invalid-milestone"),
        "expected invalid-milestone, got {:?}",
        find_kinds(doc)
    );

    // Negative control 2: row missing `optional_at` is rejected.
    let scratch_no_opt = copy_real_inputs("missing_optional_at");
    let mutated = replace_in_block(&orig, "FD-CUDA", "optional_at = []\n", "");
    fs::write(scratch_no_opt.join("franken-stack.lock"), mutated).expect("write no-opt lock");
    let (code, bytes, stderr) = run_firewall_raw(&scratch_no_opt, Some("M0"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 2, "missing optional_at must fail: {doc:?}");
    assert!(
        find_kinds(doc).contains(&"missing-firewall-field"),
        "expected missing-firewall-field, got {:?}",
        find_kinds(doc)
    );

    // Negative control 3: row missing `firewall_cells` is rejected.
    let scratch_no_cells = copy_real_inputs("missing_cells");
    let mutated = replace_in_block(
        &orig,
        "FD-CUDA",
        "firewall_cells = { M0 = \"admit\", M2 = \"CUDA backend\" }\n",
        "",
    );
    fs::write(scratch_no_cells.join("franken-stack.lock"), mutated).expect("write no-cells lock");
    let (code, bytes, stderr) = run_firewall_raw(&scratch_no_cells, Some("M0"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 2, "missing firewall_cells must fail: {doc:?}");
    assert!(find_kinds(doc).contains(&"missing-firewall-field"));
}

#[test]
fn critical_path_agrees_with_m1() {
    let root = repo_root();
    let (code, bytes, stderr) = run_firewall_raw(&root, Some("M1"));
    let adm = parse_report(code, &bytes, &stderr);
    assert_eq!(
        code,
        0,
        "real tree M1 check must pass: {:?}",
        adm.root().value
    );

    // Planted negative control: set critical_path = true on FD-FT without M1 in required_at.
    let scratch = copy_real_inputs("critical_path_ft");
    let orig = fs::read_to_string(scratch.join("franken-stack.lock")).expect("read lock");
    let mutated = replace_in_block(
        &orig,
        "FD-FT",
        "first_needed = \"M0\"",
        "first_needed = \"M0\"\ncritical_path = true",
    );
    fs::write(scratch.join("franken-stack.lock"), mutated).expect("write mutated lock");
    let (code, bytes, stderr) = run_firewall_raw(&scratch, Some("M1"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 2, "critical_path=true on FD-FT must fail: {doc:?}");
    assert!(
        find_kinds(doc).contains(&"firewall.critical-path-mismatch"),
        "expected firewall.critical-path-mismatch, got {:?}",
        find_kinds(doc)
    );
}

#[test]
fn firewall_report_matches_fixture() {
    let root = repo_root();
    let fixture =
        fs::read_to_string(root.join("crates/frob-conformance/tests/fixtures/firewall_table.md"))
            .expect("read firewall_table.md fixture");

    let (code, bytes, stderr) = run_firewall_raw(&root, Some("M0"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 0, "M0 report failed: {doc:?}\nstderr={stderr}");
    let facts = jget(doc, "facts").expect("facts");
    let rendered_table = jstr(facts, "table_markdown").expect("facts.table_markdown");
    assert_eq!(
        rendered_table, fixture,
        "rendered dependency-firewall table drifted from checked-in fixture"
    );

    // Human-readable output prints the three lists, M0 owed admissions, and the table.
    let (hcode, hstdout, hstderr) = run_firewall_human(&root, Some("M0"));
    assert_eq!(hcode, 0, "human report failed: {hstderr}");
    assert!(hstdout.contains(&fixture), "human output missing table");
    assert!(hstdout.contains("Required and admitted"));
    assert!(hstdout.contains("Required and not admitted"));
    assert!(hstdout.contains("Optional"));
    for owed in [
        "toolchain",
        "frankensim",
        "asupersync",
        "frankensqlite",
        "frankentorch",
        "cudarc",
        "frankensympy",
        "franken_numpy",
        "fastmcp_rust",
    ] {
        assert!(
            hstdout.contains(owed),
            "M0 human report missing owed admission `{owed}`:\n{hstdout}"
        );
    }

    // Metamorphic check: reversing all 18 [[foundation]] blocks yields the exact same
    // table and classification verdict.
    let scratch = copy_real_inputs("metamorphic_reorder");
    let orig = fs::read_to_string(scratch.join("franken-stack.lock")).expect("read lock");
    let first_fd = orig.find("[[foundation]]").expect("first [[foundation]]");
    let header = &orig[..first_fd];
    let mut blocks: Vec<String> = Vec::new();
    let mut pos = first_fd;
    while pos < orig.len() {
        let next = orig[pos + 1..]
            .find("\n[[foundation]]")
            .map_or(orig.len(), |off| pos + 1 + off + 1);
        blocks.push(orig[pos..next].trim_end().to_owned());
        pos = next;
    }
    assert_eq!(blocks.len(), 18);
    blocks.reverse();
    let reordered = format!("{header}{}\n", blocks.join("\n\n"));
    fs::write(scratch.join("franken-stack.lock"), reordered).expect("write reordered lock");
    let (rcode, rbytes, rstderr) = run_firewall_raw(&scratch, Some("M0"));
    let radm = parse_report(rcode, &rbytes, &rstderr);
    let rdoc = &radm.root().value;
    assert_eq!(
        rcode, 0,
        "reordered lock failed: {rdoc:?}\nstderr={rstderr}"
    );
    let rfacts = jget(rdoc, "facts").expect("rfacts");
    assert_eq!(jstr(rfacts, "table_markdown"), Some(fixture.as_str()));
    assert_eq!(
        jstr(rfacts, "stack_lock_digest"),
        jstr(facts, "stack_lock_digest")
    );
    assert_eq!(
        jint(rfacts, "required_missing_count"),
        jint(facts, "required_missing_count")
    );
}

#[test]
fn m1_requires_exactly_three() {
    let root = repo_root();
    let (code, bytes, stderr) = run_firewall_raw(&root, Some("M1"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 0, "M1 report failed: {doc:?}");
    let facts = jget(doc, "facts").expect("facts");

    let mut m1_ids: BTreeSet<String> = BTreeSet::new();
    for key in ["required_admitted", "required_not_admitted"] {
        if let Some(arr) = jarr(facts, key) {
            for sp in arr {
                if let Some(id) = jstr(&sp.value, "id") {
                    m1_ids.insert(id.to_owned());
                }
            }
        }
    }
    let expected: BTreeSet<String> = ["FD-ASUP", "FD-FSIM", "FD-FSQL"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(m1_ids, expected, "frozen M1 required set must be exact");

    // Negative control: adding a 4th foundation to M1 required_at fails.
    let scratch = copy_real_inputs("m1_fourth");
    let orig = fs::read_to_string(scratch.join("franken-stack.lock")).expect("read lock");
    let mutated = replace_in_block(
        &orig,
        "FD-FT",
        "required_at = [\"M2\", \"M4\"]",
        "required_at = [\"M1\", \"M2\", \"M4\"]",
    );
    fs::write(scratch.join("franken-stack.lock"), mutated).expect("write mutated lock");
    let (code, bytes, stderr) = run_firewall_raw(&scratch, Some("M1"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 2, "4th foundation at M1 must fail: {doc:?}");
    assert!(
        find_kinds(doc).contains(&"firewall.m1-required-set"),
        "expected firewall.m1-required-set, got {:?}",
        find_kinds(doc)
    );
}

#[test]
fn last_five_rows_never_required() {
    let root = repo_root();
    let raw = fs::read(root.join("franken-stack.lock")).expect("read franken-stack.lock");
    let parsed = toml::parse(&raw).expect("parse lock");
    let rows = parsed
        .get("foundation")
        .and_then(TomlValue::as_array)
        .expect("foundation array");
    for target in ["FD-FTUI", "FD-F3D", "FD-FDGR", "FD-FTX", "FD-FFW"] {
        let row = rows
            .iter()
            .filter_map(|sp| sp.value.as_table())
            .find(|t| t.get("id").and_then(TomlValue::as_str) == Some(target))
            .unwrap_or_else(|| panic!("missing {target}"));
        let req = row
            .get("required_at")
            .and_then(TomlValue::as_array)
            .expect("required_at");
        assert!(req.is_empty(), "{target} must have empty required_at");
    }

    // Negative control 1: marking one of the last five rows required fails.
    let scratch = copy_real_inputs("last_five_required");
    let orig = fs::read_to_string(scratch.join("franken-stack.lock")).expect("read lock");
    let mutated = replace_in_block(
        &orig,
        "FD-FTUI",
        "required_at = []\noptional_at = [\"M3\"]",
        "required_at = [\"M3\"]\noptional_at = []",
    );
    fs::write(scratch.join("franken-stack.lock"), mutated).expect("write mutated lock");
    let (code, bytes, stderr) = run_firewall_raw(&scratch, Some("M3"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 2, "FD-FTUI required at M3 must fail: {doc:?}");
    let kinds = find_kinds(doc);
    assert!(
        kinds.contains(&"firewall.last-five-required"),
        "expected firewall.last-five-required, got {kinds:?}"
    );
    assert!(
        kinds.contains(&"firewall.parenthesized-required"),
        "expected firewall.parenthesized-required, got {kinds:?}"
    );

    // Negative control 2: marking a parenthesized cell on a non-last-five row required fails.
    let scratch2 = copy_real_inputs("parenthesized_fnp");
    let mutated2 = replace_in_block(
        &orig,
        "FD-FNP",
        "required_at = [\"M2\"]\noptional_at = [\"M1\", \"M3\"]",
        "required_at = [\"M2\", \"M3\"]\noptional_at = [\"M1\"]",
    );
    fs::write(scratch2.join("franken-stack.lock"), mutated2).expect("write mutated lock");
    let (code, bytes, stderr) = run_firewall_raw(&scratch2, Some("M3"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(
        code, 2,
        "parenthesized cell marked required must fail: {doc:?}"
    );
    assert!(find_kinds(doc).contains(&"firewall.parenthesized-required"));
}

#[test]
fn required_gate_classification() {
    // Case A: pass -> admitted; killed: fallback adopted with fallback text -> fallback-adopted;
    // not-run -> missing.
    let scratch = copy_real_inputs("classify_m1_a");
    write_synthetic_gates(
        &scratch,
        &[
            ("INT-ASUP-01", "M0", "pass", None, None),
            ("INT-ASUP-02", "M2", "pass", None, None),
            (
                "INT-FSQL-01",
                "M0",
                "killed: fallback adopted",
                Some("KILL-FSQL"),
                Some("An append-only JSON-lines ledger with the same schema; LRU eviction."),
            ),
            ("INT-FSIM-01", "M0", "not-run", None, None),
        ],
    );
    let (code, bytes, stderr) = run_firewall_raw(&scratch, Some("M1"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(
        code, 0,
        "classification with missing required foundations must not fail N33b-01 (verdict is N40-07): {doc:?}\nstderr={stderr}"
    );
    let facts = jget(doc, "facts").expect("facts");
    assert_eq!(jint(facts, "required_admitted_count"), Some(1));
    assert_eq!(jint(facts, "required_fallback_adopted_count"), Some(1));
    assert_eq!(jint(facts, "required_missing_count"), Some(1));
    assert_eq!(
        jarr(facts, "required_admitted")
            .and_then(|a| a.first())
            .and_then(|e| jstr(&e.value, "id")),
        Some("FD-ASUP")
    );
    assert_eq!(
        jarr(facts, "required_fallback_adopted")
            .and_then(|a| a.first())
            .and_then(|e| jstr(&e.value, "id")),
        Some("FD-FSQL")
    );
    assert_eq!(
        jarr(facts, "required_missing")
            .and_then(|a| a.first())
            .and_then(|e| jstr(&e.value, "id")),
        Some("FD-FSIM")
    );

    // Case B: fail, blocked, and killed WITHOUT fallback text -> ALL classify as missing.
    let scratch_b = copy_real_inputs("classify_m1_b");
    write_synthetic_gates(
        &scratch_b,
        &[
            ("INT-ASUP-01", "M0", "fail", None, None),
            ("INT-FSQL-01", "M0", "blocked", None, None),
            ("INT-FSIM-01", "M0", "killed", Some("KILL-FSIM"), Some("")),
        ],
    );
    let (code, bytes, stderr) = run_firewall_raw(&scratch_b, Some("M1"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 0, "case B classification failed: {doc:?}");
    let facts = jget(doc, "facts").expect("facts");
    assert_eq!(jint(facts, "required_admitted_count"), Some(0));
    assert_eq!(jint(facts, "required_fallback_adopted_count"), Some(0));
    assert_eq!(jint(facts, "required_missing_count"), Some(3));

    // Negative control: required foundation whose admission gate is missing from gates.toml fails.
    let scratch_c = copy_real_inputs("missing_admission_gate");
    let orig_gates = fs::read_to_string(scratch_c.join("registries/gates.toml")).expect("gates");
    let stripped = orig_gates.replace("id = \"INT-CUDA-01\"", "id = \"INT-CUDA-99\"");
    fs::write(scratch_c.join("registries/gates.toml"), stripped).expect("write stripped gates");
    let (code, bytes, stderr) = run_firewall_raw(&scratch_c, Some("M0"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 2, "missing admission gate must fail: {doc:?}");
    assert!(
        find_kinds(doc).contains(&"firewall.missing-admission-gate"),
        "expected firewall.missing-admission-gate, got {:?}",
        find_kinds(doc)
    );
}

#[test]
fn fastmcp_m7_is_optional() {
    let root = repo_root();
    let raw = fs::read(root.join("franken-stack.lock")).expect("read lock");
    let parsed = toml::parse(&raw).expect("parse lock");
    let fmcp = parsed
        .get("foundation")
        .and_then(TomlValue::as_array)
        .expect("foundations")
        .iter()
        .filter_map(|sp| sp.value.as_table())
        .find(|t| t.get("id").and_then(TomlValue::as_str) == Some("FD-FMCP"))
        .expect("FD-FMCP row");
    let req: Vec<&str> = fmcp
        .get("required_at")
        .and_then(TomlValue::as_array)
        .expect("required_at")
        .iter()
        .filter_map(|v| v.value.as_str())
        .collect();
    let opt: Vec<&str> = fmcp
        .get("optional_at")
        .and_then(TomlValue::as_array)
        .expect("optional_at")
        .iter()
        .filter_map(|v| v.value.as_str())
        .collect();
    assert!(opt.contains(&"M7"), "M7 must be in FD-FMCP optional_at");
    assert!(
        !req.contains(&"M7"),
        "M7 must NOT be in FD-FMCP required_at"
    );

    let (code, bytes, stderr) = run_firewall_raw(&root, Some("M7"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 0, "M7 report must succeed: {doc:?}");
    let opt_ids: Vec<&str> = jget(doc, "facts")
        .and_then(|f| jarr(f, "optional"))
        .expect("optional array")
        .iter()
        .filter_map(|e| jstr(&e.value, "id"))
        .collect();
    assert_eq!(opt_ids, vec!["FD-FMCP"]);

    // Negative control: moving M7 into FD-FMCP required_at fails.
    let scratch = copy_real_inputs("fmcp_m7_req");
    let orig = fs::read_to_string(scratch.join("franken-stack.lock")).expect("read lock");
    let mutated = replace_in_block(
        &orig,
        "FD-FMCP",
        "required_at = [\"M3\", \"M4\"]\noptional_at = [\"M1\", \"M7\"]",
        "required_at = [\"M3\", \"M4\", \"M7\"]\noptional_at = [\"M1\"]",
    );
    fs::write(scratch.join("franken-stack.lock"), mutated).expect("write mutated lock");
    let (code, bytes, stderr) = run_firewall_raw(&scratch, Some("M7"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(code, 2, "M7 marked required on FD-FMCP must fail: {doc:?}");
    assert!(find_kinds(doc).contains(&"firewall.parenthesized-required"));
}

#[test]
fn optional_gate_any_status_is_reported_not_failed() {
    let scratch = copy_real_inputs("optional_statuses");
    write_synthetic_gates(
        &scratch,
        &[
            ("INT-FSYM-01", "M0", "pass", None, None),
            ("INT-FSYM-02", "M0", "pass", None, None),
            ("INT-FMCP-01", "M0", "fail", None, None),
            ("INT-FNP-01", "M0", "blocked", None, None),
            ("INT-FNP-02", "M0", "blocked", None, None),
            ("INT-FSIM-01", "M0", "not-run", None, None),
        ],
    );
    let (code, bytes, stderr) = run_firewall_raw(&scratch, Some("M1"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(
        code, 0,
        "optional gate failures must never fail firewall check: {doc:?}\nstderr={stderr}"
    );
    let facts = jget(doc, "facts").expect("facts");
    assert_eq!(jint(facts, "optional_admitted_count"), Some(1));
    assert_eq!(jint(facts, "optional_not_admitted_count"), Some(3));
    let opt_arr = jarr(facts, "optional").expect("optional array");
    for sp in opt_arr {
        let item = &sp.value;
        let id = jstr(item, "id").unwrap_or("");
        let cls = jstr(item, "class").unwrap_or("");
        let status_text = jstr(item, "status_text").unwrap_or("");
        if id == "FD-FSYM" {
            assert_eq!(cls, "admitted");
            assert_eq!(status_text, "admitted");
        } else {
            assert_eq!(cls, "not-admitted");
            assert_eq!(status_text, "used only if admitted: not admitted");
        }
    }
}

/// Minimal canonical `frob.stack-receipt/1` writer for `stale_admission_detected`.
struct SyntheticReceipt<'a> {
    repo_rev: &'a str,
    fsim_rev: &'a str,
}

impl Canonical for SyntheticReceipt<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|obj| {
            obj.object("build_env", |env| {
                env.str("FRANKENSIM_DEPGRAPH_SALT", "franken-robotics-dev-v1")?;
                Ok(())
            })?;
            obj.array("commands", |_a| Ok(()))?;
            obj.array("duplicates", |_a| Ok(()))?;
            obj.array("lockfiles", |_a| Ok(()))?;
            obj.array("patches", |_a| Ok(()))?;
            obj.array("profile_overrides", |_a| Ok(()))?;
            obj.bool("repo_dirty", false)?;
            obj.str("repo_rev", self.repo_rev)?;
            obj.null("repo_tree_hash")?;
            obj.str("schema", "frob.stack-receipt/1")?;
            obj.array("siblings", |arr| {
                arr.push_object(|s| {
                    s.bool("dirty", false)?;
                    s.str("fd", "FD-FSIM")?;
                    s.array("features", |fa| {
                        fa.push_str("referee");
                        fa.push_str("geometry");
                        fa.push_str("ledger");
                        Ok(())
                    })?;
                    s.object("own_lock", |ol| {
                        ol.bool("agrees", true)?;
                        ol.str("class", "on-pin")?;
                        ol.null("file")?;
                        ol.null("hash")?;
                        ol.null("reason")?;
                        Ok(())
                    })?;
                    s.str("rev", self.fsim_rev)?;
                    s.null("tree_hash")?;
                    Ok(())
                })?;
                Ok(())
            })?;
            obj.str("toolchain", "nightly-2026-08-31")?;
            Ok(())
        })
    }
}

fn git_cmd(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("run git in scratch repo");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn stale_admission_detected() {
    // 1. Source-level authority assertion: firewall.rs production code delegates to
    //    `admission::never_inherited` and performs zero pin/sibling_rev comparison itself.
    let fw_src = fs::read_to_string(repo_root().join("crates/xtask/src/stack/firewall.rs"))
        .expect("read firewall.rs");
    let prod_src = fw_src.split("#[cfg(test)]").next().unwrap_or(&fw_src);
    assert!(
        prod_src.contains("admission::never_inherited("),
        "firewall.rs must call admission::never_inherited"
    );
    assert!(
        !prod_src.contains("sibling_rev") && !prod_src.contains("git_rev"),
        "firewall.rs production code must not compare sibling_rev or git_rev directly; delegate to N33a-07's never_inherited"
    );

    // 2. Plant a valid passing admission record at OLD_REV while franken-stack.lock pins NEW_REV.
    let scratch = copy_real_inputs("stale_admission");
    let old_rev = "1111111111111111111111111111111111111111";
    let new_rev = "2222222222222222222222222222222222222222";

    fs::write(
        scratch.join("Cargo.lock"),
        "# synthetic Cargo.lock\nversion = 4\n\n\
         [[package]]\nname = \"fs-contact\"\nversion = \"0.1.0\"\n\n\
         [[package]]\nname = \"fs-ga\"\nversion = \"0.1.0\"\n\n\
         [[package]]\nname = \"fs-mbd\"\nversion = \"0.1.0\"\n\n\
         [[package]]\nname = \"fs-query\"\nversion = \"0.1.0\"\n\n\
         [[package]]\nname = \"fs-time\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.lock");

    git_cmd(&scratch, &["init", "-q", "-b", "main"]);
    git_cmd(&scratch, &["add", "."]);
    git_cmd(&scratch, &["commit", "-q", "-m", "init synthetic"]);
    let repo_rev = git_cmd(&scratch, &["rev-parse", "HEAD"]);

    let sr = SyntheticReceipt {
        repo_rev: &repo_rev,
        fsim_rev: old_rev,
    };
    let sr_bytes = to_canonical(&sr).expect("canonical receipt");
    let sr_hash = hash_blob(sr_bytes.as_bytes()).to_hex();
    fs::create_dir_all(scratch.join("receipts/outputs")).expect("mkdir receipts/outputs");
    fs::write(
        scratch.join(format!("receipts/{sr_hash}.json")),
        sr_bytes.as_bytes(),
    )
    .expect("write receipt");

    let output_bytes = b"Checking frob-fsim v0.1.0\nFinished dev profile in 0.8s\n";
    let output_hash = hash_blob(output_bytes).to_hex();
    fs::write(
        scratch.join(format!("receipts/outputs/{output_hash}.txt")),
        output_bytes,
    )
    .expect("write output blob");

    let rec = AdmissionRecord {
        schema: ADMISSION_SCHEMA.to_owned(),
        gate: "INT-FSIM-01".to_owned(),
        foundation: "FD-FSIM".to_owned(),
        covers: AdmissionCovers {
            crates: vec![
                "fs-contact".to_owned(),
                "fs-ga".to_owned(),
                "fs-mbd".to_owned(),
                "fs-query".to_owned(),
                "fs-time".to_owned(),
            ],
            groups: Vec::new(),
            tool: None,
        },
        repo_rev,
        workspace: "core".to_owned(),
        stack_receipt: format!("sr:{sr_hash}"),
        sibling_rev: Some(old_rev.to_owned()),
        toolchain: "nightly-2026-08-31".to_owned(),
        harness_receipt: Some("a".repeat(64)),
        command: vec![
            "cargo".to_owned(),
            "check".to_owned(),
            "--all-targets".to_owned(),
            "-p".to_owned(),
            "frob-fsim".to_owned(),
        ],
        exit: 0,
        output_hash,
        output_excerpt: "Finished dev profile in 0.8s\n".to_owned(),
        measured: vec![MeasuredEntry {
            name: "cold_check_s".to_owned(),
            value: Some(MeasureNum::Int(30)),
            unit: "s".to_owned(),
            threshold: MeasureNum::Int(3600),
            relation: MeasureRelation::Le,
        }],
        controls: vec![ControlResult {
            id: "NC-FSIM-01".to_owned(),
            caught: true,
        }],
        facts_reread: vec![FactReread {
            fact: "fs-contact MAX_CONTACTS".to_owned(),
            path: "crates/fs-contact/src/sustained/solve.rs:26".to_owned(),
            value: "21".to_owned(),
        }],
        status: AdmissionStatus::Pass,
        host: HostInfo {
            class: "m5-ultra".to_owned(),
            fingerprint: None,
        },
        recorded: RecordedBy {
            date: "2026-11-24T22:00:00Z".to_owned(),
            session: "session:reviewer".to_owned(),
            implemented_by: "session:author".to_owned(),
        },
    };
    let rec_canon = rec
        .to_canonical_bytes()
        .expect("canonical admission record");
    let rec_hash = hash_blob(rec_canon.as_bytes()).to_hex();
    let rec_dir = scratch.join("receipts/admissions/INT-FSIM-01");
    fs::create_dir_all(&rec_dir).expect("mkdir admissions dir");
    fs::write(
        rec_dir.join(format!("{rec_hash}.json")),
        rec_canon.as_bytes(),
    )
    .expect("write admission record");

    let orig_lock = fs::read_to_string(scratch.join("franken-stack.lock")).expect("read lock");
    let live_pin = orig_lock
        .split("\n[[foundation]]")
        .find(|block| block.contains("\nid = \"FD-FSIM\"\n"))
        .and_then(|block| block.lines().find(|line| line.starts_with("git_rev = ")))
        .expect("FD-FSIM row has a git_rev");
    let stale_lock = replace_in_block(
        &orig_lock,
        "FD-FSIM",
        live_pin,
        &format!("git_rev = \"{new_rev}\""),
    );
    fs::write(scratch.join("franken-stack.lock"), &stale_lock).expect("write stale lock");

    let (code, bytes, stderr) = run_firewall_raw(&scratch, Some("M1"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(
        code, 2,
        "stale admission record for required FD-FSIM must fail: {doc:?}\nstderr={stderr}"
    );
    let kinds = find_kinds(doc);
    assert!(
        kinds.contains(&"admission-stale"),
        "expected admission-stale from never_inherited, got kinds={kinds:?} findings={:?}",
        find_findings(doc)
    );
    assert!(
        find_findings(doc)
            .iter()
            .any(|(rule, subj, _)| *rule == "stack.admission" && subj.starts_with("FD-FSIM:")),
        "expected stack.admission finding for FD-FSIM, got {:?}",
        find_findings(doc)
    );

    // Positive control: pin matches old_rev -> zero stale findings.
    let fresh_lock = replace_in_block(
        &orig_lock,
        "FD-FSIM",
        live_pin,
        &format!("git_rev = \"{old_rev}\""),
    );
    fs::write(scratch.join("franken-stack.lock"), &fresh_lock).expect("write matching lock");
    let (code_ok, bytes_ok, stderr_ok) = run_firewall_raw(&scratch, Some("M1"));
    let adm_ok = parse_report(code_ok, &bytes_ok, &stderr_ok);
    let doc_ok = &adm_ok.root().value;
    assert_eq!(
        code_ok, 0,
        "matching admission pin must pass cleanly: {doc_ok:?}\nstderr={stderr_ok}"
    );
    let checked = jget(doc_ok, "facts")
        .and_then(|f| jint(f, "stale_admissions_checked"))
        .unwrap_or(0);
    assert!(checked >= 5, "expected >=5 checked uses, got {checked}");
}

#[test]
fn both_required_and_optional_rejected() {
    let scratch = copy_real_inputs("both_req_and_opt");
    let orig = fs::read_to_string(scratch.join("franken-stack.lock")).expect("read lock");
    let mutated = replace_in_block(
        &orig,
        "FD-CUDA",
        "required_at = [\"M2\"]\noptional_at = []",
        "required_at = [\"M2\"]\noptional_at = [\"M2\"]",
    );
    fs::write(scratch.join("franken-stack.lock"), mutated).expect("write conflicting lock");
    let (code, bytes, stderr) = run_firewall_raw(&scratch, Some("M0"));
    let adm = parse_report(code, &bytes, &stderr);
    let doc = &adm.root().value;
    assert_eq!(
        code, 2,
        "milestone in both required_at and optional_at must fail: {doc:?}"
    );
    assert!(
        find_kinds(doc).contains(&"conflicting-firewall-milestone"),
        "expected conflicting-firewall-milestone, got {:?}",
        find_kinds(doc)
    );
}
