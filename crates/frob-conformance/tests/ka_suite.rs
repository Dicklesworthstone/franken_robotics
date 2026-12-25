#![deny(unsafe_code)]

//! Suite-consumption known-answer registry tests (`N33-KA`, KA-767 to KA-780, Appendix M.32).
//!
//! Exercises the single live `crates/frob-conformance/registry/known_answers.toml`, the 14
//! `docs/derivations/suite-*.md` derivation files (both in-process Rust closed-form recomputation
//! and deterministic stdlib-only Python execution), `registries/gates.toml`, `idmap.json`, and
//! `N38b-05` seeding (`seed_tree`) on isolated scratch copies with zero mocks.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{RULE_GATES_PATH, seed_tree};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    Eligibility, RegistryReport, ValidationOptions, is_no_stated_control, load_and_validate,
    load_derivation_file, parse_and_validate, scan_second_files, validate_ids_and_history,
};
use frob_conformance::pilots::PILOTS_PATH;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, KNOWN_ANSWERS_PATH, KnownAnswers, Row, Tolerance,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const SUITE_START: u32 = 767;
const SUITE_END: u32 = 780;

struct ExpectedSuiteRow {
    id: &'static str,
    section: &'static str,
    owner: &'static str,
    fixture: &'static str,
    tier: &'static str,
    sites: &'static [&'static str],
    label: &'static str,
    due: &'static str,
    control_kind: ControlKind,
}

const EXPECTED_ROWS: &[ExpectedSuiteRow] = &[
    ExpectedSuiteRow {
        id: "KA-767",
        section: "§33.5",
        owner: "GATE-WS-01",
        fixture: "suite-stack-receipt",
        tier: "G5",
        sites: &["host"],
        label: "DESIGN",
        due: "M0",
        control_kind: ControlKind::PlantedInput,
    },
    ExpectedSuiteRow {
        id: "KA-768",
        section: "§33.9",
        owner: "INT-FSIM-13",
        fixture: "suite-floquet-monodromy",
        tier: "G1",
        sites: &["host"],
        label: "DESIGN",
        due: "M3",
        control_kind: ControlKind::PlantedInput,
    },
    ExpectedSuiteRow {
        id: "KA-769",
        section: "§33.9",
        owner: "INT-FSIM-14",
        fixture: "suite-ranking-flip-uq",
        tier: "G1",
        sites: &["host"],
        label: "DESIGN",
        due: "M3",
        control_kind: ControlKind::PlantedInput,
    },
    ExpectedSuiteRow {
        id: "KA-770",
        section: "§33.9",
        owner: "INT-FSIM-15",
        fixture: "suite-tolerance-variance-mesh",
        tier: "G1",
        sites: &["host"],
        label: "DESIGN",
        due: "M5",
        control_kind: ControlKind::PlantedInput,
    },
    ExpectedSuiteRow {
        id: "KA-771",
        section: "§33.9",
        owner: "INT-FSIM-16",
        fixture: "suite-incremental-recompute",
        tier: "G3",
        sites: &["host"],
        label: "DESIGN",
        due: "M1",
        control_kind: ControlKind::Mutation,
    },
    ExpectedSuiteRow {
        id: "KA-772",
        section: "§33.9",
        owner: "INT-FSIM-17",
        fixture: "suite-poiseuille-multiphysics",
        tier: "G1",
        sites: &["referee"],
        label: "DESIGN",
        due: "M6",
        control_kind: ControlKind::PlantedInput,
    },
    ExpectedSuiteRow {
        id: "KA-773",
        section: "§33.11 row 1",
        owner: "INT-FSIM-06",
        fixture: "suite-ppo-clip-surrogate",
        tier: "G1",
        sites: &["host"],
        label: "DESIGN",
        due: "M0",
        control_kind: ControlKind::Mutation,
    },
    ExpectedSuiteRow {
        id: "KA-774",
        section: "§33.11 row 1",
        owner: "INT-FSIM-06",
        fixture: "suite-ppo-critic-packed",
        tier: "G1",
        sites: &["host"],
        label: "DESIGN",
        due: "M0",
        control_kind: ControlKind::Mutation,
    },
    ExpectedSuiteRow {
        id: "KA-775",
        section: "§33.11 row 2",
        owner: "INT-FSIM-05",
        fixture: "suite-planar-drive-curvature",
        tier: "G1",
        sites: &["host", "referee"],
        label: "DESIGN",
        due: "M0",
        // The reported branch is the sibling's code, so NC-2799 plants it in our harness.
        control_kind: ControlKind::PlantedInput,
    },
    ExpectedSuiteRow {
        id: "KA-776",
        section: "§33.11 row 2",
        owner: "INT-FSIM-05",
        fixture: "suite-planar-chord-sinc",
        tier: "G1",
        sites: &["host"],
        label: "DESIGN",
        due: "M0",
        control_kind: ControlKind::Mutation,
    },
    ExpectedSuiteRow {
        id: "KA-777",
        section: "§33.11 row 3",
        owner: "INT-FNP-02",
        fixture: "suite-numpy-stride-views",
        tier: "G1",
        sites: &["host"],
        label: "DESIGN",
        due: "M0",
        control_kind: ControlKind::Mutation,
    },
    ExpectedSuiteRow {
        id: "KA-778",
        section: "§33.11 row 4",
        owner: "INT-FSIM-07",
        fixture: "suite-wheel-riser-contact",
        tier: "G1",
        sites: &["referee"],
        label: "FACT",
        due: "M1",
        control_kind: ControlKind::PlantedInput,
    },
    ExpectedSuiteRow {
        id: "KA-779",
        section: "§33.12",
        owner: "INT-TOOLCHAIN-01",
        fixture: "suite-units-escape-hatch",
        tier: "G0",
        sites: &["host"],
        label: "DESIGN",
        due: "M0",
        control_kind: ControlKind::PlantedInput,
    },
    ExpectedSuiteRow {
        id: "KA-780",
        section: "§33.14",
        owner: "INT-FSIM-18",
        fixture: "suite-fsim-worker-rollout",
        tier: "G5",
        sites: &["referee"],
        label: "DESIGN",
        due: "M0",
        control_kind: ControlKind::PlantedInput,
    },
];

fn workspace_root() -> PathBuf {
    for var in [
        "FROB_SUITE_KA_ROOT",
        "FROB_KA_ROOT",
        "FROB_CONFORMANCE_ROOT",
    ] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("ka-suite-{tag}-{}-{n}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn load_live(ws: &Path) -> (KnownAnswers, RegistryReport) {
    let opts = ValidationOptions::for_root(ws);
    load_and_validate(ws, &opts).expect("load and validate live known_answers.toml")
}

fn suite_ids() -> Vec<String> {
    (SUITE_START..=SUITE_END)
        .map(|n| format!("KA-{n:03}"))
        .collect()
}

fn suite_rows(ka: &KnownAnswers) -> Vec<&Row> {
    suite_ids()
        .iter()
        .map(|id| {
            let row = ka.get(id);
            assert!(row.is_some(), "missing required suite row `{id}`");
            row.expect("checked Some above")
        })
        .collect()
}

fn load_exported_bead_keys(path: &Path) -> BTreeSet<String> {
    let text = fs::read_to_string(path).expect("read idmap.json");
    let mut keys = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut expect_key = true;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                let mut s = String::new();
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        s.push(bytes[i + 1] as char);
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        s.push(bytes[i] as char);
                        i += 1;
                    }
                }
                if expect_key {
                    keys.insert(s);
                    expect_key = false;
                }
            }
            b',' => {
                expect_key = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    keys
}

fn push_csv(out: &mut Vec<String>, raw: &str) {
    for tok in raw.split(',') {
        let k = tok.trim();
        if !k.is_empty() {
            out.push(k.to_owned());
        }
    }
}

fn collect_front_matter_beads(ws: &Path, deriv_rel: &str) -> Vec<String> {
    let parsed = load_derivation_file(ws, deriv_rel);
    assert!(parsed.is_ok(), "parse derivation `{deriv_rel}`: {parsed:?}");
    let df = parsed
        .expect("checked Ok")
        .expect("derivation file must exist");
    let mut out = Vec::new();
    if let Some(ref c) = df.front_matter.carrier {
        push_csv(&mut out, c);
    }
    for e in &df.front_matter.row_entries {
        if let Some(ref c) = e.carrier {
            push_csv(&mut out, c);
        }
        for t in &e.tests {
            if let Some(start) = t.rfind('(')
                && let Some(end) = t.rfind(')')
                && end > start + 1
            {
                let tag = t[start + 1..end].trim();
                if !tag.is_empty() {
                    out.push(tag.to_owned());
                }
            }
        }
    }
    out
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("mkdir scratch subdir");
    for entry in fs::read_dir(src).expect("read source dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_all(&path, &target);
        } else if path.is_file() {
            fs::copy(&path, &target).expect("copy scratch support file");
        }
    }
}

fn copy_seed_scratch(ws: &Path, tag: &str) -> PathBuf {
    let seed_ws = scratch_dir(tag);
    for rel in [
        GATES_PATH,
        RULE_GATES_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        PILOTS_PATH,
        "crates/frob-conformance/registry/allocations.toml",
        "crates/frob-conformance/registry/seed_map.toml",
        "crates/frob-conformance/registry/seed_findings.toml",
    ] {
        let src = ws.join(rel);
        if src.is_file() {
            let dst = seed_ws.join(rel);
            fs::create_dir_all(dst.parent().expect("parent")).expect("mkdir");
            fs::copy(&src, &dst).expect("copy scratch file");
        }
    }
    for dir_rel in ["docs/pilots", "receipts/pilots"] {
        let src_dir = ws.join(dir_rel);
        if src_dir.is_dir() {
            copy_dir_all(&src_dir, &seed_ws.join(dir_rel));
        }
    }
    seed_ws
}

fn extract_python_block(md: &str) -> Option<String> {
    let marker = "```python\n";
    let start = md.find(marker)? + marker.len();
    let rest = &md[start..];
    let end = rest.find("\n```")?;
    Some(rest[..end].to_owned())
}

/// Deterministic Taylor series for `erf(x)` accurate to `< 1e-16` for `|x| <= 1`.
fn erf_series(x: f64) -> f64 {
    let two_over_sqrt_pi = 2.0 / std::f64::consts::PI.sqrt();
    let mut sum = 0.0_f64;
    let mut term = x;
    let x2 = x * x;
    for n in 0..28_u32 {
        sum += term / f64::from(2 * n + 1);
        term *= -x2 / f64::from(n + 1);
    }
    two_over_sqrt_pi * sum
}

/// Standard normal CDF `Φ(z) = 0.5 * (1 + erf(z / sqrt(2)))`.
fn normal_cdf(z: f64) -> f64 {
    0.5 * (1.0 + erf_series(z / std::f64::consts::SQRT_2))
}

// ---------------------------------------------------------------------------
// 1. suite_ka_one_file
// ---------------------------------------------------------------------------

#[test]
fn suite_ka_one_file() {
    let ws = workspace_root();

    // No chapter file and no legacy derivation directory may exist.
    assert!(
        !ws.join("crates/frob-conformance/registry/known_answers/suite.toml")
            .exists(),
        "forbidden second known-answer file suite.toml must not exist"
    );
    assert!(
        !ws.join("crates/frob-conformance/derivations/suite")
            .exists(),
        "legacy crates/frob-conformance/derivations/suite directory must not exist"
    );

    // Scratch copy moving a row into `registry/known_answers/suite.toml` is refused with KaSecondFile.
    let bad_ws = scratch_dir("second-file");
    let bad_file = bad_ws.join("crates/frob-conformance/registry/known_answers/suite.toml");
    fs::create_dir_all(bad_file.parent().expect("parent")).expect("mkdir");
    fs::write(
        &bad_file,
        "schema = \"frob.gauntlet.known-answers/1\"\n\n[[ka]]\nid = \"KA-767\"\n",
    )
    .expect("write chapter file");
    let err_second =
        scan_second_files(&bad_ws).expect_err("chapter file suite.toml must be refused");
    assert_eq!(err_second.reason, Some(HarnessReason::KaSecondFile));

    // Adding unknown key `gate` or `runs_in` to a row must fail strict schema parsing.
    let base_row = "\
schema = \"frob.gauntlet.known-answers/1\"

[[ka]]
id = \"KA-767\"
section = \"§33.5\"
owner = \"GATE-WS-01\"
fixture = \"suite-stack-receipt\"
same_as = \"\"
case = \"Stack receipt twice\"
truth = { kind = \"text\", value = \"byte-identical\" }
tolerance = { kind = \"exact\" }
tier = \"G5\"
sites = [\"host\"]
control = { text = \"Touch one tracked file\", nc = [] }
derivation = \"docs/derivations/suite-stack-receipt.md\"
label = \"DESIGN\"
due = \"M0\"
printed = \"\"
slug = \"\"
";
    let with_gate = format!("{base_row}gate = [\"GATE-WS-01\"]\n");
    let err_gate = KnownAnswers::parse_str(&with_gate, "planted-gate.toml")
        .expect_err("unknown key `gate` must fail parsing");
    assert!(
        err_gate.to_string().contains("gate"),
        "expected error naming `gate`, got: {err_gate}"
    );

    let with_runs_in = format!("{base_row}runs_in = \"xtask::check_stack\"\n");
    let err_runs = KnownAnswers::parse_str(&with_runs_in, "planted-runs-in.toml")
        .expect_err("unknown key `runs_in` must fail parsing");
    assert!(
        err_runs.to_string().contains("runs_in"),
        "expected error naming `runs_in`, got: {err_runs}"
    );
}

// ---------------------------------------------------------------------------
// 2. suite_ka_sections_owners_due
// ---------------------------------------------------------------------------

#[test]
fn suite_ka_sections_owners_due() {
    let ws = workspace_root();
    let (ka, report) = load_live(&ws);
    let known_beads = load_exported_bead_keys(&ws.join(IDMAP_PATH));

    for exp in EXPECTED_ROWS {
        let row = ka.get(exp.id).expect("expected suite row present");
        assert_eq!(row.section, exp.section, "{} section mismatch", exp.id);
        assert_eq!(row.owner, exp.owner, "{} owner mismatch", exp.id);
        assert_eq!(row.fixture, exp.fixture, "{} fixture mismatch", exp.id);
        assert!(row.same_as.is_empty(), "{} same_as must be empty", exp.id);
        assert_eq!(row.tier, exp.tier, "{} tier mismatch", exp.id);
        let exp_sites: Vec<String> = exp.sites.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(row.sites, exp_sites, "{} sites mismatch", exp.id);
        assert_eq!(row.label, exp.label, "{} label mismatch", exp.id);
        assert_eq!(row.due, exp.due, "{} due mismatch", exp.id);
        assert!(row.printed.is_empty(), "{} printed must be empty", exp.id);
        assert!(
            !matches!(row.tolerance, Tolerance::ToSet),
            "{} must not remain to-set",
            exp.id
        );
        assert!(
            !is_no_stated_control(&row.control),
            "{} must have a stated negative control",
            exp.id
        );

        let exp_deriv = format!("docs/derivations/{}.md", exp.fixture);
        assert_eq!(row.derivation, exp_deriv, "{} derivation path", exp.id);
        let df = load_derivation_file(&ws, &row.derivation)
            .expect("parse derivation")
            .expect("derivation file exists");
        assert!(
            df.front_matter.serves_row(row),
            "{} derivation must list row",
            exp.id
        );
        assert!(
            !df.front_matter.row_entries.is_empty()
                && !df.front_matter.row_entries[0].tests.is_empty(),
            "{} derivation must name carrying test path(s)",
            exp.id
        );

        let beads = collect_front_matter_beads(&ws, &row.derivation);
        assert!(!beads.is_empty(), "{} must name carrier bead keys", exp.id);
        for key in &beads {
            assert!(
                known_beads.contains(key),
                "{} names unknown carrier bead key `{key}`",
                exp.id
            );
        }

        let rrep = report.row(exp.id).expect("report row present");
        assert!(
            !rrep.has_flag(HarnessReason::BoundaryOnly),
            "{} unexpectedly flagged boundary-only: {}",
            exp.id,
            row.control.text
        );
        assert!(
            !rrep.has_state(&Eligibility::ObligationDerivation),
            "{} must not carry obligation: derivation",
            exp.id
        );
    }

    // KA-770 tolerance explicitly set to 1e-12 relative.
    let ka770 = ka.get("KA-770").expect("KA-770");
    assert_eq!(ka770.tolerance, Tolerance::Rel("1e-12".to_owned()));

    // Round-4 Note 1 (slice F-U33a): KA-771 must NOT list N33a-17 among its carriers.
    let ka771_beads =
        collect_front_matter_beads(&ws, &ka.get("KA-771").expect("KA-771").derivation);
    assert!(
        !ka771_beads.iter().any(|b| b == "N33a-17"),
        "KA-771 must drop N33a-17 per Round-4 Note 1; found {ka771_beads:?}"
    );
    assert!(
        ka771_beads.iter().any(|b| b == "N33b-15") && ka771_beads.iter().any(|b| b == "BD-111"),
        "KA-771 must carry N33b-15 and BD-111; found {ka771_beads:?}"
    );

    // KA-778 is FACT and carries obligation: rerun until admitted/re-read.
    let r778 = report.row("KA-778").expect("KA-778 report");
    assert!(
        r778.has_state(&Eligibility::ObligationRerun),
        "KA-778 FACT row must carry obligation: rerun until re-read; states={:?}",
        r778.states
    );

    // KA-779 is conditional on `BD-031: escape-hatch` and is NEVER Eligible while closed.
    let ka779 = ka.get("KA-779").expect("KA-779");
    let d779 = load_derivation_file(&ws, &ka779.derivation)
        .expect("parse KA-779 derivation")
        .expect("KA-779 derivation exists");
    let cond = d779
        .front_matter
        .conditional_on
        .as_ref()
        .expect("KA-779 must declare conditional_on");
    assert_eq!(cond.raw, "BD-031: escape-hatch");
    let r779 = report.row("KA-779").expect("KA-779 report");
    assert_eq!(
        r779.eligibility,
        Eligibility::Conditional("BD-031: escape-hatch".to_owned()),
        "KA-779 must report conditional while escape hatch is closed"
    );
    assert!(
        !r779.is_eligible(),
        "KA-779 must never be reported pass/eligible while escape hatch is closed"
    );
}

// ---------------------------------------------------------------------------
// 3. suite_ka_rows_are_fourteen_and_contiguous
// ---------------------------------------------------------------------------

#[test]
fn suite_ka_rows_are_fourteen_and_contiguous() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);

    let chapter_ids: Vec<String> = ka
        .all()
        .iter()
        .filter(|r| {
            r.id.strip_prefix("KA-")
                .and_then(|s| s.parse::<u32>().ok())
                .is_some_and(|n| (SUITE_START..=SUITE_END).contains(&n))
        })
        .map(|r| r.id.clone())
        .collect();
    let expected = suite_ids();
    assert_eq!(chapter_ids.len(), 14);
    assert_eq!(
        chapter_ids, expected,
        "suite rows must be strictly contiguous KA-767..=KA-780 with no gap or duplicate"
    );

    // Negative control: removing KA-770 must fail with MissingNumber.
    let raw_live = fs::read_to_string(ws.join(KNOWN_ANSWERS_PATH)).expect("read live toml");
    let start = raw_live
        .find("[[ka]]\nid = \"KA-770\"")
        .expect("find KA-770");
    let end = raw_live
        .find("[[ka]]\nid = \"KA-771\"")
        .expect("find KA-771");
    let without_770 = format!("{}{}", &raw_live[..start], &raw_live[end..]);
    let mut del_opts = ValidationOptions::for_root(&ws);
    del_opts.check_second_files = false;
    let err = parse_and_validate(without_770.as_bytes(), &del_opts)
        .expect_err("deleting KA-770 must fail validation");
    assert_eq!(err.reason, Some(HarnessReason::MissingNumber), "{err}");
    assert!(err.to_string().contains("KA-770"), "{err}");
}

// ---------------------------------------------------------------------------
// 4. suite_ka_derivations_reproduce (closed forms + deterministic script execution)
// ---------------------------------------------------------------------------

#[test]
fn suite_ka_derivations_reproduce() {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);

    // 1. Direct Rust closed-form checks (no external crates).
    let phi = normal_cdf(-1.0 / std::f64::consts::SQRT_2);
    assert!(
        (phi - 0.239_750_061_093_476_73_f64).abs() < 1e-15,
        "KA-769 Phi(-1/sqrt(2)) = {phi:.17}"
    );

    let two_over_pi = 2.0 / std::f64::consts::PI;
    let printed_two_over_pi: f64 = "0.6366197723675814".parse().expect("parse printed 2/pi");
    assert!(
        (two_over_pi - printed_two_over_pi).abs() < 1e-15,
        "KA-776 2/pi = {two_over_pi:.17}"
    );
    assert_eq!(format!("{two_over_pi:.16}"), "0.6366197723675814");

    // KA-777 strides: (8, 4) bytes / 4 = (2, 1) elements -> [1, 1] = 3;
    // byte origin 4 -> elem origin 1, strides (8, -4)/4 = (2, -1) -> (1, 0, 3, 2).
    let idx_1_1 = 2_i32 + 1_i32;
    assert_eq!(idx_1_1, 3);
    let mut neg_view = Vec::with_capacity(4);
    for i in 0..2_i32 {
        for j in 0..2_i32 {
            neg_view.push(1 + 2 * i - j);
        }
    }
    assert_eq!(neg_view, vec![1, 0, 3, 2]);
    assert_eq!(8 + 4, 12);

    // KA-775 (cos 32, sin 32) to eight digits.
    let c32 = 32.0_f64.cos();
    let s32 = 32.0_f64.sin();
    assert!((c32 - 0.834_223_36_f64).abs() < 5e-9, "cos 32 = {c32:.10}");
    assert!((s32 - 0.551_426_68_f64).abs() < 5e-9, "sin 32 = {s32:.10}");

    // KA-770 variance split: 0.0009 + 0.0016 = 0.0025 and sqrt(0.0025) = 0.05.
    let c1 = 1.0_f64.powi(2) * 0.03_f64.powi(2);
    let c2 = 2.0_f64.powi(2) * 0.02_f64.powi(2);
    let var_y = c1 + c2;
    assert!((c1 - 0.0009).abs() < 1e-15);
    assert!((c2 - 0.0016).abs() < 1e-15);
    assert!((var_y - 0.0025).abs() < 1e-15);
    assert!((var_y.sqrt() - 0.05).abs() < 1e-15);

    // 2. Run every derivation file's stdlib-only Python program twice and confirm byte-identical D0 output.
    let run_dir = scratch_dir("deriv-run");
    let expected_tokens: BTreeMap<&str, &[&str]> = BTreeMap::from([
        ("KA-767", &["KA-767", "byte_identical=True"][..]),
        ("KA-768", &["KA-768", "lam1=1.000000000000"][..]),
        ("KA-769", &["KA-769", "0.2397500610934767"][..]),
        (
            "KA-770",
            &[
                "KA-770",
                "c1=0.0009",
                "c2=0.0016",
                "var=0.0025",
                "sigma=0.05",
                "36%,64%",
            ][..],
        ),
        ("KA-771", &["KA-771", "omitted_key_caught=True"][..]),
        ("KA-772", &["KA-772", "u_mid=4.000000"][..]),
        ("KA-773", &["KA-773", "[0.0, -0.5, -1.0]"][..]),
        ("KA-774", &["KA-774", "grad_bias=2.000000"][..]),
        (
            "KA-775",
            &["KA-775", "0.83422336", "0.55142668", "rounds_same=True"][..],
        ),
        ("KA-776", &["KA-776", "0.6366197723675814"][..]),
        (
            "KA-777",
            &["KA-777", "idx_1_1=3", "(1, 0, 3, 2)", "buggy_idx_1_1=12"][..],
        ),
        ("KA-778", &["KA-778", "FROB-REF-721"][..]),
        ("KA-779", &["KA-779", "torque_vs_energy_rejected=True"][..]),
        (
            "KA-780",
            &["KA-780", "bit_identical=True", "FROB-REF-791"][..],
        ),
    ]);

    for row in suite_rows(&ka) {
        let body = fs::read_to_string(ws.join(&row.derivation)).expect("read derivation");
        let code = extract_python_block(&body).expect("derivation must embed stdlib python block");
        let script_path = run_dir.join(format!("{}.py", row.fixture));
        fs::write(&script_path, code.as_bytes()).expect("write scratch derivation script");

        let out1 = Command::new("python3")
            .arg("-B")
            .arg(&script_path)
            .output()
            .expect("execute python3 derivation pass 1");
        assert!(
            out1.status.success(),
            "{} derivation failed: stderr={}",
            row.id,
            String::from_utf8_lossy(&out1.stderr)
        );
        let out2 = Command::new("python3")
            .arg("-B")
            .arg(&script_path)
            .output()
            .expect("execute python3 derivation pass 2");
        assert!(out2.status.success(), "{} derivation pass 2 failed", row.id);
        assert_eq!(
            out1.stdout, out2.stdout,
            "{} derivation output must be byte-identical across runs",
            row.id
        );

        let text = String::from_utf8_lossy(&out1.stdout);
        for tok in expected_tokens
            .get(row.id.as_str())
            .expect("expected token entry")
            .iter()
        {
            assert!(
                text.contains(tok),
                "{} derivation stdout missing `{tok}`: {text}",
                row.id
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 5. suite_ka_rounding_argument
// ---------------------------------------------------------------------------

#[test]
fn suite_ka_rounding_argument() {
    let theta = black_box(32.0_f64);
    let dv = black_box(6e-13_f64);
    let track = black_box(0.5_f64);
    let dt = black_box(1.0_f64 / 400.0_f64);
    let omega = black_box(dv / track);
    let omega_dt = black_box(omega * dt);

    assert!((omega - 1.2e-12_f64).abs() < 1e-24);
    assert!((omega_dt - 3e-15_f64).abs() < 1e-27);

    let half_ulp = black_box(2.0_f64.powi(-48));
    assert!(
        half_ulp > black_box(3e-15_f64),
        "2^-48 ({half_ulp:e}) must strictly exceed 3e-15"
    );
    assert_eq!(
        black_box(theta + black_box(3e-15_f64)),
        theta,
        "32.0 + 3e-15 must round back to 32.0 in IEEE-754 f64"
    );
    assert_eq!(
        black_box(theta + omega_dt),
        theta,
        "theta + omega*dt must round back to theta in f64"
    );
}

// ---------------------------------------------------------------------------
// 6. suite_ka_every_row_has_control_and_gate (3-registry join + N38b-05 seeding)
// ---------------------------------------------------------------------------

#[test]
fn suite_ka_every_row_has_control_and_gate() {
    let ws = workspace_root();
    let gates = GateRegistry::load(&ws).expect("load registries/gates.toml");

    // Seed on an isolated scratch copy and confirm idempotence.
    let seed_ws = copy_seed_scratch(&ws, "seed-suite");
    let out1 = seed_tree(&seed_ws, None).expect("seed_tree pass 1");
    let out2 = seed_tree(&seed_ws, None).expect("seed_tree pass 2");
    assert!(out2.is_noop(), "second seeding pass must be a strict no-op");

    let ka_by_id: BTreeMap<&str, &Row> = out1
        .known_answers
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| (r.id.as_str(), r))
        .collect();
    let ctrl_by_id: BTreeMap<&str, _> = out1.controls.iter().map(|c| (c.id.as_str(), c)).collect();

    for exp in EXPECTED_ROWS {
        assert!(
            gates.get(exp.owner).is_some(),
            "{} owner gate `{}` absent from registries/gates.toml",
            exp.id,
            exp.owner
        );
        let row = ka_by_id.get(exp.id).expect("seeded suite row present");
        assert!(
            !row.control.nc.is_empty(),
            "after N38b-05 seeding, {} must carry NC- identifier(s) in control.nc",
            exp.id
        );
        for nc_id in &row.control.nc {
            let ctrl = ctrl_by_id
                .get(nc_id.as_str())
                .expect("seeded NC- record must exist in controls.toml");
            assert_eq!(
                ctrl.kind, exp.control_kind,
                "{} control {} expected kind {:?}, got {:?}",
                exp.id, nc_id, exp.control_kind, ctrl.kind
            );
            assert!(
                !ctrl.gate.is_empty(),
                "{} control {} must name at least one gate",
                exp.id,
                nc_id
            );
            assert!(
                ctrl.gate.iter().any(|g| g == exp.owner),
                "{} control {} gates {:?} must include owner {}",
                exp.id,
                nc_id,
                ctrl.gate,
                exp.owner
            );
            for gid in &ctrl.gate {
                assert!(
                    gates.get(gid).is_some(),
                    "{} control {} names unknown gate `{gid}`",
                    exp.id,
                    nc_id
                );
            }
            if exp.id == "KA-778" {
                assert!(
                    ctrl.gate.iter().any(|g| g == "INT-FSIM-04"),
                    "KA-778 control {} must carry both INT-FSIM-07 and INT-FSIM-04, got {:?}",
                    nc_id,
                    ctrl.gate
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 7. suite_ka_ids_append_only
// ---------------------------------------------------------------------------

#[test]
fn suite_ka_ids_append_only() {
    let ws = workspace_root();
    let (prev, _) = load_live(&ws);

    // Planted diff that renumbers KA-770 to a fresh post-plan-time ID at the tail (keeping all
    // plan-time IDs strictly ascending so the parser and order check pass and the append-only
    // history guard itself refuses the removal of KA-770).
    let max_num = prev
        .all()
        .iter()
        .filter_map(|r| r.id.strip_prefix("KA-").and_then(|s| s.parse::<u64>().ok()))
        .max()
        .unwrap_or(835);
    let fresh_id = format!("KA-{}", max_num.max(835) + 1);
    let mut renumbered_rows: Vec<Row> = Vec::with_capacity(prev.all().len());
    let mut moved: Option<Row> = None;
    for row in prev.all() {
        if row.id == "KA-770" {
            let mut cloned = row.clone();
            cloned.id = fresh_id.clone();
            moved = Some(cloned);
        } else {
            renumbered_rows.push(row.clone());
        }
    }
    renumbered_rows.push(moved.expect("KA-770 must exist in live registry"));
    let raw_renumbered = frob_conformance::known_answers::format_registry_toml(&renumbered_rows);
    let next = KnownAnswers::parse_str(&raw_renumbered, "renumbered-770.toml")
        .expect("renumbered copy with tail post-plan-time id parses cleanly");
    let err = validate_ids_and_history(Some(prev.all()), next.all(), "renumbered-770.toml", false)
        .expect_err("renumbering KA-770 must fail append-only history check");
    assert_eq!(err.reason, Some(HarnessReason::Removed), "{err}");
    assert!(err.to_string().contains("KA-770"), "{err}");

    // Planted diff that overwrites KA-770's case in place -> Renumbered.
    let mut mutated_rows: Vec<Row> = prev.all().to_vec();
    let r770 = mutated_rows
        .iter_mut()
        .find(|r| r.id == "KA-770")
        .expect("KA-770 present");
    r770.case = "A completely different planted case".to_owned();
    let err_case =
        validate_ids_and_history(Some(prev.all()), &mutated_rows, "mutated-770.toml", false)
            .expect_err("mutating KA-770's case must fail append-only check");
    assert_eq!(
        err_case.reason,
        Some(HarnessReason::Renumbered),
        "{err_case}"
    );
    assert!(err_case.to_string().contains("KA-770"), "{err_case}");
}

// ---------------------------------------------------------------------------
// 8. Metamorphic relation: reordering chapter rows preserves outcomes
// ---------------------------------------------------------------------------

#[test]
fn suite_ka_metamorphic_reorder_invariance() {
    let ws = workspace_root();
    let (ka, report_a) = load_live(&ws);

    // Confirm plan-time ascending ID order is enforced on numbered plan-time rows (<= KA-835).
    let mut reversed_numbered: Vec<Row> = suite_rows(&ka).into_iter().cloned().collect();
    reversed_numbered.reverse();
    let mut opts = ValidationOptions::for_root(&ws);
    opts.check_second_files = false;
    opts.check_contiguity = false;
    let raw_rev_numbered =
        frob_conformance::known_answers::format_registry_toml(&reversed_numbered);
    let order_err = parse_and_validate(raw_rev_numbered.as_bytes(), &opts)
        .expect_err("reversing numbered plan-time rows must be refused as out-of-order");
    assert!(
        order_err.reason == Some(HarnessReason::OutOfOrder)
            || order_err.to_string().contains("out of order")
            || order_err.to_string().contains("out-of-order"),
        "expected out-of-order refusal on reversed plan-time rows, got: {order_err}"
    );

    // Reorder the 14 suite rows in reverse using the late-row slug form (`id = ""`, `slug = "KA-7XX"`),
    // which is exempt from plan-time ID ordering while keeping identical derivation `serves_row`,
    // tolerance, control, tier, sites, reread, and conditional evaluation.
    let mut reversed_slugged: Vec<Row> = suite_rows(&ka)
        .into_iter()
        .map(|row| {
            let mut r = row.clone();
            r.slug = r.id.clone();
            r.id.clear();
            r
        })
        .collect();
    reversed_slugged.reverse();
    let raw_rev = frob_conformance::known_answers::format_registry_toml(&reversed_slugged);
    let (_, report_b) = parse_and_validate(raw_rev.as_bytes(), &opts)
        .expect("reordered suite rows validate cleanly");

    for exp in EXPECTED_ROWS {
        let ra = report_a.row(exp.id).expect("original report row");
        let rb = report_b.row(exp.id).expect("reordered report row");
        assert_eq!(
            ra.eligibility, rb.eligibility,
            "{} eligibility must be invariant under row reordering",
            exp.id
        );
        assert_eq!(
            ra.states, rb.states,
            "{} states must be invariant under row reordering",
            exp.id
        );
        assert_eq!(
            ra.tier, rb.tier,
            "{} tier must be invariant under row reordering",
            exp.id
        );
        assert_eq!(
            ra.unreconciled, rb.unreconciled,
            "{} unreconciled flag must be invariant under row reordering",
            exp.id
        );
        assert_eq!(
            ra.flags, rb.flags,
            "{} flags must be invariant under row reordering",
            exp.id
        );
    }
}

// ---------------------------------------------------------------------------
// 9. CLI helper invoked by scripts/e2e/suite_ka_registry.sh (--ignored)
// ---------------------------------------------------------------------------

#[test]
#[ignore = "CLI helper invoked by scripts/e2e/suite_ka_registry.sh"]
#[allow(clippy::print_stdout)]
fn suite_ka_check() {
    let ws = workspace_root();
    let opts = ValidationOptions::for_root(&ws);
    let loaded = load_and_validate(&ws, &opts);
    assert!(
        loaded.is_ok(),
        "suite_ka_check validation failed: {:?}",
        loaded.err()
    );
    let (ka, report) = loaded.expect("checked Ok");

    let rows = suite_rows(&ka);
    assert_eq!(rows.len(), 14, "expected 14 suite rows KA-767..=KA-780");

    // Enforce chapter invariants that plants explicitly violate:
    // - KA-776 must have a stated negative control
    let ka776 = ka.get("KA-776").expect("KA-776");
    assert!(
        !is_no_stated_control(&ka776.control),
        "KA-776 control text missing (`obligation: control`)"
    );
    // - KA-770 must not have tolerance `to-set`
    let ka770 = ka.get("KA-770").expect("KA-770");
    assert!(
        !matches!(ka770.tolerance, Tolerance::ToSet),
        "KA-770 tolerance reverted to `to-set` (`obligation: tolerance`)"
    );

    // Run seeding on a scratch copy of `ws` to report post-seed control.nc counts per row.
    let seed_ws = copy_seed_scratch(&ws, "cli-seed");
    let seeded = seed_tree(&seed_ws, None).expect("seed_tree on scratch copy");
    let seeded_map: BTreeMap<&str, usize> = seeded
        .known_answers
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| (r.id.as_str(), r.control.nc.len()))
        .collect();

    // Leading newline ensures libtest's inline prefix under `--nocapture` never merges with row 1.
    println!();
    for row in &rows {
        let rrep = report.row(&row.id).expect("missing report row");
        let nc_after = seeded_map.get(row.id.as_str()).copied().unwrap_or(0);
        println!(
            "SUITE_KA_ROW\t{}\t{}\t{}\t{}\t{}\t{}",
            row.id,
            row.owner,
            row.due,
            row.tier,
            rrep.eligibility.label(),
            nc_after
        );
    }

    let tol_770 = match &ka770.tolerance {
        Tolerance::Rel(v) => format!("rel:{v}"),
        Tolerance::Abs(v) => format!("abs:{v}"),
        Tolerance::Exact => "exact".to_owned(),
        Tolerance::Gate(g) => format!("gate:{g}"),
        Tolerance::PrintedDigits(d) => format!("printed:{d}"),
        Tolerance::ToSet => "to-set".to_owned(),
    };
    let r779 = report.row("KA-779").expect("KA-779 report");
    println!(
        "SUITE_KA_SUMMARY rows={} ka770_tol={} ka779_cond={}",
        rows.len(),
        tol_770,
        r779.conditional_decision
            .as_deref()
            .unwrap_or("none")
            .replace(' ', "")
    );
}

// ---------------------------------------------------------------------------
// 10. STD-TEST §2 per-row M0 bindings (KA-767, KA-773..=KA-777, KA-780)
// ---------------------------------------------------------------------------

fn assert_suite_derivation_row(ka_id: &str, expected_owner: &str, expected_tokens: &[&str]) {
    let ws = workspace_root();
    let (ka, _) = load_live(&ws);
    let row = ka.get(ka_id).expect("missing suite row");
    assert_eq!(row.due, "M0");
    assert_eq!(row.owner, expected_owner);
    assert!(
        !is_no_stated_control(&row.control),
        "{ka_id} must carry a stated negative control"
    );

    let body = fs::read_to_string(ws.join(&row.derivation)).expect("read suite derivation");
    let code = extract_python_block(&body).expect("suite derivation must embed stdlib python");
    let run_dir = scratch_dir(&format!("row-{}", ka_id.to_ascii_lowercase()));
    let script_path = run_dir.join(format!("{}.py", row.fixture));
    fs::write(&script_path, code.as_bytes()).expect("write scratch derivation script");

    let out1 = Command::new("python3")
        .arg("-B")
        .arg(&script_path)
        .output()
        .expect("execute python3 derivation pass 1");
    assert!(
        out1.status.success(),
        "{ka_id} derivation failed: stderr={}",
        String::from_utf8_lossy(&out1.stderr)
    );
    let out2 = Command::new("python3")
        .arg("-B")
        .arg(&script_path)
        .output()
        .expect("execute python3 derivation pass 2");
    assert!(out2.status.success(), "{ka_id} derivation pass 2 failed");
    assert_eq!(
        out1.stdout, out2.stdout,
        "{ka_id} derivation output must be D0 byte-identical across runs"
    );
    let text = String::from_utf8_lossy(&out1.stdout);
    for tok in expected_tokens {
        assert!(
            text.contains(tok),
            "{ka_id} derivation output missing `{tok}`: {text}"
        );
    }
}

#[test]
fn ka_767_stack_receipt_determinism() {
    assert_suite_derivation_row("KA-767", "GATE-WS-01", &["KA-767", "byte_identical=True"]);
}

#[test]
fn ka_773_ppo_negative_advantage_clip_side() {
    assert_suite_derivation_row("KA-773", "INT-FSIM-06", &["KA-773", "[0.0, -0.5, -1.0]"]);
}

#[test]
fn ka_774_critic_bias_gradient_nonzero() {
    assert_suite_derivation_row("KA-774", "INT-FSIM-06", &["KA-774", "grad_bias=2.000000"]);
}

#[test]
fn ka_775_planar_drive_small_omega_heading() {
    assert_suite_derivation_row(
        "KA-775",
        "INT-FSIM-05",
        &["KA-775", "0.83422336", "0.55142668", "rounds_same=True"],
    );
    let theta = black_box(32.0_f64);
    let omega_dt = black_box((6e-13_f64 / 0.5_f64) * (1.0_f64 / 400.0_f64));
    assert_eq!(black_box(theta + omega_dt), theta);
}

#[test]
fn ka_776_arc_chord_two_over_pi() {
    assert_suite_derivation_row("KA-776", "INT-FSIM-05", &["KA-776", "0.6366197723675814"]);
    let two_over_pi = 2.0_f64 / std::f64::consts::PI;
    assert_eq!(format!("{two_over_pi:.16}"), "0.6366197723675814");
}

#[test]
fn ka_777_numpy_torch_stride_and_negative_view() {
    assert_suite_derivation_row(
        "KA-777",
        "INT-FNP-02",
        &["KA-777", "idx_1_1=3", "(1, 0, 3, 2)", "buggy_idx_1_1=12"],
    );
}

#[test]
fn ka_780_batch_chunk_digest_parity() {
    assert_suite_derivation_row(
        "KA-780",
        "INT-FSIM-18",
        &["KA-780", "bit_identical=True", "FROB-REF-791"],
    );
}
