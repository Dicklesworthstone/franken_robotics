#![deny(unsafe_code)]

//! Meta-test for the Gauntlet's own twelve convergence gates and one kill gate
//! (`N38b-23`, §38.15, §38.17, §38.18, `ADR-GAUNT-03`, `GATE-GAUNT-01`..`11`,
//! `GATE-FID-09`, `KILL-DEVORACLE`).
//!
//! Honors `FROB_CONFORMANCE_ROOT=<dir>` for scratch-copy negative-control runs
//! (e.g. `scripts/e2e/own_gates.sh` `drop-own-control` plant).
//! Never deletes files or directories (AGENTS.md Rule 6). Determinism: D0.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::controls::{CONTROLS_PATH, check_registry, validate as validate_controls};
use frob_conformance::e2e::json;
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::register::{Claim, KillMode, Kind, Register, parse_register_bytes};
use frob_conformance::register_agreement::{AgreementOptions, check_repo_agreement};
use frob_core::registry::toml::{self as reg_toml, Value};
use frob_core::testkit::registry::{self, Controls};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Expected specification of each of the twelve Gauntlet convergence gates (`N38b-23`).
struct OwnGateSpec {
    id: &'static str,
    recurring: bool,
    parts: &'static [(&'static str, Option<&'static str>)],
    min_controls: usize,
    measured_by: &'static [&'static str],
    threshold_tokens: &'static [&'static str],
}

const OWN_TWELVE: &[OwnGateSpec] = &[
    OwnGateSpec {
        id: "GATE-GAUNT-01",
        recurring: true,
        parts: &[("M0", None)],
        min_controls: 2,
        measured_by: &[
            "N38b-09", "BD-025", "BD-146", "BD-223", "BD-318", "BD-377", "BD-411",
        ],
        threshold_tokens: &["negative control", "caught"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-02",
        recurring: true,
        parts: &[("M0", None)],
        min_controls: 2,
        measured_by: &[
            "N38a-13", "N38b-27", "N38b-28", "N38b-29", "N38b-30", "N38b-31", "N38b-32", "N38b-33",
            "N38b-34",
        ],
        threshold_tokens: &["derivation", "to set", "M3"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-03",
        recurring: true,
        parts: &[("M2", None)],
        min_controls: 2,
        measured_by: &["N38a-19"],
        threshold_tokens: &["10⁴", "mutation"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-04",
        recurring: false,
        parts: &[("M1", Some("the checker")), ("M3", Some("the lanes"))],
        min_controls: 3,
        measured_by: &["N38bp1-02", "N38b-11", "N38b-17"],
        threshold_tokens: &["1,000", "mutants"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-05",
        recurring: true,
        parts: &[("M0", None)],
        min_controls: 3,
        measured_by: &["N38a-04", "N38a-05"],
        threshold_tokens: &["pin", "capture script", "Reality"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-06",
        recurring: false,
        parts: &[("M2", Some("kernels")), ("M3", Some("the daemon"))],
        min_controls: 3,
        measured_by: &["N38a-27"],
        threshold_tokens: &["10⁵", "leaked resource"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-07",
        recurring: false,
        parts: &[("M2", None)],
        min_controls: 3,
        measured_by: &["N38a-35"],
        threshold_tokens: &["MR-01", "10⁴"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-08",
        recurring: false,
        parts: &[("M0", None)],
        min_controls: 2,
        measured_by: &["N38a-09", "N38a-10"],
        threshold_tokens: &["falsifier", "ceiling", "fallback"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-09",
        recurring: false,
        parts: &[("M1", None)],
        min_controls: 3,
        measured_by: &["N38a-07", "N38a-08"],
        threshold_tokens: &["six parts", "unreachable"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-10",
        recurring: true,
        parts: &[("M0", None)],
        min_controls: 3,
        measured_by: &["N38b-21"],
        threshold_tokens: &["README", "self-certification"],
    },
    OwnGateSpec {
        id: "GATE-GAUNT-11",
        recurring: false,
        parts: &[("M1", Some("first rows"))],
        min_controls: 9,
        measured_by: &[
            "N38b-39", "N38b-40", "N38b-41", "N38b-42", "N38b-43", "N38b-44", "N38b-45", "N38b-46",
        ],
        threshold_tokens: &["bit-exact", "rational"],
    },
    OwnGateSpec {
        id: "GATE-FID-09",
        recurring: false,
        parts: &[
            ("M1", Some("rows 1, 3 and 5")),
            ("M4", Some("row 2")),
            ("M8", Some("row 4, with the continuation lane")),
        ],
        min_controls: 5,
        measured_by: &["N38b-40", "N38b-43", "N38b-45", "N38b-46"],
        threshold_tokens: &["0.1 s", "10⁻⁵"],
    },
];

const KILL_ID: &str = "KILL-DEVORACLE";

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_CONFORMANCE_ROOT").filter(|v| !v.is_empty()) {
        return PathBuf::from(ov);
    }
    registry::root().expect("locate workspace root via franken-stack.lock")
}

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-own-gates-tests")
        .join(format!("{label}-{nanos}-{seq}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn load_register(root: &Path) -> Register {
    let p = root.join(GATES_PATH);
    let bytes = fs::read(&p).expect("read registries/gates.toml");
    parse_register_bytes(&bytes, GATES_PATH).expect("parse registries/gates.toml")
}

fn verify_own_gates_table(reg: &Register) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    for spec in OWN_TWELVE {
        let Some(row) = reg.get(spec.id) else {
            errs.push(format!("missing gate `{}`", spec.id));
            continue;
        };
        if row.kind != Some(Kind::Convergence) {
            errs.push(format!("`{}` kind must be convergence", spec.id));
        }
        if row.claim != Some(Claim::KnownAnswer) {
            errs.push(format!("`{}` claim must be known-answer", spec.id));
        }
        let thr = row.threshold.as_deref().unwrap_or("").trim();
        if thr.is_empty() {
            errs.push(format!("`{}` threshold is empty", spec.id));
        } else {
            for tok in spec.threshold_tokens {
                if !thr.contains(tok) {
                    errs.push(format!(
                        "`{}` threshold missing expected token `{tok}`",
                        spec.id
                    ));
                }
            }
        }
        let actual_parts: Vec<(&str, Option<&str>)> = row
            .parts
            .iter()
            .map(|p| (p.milestone.as_str(), p.scope.as_deref()))
            .collect();
        if actual_parts != spec.parts {
            errs.push(format!(
                "`{}` milestone parts mismatch: actual={actual_parts:?} expected={:?}",
                spec.id, spec.parts
            ));
        }
        if row.controls.len() < spec.min_controls {
            errs.push(format!(
                "`{}` has {} controls, expected at least {}",
                spec.id,
                row.controls.len(),
                spec.min_controls
            ));
        }
        if row.tier.is_empty() || row.tier.iter().any(|t| t == "unassigned") {
            errs.push(format!("`{}` has unassigned tier {:?}", spec.id, row.tier));
        }
    }
    if reg.get(KILL_ID).is_none() {
        errs.push(format!("missing kill gate `{KILL_ID}`"));
    }
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Parse owner `[[gate]]` blocks from `crates/frob-conformance/contract.toml`.
fn load_contract_owners(root: &Path) -> BTreeMap<String, (String, Vec<String>)> {
    let path = root.join("crates/frob-conformance/contract.toml");
    let raw = fs::read(&path).expect("read crates/frob-conformance/contract.toml");
    let doc = reg_toml::parse(&raw).expect("parse frob-conformance/contract.toml");
    let mut map = BTreeMap::new();
    if let Some(Value::Array(arr)) = doc.get("gate") {
        for item in arr {
            let Value::Table(tbl) = &item.value else {
                continue;
            };
            let role = tbl.get("role").and_then(Value::as_str).unwrap_or("");
            if role != "owner" {
                continue;
            }
            let Some(id) = tbl.get("id").and_then(Value::as_str) else {
                continue;
            };
            let criterion = tbl
                .get("criterion")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let measured_by = tbl
                .get("measured_by")
                .and_then(Value::as_array)
                .map(|vals| {
                    vals.iter()
                        .filter_map(|v| v.value.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            map.insert(id.to_owned(), (criterion, measured_by));
        }
    }
    map
}

/// Inspect a git repository's history to verify that for each gate in `gate_ids`, the first
/// commit registering a control (`controls = [...]` non-empty) is no later than the first
/// commit recording a `status = "pass"` part for that gate.
fn check_controls_before_first_pass_in_git(
    repo: &Path,
    gate_ids: &[&str],
) -> Result<(), Vec<String>> {
    let log_out = Command::new("git")
        .args(["log", "--reverse", "--format=%H", "--", GATES_PATH])
        .current_dir(repo)
        .output()
        .map_err(|e| vec![format!("git log failed: {e}")])?;
    if !log_out.status.success() {
        return Err(vec![format!(
            "git log exited {:?}: {}",
            log_out.status.code(),
            String::from_utf8_lossy(&log_out.stderr)
        )]);
    }
    let commits: Vec<String> = String::from_utf8_lossy(&log_out.stdout)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();

    let mut first_ctrl_idx: BTreeMap<&str, usize> = BTreeMap::new();
    let mut first_pass_idx: BTreeMap<&str, usize> = BTreeMap::new();

    for (idx, sha) in commits.iter().enumerate() {
        let show = Command::new("git")
            .args(["show", &format!("{sha}:{GATES_PATH}")])
            .current_dir(repo)
            .output()
            .map_err(|e| vec![format!("git show {sha} failed: {e}")])?;
        if !show.status.success() {
            continue;
        }
        let Ok(reg) = parse_register_bytes(&show.stdout, GATES_PATH) else {
            continue;
        };
        for &gid in gate_ids {
            if let Some(row) = reg.get(gid) {
                if !row.controls.is_empty() {
                    first_ctrl_idx.entry(gid).or_insert(idx);
                }
                if row
                    .parts
                    .iter()
                    .any(|p| p.status.as_str() == "pass" && !p.evidence.is_empty())
                {
                    first_pass_idx.entry(gid).or_insert(idx);
                }
            }
        }
    }

    let mut errs = Vec::new();
    for &gid in gate_ids {
        if let Some(&pass_i) = first_pass_idx.get(gid) {
            match first_ctrl_idx.get(gid) {
                None => errs.push(format!(
                    "`{gid}` recorded a passing receipt at commit #{pass_i} without any control registered"
                )),
                Some(&ctrl_i) if ctrl_i > pass_i => errs.push(format!(
                    "`{gid}` first control arrived at commit #{ctrl_i}, after first passing receipt at commit #{pass_i}"
                )),
                Some(_) => {}
            }
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

// ============================================================================
// 8 Named Unit Tests from N38b-23 Test Plan + Agreement & Citation Checks
// ============================================================================

#[test]
fn thirteen_rows_present() {
    let root = active_root();
    let reg = load_register(&root);

    verify_own_gates_table(&reg).unwrap_or_else(|errs| {
        panic!(
            "N38b-23 table check failed on {}:\n{}",
            root.display(),
            errs.join("\n")
        )
    });

    // All twelve measured gates have owner declarations in `crates/frob-conformance/contract.toml`
    // carrying full criterion text and `measured_by`.
    let owners = load_contract_owners(&root);
    for spec in OWN_TWELVE {
        let (criterion, measured_by) = owners.get(spec.id).unwrap_or_else(|| {
            panic!(
                "missing owner declaration for `{}` in contract.toml",
                spec.id
            )
        });
        assert!(
            !criterion.trim().is_empty(),
            "`{}` owner declaration criterion must be non-empty",
            spec.id
        );
        let actual_mb: BTreeSet<&str> = measured_by.iter().map(String::as_str).collect();
        for &expected_bead in spec.measured_by {
            assert!(
                actual_mb.contains(expected_bead),
                "`{}` owner declaration missing measured_by `{expected_bead}`",
                spec.id
            );
        }
    }

    // Negative controls (AC3): removing a threshold, milestone part, or control fails the meta-test.
    let mut no_threshold = reg.clone();
    no_threshold.get_mut("GATE-GAUNT-02").unwrap().threshold = Some(String::new());
    assert!(
        verify_own_gates_table(&no_threshold).is_err(),
        "removing threshold must fail meta-test"
    );

    let mut no_milestone = reg.clone();
    no_milestone.get_mut("GATE-FID-09").unwrap().parts.pop();
    assert!(
        verify_own_gates_table(&no_milestone).is_err(),
        "removing milestone part must fail meta-test"
    );

    let mut no_controls = reg;
    no_controls
        .get_mut("GATE-GAUNT-10")
        .unwrap()
        .controls
        .clear();
    assert!(
        verify_own_gates_table(&no_controls).is_err(),
        "removing controls must fail meta-test"
    );
}

#[test]
fn claims_are_known_answer() {
    let root = active_root();
    let reg = load_register(&root);

    for spec in OWN_TWELVE {
        let row = reg
            .get(spec.id)
            .unwrap_or_else(|| panic!("missing `{}`", spec.id));
        assert_eq!(
            row.claim,
            Some(Claim::KnownAnswer),
            "`{}` must have claim = known-answer",
            spec.id
        );
    }
    let kill = reg.get(KILL_ID).expect("KILL-DEVORACLE present");
    assert_eq!(
        kill.claim, None,
        "{KILL_ID} is a kill gate and must carry no claim kind"
    );
}

#[test]
fn milestones_match_table() {
    let root = active_root();
    let reg = load_register(&root);

    for spec in OWN_TWELVE {
        let row = reg
            .get(spec.id)
            .unwrap_or_else(|| panic!("missing `{}`", spec.id));
        let actual: Vec<(&str, Option<&str>)> = row
            .parts
            .iter()
            .map(|p| (p.milestone.as_str(), p.scope.as_deref()))
            .collect();
        assert_eq!(
            actual, spec.parts,
            "milestone parts mismatch for `{}`",
            spec.id
        );
    }

    // Explicit spot checks called out in the test plan:
    let g04 = reg.get("GATE-GAUNT-04").unwrap();
    assert_eq!(g04.parts.len(), 2);
    assert_eq!(g04.parts[0].milestone, "M1");
    assert_eq!(g04.parts[1].milestone, "M3");

    let fid09 = reg.get("GATE-FID-09").unwrap();
    let fid_ms: Vec<&str> = fid09.parts.iter().map(|p| p.milestone.as_str()).collect();
    assert_eq!(fid_ms, vec!["M1", "M4", "M8"]);

    let g11 = reg.get("GATE-GAUNT-11").unwrap();
    assert_eq!(g11.parts.len(), 1);
    assert_eq!(g11.parts[0].milestone, "M1");
    assert_eq!(g11.parts[0].scope.as_deref(), Some("first rows"));

    let kill = reg.get(KILL_ID).unwrap();
    assert_eq!(kill.kill.decided.as_deref(), Some("M1"));
}

#[test]
fn one_record_per_identifier() {
    let root = active_root();
    let raw = fs::read_to_string(root.join(GATES_PATH)).expect("read registries/gates.toml");

    // Count exact `id = "<ID>"` occurrences in the live file for all 13 identifiers.
    let all_13: Vec<&str> = OWN_TWELVE
        .iter()
        .map(|s| s.id)
        .chain(std::iter::once(KILL_ID))
        .collect();
    for id in all_13 {
        let needle = format!("id = \"{id}\"");
        let count = raw.lines().filter(|l| l.trim() == needle).count();
        assert_eq!(
            count, 1,
            "`{id}` must be the id of exactly one record in {GATES_PATH} (found {count})"
        );
    }

    // Negative control: planting a duplicate `GATE-GAUNT-10` fails load with `duplicate-id`.
    let planted = format!(
        "{raw}\n[[gate]]\nid = \"GATE-GAUNT-10\"\nkind = \"convergence\"\nclaim = \"known-answer\"\nclaim_id = \"INV-GAUNT-06\"\nsection = \"38.15\"\nthreshold = \"duplicate\"\nmilestone = \"M0\"\ntier = [\"G0:host\"]\ncontrols = [\"NC-0004\"]\n\n[[gate.part]]\nmilestone = \"M0\"\nstatus = \"not-run\"\nmeasured = \"\"\nevidence = []\nrecorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n"
    );
    let errs = parse_register_bytes(planted.as_bytes(), "synthetic:duplicate_gaunt10")
        .expect_err("duplicate GATE-GAUNT-10 must fail load");
    let rendered = errs
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ");
    assert!(
        rendered.contains("duplicate-id") || rendered.contains("duplicate"),
        "expected duplicate-id refusal, got: {rendered}"
    );
}

#[test]
fn controls_registered_first() {
    // 1. Scratch history fixture (positive + negative control):
    let good_repo = scratch_dir("history_good");
    let run_git = |dir: &Path, args: &[&str]| {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "Synthetic")
            .env("GIT_AUTHOR_EMAIL", "synthetic@example.invalid")
            .env("GIT_COMMITTER_NAME", "Synthetic")
            .env("GIT_COMMITTER_EMAIL", "synthetic@example.invalid")
            .status()
            .expect("invoke git");
        assert!(st.success(), "git {args:?} failed");
    };

    run_git(&good_repo, &["init", "-q"]);
    fs::create_dir_all(good_repo.join("registries")).unwrap();

    // Commit 1: control registered while part is `not-run`.
    let c1 = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-10"
kind = "convergence"
claim = "known-answer"
claim_id = "INV-GAUNT-06"
section = "38.15"
threshold = "status accounting"
milestone = "M0"
recurring = true
tier = ["G0:host"]
controls = ["NC-0004"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#;
    fs::write(good_repo.join(GATES_PATH), c1).unwrap();
    run_git(&good_repo, &["add", GATES_PATH]);
    run_git(
        &good_repo,
        &["commit", "-q", "-m", "register control first"],
    );

    // Commit 2: passing receipt recorded AFTER control was registered.
    let c2 = c1
        .replace("status = \"not-run\"", "status = \"pass\"")
        .replace("evidence = []", "evidence = [\"receipts/gates/m0.json\"]")
        .replace("measured = \"\"", "measured = \"clean\"");
    fs::write(good_repo.join(GATES_PATH), c2).unwrap();
    run_git(&good_repo, &["add", GATES_PATH]);
    run_git(
        &good_repo,
        &["commit", "-q", "-m", "record pass after control"],
    );

    assert!(
        check_controls_before_first_pass_in_git(&good_repo, &["GATE-GAUNT-10"]).is_ok(),
        "control registered before first passing receipt must pass"
    );

    // Negative control: passing receipt committed BEFORE control is registered!
    let bad_repo = scratch_dir("history_bad");
    run_git(&bad_repo, &["init", "-q"]);
    fs::create_dir_all(bad_repo.join("registries")).unwrap();

    let b1 = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-10"
kind = "convergence"
claim = "known-answer"
claim_id = "INV-GAUNT-06"
section = "38.15"
threshold = "status accounting"
milestone = "M0"
recurring = true
tier = ["G0:host"]
controls = []

[[gate.part]]
milestone = "M0"
status = "pass"
measured = "premature"
evidence = ["receipts/gates/premature.json"]
recorded = { date = "2026-11-24", session = "session:rev", implemented_by = "session:impl" }
"#;
    fs::write(bad_repo.join(GATES_PATH), b1).unwrap();
    run_git(&bad_repo, &["add", GATES_PATH]);
    run_git(&bad_repo, &["commit", "-q", "-m", "pass before control"]);

    let b2 = b1.replace("controls = []", "controls = [\"NC-0004\"]");
    fs::write(bad_repo.join(GATES_PATH), b2).unwrap();
    run_git(&bad_repo, &["add", GATES_PATH]);
    run_git(&bad_repo, &["commit", "-q", "-m", "add control too late"]);

    let bad_res = check_controls_before_first_pass_in_git(&bad_repo, &["GATE-GAUNT-10"]);
    assert!(
        bad_res.is_err(),
        "gate passing before its first control must fail commit-order check"
    );

    // 2. Also verify the live repository's current register has no passing part without a control.
    let root = active_root();
    let reg = load_register(&root);
    for spec in OWN_TWELVE {
        let row = reg.get(spec.id).unwrap();
        assert!(
            !row.controls.is_empty(),
            "`{}` must have controls registered before any pass",
            spec.id
        );
    }
}

#[test]
fn gauntlet_01_is_recurring() {
    let root = active_root();
    let reg = load_register(&root);
    let g01 = reg.get("GATE-GAUNT-01").expect("GATE-GAUNT-01 present");
    assert!(
        g01.recurring,
        "GATE-GAUNT-01 must be marked recurring = true"
    );
    for spec in OWN_TWELVE {
        let row = reg.get(spec.id).unwrap();
        assert_eq!(
            row.recurring, spec.recurring,
            "`{}` recurring flag mismatch",
            spec.id
        );
    }
}

#[test]
fn kill_gate_has_trigger_and_fallback() {
    let root = active_root();
    let reg = load_register(&root);
    let kill = reg.get(KILL_ID).expect("KILL-DEVORACLE present");
    assert_eq!(kill.kind, Some(Kind::Kill));
    assert_eq!(kill.kill.decided.as_deref(), Some("M1"));
    assert_eq!(kill.kill.mode, KillMode::Exit);
    let trig = kill.kill.trigger.as_deref().unwrap_or("");
    let fb = kill.kill.fallback.as_deref().unwrap_or("");
    assert!(
        trig.contains("two or more change verdict"),
        "{KILL_ID} trigger text unexpected: {trig}"
    );
    assert!(
        fb.contains("lose standing as funding evidence"),
        "{KILL_ID} fallback text unexpected: {fb}"
    );
}

#[test]
fn no_row_not_eligible() {
    let root = active_root();
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let ctrls_raw = fs::read_to_string(root.join(CONTROLS_PATH)).expect("read controls.toml");
    let controls = Controls::parse_str(&ctrls_raw, CONTROLS_PATH)
        .unwrap_or_else(|err| panic!("controls parse failed: {err}"));

    let own_ids: BTreeSet<&str> = OWN_TWELVE.iter().map(|s| s.id).collect();
    let own_ctrl_ids: BTreeSet<&str> = controls
        .all()
        .iter()
        .filter(|c| c.gate.iter().any(|g| own_ids.contains(g.as_str())))
        .map(|c| c.id.as_str())
        .chain(
            gates
                .all()
                .iter()
                .filter(|g| own_ids.contains(g.id.as_str()))
                .flat_map(|g| g.controls.iter().map(String::as_str)),
        )
        .collect();

    let report = check_registry(&gates, &controls);
    let bad_not_eligible: Vec<String> = report
        .not_eligible
        .iter()
        .filter(|ne| own_ids.contains(ne.gate_id.as_str()))
        .map(|ne| {
            format!(
                "not-eligible: {} ({}) - {}",
                ne.gate_id, ne.milestone, ne.reason
            )
        })
        .collect();
    assert!(
        bad_not_eligible.is_empty(),
        "none of the twelve Gauntlet convergence rows may be not-eligible:\n{}",
        bad_not_eligible.join("\n")
    );

    let own_validation: Vec<String> = validate_controls(&controls, None, &gates, &root)
        .into_iter()
        .filter(|f| own_ids.contains(f.record.as_str()) || own_ctrl_ids.contains(f.record.as_str()))
        .map(|f| f.to_string())
        .collect();
    assert!(
        own_validation.is_empty(),
        "controls validation failed on Gauntlet's own gates:\n{}",
        own_validation.join("\n")
    );

    let own_reg_findings: Vec<String> = report
        .findings
        .iter()
        .filter(|f| own_ids.contains(f.record.as_str()) || own_ctrl_ids.contains(f.record.as_str()))
        .map(ToString::to_string)
        .collect();
    assert!(
        own_reg_findings.is_empty(),
        "registry_check failed on Gauntlet's own gates:\n{}",
        own_reg_findings.join("\n")
    );
}

#[test]
fn owner_declarations_agree_with_register() {
    let root = active_root();
    let report = check_repo_agreement(&root, &AgreementOptions::default())
        .expect("run N40-09 register_agreement");
    let own_ids: BTreeSet<&str> = OWN_TWELVE
        .iter()
        .map(|s| s.id)
        .chain(std::iter::once(KILL_ID))
        .collect();
    let own_findings: Vec<String> = report
        .findings
        .iter()
        .filter(|f| own_ids.contains(f.gate_id.as_str()))
        .map(|f| format!("{}: {} ({})", f.gate_id, f.reason, f.field))
        .collect();
    assert!(
        own_findings.is_empty(),
        "N40-09 register_agreement findings on Gauntlet's own gates:\n{}",
        own_findings.join("\n")
    );
}

#[test]
fn measuring_beads_bidirectional_citation() {
    let root = active_root();
    let issues_path = root.join(".beads/issues.jsonl");
    if !issues_path.is_file() {
        return;
    }
    let raw = fs::read_to_string(&issues_path).expect("read .beads/issues.jsonl");
    let mut bead_text: BTreeMap<String, String> = BTreeMap::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let Ok(val) = json::parse_strict(t) else {
            continue;
        };
        let title = val
            .get("title")
            .and_then(json::JsonValue::as_str)
            .unwrap_or("");
        let desc = val
            .get("description")
            .and_then(json::JsonValue::as_str)
            .unwrap_or("");
        let ac = val
            .get("acceptance_criteria")
            .and_then(json::JsonValue::as_str)
            .unwrap_or("");
        let full = format!("{title}\n{desc}\n{ac}");
        if let Some(ext) = val
            .get("external_ref")
            .and_then(json::JsonValue::as_str)
            .filter(|s| !s.is_empty())
        {
            bead_text.insert(ext.to_owned(), full.clone());
        }
        if let Some(rest) = title.strip_prefix('[')
            && let Some(end) = rest.find(']')
        {
            bead_text.insert(rest[..end].to_owned(), full);
        }
    }

    for spec in OWN_TWELVE {
        for &bkey in spec.measured_by {
            let txt = bead_text.get(bkey).unwrap_or_else(|| {
                panic!(
                    "measuring bead `{bkey}` for `{}` absent from .beads/issues.jsonl",
                    spec.id
                )
            });
            assert!(
                txt.contains(spec.id),
                "measuring bead `{bkey}` must cite `{}`",
                spec.id
            );
        }
    }
    let n24 = bead_text
        .get("N38b-24")
        .expect("decision bead N38b-24 for KILL-DEVORACLE present");
    assert!(
        n24.contains(KILL_ID),
        "decision bead N38b-24 must cite {KILL_ID}"
    );
}
