#![deny(unsafe_code)]

//! Tether gate register and kill-gate conformance tests (`N32b-25`, §32.21, §40.3, §40.4, §40.8, §40.9).
//!
//! Covers every named test of the `N32b-25` test plan plus negative controls,
//! owner/measuring-bead completeness, `KILL-PEERLINK` ADR-PROG-12 audit, and
//! scratch-repo recorder refusals (`pass-without-control` and `self-certified`)
//! without ever mutating the live `registries/gates.toml`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::controls::{
    CONTROLS_PATH, check_registry, is_placeholder_target, load_and_validate,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::reasons::{HarnessReason, workspace_root};
use frob_conformance::register::milestones::MilestoneId;
use frob_conformance::register::record::{RecordOptions, record_gate};
use frob_conformance::register::row::Claim;
use frob_conformance::register::validate::{
    Register, ValidationContext, parse_register_bytes, validate as validate_register,
};
use frob_conformance::register_agreement::{
    AgreementOptions, CollectedDecls, RESOLVED_DISCREPANCIES_PATH, ResolvedRegistry,
    check_agreement, collect_crate_gate_decls,
};
use frob_conformance::tiers::{
    ControlRunOutcome, GauntletReceipt, ReceiptControl, ReceiptCounts, ReceiptEntry, ReceiptGate,
    ReceiptMeasured, Site, Tier, write_receipt,
};
use frob_core::contract::{GateRole, read_gate_decls_str};
use frob_core::evidence::DetClass;
use frob_core::json::{Limits, admit};
use frob_core::stack::BUILT_UNDER;
use frob_core::testkit::registry::{Control, ControlState, Controls};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

struct TetherGateSpec {
    id: &'static str,
    claim: Claim,
    milestone: &'static str,
    expected_controls: &'static [&'static str],
    measured_by: &'static [&'static str],
    expects_reconciliation_note: bool,
}

struct TetherKillSpec {
    id: &'static str,
    decision_bead: &'static str,
    due_milestone: MilestoneId,
}

const TETHER_GATES: &[TetherGateSpec] = &[
    TetherGateSpec {
        id: "GATE-TETHER-01",
        claim: Claim::DesignComparison,
        milestone: "M3",
        expected_controls: &["NC-0588", "NC-0589"],
        measured_by: &["BD-313"],
        expects_reconciliation_note: true,
    },
    TetherGateSpec {
        id: "GATE-TETHER-02",
        claim: Claim::KnownAnswer,
        milestone: "M1",
        expected_controls: &["NC-0590", "NC-0591"],
        measured_by: &["BD-137", "BD-138", "BD-222", "BD-312", "BD-376", "BD-409"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-03",
        claim: Claim::KnownAnswer,
        milestone: "M0",
        expected_controls: &["NC-0592", "NC-0593"],
        measured_by: &["BD-022"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-04",
        claim: Claim::KnownAnswer,
        milestone: "M2",
        expected_controls: &["NC-0594", "NC-0595"],
        measured_by: &["BD-299", "N32b-21"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-05",
        claim: Claim::KnownAnswer,
        milestone: "M2",
        expected_controls: &["NC-0596"],
        measured_by: &["BD-211"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-06",
        claim: Claim::KnownAnswer,
        milestone: "M2",
        expected_controls: &["NC-0597", "NC-0598"],
        measured_by: &["BD-211"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-07",
        claim: Claim::KnownAnswer,
        milestone: "M1",
        expected_controls: &["NC-0599"],
        measured_by: &["BD-211"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-08",
        claim: Claim::KnownAnswer,
        milestone: "M2",
        expected_controls: &["NC-0600", "NC-0601"],
        measured_by: &["BD-210"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-09",
        claim: Claim::Performance,
        milestone: "M3",
        expected_controls: &["NC-0602"],
        measured_by: &["BD-295"],
        expects_reconciliation_note: true,
    },
    TetherGateSpec {
        id: "GATE-TETHER-10",
        claim: Claim::Performance,
        milestone: "M3",
        expected_controls: &["NC-0603", "NC-0604"],
        measured_by: &["BD-296"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-11",
        claim: Claim::KnownAnswer,
        milestone: "M3",
        expected_controls: &["NC-0605", "NC-0606"],
        measured_by: &["BD-297"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-12",
        claim: Claim::KnownAnswer,
        milestone: "M3",
        expected_controls: &["NC-0607", "NC-0608"],
        measured_by: &["BD-298", "N32b-18"],
        expects_reconciliation_note: true,
    },
    TetherGateSpec {
        id: "GATE-TETHER-13",
        claim: Claim::DesignComparison,
        milestone: "M4",
        expected_controls: &["NC-0609", "NC-0610"],
        measured_by: &["BD-373", "BD-372"],
        expects_reconciliation_note: true,
    },
    TetherGateSpec {
        id: "GATE-TETHER-14",
        claim: Claim::KnownAnswer,
        milestone: "M3",
        expected_controls: &["NC-0611", "NC-0612"],
        measured_by: &["BD-300", "N32b-09", "N32b-14"],
        expects_reconciliation_note: false,
    },
    TetherGateSpec {
        id: "GATE-TETHER-15",
        claim: Claim::DesignComparison,
        milestone: "M3",
        expected_controls: &["NC-0613", "NC-0614"],
        measured_by: &["N32b-39"],
        expects_reconciliation_note: true,
    },
    TetherGateSpec {
        id: "GATE-TETHER-16",
        claim: Claim::KnownAnswer,
        milestone: "M3",
        expected_controls: &["NC-0615", "NC-0616"],
        measured_by: &["N32b-43"],
        expects_reconciliation_note: true,
    },
];

const TETHER_KILLS: &[TetherKillSpec] = &[
    TetherKillSpec {
        id: "KILL-MCP",
        decision_bead: "N32a-05",
        due_milestone: MilestoneId::M0,
    },
    TetherKillSpec {
        id: "KILL-SLOT",
        decision_bead: "N32a-23",
        due_milestone: MilestoneId::M0,
    },
    TetherKillSpec {
        id: "KILL-PREEMPT",
        decision_bead: "N32a-24",
        due_milestone: MilestoneId::M0,
    },
    TetherKillSpec {
        id: "KILL-MCPTASKS",
        decision_bead: "N32a-29",
        due_milestone: MilestoneId::M0,
    },
    TetherKillSpec {
        id: "KILL-SOLVE",
        decision_bead: "N32a-32",
        due_milestone: MilestoneId::M0,
    },
    TetherKillSpec {
        id: "KILL-TUI",
        decision_bead: "N32b-31",
        due_milestone: MilestoneId::M0,
    },
    TetherKillSpec {
        id: "KILL-REPLAYPACK",
        decision_bead: "N32b-32",
        due_milestone: MilestoneId::M1,
    },
    TetherKillSpec {
        id: "KILL-PEERLINK",
        decision_bead: "N32a-35",
        due_milestone: MilestoneId::M4,
    },
];

const ADR_PROG_12_REL: &str = "docs/adr/ADR-PROG-12-peer-link.md";

fn target_root() -> PathBuf {
    if let Some(raw) = env::var_os("FROB_TETHER_GATES_ROOT")
        && !raw.is_empty()
    {
        return PathBuf::from(raw);
    }
    workspace_root()
}

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-n32b25").join(format!(
        "tether-gate-rows-{label}-{ts}-{}-{seq}",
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

fn load_known_bead_keys(root: &Path) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let jsonl = root.join(".beads/issues.jsonl");
    if jsonl.is_file() {
        let raw = fs::read_to_string(&jsonl).expect("read .beads/issues.jsonl");
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(doc) = admit(trimmed.as_bytes(), &Limits::default()) {
                let val = doc.value();
                if let Some(id) = val.get("id").and_then(|v| v.as_str()) {
                    keys.insert(id.to_owned());
                }
                if let Some(ext) = val.get("external_ref").and_then(|v| v.as_str()) {
                    keys.insert(ext.to_owned());
                }
            }
        }
    }
    keys
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PeerlinkRuling {
    Standalone,
    Build,
    MissingAdr,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PeerlinkAudit {
    ok: bool,
    status: String,
    detail: String,
}

fn parse_adr_prog_12_ruling(root: &Path) -> PeerlinkRuling {
    let adr_path = root.join(ADR_PROG_12_REL);
    let Ok(raw) = fs::read_to_string(&adr_path) else {
        return PeerlinkRuling::MissingAdr;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower
            .strip_prefix("ruling:")
            .or_else(|| lower.strip_prefix("- ruling:"))
            .or_else(|| lower.strip_prefix("decision:"))
            .or_else(|| lower.strip_prefix("- decision:"))
        {
            let tok = rest
                .trim()
                .trim_matches('`')
                .trim_matches('*')
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches('`')
                .trim_matches('*')
                .trim_end_matches('.')
                .trim_end_matches(',');
            if tok == "standalone" {
                return PeerlinkRuling::Standalone;
            }
            if tok == "build" {
                return PeerlinkRuling::Build;
            }
            return PeerlinkRuling::Unknown(tok.to_owned());
        }
    }
    PeerlinkRuling::Unknown("unparsed".to_owned())
}

fn audit_peerlink(root: &Path, reg: &Register, milestone: MilestoneId) -> PeerlinkAudit {
    let has_record = reg.get("KILL-PEERLINK").is_some();
    if milestone < MilestoneId::M4 {
        if has_record {
            return PeerlinkAudit {
                ok: true,
                status: "present".to_owned(),
                detail: "KILL-PEERLINK record already present before M4".to_owned(),
            };
        }
        return PeerlinkAudit {
            ok: true,
            status: "due M4".to_owned(),
            detail: format!("KILL-PEERLINK is due M4 (checked at {milestone:?})"),
        };
    }

    if has_record {
        return PeerlinkAudit {
            ok: true,
            status: "present".to_owned(),
            detail: "KILL-PEERLINK record present at M4 exit".to_owned(),
        };
    }

    match parse_adr_prog_12_ruling(root) {
        PeerlinkRuling::Standalone => PeerlinkAudit {
            ok: true,
            status: "not-reached".to_owned(),
            detail: format!(
                "KILL-PEERLINK not-reached under ADR-PROG-12 (`{ADR_PROG_12_REL}`) ruling `standalone`"
            ),
        },
        PeerlinkRuling::Build => PeerlinkAudit {
            ok: false,
            status: "missing".to_owned(),
            detail: "KILL-PEERLINK record missing under ADR-PROG-12 ruling `build`; required from N32a-35 before first forwarded job".to_owned(),
        },
        PeerlinkRuling::MissingAdr => PeerlinkAudit {
            ok: false,
            status: "decision-missing".to_owned(),
            detail: format!(
                "KILL-PEERLINK absent and `{ADR_PROG_12_REL}` is missing (owner decision N41-12 not recorded)"
            ),
        },
        PeerlinkRuling::Unknown(raw) => PeerlinkAudit {
            ok: false,
            status: "decision-invalid".to_owned(),
            detail: format!(
                "KILL-PEERLINK absent and `{ADR_PROG_12_REL}` has unrecognized ruling `{raw}` (N41-12)"
            ),
        },
    }
}

fn audit_replaypack(reg: &Register, milestone: MilestoneId) -> Result<&'static str, String> {
    if reg.get("KILL-REPLAYPACK").is_some() {
        return Ok("present");
    }
    if milestone < MilestoneId::M1 {
        Ok("due M1")
    } else {
        Err(
            "KILL-REPLAYPACK record missing from registries/gates.toml (due M1 via N40-29)"
                .to_owned(),
        )
    }
}

/// Detect any plant that has two controls (for instance, both a gate-seeded NC and a CX-seeded NC
/// targeting the same feature/fixture or same `(CX-nnn)` plant on the same gate).
fn check_no_duplicate_plants(controls: &Controls) -> Vec<String> {
    let mut findings = Vec::new();
    let tether_controls: Vec<&Control> = controls
        .all()
        .iter()
        .filter(|c| c.gate.iter().any(|g| g.starts_with("GATE-TETHER-")))
        .collect();

    let mut by_feature: BTreeMap<(String, String), Vec<&str>> = BTreeMap::new();
    let mut by_fixture: BTreeMap<(String, String), Vec<&str>> = BTreeMap::new();
    let mut by_cx_tag: BTreeMap<(String, String), Vec<&str>> = BTreeMap::new();

    for c in &tether_controls {
        for g in c.gate.iter().filter(|g| g.starts_with("GATE-TETHER-")) {
            if let Some(feat) = c
                .feature
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let norm = feat.rsplit('/').next().unwrap_or(feat).to_ascii_lowercase();
                by_feature
                    .entry((g.clone(), norm))
                    .or_default()
                    .push(c.id.as_str());
            }
            if let Some(fx) = c
                .fixture
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                by_fixture
                    .entry((g.clone(), fx.to_owned()))
                    .or_default()
                    .push(c.id.as_str());
            }
            if c.seed.starts_with("CX-") {
                by_cx_tag
                    .entry((g.clone(), c.seed.clone()))
                    .or_default()
                    .push(c.id.as_str());
            }
            for cx_id in extract_cx_tags(&c.defect) {
                by_cx_tag
                    .entry((g.clone(), cx_id))
                    .or_default()
                    .push(c.id.as_str());
            }
        }
    }

    for ((gate, key), mut ids) in by_feature {
        ids.sort_unstable();
        ids.dedup();
        if ids.len() > 1 {
            findings.push(format!(
                "duplicate plant feature `{key}` on {gate}: {}",
                ids.join(", ")
            ));
        }
    }
    for ((gate, key), mut ids) in by_fixture {
        ids.sort_unstable();
        ids.dedup();
        if ids.len() > 1 {
            findings.push(format!(
                "duplicate plant fixture `{key}` on {gate}: {}",
                ids.join(", ")
            ));
        }
    }
    for ((gate, cx_id), mut ids) in by_cx_tag {
        ids.sort_unstable();
        ids.dedup();
        if ids.len() > 1 {
            findings.push(format!(
                "duplicate plant `{cx_id}` on {gate}: {}",
                ids.join(", ")
            ));
        }
    }
    findings.sort();
    findings.dedup();
    findings
}

fn extract_cx_tags(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 3 < bytes.len() {
        if &bytes[i..i + 3] == b"CX-" && bytes[i + 3].is_ascii_digit() {
            let start = i;
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            out.push(text[start..j].to_owned());
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Lint `tether_gates_have_owners`: every Tether gate has >= 1 control, an assigned tier,
/// exactly one owner declaration with non-empty `measured_by` naming existing beads, and every
/// Tether kill gate maps to an existing decision bead.
fn tether_gates_have_owners(
    root: &Path,
    reg: &Register,
    controls: &Controls,
    collected: &CollectedDecls,
    known_beads: &BTreeSet<String>,
) -> Vec<String> {
    let mut findings = Vec::new();

    for spec in TETHER_GATES {
        let Some(row) = reg.get(spec.id) else {
            findings.push(format!(
                "{}: missing from `{}/registries/gates.toml`",
                spec.id,
                root.display()
            ));
            continue;
        };
        if row.controls.is_empty() {
            findings.push(format!("{}: has no registered controls", spec.id));
        } else {
            for cid in &row.controls {
                match controls.get(cid) {
                    None => findings.push(format!("{}: lists missing control `{cid}`", spec.id)),
                    Some(ctrl) => {
                        if !ctrl.gate.iter().any(|g| g == spec.id) {
                            findings.push(format!(
                                "{}: control `{cid}` does not link back to `{}`",
                                spec.id, spec.id
                            ));
                        }
                    }
                }
            }
        }
        if row.tier.is_empty() || row.tier.iter().any(|t| t == "unassigned") {
            findings.push(format!("{}: tier is unassigned ({:?})", spec.id, row.tier));
        }

        let owners: Vec<_> = collected
            .decls
            .iter()
            .filter(|d| d.decl.id == spec.id && d.decl.role == GateRole::Owner)
            .collect();
        if owners.is_empty() {
            findings.push(format!("{}: missing owner [[gate]] declaration", spec.id));
            continue;
        }
        if owners.len() > 1 {
            let crates: Vec<&str> = owners.iter().map(|o| o.crate_name.as_str()).collect();
            findings.push(format!(
                "{}: duplicate owner declarations in {}",
                spec.id,
                crates.join(", ")
            ));
            continue;
        }
        let owner = owners[0];
        if owner.decl.chapter.measured_by.is_empty() {
            findings.push(format!(
                "{}: owner declaration in `{}` has empty `measured_by`",
                spec.id, owner.contract_path
            ));
        } else {
            for bead in &owner.decl.chapter.measured_by {
                if !known_beads.contains(bead) {
                    findings.push(format!(
                        "{}: `measured_by` names unknown bead `{bead}` in `{}`",
                        spec.id, owner.contract_path
                    ));
                }
            }
        }
        if owner
            .decl
            .chapter
            .criterion
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            findings.push(format!(
                "{}: owner declaration in `{}` has empty `criterion`",
                spec.id, owner.contract_path
            ));
        }
    }

    for kill in TETHER_KILLS {
        if !known_beads.contains(kill.decision_bead) {
            findings.push(format!(
                "{}: decision bead `{}` not found in `.beads/issues.jsonl`",
                kill.id, kill.decision_bead
            ));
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
            let f = root.join(format!("tether_impl_{idx}.txt"));
            fs::write(&f, format!("tether capability {sess} {idx}\n")).expect("write impl file");
            git(&root, &["add", "."]);
            let msg = format!("implement tether capability {idx}\n\nFrob-Session: {sess}");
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

fn scratch_tether_03_gate_toml(controls: &str) -> String {
    format!(
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-TETHER-03"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-TETHER-03"
section = "32.21"
threshold = "Envelope and exit-code conformance on malformed, unknown and over-budget inputs."
milestone = "M0"
tier = ["G1:host"]
controls = [{controls}]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = {{ date = "", session = "", implemented_by = "" }}
"#
    )
}

fn scratch_tether_03_controls_toml() -> &'static str {
    r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0592"
seed = "GATE-TETHER-03"
gate = ["GATE-TETHER-03"]
kind = "mutation"
target = "frob-verbs::envelope::output::emit"
defect = "CLI/verb response path that prints two JSON envelopes to stdout"
expect = "single-envelope check fails GATE-TETHER-03 reporting 2 envelopes"
feature = "frob-verbs/nc-second-envelope"
due = "M0"
state = "runnable"

[[control]]
id = "NC-0593"
seed = "GATE-TETHER-03"
gate = ["GATE-TETHER-03"]
kind = "mutation"
target = "frob-cli::exit::map_status"
defect = "Deliberate exit 1 returned for a typed refusal instead of its mapped exit code"
expect = "exit-code conformance fails GATE-TETHER-03 on unexpected exit 1"
feature = "tether-deliberate-exit-1"
due = "M0"
state = "runnable"
"#
}

fn make_tether_03_receipt(commit: &str, controls: Vec<ReceiptControl>) -> GauntletReceipt {
    GauntletReceipt {
        schema: "frob.gauntlet.receipt/1".to_owned(),
        tier: Tier::G1KnownAnswers,
        filter: "gate:GATE-TETHER-03".to_owned(),
        commit: commit.to_owned(),
        dirty: false,
        toolchain: "rustc-nightly-2026-07-06".to_owned(),
        fingerprint: "host-cpu-fp".to_owned(),
        seed: 0,
        profile: "dev".to_owned(),
        started: "2026-12-15T12:00:00Z".to_owned(),
        wall_ms: 14,
        entries: vec![ReceiptEntry {
            id: "ka:tether-envelope-conformance@host".to_owned(),
            site: Site::Host,
            outcome: "pass".to_owned(),
            measured: Some(ReceiptMeasured {
                class: None,
                parity: None,
                name: "conformance_cases_passed".to_owned(),
                value: "24/24".to_owned(),
                unit: "cases".to_owned(),
                threshold: "all malformed, unknown and over-budget inputs conform".to_owned(),
            }),
            first_diff: None,
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        }],
        controls,
        gates: vec![ReceiptGate {
            id: "GATE-TETHER-03".to_owned(),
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
        session: "session:tether-runner".to_owned(),
        stack_receipt: BUILT_UNDER.receipt.to_string(),
        stack_dev: false,
        build_identity: "depgraph-receipt".to_owned(),
        planted: None,
    }
}

fn record_opts(repo: &ScratchRepo, hash: String, session: &str) -> RecordOptions {
    let mut opts = RecordOptions::new(&repo.root, "GATE-TETHER-03", vec![hash]);
    opts.session = Some(session.to_owned());
    opts.date = Some("2026-12-15".to_owned());
    opts.bead_id = Some("BD-022".to_owned());
    opts.skip_global_checks = true;
    opts
}

// ===========================================================================
// 1. rows_present_and_valid
// ===========================================================================

#[test]
fn rows_present_and_valid() {
    let root = workspace_root();
    let reg = load_register(&root);
    let (controls, _) = Controls::load(&root).expect("load controls.toml");

    // 16 acceptance gates + 6 M0 kill gates + 1 M1 kill gate (KILL-REPLAYPACK) = 23 live records;
    // KILL-PEERLINK is due M4 under N32a-35 / ADR-PROG-12.
    let mut tether_gate_count = 0usize;
    for spec in TETHER_GATES {
        let row = reg
            .get(spec.id)
            .unwrap_or_else(|| panic!("{} missing from registries/gates.toml", spec.id));
        assert!(!row.is_kill(), "{} must be an acceptance gate", spec.id);
        assert!(
            !row.controls.is_empty(),
            "{} must list >= 1 control",
            spec.id
        );
        assert!(
            !row.tier.is_empty() && !row.tier.iter().any(|t| t == "unassigned"),
            "{} must have assigned tier(s), got {:?}",
            spec.id,
            row.tier
        );
        tether_gate_count += 1;
    }
    assert_eq!(tether_gate_count, 16);

    let mut m0_kills = 0usize;
    let mut present_kills = 0usize;
    for kill in TETHER_KILLS {
        if kill.due_milestone >= MilestoneId::M4 {
            let audit = audit_peerlink(&root, &reg, MilestoneId::M0);
            assert!(audit.ok, "peerlink pre-M4 audit must pass: {audit:?}");
            assert_eq!(audit.status, "due M4");
            continue;
        }
        let row = reg
            .get(kill.id)
            .unwrap_or_else(|| panic!("{} missing from registries/gates.toml", kill.id));
        assert!(row.is_kill(), "{} must have kind = kill", kill.id);
        if kill.due_milestone == MilestoneId::M0 {
            m0_kills += 1;
        }
        present_kills += 1;
    }
    assert_eq!(m0_kills, 6, "six Tether kill gates are due at M0");
    assert_eq!(
        present_kills, 7,
        "seven Tether kill gates present (6 M0 + KILL-REPLAYPACK)"
    );
    assert_eq!(tether_gate_count + present_kills, 23);

    // Every Tether identifier appears exactly once in raw registries/gates.toml.
    let raw = fs::read_to_string(root.join("registries/gates.toml")).expect("read gates.toml");
    for id in TETHER_GATES.iter().map(|g| g.id).chain(
        TETHER_KILLS
            .iter()
            .filter(|k| k.id != "KILL-PEERLINK")
            .map(|k| k.id),
    ) {
        let needle = format!("id = \"{id}\"");
        let count = raw.lines().filter(|l| l.trim() == needle).count();
        assert_eq!(
            count, 1,
            "expected exactly 1 record for {id}, found {count}"
        );
    }

    // Schema & rule validation produces zero findings on any Tether gate or kill row.
    let ctx = ValidationContext {
        controls: Some(controls),
        ..ValidationContext::default()
    };
    let tether_ids: BTreeSet<&str> = TETHER_GATES
        .iter()
        .map(|g| g.id)
        .chain(TETHER_KILLS.iter().map(|k| k.id))
        .collect();
    let violations: Vec<_> = validate_register(&reg, &ctx)
        .into_iter()
        .filter(|v| {
            v.gate_id
                .as_deref()
                .is_some_and(|id| tether_ids.contains(id))
        })
        .collect();
    assert!(
        violations.is_empty(),
        "live Tether rows must have 0 register violations, got: {violations:?}"
    );

    // Scratch check: if KILL-REPLAYPACK is absent at M0, audit_replaypack reports `due M1`;
    // at M1 it fails naming KILL-REPLAYPACK.
    let minimal_m0 = scratch_tether_03_gate_toml("\"NC-0592\", \"NC-0593\"");
    let min_reg = parse_register_bytes(minimal_m0.as_bytes(), "minimal-m0.toml")
        .expect("parse minimal M0 register");
    assert_eq!(
        audit_replaypack(&min_reg, MilestoneId::M0).unwrap(),
        "due M1"
    );
    let m1_err = audit_replaypack(&min_reg, MilestoneId::M1).unwrap_err();
    assert!(m1_err.contains("KILL-REPLAYPACK"), "got: {m1_err}");

    // Negative control 1: planted duplicate GATE-TETHER-03 fails load with `duplicate-id`.
    let dup = format!(
        "{raw}\n\n[[gate]]\nid = \"GATE-TETHER-03\"\nkind = \"convergence\"\n\
         claim = \"known-answer\"\nclaim_id = \"GATE-TETHER-03\"\nsection = \"32.21\"\n\
         threshold = \"planted duplicate\"\nmilestone = \"M0\"\ntier = [\"G1:host\"]\n\
         controls = [\"NC-0592\"]\n\n[[gate.part]]\nmilestone = \"M0\"\nstatus = \"not-run\"\n\
         measured = \"\"\nevidence = []\nrecorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n"
    );
    let dup_errs = parse_register_bytes(dup.as_bytes(), "dup-tether-03.toml")
        .expect_err("duplicate GATE-TETHER-03 must fail load");
    assert!(
        dup_errs
            .iter()
            .any(|v| v.gate_id.as_deref() == Some("GATE-TETHER-03") && v.reason == "duplicate-id"),
        "expected duplicate-id naming GATE-TETHER-03, got: {dup_errs:?}"
    );
}

// ===========================================================================
// 2. peerlink_absent_under_standalone_is_not_reached
// ===========================================================================

#[test]
fn peerlink_absent_under_standalone_is_not_reached() {
    let min_toml = scratch_tether_03_gate_toml("\"NC-0592\", \"NC-0593\"");
    let reg_without_peerlink = parse_register_bytes(min_toml.as_bytes(), "without-peerlink.toml")
        .expect("parse scratch register");

    // Case A: ADR-PROG-12 ruling `standalone` -> M4 passes and reports `not-reached` citing ADR-PROG-12.
    let ws_standalone = scratch_dir("peerlink-standalone");
    fs::create_dir_all(ws_standalone.join("docs/adr")).expect("mkdir adr");
    fs::write(
        ws_standalone.join(ADR_PROG_12_REL),
        "# ADR-PROG-12: Peer link\n\nRuling: `standalone`\n",
    )
    .expect("write standalone ADR");

    let m4_standalone = audit_peerlink(&ws_standalone, &reg_without_peerlink, MilestoneId::M4);
    assert!(m4_standalone.ok, "standalone must pass: {m4_standalone:?}");
    assert_eq!(m4_standalone.status, "not-reached");
    assert!(
        m4_standalone.detail.contains("ADR-PROG-12"),
        "detail must cite ADR-PROG-12: {}",
        m4_standalone.detail
    );

    // Case B: ADR-PROG-12 ruling `build`, no KILL-PEERLINK record -> M4 fails naming KILL-PEERLINK and N32a-35.
    let ws_build = scratch_dir("peerlink-build");
    fs::create_dir_all(ws_build.join("docs/adr")).expect("mkdir adr");
    fs::write(
        ws_build.join(ADR_PROG_12_REL),
        "# ADR-PROG-12: Peer link\n\nRuling: `build`\n",
    )
    .expect("write build ADR");

    let m4_build = audit_peerlink(&ws_build, &reg_without_peerlink, MilestoneId::M4);
    assert!(!m4_build.ok, "build without record must fail");
    assert!(
        m4_build.detail.contains("KILL-PEERLINK") && m4_build.detail.contains("N32a-35"),
        "failure must name KILL-PEERLINK and N32a-35: {}",
        m4_build.detail
    );

    // Case C: No ADR-PROG-12 file, no KILL-PEERLINK record -> M4 fails naming N41-12.
    let ws_no_adr = scratch_dir("peerlink-no-adr");
    let m4_no_adr = audit_peerlink(&ws_no_adr, &reg_without_peerlink, MilestoneId::M4);
    assert!(!m4_no_adr.ok, "missing ADR at M4 must fail");
    assert!(
        m4_no_adr.detail.contains("N41-12"),
        "failure must name N41-12: {}",
        m4_no_adr.detail
    );

    // Before M4 exit (M0..M3), every one of the three cases passes and reports `due M4`.
    for ws in [&ws_standalone, &ws_build, &ws_no_adr] {
        for ms in [
            MilestoneId::M0,
            MilestoneId::M1,
            MilestoneId::M2,
            MilestoneId::M3,
        ] {
            let pre = audit_peerlink(ws, &reg_without_peerlink, ms);
            assert!(pre.ok, "pre-M4 ({ms:?}) must pass: {pre:?}");
            assert_eq!(pre.status, "due M4");
        }
    }
}

// ===========================================================================
// 3. gate_seeded_controls_registered
// ===========================================================================

#[test]
fn gate_seeded_controls_registered() {
    let root = workspace_root();
    let v0_gates = GateRegistry::load(&root).expect("load gates_v0 GateRegistry");
    let controls_raw = fs::read_to_string(root.join(CONTROLS_PATH)).expect("read controls.toml");
    let controls = load_and_validate(&controls_raw, CONTROLS_PATH, None, &v0_gates, &root)
        .expect("live controls.toml must validate with zero findings");

    let reg_report = check_registry(&v0_gates, &controls);
    let tether_gate_ids: BTreeSet<&str> = TETHER_GATES.iter().map(|g| g.id).collect();
    let tether_ctrl_ids: BTreeSet<&str> = TETHER_GATES
        .iter()
        .flat_map(|g| g.expected_controls.iter().copied())
        .collect();

    let tether_findings: Vec<_> = reg_report
        .findings
        .iter()
        .filter(|f| {
            tether_gate_ids.contains(f.record.as_str())
                || tether_ctrl_ids.contains(f.record.as_str())
        })
        .collect();
    assert!(
        tether_findings.is_empty(),
        "Tether gates and controls must have zero registry_check findings, got: {tether_findings:?}"
    );

    for spec in TETHER_GATES {
        let row = v0_gates
            .get(spec.id)
            .unwrap_or_else(|| panic!("{} missing from gates_v0", spec.id));
        let expected: Vec<String> = spec
            .expected_controls
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(
            row.controls, expected,
            "{} controls list differs from registered Tether controls",
            spec.id
        );
        for cid in spec.expected_controls {
            let ctrl = controls
                .get(cid)
                .unwrap_or_else(|| panic!("{cid} missing from controls.toml"));
            assert_eq!(
                ctrl.seed, spec.id,
                "{cid} must carry seed = \"{}\"",
                spec.id
            );
            assert!(
                ctrl.gate.iter().any(|g| g == spec.id),
                "{cid} must list {} in its gate array",
                spec.id
            );
            assert_eq!(
                ctrl.state,
                ControlState::Obligation,
                "{cid} plant is built later by its measuring bead, so state must be obligation"
            );
            assert!(
                is_placeholder_target(&ctrl.target),
                "{cid} target `{}` must be a legal placeholder (<BeadKey>:<plant>) for one-time upgrade",
                ctrl.target
            );
            assert_eq!(
                ctrl.due.as_deref(),
                Some(spec.milestone),
                "{cid} due milestone must match {} ({})",
                spec.id,
                spec.milestone
            );
        }
    }

    // Live Tether controls have zero duplicate plants.
    let live_dups = check_no_duplicate_plants(&controls);
    assert!(
        live_dups.is_empty(),
        "live Tether controls must have no duplicate plants: {live_dups:?}"
    );

    // Negative control: scratch registry adding a CX-345-seeded control duplicating NC-0596's plant
    // fails duplicate-plant detection naming BOTH NC-0596 and NC-9999. The plant takes the last possible id
    // because the parser refuses a control id that is not above every earlier one.
    let dup_toml = format!(
        "{controls_raw}\n\n[[control]]\nid = \"NC-9999\"\nseed = \"CX-345\"\n\
         gate = [\"GATE-TETHER-05\"]\nkind = \"mutation\"\ntarget = \"BD-211:cx345-dup\"\n\
         defect = \"Duplicate two-statement idempotency variant (CX-345)\"\n\
         expect = \"idempotency race test fails GATE-TETHER-05 with 2 jobs\"\n\
         feature = \"cx-345\"\ndue = \"M2\"\nstate = \"obligation\"\n"
    );
    let dup_controls =
        Controls::parse_str(&dup_toml, "dup-plant.toml").expect("parse scratch duplicate controls");
    let dup_findings = check_no_duplicate_plants(&dup_controls);
    assert!(
        dup_findings
            .iter()
            .any(|msg| msg.contains("NC-0596") && msg.contains("NC-9999")),
        "duplicate plant check must name both NC-0596 and NC-9999, got: {dup_findings:?}"
    );
}

// ===========================================================================
// 4. declarations_agree_with_records
// ===========================================================================

#[test]
fn declarations_agree_with_records() {
    let root = workspace_root();
    let reg = load_register(&root);
    let subs = SubsystemsRegistry::load(&root).expect("load subsystems.toml");
    let resolved = ResolvedRegistry::load(&root.join(RESOLVED_DISCREPANCIES_PATH))
        .expect("load resolved_discrepancies.toml");
    let collected = collect_crate_gate_decls(&root).expect("collect crate [[gate]] decls");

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
    let tether_ids: BTreeSet<&str> = TETHER_GATES.iter().map(|g| g.id).collect();
    let tether_findings: Vec<_> = report
        .findings
        .iter()
        .filter(|f| tether_ids.contains(f.gate_id.as_str()))
        .collect();
    assert!(
        tether_findings.is_empty(),
        "Tether owner declarations must agree with registries/gates.toml, got: {tether_findings:?}"
    );

    let mut verbs_count = 0usize;
    let mut cli_count = 0usize;
    for spec in TETHER_GATES {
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
        if owner.crate_name == "frob-verbs" {
            verbs_count += 1;
        } else if owner.crate_name == "frob-cli" {
            cli_count += 1;
        } else {
            panic!(
                "{} owned by unexpected crate `{}`",
                spec.id, owner.crate_name
            );
        }
        assert!(
            owner
                .decl
                .chapter
                .criterion
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty()),
            "{} owner declaration missing threshold `criterion`",
            spec.id
        );
        if spec.expects_reconciliation_note {
            assert!(
                owner
                    .decl
                    .chapter
                    .notes
                    .as_deref()
                    .is_some_and(|n| !n.trim().is_empty()),
                "{} must carry reconciliation text in `notes`",
                spec.id
            );
        }
    }
    assert_eq!(verbs_count, 1, "frob-verbs owns GATE-TETHER-02");
    assert_eq!(cli_count, 15, "frob-cli owns the other 15 Tether gates");
}

// ===========================================================================
// 5. claims_are_one_of_seven
// ===========================================================================

#[test]
fn claims_are_one_of_seven() {
    let root = workspace_root();
    let reg = load_register(&root);

    for spec in TETHER_GATES {
        let row = reg
            .get(spec.id)
            .unwrap_or_else(|| panic!("{} missing from gates.toml", spec.id));
        assert_eq!(
            row.claim,
            Some(spec.claim),
            "{} claim mismatch: expected {:?}, got {:?}",
            spec.id,
            spec.claim,
            row.claim
        );
    }

    // Negative control: `claim = "performance-of-the-method"` must be rejected by the schema.
    let bad_claim = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-TETHER-01"
kind = "convergence"
claim = "performance-of-the-method"
claim_id = "GATE-TETHER-01"
section = "32.21"
threshold = "invalid claim kind negative control"
milestone = "M3"
tier = ["G1:host"]
controls = ["NC-0588"]

[[gate.part]]
milestone = "M3"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
"#;
    let errs = parse_register_bytes(bad_claim.as_bytes(), "bad-claim-kind.toml")
        .expect_err("claim = performance-of-the-method must be rejected");
    assert!(
        !errs.is_empty(),
        "expected schema error for performance-of-the-method"
    );
}

// ===========================================================================
// 6. milestones_match_register
// ===========================================================================

#[test]
fn milestones_match_register() {
    let root = workspace_root();
    let reg = load_register(&root);

    for spec in TETHER_GATES {
        let row = reg
            .get(spec.id)
            .unwrap_or_else(|| panic!("{} missing from gates.toml", spec.id));
        assert_eq!(
            row.milestone.as_deref(),
            Some(spec.milestone),
            "{} milestone mismatch",
            spec.id
        );
        assert!(
            row.parts.iter().any(|p| p.milestone == spec.milestone),
            "{} missing part for milestone {}",
            spec.id,
            spec.milestone
        );
    }
}

// ===========================================================================
// 7. every_gate_has_control_and_owner
// ===========================================================================

#[test]
fn every_gate_has_control_and_owner() {
    let root = workspace_root();
    let reg = load_register(&root);
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let collected = collect_crate_gate_decls(&root).expect("collect decls");
    let known_beads = load_known_bead_keys(&root);

    let findings = tether_gates_have_owners(&root, &reg, &controls, &collected, &known_beads);
    assert!(
        findings.is_empty(),
        "tether_gates_have_owners must pass on live tree, got: {findings:?}"
    );

    // Check every expected measuring bead is declared on the right gate.
    for spec in TETHER_GATES {
        let owner = collected
            .decls
            .iter()
            .find(|d| d.decl.id == spec.id && d.decl.role == GateRole::Owner)
            .unwrap_or_else(|| panic!("{} owner missing", spec.id));
        let expected: Vec<String> = spec.measured_by.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(
            owner.decl.chapter.measured_by, expected,
            "{} measured_by differs from chapter table",
            spec.id
        );
    }

    // Negative control: a gate row whose `measured_by` names no existing bead fails the lint.
    let mut bad_collected = collected;
    let mutated = bad_collected
        .decls
        .iter_mut()
        .find(|d| d.decl.id == "GATE-TETHER-03" && d.decl.role == GateRole::Owner)
        .expect("GATE-TETHER-03 owner decl");
    mutated.decl.chapter.measured_by = vec!["BD-999999".to_owned()];

    let bad_findings =
        tether_gates_have_owners(&root, &reg, &controls, &bad_collected, &known_beads);
    assert!(
        bad_findings
            .iter()
            .any(|msg| msg.contains("GATE-TETHER-03") && msg.contains("BD-999999")),
        "expected lint failure naming GATE-TETHER-03 and BD-999999, got: {bad_findings:?}"
    );

    // Also confirm `read_gate_decls_str` parses the live frob-cli and frob-verbs contracts cleanly.
    let cli_raw =
        fs::read_to_string(root.join("crates/frob-cli/contract.toml")).expect("read frob-cli");
    let cli_decls =
        read_gate_decls_str(&cli_raw, "crates/frob-cli/contract.toml").expect("parse frob-cli");
    assert_eq!(cli_decls.len(), 15);
}

// ===========================================================================
// 8. pass_without_control_refused & self_certification_refused
// ===========================================================================

#[test]
fn pass_without_control_refused() {
    let repo = ScratchRepo::new("tether03-nocontrol", &["session:implementer-tether"]);
    let gates_path = repo.write_gates(&scratch_tether_03_gate_toml(""));
    let before = fs::read(&gates_path).expect("read scratch gates before");
    let _ = repo.write_controls(scratch_tether_03_controls_toml());

    let receipt = make_tether_03_receipt(&repo.head, Vec::new());
    let (_, hash) = repo.write_receipt(&receipt);
    let opts = record_opts(&repo, hash, "session:verifier-tether");

    let err = record_gate(&opts).expect_err("empty controls on GATE-TETHER-03 must be refused");
    assert_eq!(
        err.harness_reason,
        Some(HarnessReason::PassWithoutControl),
        "expected PassWithoutControl, got: {err:?}"
    );
    assert_eq!(
        fs::read(&gates_path).expect("read scratch gates after"),
        before,
        "refused recording must leave registries/gates.toml byte-unchanged"
    );
}

#[test]
fn self_certification_refused() {
    let repo = ScratchRepo::new("tether03-selfcert", &["session:implementer-tether"]);
    let gates_path = repo.write_gates(&scratch_tether_03_gate_toml("\"NC-0592\", \"NC-0593\""));
    let before = fs::read(&gates_path).expect("read scratch gates before");
    let _ = repo.write_controls(scratch_tether_03_controls_toml());

    let receipt = make_tether_03_receipt(
        &repo.head,
        vec![
            ReceiptControl {
                id: "NC-0592".to_owned(),
                gate: "GATE-TETHER-03".to_owned(),
                outcome: ControlRunOutcome::Caught,
            },
            ReceiptControl {
                id: "NC-0593".to_owned(),
                gate: "GATE-TETHER-03".to_owned(),
                outcome: ControlRunOutcome::Caught,
            },
        ],
    );
    let (_, hash) = repo.write_receipt(&receipt);
    let opts = record_opts(&repo, hash, "session:implementer-tether");

    let err =
        record_gate(&opts).expect_err("implementing session recording GATE-TETHER-03 must fail");
    assert_eq!(
        err.harness_reason,
        Some(HarnessReason::SelfCertified),
        "expected SelfCertified, got: {err:?}"
    );
    assert_eq!(
        fs::read(&gates_path).expect("read scratch gates after"),
        before,
        "refused self-certified recording must leave registries/gates.toml byte-unchanged"
    );
}

// ===========================================================================
// 9. E2E driver helper (runs on live tree or FROB_TETHER_GATES_ROOT scratch copy)
// ===========================================================================

#[test]
#[ignore = "invoked explicitly by scripts/e2e/tether_gate_rows.sh on live and planted scratch roots"]
fn tether_gate_rows_check() {
    let root = target_root();
    let gates_path = root.join("registries/gates.toml");
    let gates_bytes = fs::read(&gates_path).expect("read registries/gates.toml");
    let reg = parse_register_bytes(&gates_bytes, &gates_path.display().to_string()).unwrap_or_else(
        |errs| {
            panic!(
                "tether_gate_rows_check parse failed on {}: {errs:?}",
                gates_path.display()
            )
        },
    );
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let collected = collect_crate_gate_decls(&root).expect("collect crate gate decls");
    assert!(
        collected.parse_findings.is_empty(),
        "contract parse findings: {:?}",
        collected.parse_findings
    );
    let known_beads = load_known_bead_keys(&root);

    let owner_findings = tether_gates_have_owners(&root, &reg, &controls, &collected, &known_beads);
    assert!(
        owner_findings.is_empty(),
        "tether_gates_have_owners failed on {}: {owner_findings:?}",
        root.display()
    );

    let dup_findings = check_no_duplicate_plants(&controls);
    assert!(
        dup_findings.is_empty(),
        "duplicate plant check failed: {dup_findings:?}"
    );

    let peerlink = audit_peerlink(&root, &reg, MilestoneId::M0);
    assert!(peerlink.ok, "peerlink audit failed: {peerlink:?}");

    let gates_found = TETHER_GATES
        .iter()
        .filter(|g| reg.get(g.id).is_some())
        .count();
    let kills_found = TETHER_KILLS
        .iter()
        .filter(|k| reg.get(k.id).is_some())
        .count();
    let min_controls = TETHER_GATES
        .iter()
        .filter_map(|g| reg.get(g.id).map(|r| r.controls.len()))
        .min()
        .unwrap_or(0);
    let total_controls: usize = TETHER_GATES
        .iter()
        .filter_map(|g| reg.get(g.id).map(|r| r.controls.len()))
        .sum();

    #[allow(clippy::print_stdout)]
    {
        println!(
            "tether_rows_found={} tether_gates={} tether_kills={} min_controls_per_gate={} total_controls={} peerlink={}",
            gates_found + kills_found,
            gates_found,
            kills_found,
            min_controls,
            total_controls,
            peerlink.status
        );
    }
    assert_eq!(gates_found, 16);
    assert!(kills_found >= 6);
    assert!(min_controls >= 1);
}
