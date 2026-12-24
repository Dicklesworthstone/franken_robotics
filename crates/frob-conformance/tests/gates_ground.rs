#![deny(unsafe_code)]

//! Ground gate register and kill-gate conformance tests (`N30b-22`, §30.22, §30.24,
//! §40.1, §40.3, §40.4, §40.6, §40.8, `BET-28`).
//!
//! Covers all twelve named unit tests of the `N30b-22` test plan, every acceptance
//! criterion, Round-4 Note #1 (`N30a-19` in `GATE-GROUND-03`'s `measured_by`),
//! every reference value and negative control, and scratch-repo recorder/amendment
//! refusals without mutating the live checkout or deleting files (AGENTS.md Rule 6).
//! Determinism class D0; zero `unsafe`; zero stdout/stderr writes (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::controls::{CONTROLS_PATH, check_registry, load_and_validate};
use frob_conformance::controls_print::{
    CONTROL_HISTORY_PATH, CONTROLS_PRINTOUT_PATH, print as print_controls_md,
};
use frob_conformance::exit::{ExitQueryOptions, query_exit_in_memory};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::reasons::{HarnessReason, workspace_root};
use frob_conformance::register::kill::{KillMode, KillValidationContext, SeededKillRow};
use frob_conformance::register::ledger::record::gate_failure_row_fired;
use frob_conformance::register::milestones::{MILESTONES_PATH, MilestoneId, MilestoneRegistry};
use frob_conformance::register::print::{readme_table, rubric};
use frob_conformance::register::record::{RecordOptions, record_gate};
use frob_conformance::register::row::{Claim, Status};
use frob_conformance::register::validate::{
    Kind, Needs, Register, ValidationContext, parse_and_validate_bytes, parse_register_bytes,
    validate as validate_register,
};
use frob_conformance::register_agreement::{
    AgreementOptions, RESOLVED_DISCREPANCIES_PATH, ResolvedRegistry, check_agreement,
    collect_crate_gate_decls, missing_brief_numbers, parse_exact_ratio,
};
use frob_conformance::tiers::{
    ControlRunOutcome, GauntletReceipt, ReceiptControl, ReceiptCounts, ReceiptEntry, ReceiptGate,
    ReceiptMeasured, Site, Tier, write_receipt,
};
use frob_core::contract::{GateDecl, GateRole, read_gate_decls_str};
use frob_core::evidence::DetClass;
use frob_core::json::{Limits, admit};
use frob_core::proof::num::Ratio;
use frob_core::stack::BUILT_UNDER;
use frob_core::testkit::registry::Controls;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const GROUND_CONTRACT_REL: &str = "crates/frob-ground/contract.toml";

/// Specification of one Ground convergence gate row (`N30b-22`).
struct GroundGateSpec {
    id: &'static str,
    claim: Claim,
    section: &'static str,
    milestone: &'static str,
    recurring: bool,
    import_lane: bool,
    tiers: &'static [&'static str],
    measured_by: &'static [&'static str],
    script: &'static str,
    fixture: &'static str,
    kill: Option<&'static str>,
    expected_numbers: &'static [&'static str],
}

/// Specification of one Ground kill gate row (`N30b-22`).
struct GroundKillSpec {
    id: &'static str,
    decided: &'static str,
    decision_bead: &'static str,
    reads: &'static [&'static str],
    repair_cycles_required: u32,
}

const GROUND_GATES: &[GroundGateSpec] = &[
    GroundGateSpec {
        id: "GATE-GROUND-01",
        claim: Claim::KnownAnswer,
        section: "30.22",
        milestone: "M1",
        recurring: true,
        import_lane: false,
        tiers: &["G1:host"],
        measured_by: &["BD-139", "N30b-01"],
        script: "scripts/e2e/ground_reality_line.sh",
        fixture: "Built-in fixtures; the misuse registry",
        kill: None,
        expected_numbers: &["50"],
    },
    GroundGateSpec {
        id: "GATE-GROUND-02",
        claim: Claim::KnownAnswer,
        section: "30.22",
        milestone: "M5",
        recurring: false,
        import_lane: false,
        tiers: &["G1:host", "G1:referee"],
        measured_by: &["BD-389", "N30a-14"],
        script: "scripts/e2e/ground_clock.sh",
        fixture: "Rehearsal R-01, R-05",
        kill: Some("KILL-CLOCK"),
        expected_numbers: &["100", "3.7", "50", "10", "21", "0.99", "990", "1000"],
    },
    GroundGateSpec {
        id: "GATE-GROUND-03",
        claim: Claim::KnownAnswer,
        section: "30.22",
        milestone: "M5",
        recurring: false,
        import_lane: false,
        tiers: &["G1:host"],
        measured_by: &["BD-390", "N30b-31", "N30a-19"],
        script: "scripts/e2e/ground_excite.sh",
        fixture: "Rehearsal R-02, R-03",
        kill: None,
        expected_numbers: &["8"],
    },
    GroundGateSpec {
        id: "GATE-GROUND-04",
        claim: Claim::KnownAnswer,
        section: "30.22",
        milestone: "M5",
        recurring: false,
        import_lane: false,
        tiers: &["G1:referee"],
        measured_by: &[
            "BD-391", "N30a-23", "N30a-24", "N30a-27", "N30a-28", "N30a-26",
        ],
        script: "scripts/e2e/ground_identify.sh",
        fixture: "Rehearsal R-04, R-06, R-07",
        kill: Some("KILL-GROUND"),
        expected_numbers: &["0.10", "95", "100", "0.30", "0.70", "90"],
    },
    GroundGateSpec {
        id: "GATE-GROUND-05",
        claim: Claim::KnownAnswer,
        section: "30.22",
        milestone: "M5",
        recurring: false,
        import_lane: false,
        tiers: &["G0:host", "G1:daemon"],
        measured_by: &["BD-392", "N30b-06", "N30a-35"],
        script: "scripts/e2e/ground_protocol.sh",
        fixture: "Rehearsal R-14, R-12",
        kill: Some("KILL-CLOCK"),
        expected_numbers: &["3"],
    },
    GroundGateSpec {
        id: "GATE-GROUND-06",
        claim: Claim::KnownAnswer,
        section: "30.22",
        milestone: "M5",
        recurring: false,
        import_lane: false,
        tiers: &["G0:host", "G1:host"],
        measured_by: &["BD-393", "N30a-37", "N30a-38", "N30a-39"],
        script: "scripts/e2e/ground_band.sh",
        fixture: "Rehearsal R-08, R-09",
        kill: Some("KILL-BAND"),
        expected_numbers: &["0.01", "19/21", "0.9048", "0.80", "0.03", "0.069", "0"],
    },
    GroundGateSpec {
        id: "GATE-GROUND-07",
        claim: Claim::KnownAnswer,
        section: "30.22",
        milestone: "M5",
        recurring: false,
        import_lane: false,
        tiers: &["G0:host", "G0:referee"],
        measured_by: &["BD-394", "N30a-40", "N30a-43", "N30a-44"],
        script: "scripts/e2e/ground_drift.sh",
        fixture: "Rehearsal R-10, R-11",
        kill: Some("KILL-BAND"),
        expected_numbers: &["20", "0.90", "0.05", "10000"],
    },
    GroundGateSpec {
        id: "GATE-GROUND-08",
        claim: Claim::KnownAnswer,
        section: "30.22",
        milestone: "M5",
        recurring: false,
        import_lane: false,
        tiers: &["G1:host"],
        measured_by: &["BD-395", "N30a-47", "N30a-48"],
        script: "scripts/e2e/ground_asbuilt.sh",
        fixture: "Rehearsal R-13",
        kill: Some("KILL-ASBUILT"),
        expected_numbers: &["0.3", "2", "25.4"],
    },
    GroundGateSpec {
        id: "GATE-GROUND-09",
        claim: Claim::KnownAnswer,
        section: "30.22",
        milestone: "M5",
        recurring: false,
        import_lane: false,
        tiers: &["G1:host"],
        measured_by: &["BD-396", "N30b-12", "N30b-36"],
        script: "scripts/e2e/ground_kit.sh",
        fixture: "The rehearsal kit",
        kill: Some("KILL-KIT"),
        expected_numbers: &[],
    },
    GroundGateSpec {
        id: "GATE-GROUND-10",
        claim: Claim::Reality,
        section: "30.22",
        milestone: "M5",
        recurring: false,
        import_lane: true,
        tiers: &["G2:host"],
        measured_by: &["BD-397"],
        script: "scripts/e2e/ground_first_record.sh",
        fixture: "An admitted real dataset",
        kill: None,
        expected_numbers: &[],
    },
    GroundGateSpec {
        id: "GATE-GROUND-11",
        claim: Claim::KnownAnswer,
        section: "30.24",
        milestone: "M5",
        recurring: false,
        import_lane: false,
        tiers: &["G1:referee"],
        measured_by: &["N30b-29", "N30b-30"],
        script: "scripts/e2e/ground_alias9.sh",
        fixture: "Rehearsal R-15",
        kill: None,
        expected_numbers: &["2", "40", "20", "80", "1/1000000000"],
    },
];

const GROUND_KILLS: &[GroundKillSpec] = &[
    GroundKillSpec {
        id: "KILL-GROUND",
        decided: "M5",
        decision_bead: "N30b-17",
        reads: &["GATE-GROUND-04"],
        repair_cycles_required: 1,
    },
    GroundKillSpec {
        id: "KILL-BAND",
        decided: "M5",
        decision_bead: "N30b-18",
        reads: &["GATE-GROUND-06", "GATE-GROUND-07"],
        repair_cycles_required: 0,
    },
    GroundKillSpec {
        id: "KILL-CLOCK",
        decided: "M5",
        decision_bead: "N30b-19",
        reads: &["GATE-GROUND-02", "GATE-GROUND-05"],
        repair_cycles_required: 0,
    },
    GroundKillSpec {
        id: "KILL-ASBUILT",
        decided: "M5",
        decision_bead: "N30b-20",
        reads: &["GATE-GROUND-08"],
        repair_cycles_required: 0,
    },
    GroundKillSpec {
        id: "KILL-KIT",
        decided: "M5",
        decision_bead: "N30b-21",
        reads: &["GATE-GROUND-09"],
        repair_cycles_required: 0,
    },
];

// ---------------------------------------------------------------------------
// Shared loaders and scratch helpers
// ---------------------------------------------------------------------------

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-n30b22").join(format!(
        "gates-ground-{label}-{ts}-{}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn load_register(root: &Path) -> Register {
    let path = root.join("registries/gates.toml");
    let bytes = fs::read(&path).expect("read registries/gates.toml");
    parse_register_bytes(&bytes, &path.display().to_string()).expect("parse registries/gates.toml")
}

fn load_ground_decls(root: &Path) -> Vec<GateDecl> {
    let path = root.join(GROUND_CONTRACT_REL);
    let raw = fs::read_to_string(&path).expect("read crates/frob-ground/contract.toml");
    read_gate_decls_str(&raw, GROUND_CONTRACT_REL).expect("parse frob-ground contract [[gate]]")
}

#[derive(Debug, Clone)]
struct BeadRecord {
    status: String,
    description: String,
}

fn load_beads_by_key(root: &Path) -> BTreeMap<String, BeadRecord> {
    let mut map = BTreeMap::new();
    let path = root.join(".beads/issues.jsonl");
    let raw = fs::read_to_string(&path).expect("read .beads/issues.jsonl");
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(doc) = admit(trimmed.as_bytes(), &Limits::default()) else {
            continue;
        };
        let val = doc.value();
        let status = val
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let description = val
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let rec = BeadRecord {
            status,
            description,
        };
        if let Some(ext) = val.get("external_ref").and_then(|v| v.as_str()) {
            map.insert(ext.to_owned(), rec.clone());
        }
        if let Some(id) = val.get("id").and_then(|v| v.as_str()) {
            map.insert(id.to_owned(), rec);
        }
    }
    map
}

/// Ground register lint rule for `GATE-GROUND-10` scheduling (`N30b-22` Test Plan).
fn check_gate_10_unscheduled(reg: &Register) -> Result<(), String> {
    let row = reg
        .get("GATE-GROUND-10")
        .ok_or_else(|| "GATE-GROUND-10 missing from registries/gates.toml".to_owned())?;
    if row.needs != Needs::ImportLane {
        return Err(format!(
            "GATE-GROUND-10 must carry `needs = \"import-lane\"` (found `{}`)",
            row.needs.as_str()
        ));
    }
    if row.claim != Some(Claim::Reality) {
        return Err(format!(
            "GATE-GROUND-10 must have `claim = \"reality\"` (found `{:?}`)",
            row.claim
        ));
    }
    if !row.parts.is_empty() {
        let milestones: Vec<&str> = row.parts.iter().map(|p| p.milestone.as_str()).collect();
        return Err(format!(
            "GATE-GROUND-10 is unscheduled (import lane) and must not have a scheduled part due at an exit (found parts at {milestones:?})"
        ));
    }
    for ms in MilestoneId::ALL {
        if reg
            .due_gates(ms.as_str())
            .iter()
            .any(|g| g.id == "GATE-GROUND-10")
        {
            return Err(format!(
                "GATE-GROUND-10 illegally enters the {} due set and would block the exit",
                ms.as_str()
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Script-vs-declaration lint (`N30b-22` Technical Approach §5 & AC 4)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct ScriptLintFinding {
    code: &'static str,
    gate_or_script: String,
    detail: String,
}

struct ParsedE2eHeader {
    bead: Option<String>,
    gates: Vec<String>,
    emits_gate_tokens: BTreeSet<String>,
}

fn parse_e2e_script_metadata(contents: &str) -> ParsedE2eHeader {
    let mut bead = None;
    let mut gates = Vec::new();
    for line in contents.lines().take(20) {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("# e2e:") else {
            continue;
        };
        for tok in rest.split_whitespace() {
            if let Some(val) = tok.strip_prefix("bead=") {
                bead = Some(val.to_owned());
            } else if let Some(val) = tok.strip_prefix("gates=") {
                for g in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    gates.push(g.to_owned());
                }
            }
        }
        break;
    }

    let mut emits = BTreeSet::new();
    for line in contents.lines() {
        let t = line.trim();
        if t.starts_with('#') {
            continue;
        }
        // Check `e2e_gate`, `e2e_metric ... --gate`, and `summary` lines that emit a gate ID.
        if t.contains("e2e_gate") || t.contains("--gate") || t.contains("summary") {
            for spec in GROUND_GATES {
                if t.contains(spec.id) {
                    emits.insert(spec.id.to_owned());
                }
            }
        }
    }

    ParsedE2eHeader {
        bead,
        gates,
        emits_gate_tokens: emits,
    }
}

/// Lint every Ground owner declaration's `script` against `<root>/scripts/e2e/`:
/// - Each declaration must specify a unique `scripts/e2e/*.sh` path.
/// - Whenever a script exists on disk (or its gate is in `require_present`), the script must
///   exist, its `# e2e: bead=...` header must appear in the declaration's `measured_by`, and its
///   `e2e_gate` / `summary` line must be able to emit the gate identifier.
/// - Every `.sh` script under `<root>/scripts/e2e/` (excluding program-wide cross-cutting
///   harnesses in `exempt_harnesses`) that claims any `GATE-GROUND-*` gate in its header or
///   `e2e_gate` emission must be assigned to that gate by a Ground owner declaration.
fn lint_ground_scripts(
    root: &Path,
    decls: &[GateDecl],
    require_present: &BTreeSet<&str>,
    exempt_harnesses: &BTreeSet<&str>,
) -> Vec<ScriptLintFinding> {
    let mut findings = Vec::new();
    let mut assigned_by_script: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for decl in decls.iter().filter(|d| d.role == GateRole::Owner) {
        let Some(script_rel) = decl.chapter.script.as_deref().map(str::trim) else {
            findings.push(ScriptLintFinding {
                code: "missing-script-field",
                gate_or_script: decl.id.clone(),
                detail: format!("{} owner declaration has no `script` field", decl.id),
            });
            continue;
        };
        if !script_rel.starts_with("scripts/e2e/") || !script_rel.ends_with(".sh") {
            findings.push(ScriptLintFinding {
                code: "invalid-script-path",
                gate_or_script: decl.id.clone(),
                detail: format!(
                    "{} script `{script_rel}` must live under `scripts/e2e/*.sh`",
                    decl.id
                ),
            });
            continue;
        }
        assigned_by_script
            .entry(script_rel.to_owned())
            .or_default()
            .insert(decl.id.clone());

        let abs = root.join(script_rel);
        let must_exist = require_present.contains(decl.id.as_str());
        if !abs.is_file() {
            if must_exist {
                findings.push(ScriptLintFinding {
                    code: "missing-script",
                    gate_or_script: decl.id.clone(),
                    detail: format!(
                        "{} names `{script_rel}` which does not exist under `{}`",
                        decl.id,
                        root.display()
                    ),
                });
            }
            continue;
        }

        let body = fs::read_to_string(&abs).unwrap_or_default();
        let meta = parse_e2e_script_metadata(&body);
        match meta.bead.as_deref() {
            None => findings.push(ScriptLintFinding {
                code: "script-missing-bead-header",
                gate_or_script: decl.id.clone(),
                detail: format!("`{script_rel}` lacks `# e2e: bead=<BEAD>` header"),
            }),
            Some(bead) if !decl.chapter.measured_by.iter().any(|m| m == bead) => {
                findings.push(ScriptLintFinding {
                    code: "script-bead-not-in-measured-by",
                    gate_or_script: decl.id.clone(),
                    detail: format!(
                        "`{script_rel}` header names bead `{bead}`, which is absent from {} `measured_by` ({:?})",
                        decl.id, decl.chapter.measured_by
                    ),
                });
            }
            Some(_) => {}
        }

        if !meta.emits_gate_tokens.contains(&decl.id) {
            findings.push(ScriptLintFinding {
                code: "script-does-not-emit-gate",
                gate_or_script: decl.id.clone(),
                detail: format!(
                    "`{script_rel}` has no `e2e_gate`/`summary` line emitting `{}`",
                    decl.id
                ),
            });
        }
    }

    let scripts_dir = root.join("scripts/e2e");
    if scripts_dir.is_dir() {
        let mut entries: Vec<PathBuf> = fs::read_dir(&scripts_dir)
            .expect("read scripts/e2e")
            .filter_map(|e| e.ok().map(|d| d.path()))
            .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("sh"))
            .collect();
        entries.sort();

        for path in entries {
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if exempt_harnesses.contains(fname) {
                continue;
            }
            let rel = format!("scripts/e2e/{fname}");
            let body = fs::read_to_string(&path).unwrap_or_default();
            let meta = parse_e2e_script_metadata(&body);

            let mut claimed: BTreeSet<String> = BTreeSet::new();
            for g in &meta.gates {
                if g.starts_with("GATE-GROUND-") {
                    claimed.insert(g.clone());
                }
            }
            for g in &meta.emits_gate_tokens {
                if g.starts_with("GATE-GROUND-") {
                    claimed.insert(g.clone());
                }
            }

            let allowed = assigned_by_script.get(&rel);
            for gate_id in claimed {
                let is_assigned = allowed.is_some_and(|set| set.contains(&gate_id));
                if !is_assigned {
                    findings.push(ScriptLintFinding {
                        code: "unassigned-gate-claim",
                        gate_or_script: rel.clone(),
                        detail: format!(
                            "`{rel}` claims `{gate_id}`, which no Ground gate declaration assigns to `{rel}`"
                        ),
                    });
                }
            }
        }
    }

    findings
}

// ---------------------------------------------------------------------------
// Scratch Git repo helper for recorder refusal tests
// ---------------------------------------------------------------------------

struct ScratchRepo {
    root: PathBuf,
    head: String,
}

impl ScratchRepo {
    fn new(name: &str, impl_sessions: &[&str]) -> Self {
        let root = scratch_dir(name);
        fs::create_dir_all(root.join("registries")).expect("mkdir registries");
        fs::create_dir_all(root.join("crates/frob-conformance/registry")).expect("mkdir reg");
        fs::create_dir_all(root.join("target/gauntlet/receipts")).expect("mkdir receipts");
        fs::create_dir_all(root.join("receipts/gates")).expect("mkdir committed receipts");
        fs::create_dir_all(root.join("docs/delivery/logs")).expect("mkdir logs");
        fs::create_dir_all(root.join("docs/adr")).expect("mkdir adr");

        git(&root, &["init", "-q"]);
        git(&root, &["config", "user.email", "test@franken.invalid"]);
        git(&root, &["config", "user.name", "Franken Test"]);
        git(&root, &["config", "commit.gpgsign", "false"]);

        for (idx, sess) in impl_sessions.iter().enumerate() {
            let f = root.join(format!("ground_impl_{idx}.txt"));
            fs::write(&f, format!("ground capability {sess} {idx}\n")).expect("write impl file");
            git(&root, &["add", "."]);
            let msg = format!("implement ground capability {idx}\n\nFrob-Session: {sess}");
            git(&root, &["commit", "-q", "-m", &msg]);
        }
        let head = git_stdout(&root, &["rev-parse", "HEAD"]);
        Self { root, head }
    }

    fn write_gates(&self, toml: &str) -> PathBuf {
        let p = self.root.join("registries/gates.toml");
        fs::write(&p, toml).expect("write scratch gates.toml");
        p
    }

    fn write_controls(&self, toml: &str) -> PathBuf {
        let p = self.root.join(CONTROLS_PATH);
        fs::write(&p, toml).expect("write scratch controls.toml");
        p
    }

    fn write_receipt(&self, receipt: &GauntletReceipt) -> (PathBuf, String) {
        write_receipt(&self.root.join("target/gauntlet/receipts"), receipt)
            .expect("write scratch receipt")
    }
}

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn git_stdout(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("run git");
    assert!(out.status.success(), "git {args:?} failed");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn scratch_ground_01_gate_toml(controls: &str) -> String {
    format!(
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GROUND-01"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-GROUND-01"
section = "30.22"
threshold = "Every report prints the `reality:` line; with no dataset it reads `no-claim`; a negative battery of 50 planted misuses is refused in full."
milestone = "M1"
recurring = true
tier = ["G1:host"]
controls = [{controls}]

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = {{ date = "", session = "", implemented_by = "" }}
"#
    )
}

fn scratch_ground_01_controls_toml() -> &'static str {
    r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-1467"
seed = "CX-334"
gate = ["GATE-GROUND-01"]
kind = "planted-input"
target = "frob-ground::reality::guard::combine"
defect = "synthetic data promoted in battery rows 26..=30"
expect = "with synthetic made non-sticky row 28 passes as calibrated and GATE-GROUND-01 fails"
fixture = "cx-334"
due = "M1"
state = "runnable"
removed_check = "synthetic origin stickiness removed (BD-139 mutation synthetic-not-sticky)"

[[control]]
id = "NC-1484"
seed = "GATE-GROUND-01"
gate = ["GATE-GROUND-01"]
kind = "mutation"
target = "frob-ground::reality::render"
defect = "renderer mutant omitting reality: line"
expect = "GATE-GROUND-01 fails: surface check finds 0 reality: lines where 1 is required"
feature = "renderer-omits-line"
due = "M1"
state = "runnable"
"#
}

fn make_ground_01_receipt(commit: &str, controls: Vec<ReceiptControl>) -> GauntletReceipt {
    GauntletReceipt {
        schema: "frob.gauntlet.receipt/1".to_owned(),
        tier: Tier::G1KnownAnswers,
        filter: "gate:GATE-GROUND-01".to_owned(),
        commit: commit.to_owned(),
        dirty: false,
        toolchain: "rustc-nightly-2026-08-31".to_owned(),
        fingerprint: "host-cpu-fp".to_owned(),
        seed: 1,
        profile: "dev".to_owned(),
        started: "2026-12-20T12:00:00Z".to_owned(),
        wall_ms: 19,
        entries: vec![ReceiptEntry {
            id: "ka:KA-735@host".to_owned(),
            site: Site::Host,
            outcome: "pass".to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                name: "misuses_refused".to_owned(),
                value: "50/50".to_owned(),
                unit: "rows".to_owned(),
                threshold: "50 of 50 planted misuses refused and reality: no-claim on every report"
                    .to_owned(),
            }),
            first_diff: None,
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        }],
        controls,
        gates: vec![ReceiptGate {
            id: "GATE-GROUND-01".to_owned(),
            line: "pass".to_owned(),
            reduced: None,
        }],
        counts: ReceiptCounts {
            known_answers: None,
            pass: 1,
            fail: 0,
            refused: 0,
            skipped: 0,
            obligations: 0,
        },
        session: "session:ground-runner".to_owned(),
        stack_receipt: BUILT_UNDER.receipt.to_string(),
        stack_dev: false,
        build_identity: "depgraph-receipt".to_owned(),
        planted: None,
    }
}

fn ground_record_opts(
    repo: &ScratchRepo,
    gate: &str,
    hash: String,
    session: &str,
    milestone_part: Option<&str>,
) -> RecordOptions {
    let mut opts = RecordOptions::new(&repo.root, gate, vec![hash]);
    opts.session = Some(session.to_owned());
    opts.date = Some("2026-12-20".to_owned());
    opts.part_milestone = milestone_part.map(str::to_owned);
    opts
}

// ===========================================================================
// 1. sixteen_rows (plus AC 2 honest M1 status-table projection)
// ===========================================================================

#[test]
fn sixteen_rows() {
    let root = workspace_root();
    let reg = load_register(&root);

    assert_eq!(GROUND_GATES.len(), 11);
    assert_eq!(GROUND_KILLS.len(), 5);

    let mut ground_ids: BTreeSet<&str> = BTreeSet::new();
    for spec in GROUND_GATES {
        assert!(ground_ids.insert(spec.id), "duplicate spec {}", spec.id);
        let row = reg
            .get(spec.id)
            .unwrap_or_else(|| panic!("{} missing from registries/gates.toml", spec.id));
        assert_eq!(
            row.kind,
            Some(Kind::Convergence),
            "{} must be convergence",
            spec.id
        );
        assert_eq!(row.section, spec.section, "{} section mismatch", spec.id);
        assert!(
            row.threshold
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty()),
            "{} threshold must be non-empty",
            spec.id
        );
    }

    for kspec in GROUND_KILLS {
        assert!(ground_ids.insert(kspec.id), "duplicate spec {}", kspec.id);
        let row = reg
            .get(kspec.id)
            .unwrap_or_else(|| panic!("{} missing from registries/gates.toml", kspec.id));
        assert_eq!(row.kind, Some(Kind::Kill), "{} must be kill", kspec.id);
        assert_eq!(row.section, "30.22", "{} section mismatch", kspec.id);
    }
    assert_eq!(ground_ids.len(), 16);

    // Every GATE-GROUND-* and Ground KILL-* row in registries/gates.toml belongs to these 16.
    let actual_ground_gates: BTreeSet<&str> = reg
        .gates
        .iter()
        .filter(|g| g.id.starts_with("GATE-GROUND-"))
        .map(|g| g.id.as_str())
        .collect();
    let expected_ground_gates: BTreeSet<&str> = GROUND_GATES.iter().map(|g| g.id).collect();
    assert_eq!(
        actual_ground_gates, expected_ground_gates,
        "unexpected set of GATE-GROUND-* rows in registries/gates.toml"
    );

    // Live register: zero violations on all 16 Ground rows.
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let ctx = ValidationContext {
        repo_root: Some(root.clone()),
        controls: Some(controls),
        enforce_recurring_flags: true,
        ..ValidationContext::default()
    };
    let violations: Vec<_> = validate_register(&reg, &ctx)
        .into_iter()
        .filter(|v| {
            v.gate_id
                .as_deref()
                .is_some_and(|id| ground_ids.contains(id))
        })
        .collect();
    assert!(
        violations.is_empty(),
        "live Ground rows must validate cleanly, got: {violations:?}"
    );

    // AC 2 (live): the generated status table never prints `pass` for any row with no record.
    let live_gates_bytes = fs::read(root.join("registries/gates.toml")).expect("read gates.toml");
    let live_ms_bytes =
        fs::read(root.join(MILESTONES_PATH)).expect("read registries/milestones.toml");
    let live_readme = readme_table(&live_gates_bytes).expect("render README status table");
    let live_rubric = rubric(&live_gates_bytes, &live_ms_bytes).expect("render STATUS.md");
    for spec in GROUND_GATES {
        let line = live_readme
            .lines()
            .find(|l| l.starts_with(&format!("| {} ", spec.id)))
            .unwrap_or_else(|| panic!("{} row missing from rendered README table", spec.id));
        assert!(
            !line.contains("| pass"),
            "{} with no record must never print as pass in README table: {line}",
            spec.id
        );
        assert!(
            line.contains("| open"),
            "{} with no record must print as open in README table: {line}",
            spec.id
        );
        assert!(
            !line.contains("**none registered**"),
            "{} must show registered controls in README table: {line}",
            spec.id
        );
    }
    assert!(
        !live_rubric
            .lines()
            .any(|l| l.starts_with("| GATE-GROUND-") && l.contains("| pass |")),
        "STATUS.md must never print pass for a Ground row with no record"
    );

    // AC 2 (M1 status projection on scratch register): GATE-GROUND-01 measured at M1,
    // nine scheduled rows (-02..-09, -11) not-run (open), GATE-GROUND-10 blocked: OPEN-GROUND-1.
    let mut m1_reg = reg;
    let g01 = m1_reg
        .get_mut("GATE-GROUND-01")
        .expect("GATE-GROUND-01 row");
    g01.parts[0].status = Status::Pass;
    g01.parts[0].measured = "50/50 misuses refused; reality: no-claim on 18/18 surfaces".to_owned();
    g01.parts[0].commit = "1111111111111111111111111111111111111111".to_owned();
    g01.parts[0].command = "scripts/e2e/ground_reality_line.sh".to_owned();
    g01.parts[0].receipt =
        "blake3:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned();
    g01.parts[0].fingerprint = "host-cpu-fp".to_owned();
    g01.parts[0].seed = "1".to_owned();
    g01.parts[0].recorded.date = "2026-12-20".to_owned();
    g01.parts[0].recorded.session = "session:verifier-m1".to_owned();
    g01.parts[0].recorded.implemented_by = "session:impl-bd139".to_owned();

    let g10 = m1_reg
        .get_mut("GATE-GROUND-10")
        .expect("GATE-GROUND-10 row");
    g10.parts.push(frob_conformance::register::validate::Part {
        milestone: "M5".to_owned(),
        scope: None,
        status: Status::Blocked,
        measured: String::new(),
        commit: String::new(),
        command: String::new(),
        receipt: String::new(),
        fingerprint: String::new(),
        seed: String::new(),
        evidence: Vec::new(),
        recorded: frob_conformance::register::row::Recorded {
            date: "2026-12-20".to_owned(),
            session: "session:verifier-m1".to_owned(),
            implemented_by: String::new(),
        },
        kill_gate: None,
        fallback: None,
        open_question: Some("OPEN-GROUND-1".to_owned()),
        detail: Some("OPEN-GROUND-1".to_owned()),
    });

    let m1_toml = m1_reg.print_toml();
    let m1_table = readme_table(m1_toml.as_bytes()).expect("render M1 scratch README table");
    let g01_line = m1_table
        .lines()
        .find(|l| l.starts_with("| GATE-GROUND-01 "))
        .expect("GATE-GROUND-01 line");
    assert!(
        g01_line.contains("| pass") && g01_line.contains("50/50 misuses refused"),
        "GATE-GROUND-01 must show its measured record at M1: {g01_line}"
    );
    for id in [
        "GATE-GROUND-02",
        "GATE-GROUND-03",
        "GATE-GROUND-04",
        "GATE-GROUND-05",
        "GATE-GROUND-06",
        "GATE-GROUND-07",
        "GATE-GROUND-08",
        "GATE-GROUND-09",
        "GATE-GROUND-11",
    ] {
        let line = m1_table
            .lines()
            .find(|l| l.starts_with(&format!("| {id} ")))
            .unwrap_or_else(|| panic!("{id} missing from M1 scratch table"));
        assert!(
            line.contains("| open") && !line.contains("| pass"),
            "{id} with no record must remain open (not-run) at M1: {line}"
        );
    }
    let g10_line = m1_table
        .lines()
        .find(|l| l.starts_with("| GATE-GROUND-10 "))
        .expect("GATE-GROUND-10 line");
    assert!(
        g10_line.contains("blocked: OPEN-GROUND-1") && !g10_line.contains("| pass"),
        "GATE-GROUND-10 must render as `blocked: OPEN-GROUND-1` at M1: {g10_line}"
    );
}

// ===========================================================================
// 2. claims_one_each
// ===========================================================================

#[test]
fn claims_one_each() {
    let root = workspace_root();
    let reg = load_register(&root);

    let mut known_answer_count = 0usize;
    let mut reality_count = 0usize;
    for spec in GROUND_GATES {
        let row = reg
            .get(spec.id)
            .unwrap_or_else(|| panic!("{} missing", spec.id));
        assert_eq!(
            row.claim,
            Some(spec.claim),
            "{} claim mismatch: expected {:?}, got {:?}",
            spec.id,
            spec.claim,
            row.claim
        );
        match row.claim {
            Some(Claim::KnownAnswer) => known_answer_count += 1,
            Some(Claim::Reality) => reality_count += 1,
            other => panic!("{} has unexpected claim {:?}", spec.id, other),
        }
    }
    assert_eq!(known_answer_count, 10, "expected 10 Known answer gates");
    assert_eq!(reality_count, 1, "expected 1 Reality gate (GATE-GROUND-10)");

    for kspec in GROUND_KILLS {
        let row = reg
            .get(kspec.id)
            .unwrap_or_else(|| panic!("{} missing", kspec.id));
        assert_eq!(
            row.claim, None,
            "kill gate {} must carry no claim kind",
            kspec.id
        );
    }

    // Negative controls: two claims (array or comma-joined) or unknown claim must fail parse.
    for bad_claim in [
        "claim = [\"known-answer\", \"reality\"]",
        "claim = \"known-answer, reality\"",
        "claim = \"performance-of-the-method\"",
    ] {
        let doc = format!(
            "schema = \"frob.gates/1\"\n\n\
             [[gate]]\n\
             id = \"GATE-GROUND-02\"\n\
             kind = \"convergence\"\n\
             {bad_claim}\n\
             claim_id = \"GATE-GROUND-02\"\n\
             section = \"30.22\"\n\
             threshold = \"bad claim negative control\"\n\
             milestone = \"M5\"\n\
             tier = [\"G1:host\"]\n\
             controls = [\"NC-1459\"]\n\n\
             [[gate.part]]\n\
             milestone = \"M5\"\n\
             status = \"not-run\"\n\
             measured = \"\"\n\
             evidence = []\n\
             recorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n"
        );
        assert!(
            parse_register_bytes(doc.as_bytes(), "bad-ground-claim.toml").is_err(),
            "{bad_claim} must be rejected by register parser"
        );
    }
}

// ===========================================================================
// 3. milestones_per_register (03 at M5, 10 unscheduled, 01 recurring + NCs)
// ===========================================================================

#[test]
fn milestones_per_register() {
    let root = workspace_root();
    let reg = load_register(&root);

    // GATE-GROUND-01: recurring from M1 on (enters M1..=M8 due sets).
    let g01 = reg.get("GATE-GROUND-01").expect("GATE-GROUND-01");
    assert_eq!(g01.milestone.as_deref(), Some("M1"));
    assert!(g01.recurring, "GATE-GROUND-01 must carry recurring = true");
    assert_eq!(g01.parts.len(), 1);
    assert_eq!(g01.parts[0].milestone, "M1");
    assert!(
        !reg.due_gates("M0").iter().any(|g| g.id == "GATE-GROUND-01"),
        "GATE-GROUND-01 is not due at M0"
    );
    for m in ["M1", "M2", "M3", "M4", "M5", "M6", "M7", "M8"] {
        assert!(
            reg.due_gates(m).iter().any(|g| g.id == "GATE-GROUND-01"),
            "recurring GATE-GROUND-01 must be due at {m}"
        );
    }

    // GATE-GROUND-03: register has one part at M5 (subsystem M4 note adds no M4 part).
    let g03 = reg.get("GATE-GROUND-03").expect("GATE-GROUND-03");
    assert_eq!(g03.milestone.as_deref(), Some("M5"));
    assert!(!g03.recurring);
    assert_eq!(g03.parts.len(), 1);
    assert_eq!(g03.parts[0].milestone, "M5");
    assert!(
        !reg.due_gates("M4").iter().any(|g| g.id == "GATE-GROUND-03"),
        "GATE-GROUND-03 must not be due at M4"
    );
    assert!(
        reg.due_gates("M5").iter().any(|g| g.id == "GATE-GROUND-03"),
        "GATE-GROUND-03 must be due at M5"
    );

    // Remaining scheduled gates (-02, -04..-09, -11): one part at M5, non-recurring.
    for spec in GROUND_GATES
        .iter()
        .filter(|s| s.id != "GATE-GROUND-01" && !s.import_lane)
    {
        let row = reg
            .get(spec.id)
            .unwrap_or_else(|| panic!("missing {}", spec.id));
        assert_eq!(row.milestone.as_deref(), Some(spec.milestone));
        assert_eq!(row.recurring, spec.recurring);
        assert_eq!(row.parts.len(), 1, "{} must have exactly 1 part", spec.id);
        assert_eq!(row.parts[0].milestone, spec.milestone);
    }

    // GATE-GROUND-10: unscheduled import lane; enters no exit due set; appears unscheduled from M5 on.
    check_gate_10_unscheduled(&reg).expect("live GATE-GROUND-10 must satisfy unscheduled lint");
    let ms_reg = MilestoneRegistry::load(&root.join(MILESTONES_PATH)).expect("load milestones");
    let (controls, _) = Controls::load(&root).expect("load controls");
    let exit_opts = ExitQueryOptions {
        root: Some(&root),
        exit_commit: Some("commit-ground-m5".to_owned()),
        ..ExitQueryOptions::default()
    };
    let m5_report =
        query_exit_in_memory("M5", &reg, Some(&ms_reg), &controls, &[], None, &exit_opts)
            .expect("query M5 exit");
    assert!(
        m5_report
            .unscheduled
            .iter()
            .any(|u| u.gate_id == "GATE-GROUND-10"),
        "GATE-GROUND-10 must appear in M5 unscheduled section"
    );
    assert!(
        !m5_report
            .blocking
            .iter()
            .any(|b| b.gate_id == "GATE-GROUND-10"),
        "GATE-GROUND-10 must never block M5 exit"
    );

    // Negative control 1 (Test Plan): declaration tagging GATE-GROUND-03 as M4 only fails
    // the milestone comparison against the register (`owner-milestone-differs`).
    let subs = SubsystemsRegistry::load(&root).expect("load subsystems.toml");
    let resolved =
        ResolvedRegistry::load(&root.join(RESOLVED_DISCREPANCIES_PATH)).expect("load resolved");
    let mut bad_collected = collect_crate_gate_decls(&root).expect("collect crate gate decls");
    let g03_decl = bad_collected
        .decls
        .iter_mut()
        .find(|d| d.decl.id == "GATE-GROUND-03" && d.decl.role == GateRole::Owner)
        .expect("GATE-GROUND-03 owner decl");
    g03_decl.decl.milestone_parts = vec!["M4: whole".to_owned()];
    let ag = check_agreement(
        &reg,
        &subs,
        &resolved,
        &bad_collected,
        &AgreementOptions::default(),
    );
    assert!(
        ag.findings
            .iter()
            .any(|f| f.gate_id == "GATE-GROUND-03" && f.reason == "owner-milestone-differs"),
        "GATE-GROUND-03 tagged M4 only must fail milestone comparison, got: {:?}",
        ag.findings
    );

    // Negative control 2 (Test Plan): record for GATE-GROUND-10 with a part due at M5 is refused.
    let mut bad_g10_reg = reg;
    let g10_mut = bad_g10_reg
        .get_mut("GATE-GROUND-10")
        .expect("GATE-GROUND-10");
    g10_mut.needs = Needs::Simulator;
    g10_mut
        .parts
        .push(frob_conformance::register::validate::Part {
            milestone: "M5".to_owned(),
            scope: None,
            status: Status::NotRun,
            measured: String::new(),
            commit: String::new(),
            command: String::new(),
            receipt: String::new(),
            fingerprint: String::new(),
            seed: String::new(),
            evidence: Vec::new(),
            recorded: frob_conformance::register::row::Recorded::default(),
            kill_gate: None,
            fallback: None,
            open_question: None,
            detail: None,
        });
    assert!(
        check_gate_10_unscheduled(&bad_g10_reg).is_err(),
        "GATE-GROUND-10 with a part due at M5 must be refused by the lint"
    );
}

// ===========================================================================
// 4. kill_linkage (02/05->CLOCK, 06/07->BAND, 04->GROUND repair_cycles=1, 08->ASBUILT, 09->KIT)
// ===========================================================================

#[test]
fn kill_linkage() {
    let root = workspace_root();
    let reg = load_register(&root);
    let decls = load_ground_decls(&root);
    let beads = load_beads_by_key(&root);

    // 1. Every convergence declaration carries the exact kill linkage of the chapter table.
    let decl_by_id: BTreeMap<&str, &GateDecl> = decls.iter().map(|d| (d.id.as_str(), d)).collect();
    for spec in GROUND_GATES {
        let decl = decl_by_id
            .get(spec.id)
            .unwrap_or_else(|| panic!("missing declaration for {}", spec.id));
        assert_eq!(
            decl.chapter.kill.as_deref(),
            spec.kill,
            "{} kill linkage mismatch",
            spec.id
        );
    }

    // 2. Kill gates live in registries/gates.toml (created by N40-27), map cleanly to their
    //    decision beads (N30b-17..N30b-21), and read the exact convergence gates.
    for kspec in GROUND_KILLS {
        let row = reg
            .get(kspec.id)
            .unwrap_or_else(|| panic!("{} missing from registries/gates.toml", kspec.id));
        assert_eq!(row.kind, Some(Kind::Kill));
        assert_eq!(row.kill.decided.as_deref(), Some(kspec.decided));
        assert_eq!(row.kill.mode, KillMode::Exit);
        let expected_reads: Vec<String> = kspec.reads.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(
            row.kill.reads, expected_reads,
            "{} reads mismatch",
            kspec.id
        );
        assert!(
            row.kill
                .trigger
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty()),
            "{} trigger empty",
            kspec.id
        );
        assert!(
            row.kill
                .fallback
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty()),
            "{} fallback empty",
            kspec.id
        );
        assert!(
            beads.contains_key(kspec.decision_bead),
            "{} decision bead `{}` missing from .beads/issues.jsonl",
            kspec.id,
            kspec.decision_bead
        );
        // N30b-22 Scope: kill owner declarations are written by decision beads, not by N30b-22.
        assert!(
            !decl_by_id.contains_key(kspec.id),
            "{} owner declaration belongs to decision bead {}, not N30b-22",
            kspec.id,
            kspec.decision_bead
        );
    }

    // 3. Verify exact trigger firing semantics via ledger::record::gate_failure_row_fired:
    //    KILL-GROUND requires repair_cycles = 1; the other four fire immediately on failure.
    for kspec in GROUND_KILLS {
        for &gate_id in kspec.reads {
            let failed = BTreeSet::from([gate_id]);
            if kspec.repair_cycles_required > 0 {
                assert_eq!(
                    gate_failure_row_fired(kspec.id, &failed, kspec.repair_cycles_required - 1),
                    Some(false),
                    "{} must NOT fire before {} repair cycle(s)",
                    kspec.id,
                    kspec.repair_cycles_required
                );
            }
            assert_eq!(
                gate_failure_row_fired(kspec.id, &failed, kspec.repair_cycles_required),
                Some(true),
                "{} must fire on {gate_id} failure at repair_cycles = {}",
                kspec.id,
                kspec.repair_cycles_required
            );
        }
        let empty: BTreeSet<&str> = BTreeSet::new();
        assert_eq!(
            gate_failure_row_fired(kspec.id, &empty, kspec.repair_cycles_required.max(1)),
            Some(false),
            "{} must not fire when no read gate failed",
            kspec.id
        );
    }
    assert!(
        reg.get("KILL-GROUND")
            .and_then(|r| r.kill.trigger.as_deref())
            .is_some_and(|t| t.contains("one repair cycle")),
        "KILL-GROUND trigger must state one repair cycle"
    );

    // 4. Gates without kill gates block exits (GATE-GROUND-01, -03, -11); GATE-GROUND-10 is
    //    import-lane and linked to BET-28.
    for id in ["GATE-GROUND-01", "GATE-GROUND-03", "GATE-GROUND-11"] {
        let row = reg.get(id).expect("blocking ground gate");
        assert!(row.blocks_exit, "{id} must block exits");
        assert!(decl_by_id[id].chapter.kill.is_none());
    }
    assert_eq!(
        decl_by_id["GATE-GROUND-10"].chapter.bet.as_deref(),
        Some("BET-28")
    );
}

// ===========================================================================
// 5. rows_have_controls
// ===========================================================================

#[test]
fn rows_have_controls() {
    let root = workspace_root();
    let reg = load_register(&root);
    let v0_gates = GateRegistry::load(&root).expect("load gates_v0 GateRegistry");
    let controls_raw = fs::read_to_string(root.join(CONTROLS_PATH)).expect("read controls.toml");
    let controls = load_and_validate(&controls_raw, CONTROLS_PATH, None, &v0_gates, &root)
        .unwrap_or_else(|findings| panic!("live controls.toml validation failed: {findings:?}"));

    let reg_report = check_registry(&v0_gates, &controls);
    let ground_gate_ids: BTreeSet<&str> = GROUND_GATES.iter().map(|g| g.id).collect();
    let ground_ctrl_ids: BTreeSet<&str> = GROUND_GATES
        .iter()
        .flat_map(|g| reg.get(g.id).into_iter().flat_map(|r| r.controls.iter()))
        .map(String::as_str)
        .collect();

    let ground_findings: Vec<_> = reg_report
        .findings
        .iter()
        .filter(|f| {
            ground_gate_ids.contains(f.record.as_str())
                || ground_ctrl_ids.contains(f.record.as_str())
        })
        .collect();
    assert!(
        ground_findings.is_empty(),
        "Ground gates and controls must have zero BD-025 findings, got: {ground_findings:?}"
    );

    // Every Ground convergence gate has >= 1 resolving, bidirectionally linked control and exact tiers.
    for spec in GROUND_GATES {
        let row = reg
            .get(spec.id)
            .unwrap_or_else(|| panic!("missing {}", spec.id));
        assert!(
            !row.controls.is_empty(),
            "{} must have at least one control",
            spec.id
        );
        for cid in &row.controls {
            let ctrl = controls.get(cid).unwrap_or_else(|| {
                panic!("{} control `{cid}` missing from controls.toml", spec.id)
            });
            assert!(
                ctrl.gate.iter().any(|g| g == spec.id),
                "control `{cid}` must link back to {}",
                spec.id
            );
        }
        let expected_tiers: Vec<String> = spec.tiers.iter().map(|t| (*t).to_owned()).collect();
        assert_eq!(row.tier, expected_tiers, "{} tier mismatch", spec.id);
        assert!(
            !row.tier.iter().any(|t| t == "unassigned"),
            "{} tier must not be unassigned",
            spec.id
        );
    }

    // GATE-GROUND-01 carries the three BD-139 mutation controls (seed = "GATE-GROUND-01")
    // and the CX-334 & CX-335 controls (by their registry NC- numbers).
    let g01 = reg.get("GATE-GROUND-01").expect("GATE-GROUND-01");
    let g01_controls: Vec<_> = g01
        .controls
        .iter()
        .map(|cid| controls.get(cid).expect("g01 control"))
        .collect();
    for plant_label in [
        "BD-139:renderer-omits-line",
        "BD-139:guard-no-min-count",
        "BD-139:synthetic-not-sticky",
    ] {
        assert!(
            g01_controls
                .iter()
                .any(|c| c.seed == "GATE-GROUND-01" && c.target == plant_label),
            "GATE-GROUND-01 missing BD-139 mutation control `{plant_label}`"
        );
    }
    for cx_seed in ["CX-334", "CX-335"] {
        assert!(
            g01_controls.iter().any(|c| c.seed == cx_seed),
            "GATE-GROUND-01 missing seeded control from `{cx_seed}`"
        );
    }

    // Verify docs/registers/CONTROLS.md matches controls_print::print byte-for-byte.
    let history_bytes =
        fs::read(root.join(CONTROL_HISTORY_PATH)).expect("read control_history.ndjson");
    let expected_md =
        print_controls_md(controls_raw.as_bytes(), &history_bytes).expect("render CONTROLS.md");
    let committed_md =
        fs::read_to_string(root.join(CONTROLS_PRINTOUT_PATH)).expect("read CONTROLS.md");
    assert_eq!(
        committed_md, expected_md,
        "docs/registers/CONTROLS.md must match controls_print::print byte-for-byte"
    );
}

// ===========================================================================
// 6. scripts_match_rows (live cross-check + strict 11-script scratch & NCs)
// ===========================================================================

#[test]
fn scripts_match_rows() {
    let root = workspace_root();
    let decls = load_ground_decls(&root);
    let beads = load_beads_by_key(&root);

    // 1. Every Ground owner declaration matches the chapter table's measured_by (including
    //    Round-4 Note #1: N30a-19 on GATE-GROUND-03) and names a distinct recorder script
    //    referenced in its recorder bead's description.
    let mut seen_scripts: BTreeSet<&str> = BTreeSet::new();
    let mut closed_recorders: BTreeSet<&str> = BTreeSet::new();
    for spec in GROUND_GATES {
        let decl = decls
            .iter()
            .find(|d| d.id == spec.id && d.role == GateRole::Owner)
            .unwrap_or_else(|| panic!("missing owner decl for {}", spec.id));
        let expected_mb: Vec<String> = spec.measured_by.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(
            decl.chapter.measured_by, expected_mb,
            "{} measured_by mismatch",
            spec.id
        );
        assert_eq!(
            decl.chapter.script.as_deref(),
            Some(spec.script),
            "{} script mismatch",
            spec.id
        );
        assert!(
            seen_scripts.insert(spec.script),
            "duplicate recorder script `{}`",
            spec.script
        );

        let recorder = *spec
            .measured_by
            .last()
            .expect("each Ground gate has one recorder last");
        let rec_bead = beads
            .get(recorder)
            .unwrap_or_else(|| panic!("recorder bead `{recorder}` missing for {}", spec.id));
        assert!(
            rec_bead.description.contains(spec.script),
            "recorder bead `{recorder}` for {} must reference `{}`",
            spec.id,
            spec.script
        );
        if rec_bead.status == "closed" {
            closed_recorders.insert(spec.id);
        }
    }

    // Program-level cross-cutting exit / RCB harnesses exercise GATE-GROUND-01 across chapters;
    // every Ground-owned script on disk must match its declared row with zero findings.
    let live_exempt = BTreeSet::from([
        "exit_protocol.sh",
        "rcb_m5_m8_safety_and_m7.sh",
        "rcb_09_m5_m8_foundry_ground_m7.sh",
    ]);
    let live_findings = lint_ground_scripts(&root, &decls, &closed_recorders, &live_exempt);
    assert!(
        live_findings.is_empty(),
        "live Ground script lint failed: {live_findings:?}"
    );

    // 2. Full strict 11-script scratch verification (ZERO exemptions, ALL 11 scripts required).
    let scratch = scratch_dir("scripts-match");
    let e2e_dir = scratch.join("scripts/e2e");
    fs::create_dir_all(&e2e_dir).expect("mkdir scratch scripts/e2e");
    for spec in GROUND_GATES {
        let recorder = *spec.measured_by.last().expect("recorder bead");
        let fname = spec
            .script
            .strip_prefix("scripts/e2e/")
            .expect("scripts/e2e/ prefix");
        let body = format!(
            "#!/usr/bin/env bash\n\
             # e2e: bead={recorder} milestone={} labels=ground,e2e,gate gates={} seed=1 needs=cpu\n\
             set -euo pipefail\n\
             e2e_gate \"{}\"\n",
            spec.milestone, spec.id, spec.id
        );
        fs::write(e2e_dir.join(fname), body).expect("write scratch recorder script");
    }

    let all_eleven: BTreeSet<&str> = GROUND_GATES.iter().map(|g| g.id).collect();
    let no_exempt: BTreeSet<&str> = BTreeSet::new();
    let clean = lint_ground_scripts(&scratch, &decls, &all_eleven, &no_exempt);
    assert!(
        clean.is_empty(),
        "complete 11-script scratch tree must pass lint, got: {clean:?}"
    );

    // Negative control A: missing script fails with `missing-script`.
    let scratch_missing = scratch_dir("scripts-missing");
    let missing_dir = scratch_missing.join("scripts/e2e");
    fs::create_dir_all(&missing_dir).expect("mkdir missing_dir");
    for spec in GROUND_GATES.iter().filter(|g| g.id != "GATE-GROUND-02") {
        let fname = spec.script.strip_prefix("scripts/e2e/").expect("prefix");
        fs::copy(e2e_dir.join(fname), missing_dir.join(fname)).expect("copy script");
    }
    let missing_findings = lint_ground_scripts(&scratch_missing, &decls, &all_eleven, &no_exempt);
    assert!(
        missing_findings
            .iter()
            .any(|f| f.code == "missing-script" && f.gate_or_script == "GATE-GROUND-02"),
        "missing ground_clock.sh must fail with missing-script for GATE-GROUND-02, got: {missing_findings:?}"
    );

    // Negative control B: a script claiming a gate no row assigns to it fails `unassigned-gate-claim`.
    let scratch_unassigned = scratch_dir("scripts-unassigned");
    let unassigned_dir = scratch_unassigned.join("scripts/e2e");
    fs::create_dir_all(&unassigned_dir).expect("mkdir unassigned_dir");
    for spec in GROUND_GATES {
        let fname = spec.script.strip_prefix("scripts/e2e/").expect("prefix");
        fs::copy(e2e_dir.join(fname), unassigned_dir.join(fname)).expect("copy script");
    }
    fs::write(
        unassigned_dir.join("ground_rogue.sh"),
        "#!/usr/bin/env bash\n\
         # e2e: bead=BD-391 milestone=M5 labels=ground,e2e gates=GATE-GROUND-04 seed=1 needs=cpu\n\
         e2e_gate \"GATE-GROUND-04\"\n",
    )
    .expect("write rogue script");
    let unassigned_findings =
        lint_ground_scripts(&scratch_unassigned, &decls, &all_eleven, &no_exempt);
    assert!(
        unassigned_findings.iter().any(|f| {
            f.code == "unassigned-gate-claim" && f.gate_or_script == "scripts/e2e/ground_rogue.sh"
        }),
        "rogue script claiming GATE-GROUND-04 must fail unassigned-gate-claim, got: {unassigned_findings:?}"
    );

    // Negative control C (Round-4 Note #1): dropping N30a-19 from GATE-GROUND-03's measured_by
    // fails `script-bead-not-in-measured-by` on scripts/e2e/ground_excite.sh.
    let mut decls_without_n30a19 = decls.clone();
    let g03_decl = decls_without_n30a19
        .iter_mut()
        .find(|d| d.id == "GATE-GROUND-03")
        .expect("GATE-GROUND-03 decl");
    g03_decl.chapter.measured_by.retain(|b| b != "N30a-19");
    let r4_findings = lint_ground_scripts(&scratch, &decls_without_n30a19, &all_eleven, &no_exempt);
    assert!(
        r4_findings.iter().any(|f| {
            f.code == "script-bead-not-in-measured-by"
                && f.gate_or_script == "GATE-GROUND-03"
                && f.detail.contains("N30a-19")
        }),
        "omitting N30a-19 from GATE-GROUND-03 measured_by must fail lint, got: {r4_findings:?}"
    );

    // Negative control D: a script whose body never emits its assigned gate fails `script-does-not-emit-gate`.
    let scratch_no_emit = scratch_dir("scripts-no-emit");
    let no_emit_dir = scratch_no_emit.join("scripts/e2e");
    fs::create_dir_all(&no_emit_dir).expect("mkdir no_emit_dir");
    for spec in GROUND_GATES {
        let fname = spec.script.strip_prefix("scripts/e2e/").expect("prefix");
        fs::copy(e2e_dir.join(fname), no_emit_dir.join(fname)).expect("copy script");
    }
    fs::write(
        no_emit_dir.join("ground_band.sh"),
        "#!/usr/bin/env bash\n\
         # e2e: bead=N30a-39 milestone=M5 labels=ground,e2e gates=GATE-GROUND-06 seed=1 needs=cpu\n\
         set -euo pipefail\n\
         true\n",
    )
    .expect("overwrite ground_band.sh without gate emission");
    let no_emit_findings = lint_ground_scripts(&scratch_no_emit, &decls, &all_eleven, &no_exempt);
    assert!(
        no_emit_findings
            .iter()
            .any(|f| f.code == "script-does-not-emit-gate" && f.gate_or_script == "GATE-GROUND-06"),
        "script lacking e2e_gate/summary emission must fail, got: {no_emit_findings:?}"
    );
}

// ===========================================================================
// 7. self_certified_pass_refused
// ===========================================================================

#[test]
fn self_certified_pass_refused() {
    let repo = ScratchRepo::new("ground01-selfcert", &["session:impl-ground"]);
    let gates_path = repo.write_gates(&scratch_ground_01_gate_toml("\"NC-1467\", \"NC-1484\""));
    let before = fs::read(&gates_path).expect("read scratch gates before");
    let _ = repo.write_controls(scratch_ground_01_controls_toml());

    let receipt = make_ground_01_receipt(
        &repo.head,
        vec![
            ReceiptControl {
                id: "NC-1467".to_owned(),
                gate: "GATE-GROUND-01".to_owned(),
                outcome: ControlRunOutcome::Caught,
            },
            ReceiptControl {
                id: "NC-1484".to_owned(),
                gate: "GATE-GROUND-01".to_owned(),
                outcome: ControlRunOutcome::Caught,
            },
        ],
    );
    let (_, hash) = repo.write_receipt(&receipt);
    let opts = ground_record_opts(
        &repo,
        "GATE-GROUND-01",
        hash,
        "session:impl-ground",
        Some("M1"),
    );

    let err = record_gate(&opts)
        .expect_err("implementing session recording GATE-GROUND-01 pass must be refused");
    assert_eq!(
        err.harness_reason,
        Some(HarnessReason::SelfCertified),
        "expected SelfCertified, got: {err:?}"
    );
    assert_eq!(
        fs::read(&gates_path).expect("read scratch gates after"),
        before,
        "refused self-certified pass must leave registries/gates.toml byte-unchanged"
    );
}

// ===========================================================================
// 8. pass_with_uncaught_control_refused
// ===========================================================================

#[test]
fn pass_with_uncaught_control_refused() {
    // Case A: registered control NC-1484 reported as Missed (uncaught) -> ControlNotCaught.
    let repo = ScratchRepo::new("ground01-uncaught", &["session:impl-ground"]);
    let gates_path = repo.write_gates(&scratch_ground_01_gate_toml("\"NC-1467\", \"NC-1484\""));
    let before = fs::read(&gates_path).expect("read scratch gates before");
    let _ = repo.write_controls(scratch_ground_01_controls_toml());

    let receipt = make_ground_01_receipt(
        &repo.head,
        vec![
            ReceiptControl {
                id: "NC-1467".to_owned(),
                gate: "GATE-GROUND-01".to_owned(),
                outcome: ControlRunOutcome::Caught,
            },
            ReceiptControl {
                id: "NC-1484".to_owned(),
                gate: "GATE-GROUND-01".to_owned(),
                outcome: ControlRunOutcome::Missed,
            },
        ],
    );
    let (_, hash) = repo.write_receipt(&receipt);
    let opts = ground_record_opts(
        &repo,
        "GATE-GROUND-01",
        hash,
        "session:verifier-ground",
        Some("M1"),
    );

    let err = record_gate(&opts)
        .expect_err("GATE-GROUND-01 pass with uncaught control NC-1484 must be refused");
    assert_eq!(
        err.harness_reason,
        Some(HarnessReason::ControlNotCaught),
        "expected ControlNotCaught, got: {err:?}"
    );
    assert_eq!(
        fs::read(&gates_path).expect("read scratch gates after"),
        before,
        "refused uncaught-control pass must leave registries/gates.toml byte-unchanged"
    );

    // Case B: empty controls list -> PassWithoutControl.
    let repo_empty = ScratchRepo::new("ground01-nocontrol", &["session:impl-ground"]);
    let empty_gates = repo_empty.write_gates(&scratch_ground_01_gate_toml(""));
    let empty_before = fs::read(&empty_gates).expect("read empty gates before");
    let _ = repo_empty.write_controls(scratch_ground_01_controls_toml());

    let empty_receipt = make_ground_01_receipt(&repo_empty.head, Vec::new());
    let (_, empty_hash) = repo_empty.write_receipt(&empty_receipt);
    let empty_opts = ground_record_opts(
        &repo_empty,
        "GATE-GROUND-01",
        empty_hash,
        "session:verifier-ground",
        Some("M1"),
    );
    let empty_err =
        record_gate(&empty_opts).expect_err("GATE-GROUND-01 pass with zero controls must fail");
    assert_eq!(
        empty_err.harness_reason,
        Some(HarnessReason::PassWithoutControl),
        "expected PassWithoutControl, got: {empty_err:?}"
    );
    assert_eq!(
        fs::read(&empty_gates).expect("read empty gates after"),
        empty_before
    );
}

// ===========================================================================
// 9. late_amendment_refused
// ===========================================================================

#[test]
fn late_amendment_refused() {
    let orig_trigger = "GATE-GROUND-04 fails after one repair cycle";
    let new_trigger = "GATE-GROUND-04 fails after two repair cycles";
    let orig_fallback = "No identification; Ground keeps admission, clocks, frozen predictions and bands on direct measurements with prior cards";

    let mut seeds = BTreeMap::new();
    seeds.insert(
        "KILL-GROUND".to_owned(),
        SeededKillRow {
            trigger: orig_trigger.to_owned(),
            fallback: orig_fallback.to_owned(),
            decided: Some("M5".to_owned()),
            mode: KillMode::Exit,
            reads: vec!["GATE-GROUND-04".to_owned()],
        },
    );

    let mut gate_earliest = BTreeMap::new();
    gate_earliest.insert(
        "GATE-GROUND-04".to_owned(),
        "2027-02-03T12:00:00Z".to_owned(),
    );

    let ctx = ValidationContext {
        kill: KillValidationContext {
            seeded_kill_rows: Some(seeds),
            gate_earliest_receipt_ts: gate_earliest,
            ..KillValidationContext::default()
        },
        ..ValidationContext::default()
    };

    let render_doc = |trigger: &str, amendment_date: Option<&str>| {
        let mut s = format!(
            "schema = \"frob.gates/1\"\n\n\
             [[gate]]\n\
             id = \"GATE-GROUND-04\"\n\
             kind = \"convergence\"\n\
             claim = \"known-answer\"\n\
             claim_id = \"GATE-GROUND-04\"\n\
             section = \"30.22\"\n\
             threshold = \"Planted actuator parameters within 10% on at least 95 of 100 synthetic rigs.\"\n\
             milestone = \"M5\"\n\
             tier = [\"G1:referee\"]\n\
             controls = [\"NC-1464\"]\n\n\
             [[gate.part]]\n\
             milestone = \"M5\"\n\
             status = \"not-run\"\n\
             measured = \"\"\n\
             evidence = []\n\
             recorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n\n\
             [[gate]]\n\
             id = \"KILL-GROUND\"\n\
             kind = \"kill\"\n\
             section = \"30.22\"\n\
             consumers = []\n\
             trigger = \"{trigger}\"\n\
             fallback = \"{orig_fallback}\"\n\
             decided = \"M5\"\n\
             mode = \"exit\"\n\
             reads = [\"GATE-GROUND-04\"]\n"
        );
        if let Some(date) = amendment_date {
            s.push_str(&format!(
                "\n[[amendment]]\n\
                 id = \"AMD-GROUND-01\"\n\
                 gate = \"KILL-GROUND\"\n\
                 field = \"trigger\"\n\
                 old = \"{orig_trigger}\"\n\
                 new = \"{new_trigger}\"\n\
                 reason = \"pre-measurement repair-cycle adjustment\"\n\
                 date = \"{date}\"\n\
                 commit = \"2222222222222222222222222222222222222222\"\n"
            ));
        }
        s
    };

    // 1. Silent change without an [[amendment]] record -> refused (`changed-without-amendment`).
    let unamended = render_doc(new_trigger, None);
    let errs_unamended = parse_and_validate_bytes(unamended.as_bytes(), "unamended.toml", &ctx)
        .expect_err("silent change to KILL-GROUND trigger must be refused");
    assert!(
        errs_unamended
            .iter()
            .any(|v| v.reason == "changed-without-amendment"),
        "expected changed-without-amendment, got: {errs_unamended:?}"
    );

    // 2. Late amendment dated AFTER the governing measurement receipt -> refused (`amended-after-measurement`).
    let late = render_doc(new_trigger, Some("2027-02-03T13:00:00Z"));
    let errs_late = parse_and_validate_bytes(late.as_bytes(), "late-amendment.toml", &ctx)
        .expect_err("late amendment after measurement receipt must be refused");
    assert!(
        errs_late
            .iter()
            .any(|v| v.reason == "amended-after-measurement"),
        "expected amended-after-measurement, got: {errs_late:?}"
    );

    // 3. Dated amendment preceding the measurement receipt -> accepted.
    let early = render_doc(new_trigger, Some("2027-02-03T11:00:00Z"));
    parse_and_validate_bytes(early.as_bytes(), "early-amendment.toml", &ctx)
        .expect("dated amendment preceding measurement must be accepted");
}

// ===========================================================================
// 10. one_record_per_identifier (planted duplicate GATE-GROUND-02 -> duplicate-id)
// ===========================================================================

#[test]
fn one_record_per_identifier() {
    let root = workspace_root();
    let path = root.join("registries/gates.toml");
    let raw = fs::read_to_string(&path).expect("read registries/gates.toml");
    let reg = parse_register_bytes(raw.as_bytes(), "registries/gates.toml")
        .expect("parse registries/gates.toml");

    for id in GROUND_GATES
        .iter()
        .map(|g| g.id)
        .chain(GROUND_KILLS.iter().map(|k| k.id))
    {
        let count = reg.gates.iter().filter(|g| g.id == id).count();
        assert_eq!(
            count, 1,
            "{id} must appear exactly once in registries/gates.toml, found {count}"
        );
    }

    // Planted second record for GATE-GROUND-02 fails the load with `duplicate-id`.
    let dup = format!(
        "{raw}\n\n[[gate]]\n\
         id = \"GATE-GROUND-02\"\n\
         kind = \"convergence\"\n\
         claim = \"known-answer\"\n\
         claim_id = \"GATE-GROUND-02\"\n\
         section = \"30.22\"\n\
         threshold = \"planted duplicate record\"\n\
         milestone = \"M5\"\n\
         tier = [\"G1:host\"]\n\
         controls = [\"NC-1459\"]\n\n\
         [[gate.part]]\n\
         milestone = \"M5\"\n\
         status = \"not-run\"\n\
         measured = \"\"\n\
         evidence = []\n\
         recorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n"
    );
    let errs = parse_register_bytes(dup.as_bytes(), "dup-ground-02.toml")
        .expect_err("planted duplicate GATE-GROUND-02 must fail load");
    assert!(
        errs.iter()
            .any(|v| v.gate_id.as_deref() == Some("GATE-GROUND-02") && v.reason == "duplicate-id"),
        "expected duplicate-id naming GATE-GROUND-02, got: {errs:?}"
    );
}

// ===========================================================================
// 11. declarations_agree_with_records (+ all Test Plan KA reference values)
// ===========================================================================

#[test]
fn declarations_agree_with_records() {
    let root = workspace_root();
    let reg = load_register(&root);
    let subs = SubsystemsRegistry::load(&root).expect("load subsystems.toml");
    let resolved =
        ResolvedRegistry::load(&root.join(RESOLVED_DISCREPANCIES_PATH)).expect("load resolved");
    let collected = collect_crate_gate_decls(&root).expect("collect crate gate decls");

    assert!(
        collected.parse_findings.is_empty(),
        "crate contract [[gate]] parse findings must be empty: {:?}",
        collected.parse_findings
    );

    let report = check_agreement(
        &reg,
        &subs,
        &resolved,
        &collected,
        &AgreementOptions::default(),
    );
    let ground_ids: BTreeSet<&str> = GROUND_GATES.iter().map(|g| g.id).collect();
    let ground_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| ground_ids.contains(f.gate_id.as_str()))
        .collect();
    assert!(
        ground_findings.is_empty(),
        "N40-09 register_agreement must report 0 Ground findings, got: {ground_findings:?}"
    );

    let decls = load_ground_decls(&root);
    assert_eq!(
        decls.len(),
        11,
        "crates/frob-ground/contract.toml must declare all 11 Ground convergence gates"
    );

    for spec in GROUND_GATES {
        let owners: Vec<_> = collected
            .decls
            .iter()
            .filter(|d| d.decl.id == spec.id && d.decl.role == GateRole::Owner)
            .collect();
        assert_eq!(
            owners.len(),
            1,
            "{} must have exactly 1 owner declaration, got {}",
            spec.id,
            owners.len()
        );
        let owner = owners[0];
        assert_eq!(owner.crate_name, "frob-ground");
        assert_eq!(
            owner.decl.chapter.fixture.as_deref(),
            Some(spec.fixture),
            "{} fixture mismatch",
            spec.id
        );
        assert!(
            owner
                .decl
                .chapter
                .criterion
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty()),
            "{} missing criterion text",
            spec.id
        );

        let expected_nums: Vec<String> = spec
            .expected_numbers
            .iter()
            .map(|n| (*n).to_owned())
            .collect();
        assert_eq!(
            owner.decl.threshold_numbers, expected_nums,
            "{} threshold_numbers mismatch against N30b-22 table",
            spec.id
        );

        let row = reg.get(spec.id).expect("register row");
        let brief = row.threshold.as_deref().unwrap_or("");
        let missing = missing_brief_numbers(brief, &owner.decl.threshold_numbers);
        assert!(
            missing.is_empty(),
            "{} declaration threshold_numbers missing register brief numbers: {missing:?}",
            spec.id
        );
    }

    // Known-answer reference values pinned in Test Plan:
    // 19/21 = 0.9048; 0.069; 21 ppm; 990 of 1,000; 95, 0.70 and 90;
    // 20 episodes; 10^4 null runs; 80 mm to 10^-9.
    let g02 = decls
        .iter()
        .find(|d| d.id == "GATE-GROUND-02")
        .expect("g02");
    assert!(g02.threshold_numbers.iter().any(|n| n == "21"));
    assert!(g02.threshold_numbers.iter().any(|n| n == "990"));
    assert!(g02.threshold_numbers.iter().any(|n| n == "1000"));
    assert_eq!(
        Ratio::new(990, 1000).expect("990/1000"),
        parse_exact_ratio("0.99").expect("0.99")
    );

    let g04 = decls
        .iter()
        .find(|d| d.id == "GATE-GROUND-04")
        .expect("g04");
    for num in ["95", "0.70", "90"] {
        assert!(
            g04.threshold_numbers.iter().any(|n| n == num),
            "GATE-GROUND-04 missing KA reference `{num}`"
        );
    }
    let cut = parse_exact_ratio("0.30").expect("0.30");
    let rem = parse_exact_ratio("0.70").expect("0.70");
    assert_eq!(cut, Ratio::new(3, 10).expect("3/10"));
    assert_eq!(rem, Ratio::new(7, 10).expect("7/10"));
    assert_eq!(cut.numer() + rem.numer(), 10);

    let g06 = decls
        .iter()
        .find(|d| d.id == "GATE-GROUND-06")
        .expect("g06");
    assert!(g06.threshold_numbers.iter().any(|n| n == "19/21"));
    assert!(g06.threshold_numbers.iter().any(|n| n == "0.9048"));
    assert!(g06.threshold_numbers.iter().any(|n| n == "0.069"));
    let cov_err = (19.0_f64 / 21.0_f64 - 0.9048_f64).abs();
    assert!(cov_err < 5e-5, "19/21 vs 0.9048 drift {cov_err}");

    let g07 = decls
        .iter()
        .find(|d| d.id == "GATE-GROUND-07")
        .expect("g07");
    assert!(g07.threshold_numbers.iter().any(|n| n == "20"));
    assert!(g07.threshold_numbers.iter().any(|n| n == "10000"));
    assert_eq!(parse_exact_ratio("10000"), Some(Ratio::from_int(10_000)));

    let g11 = decls
        .iter()
        .find(|d| d.id == "GATE-GROUND-11")
        .expect("g11");
    assert!(g11.threshold_numbers.iter().any(|n| n == "80"));
    assert!(g11.threshold_numbers.iter().any(|n| n == "1/1000000000"));
    assert_eq!(
        parse_exact_ratio("1/1000000000"),
        Ratio::new(1, 1_000_000_000).ok()
    );
    // Exact alias-9 reversed-pass separation: 2 * v * delta = 2 * 2 m/s * 20 ms = 80 mm.
    let sep_mm = Ratio::new(2 * 2 * 20, 1).expect("80 mm");
    assert_eq!(sep_mm, Ratio::from_int(80));
}

// ===========================================================================
// 12. gate_10_status_sequence (OPEN-GROUND-1 -> no-claim -> refuse synthetic form A)
// ===========================================================================

#[test]
fn gate_10_status_sequence() {
    let make_g10_toml = |status: &str, detail: &str| {
        format!(
            "schema = \"frob.gates/1\"\n\n\
             [[gate]]\n\
             id = \"GATE-GROUND-10\"\n\
             kind = \"convergence\"\n\
             claim = \"reality\"\n\
             claim_id = \"GATE-GROUND-10\"\n\
             section = \"30.22\"\n\
             threshold = \"The first real cell: a frozen prediction scored on sealed data and a band issued. An import lane: it blocks nothing, and its resting state is `no-claim`.\"\n\
             milestone = \"M5\"\n\
             needs = \"import-lane\"\n\
             tier = [\"G2:host\"]\n\
             controls = [\"NC-1483\"]\n\n\
             [[gate.part]]\n\
             milestone = \"M5\"\n\
             status = \"{status}\"\n\
             measured = \"\"\n\
             evidence = []\n\
             recorded = {{ date = \"2026-12-20\", session = \"session:verifier-ground\", implemented_by = \"\" }}\n\
             detail = \"{detail}\"\n"
        )
    };

    // State 1: no decision record -> `blocked` with detail `OPEN-GROUND-1`; blocks no exit.
    let blocked_toml = make_g10_toml("blocked", "OPEN-GROUND-1");
    let blocked_reg = parse_and_validate_bytes(
        blocked_toml.as_bytes(),
        "g10-blocked.toml",
        &ValidationContext::default(),
    )
    .expect("GATE-GROUND-10 blocked: OPEN-GROUND-1 must validate");
    for m in MilestoneId::ALL {
        assert!(
            blocked_reg.due_gates(m.as_str()).is_empty(),
            "GATE-GROUND-10 blocked must never enter {} due set",
            m.as_str()
        );
    }
    let blocked_readme = readme_table(blocked_toml.as_bytes()).expect("render blocked table");
    assert!(
        blocked_readme.contains("blocked: OPEN-GROUND-1"),
        "status table must print `blocked: OPEN-GROUND-1`, got:\n{blocked_readme}"
    );

    // State 2: default recorded -> terminal `no-claim` with reason `no-dataset-admitted`;
    // empty detail on `no-claim` is refused.
    let noclaim_toml = make_g10_toml("no-claim", "no-dataset-admitted");
    let noclaim_reg = parse_and_validate_bytes(
        noclaim_toml.as_bytes(),
        "g10-noclaim.toml",
        &ValidationContext::default(),
    )
    .expect("GATE-GROUND-10 no-claim: no-dataset-admitted must validate");
    for m in MilestoneId::ALL {
        assert!(
            noclaim_reg.due_gates(m.as_str()).is_empty(),
            "GATE-GROUND-10 no-claim must never enter {} due set",
            m.as_str()
        );
    }
    let noclaim_readme = readme_table(noclaim_toml.as_bytes()).expect("render no-claim table");
    assert!(
        noclaim_readme.contains("| no-claim") && !noclaim_readme.contains("| pass"),
        "status table must print `no-claim` and never `pass`, got:\n{noclaim_readme}"
    );
    let empty_noclaim = make_g10_toml("no-claim", "");
    let empty_errs = parse_and_validate_bytes(
        empty_noclaim.as_bytes(),
        "g10-noclaim-empty.toml",
        &ValidationContext::default(),
    )
    .expect_err("no-claim without reason detail must be refused");
    assert!(
        empty_errs
            .iter()
            .any(|v| v.harness_reason == Some(HarnessReason::NoClaimOnNonReality)),
        "expected NoClaimOnNonReality on empty no-claim detail, got: {empty_errs:?}"
    );

    // State 3: NEVER `pass` on a `synthetic` form A:
    // (a) synthetic receipt reaching `origin_labels_admissible` -> refused with OriginNotAdmissible;
    // (b) parity-tier (`G2Parity`) receipt on a Reality gate -> refused with ClaimEvidenceMismatch.
    let repo = ScratchRepo::new("ground10-synthetic", &["session:impl-bd397"]);
    let g10_open_toml = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GROUND-10"
kind = "convergence"
claim = "reality"
claim_id = "clm:1111111111111111111111111111111111111111111111111111111111111111"
section = "30.22"
threshold = "The first real cell: a frozen prediction scored on sealed data and a band issued. An import lane: it blocks nothing, and its resting state is `no-claim`."
milestone = "M5"
needs = "import-lane"
tier = ["G1:host"]
controls = ["NC-1483"]

[[gate.part]]
milestone = "M5"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#;
    let g10_controls = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-1483"
seed = "CX-570"
gate = ["GATE-GROUND-10"]
kind = "mutation"
target = "frob-ground::lane::record"
defect = "the origin check removed so a synthetic stand-in is offered as the first real cell"
expect = "synthetic_receipt_refused_origin_not_admissible records a pass and fails"
feature = "cx-570"
due = "M5"
state = "runnable"
"#;
    let gates_path = repo.write_gates(g10_open_toml);
    let before = fs::read(&gates_path).expect("read g10 gates before");
    let _ = repo.write_controls(g10_controls);

    let make_syn_receipt = |tier: Tier| GauntletReceipt {
        schema: "frob.gauntlet.receipt/1".to_owned(),
        tier,
        filter: "gate:GATE-GROUND-10".to_owned(),
        commit: repo.head.clone(),
        dirty: false,
        toolchain: "rustc-nightly-2026-08-31".to_owned(),
        fingerprint: "host-cpu-fp".to_owned(),
        seed: 1,
        profile: "dev".to_owned(),
        started: "2026-12-20T12:00:00Z".to_owned(),
        wall_ms: 21,
        entries: vec![ReceiptEntry {
            id: "lane:ground-form-a@host".to_owned(),
            site: Site::Host,
            outcome: "pass".to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                // The quantity BET-28 reads here, so that only the origin is wrong.
                name: "coverage_shortfall_below_nominal".to_owned(),
                value: "0.02".to_owned(),
                unit: "fraction".to_owned(),
                threshold: "<= 0.06 (n=20, level=0.90)".to_owned(),
            }),
            first_diff: None,
            determinism: Some(DetClass::D0Exact),
            synthetic: true,
            reduced: None,
        }],
        controls: vec![ReceiptControl {
            id: "NC-1483".to_owned(),
            gate: "GATE-GROUND-10".to_owned(),
            outcome: ControlRunOutcome::Caught,
        }],
        gates: vec![ReceiptGate {
            id: "GATE-GROUND-10".to_owned(),
            line: "pass".to_owned(),
            reduced: None,
        }],
        counts: ReceiptCounts {
            known_answers: None,
            pass: 1,
            fail: 0,
            refused: 0,
            skipped: 0,
            obligations: 0,
        },
        session: "session:ground-runner".to_owned(),
        stack_receipt: BUILT_UNDER.receipt.to_string(),
        stack_dev: false,
        build_identity: "depgraph-receipt".to_owned(),
        planted: None,
    };

    let (_, syn_hash) = repo.write_receipt(&make_syn_receipt(Tier::G1KnownAnswers));
    let opts = ground_record_opts(
        &repo,
        "GATE-GROUND-10",
        syn_hash,
        "session:verifier-ground",
        Some("M5"),
    );
    let err = record_gate(&opts)
        .expect_err("synthetic form A receipt must never record `pass` for GATE-GROUND-10");
    assert_eq!(
        err.harness_reason,
        Some(HarnessReason::OriginNotAdmissible),
        "expected OriginNotAdmissible on synthetic form A receipt, got: {err:?}"
    );
    assert_eq!(
        fs::read(&gates_path).expect("read g10 gates after"),
        before,
        "refused synthetic form A pass must leave registries/gates.toml byte-unchanged"
    );

    // Parity-tier receipt (`G2Parity`) is likewise refused for a Reality gate.
    let g10_g2_toml = g10_open_toml.replace("tier = [\"G1:host\"]", "tier = [\"G2:host\"]");
    let g2_before = g10_g2_toml.as_bytes().to_vec();
    let _ = repo.write_gates(&g10_g2_toml);
    let (_, g2_hash) = repo.write_receipt(&make_syn_receipt(Tier::G2Parity));
    let g2_opts = ground_record_opts(
        &repo,
        "GATE-GROUND-10",
        g2_hash,
        "session:verifier-ground",
        Some("M5"),
    );
    let g2_err = record_gate(&g2_opts)
        .expect_err("parity-tier synthetic receipt must never record `pass` for GATE-GROUND-10");
    assert_eq!(
        g2_err.harness_reason,
        Some(HarnessReason::ClaimEvidenceMismatch),
        "expected ClaimEvidenceMismatch on G2Parity receipt for Reality gate, got: {g2_err:?}"
    );
    assert_eq!(
        fs::read(&gates_path).expect("read g10 gates after g2 refusal"),
        g2_before
    );
}
