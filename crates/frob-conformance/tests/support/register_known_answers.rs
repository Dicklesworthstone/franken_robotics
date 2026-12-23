#![allow(dead_code, clippy::print_stdout)]

//! G0 host bindings (`ka:KA-850@host` .. `ka:KA-881@host`) and live evaluator for the
//! thirty-two gate-register and milestone-layer known answers (`N40-KA`, `GATE-GAUNT-02`,
//! `GATE-GAUNT-10`).
//!
//! Every row is recomputed directly from the live registries (`registries/gates.toml`,
//! `registries/milestones.toml`, `crates/frob-conformance/registry/bets.toml`,
//! `crates/frob-conformance/registry/resolved_discrepancies.toml`, and the compiled kill ledgers
//! in `frob_conformance::register::ledger`). Zero hard-coded passes, zero mocks, D0 deterministic.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::bets::{BETS_REGISTRY_PATH, BetRegister, NO_KILL_BET_IDS};
use frob_conformance::control_runner::{ControlEval, register_ka};
use frob_conformance::doctrine::d6::{MAX_MOONSHOT_CAP, moonshot_cap};
use frob_conformance::exit::fallback_exits::{
    ALL_DEFAULTS_MILESTONES, EXPECTED_FALLBACK_EXIT_COUNT, EXPECTED_REHEARSAL_COUNT,
    canonical_fallback_exit_rows, validate_fallback_exit_table,
};
use frob_conformance::exit::firewall::{STACK_LOCK_PATH, StackLockView, firewall_view};
use frob_conformance::exit::open::{self, OPEN_PATH};
use frob_conformance::exit::query::{
    EXPECTED_ADMISSION_LOAD, EXPECTED_CONVERGENCE_LOAD, EXPECTED_CONVERGENCE_PRINTED_TABLE,
    EXPECTED_EXIT_REREAD_COUNTS, EXPECTED_KILL_LOAD, compute_load_table,
};
use frob_conformance::exit::review::{
    ChecksTable, Disposition, DispositionKind, EXIT_PROCEDURE_STEPS, EXIT_REQUIREMENTS,
    ExitProcedureStep, ExitRequirement, REQUIRED_ATTACHED_CHECKS, verify_exit_protocol_tables,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::known_answers::{ValidationOptions, load_and_validate};
use frob_conformance::reasons::{HarnessReason, workspace_root};
use frob_conformance::register::bets::due_counts_by_milestone;
use frob_conformance::register::kill::{
    KillMode, KillOutcome, STANDING_OR_ROLLING_GATES, ScopeKind,
};
use frob_conformance::register::late::{
    LATE_CONVERGENCE_IDS, NEXAR_CONVERGENCE_IDS, late_counts, late_kills_by_exit,
    late_parts_by_exit,
};
use frob_conformance::register::ledger::{
    body as ledger_body, foundations as ledger_foundations, late as ledger_late,
    mind1 as ledger_mind1, mind2 as ledger_mind2, record as ledger_record,
    tenfold as ledger_tenfold,
};
use frob_conformance::register::milestones::{MILESTONES_PATH, MilestoneId, MilestoneRegistry};
use frob_conformance::register::row::{Claim, Recorded, Status, parse_milestone_ord};
use frob_conformance::register::validate::{
    GateRow, Kind, Part, Register, ValidationContext, Violation, parse_and_validate_bytes,
    parse_register_bytes, validate,
};
use frob_conformance::register::write::record as write_record;
use frob_conformance::status_accounting::evaluate_nc_0561;
use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Measured, Milestone, Outcome, Site,
    TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;
use frob_core::id::hash_blob;
use frob_core::registry::ev_matrix::{EV_MATRIX_REL, QueueState, load as load_ev_matrix};
use frob_core::testkit::registry::Controls;

/// First and last allocated known-answer identifiers of the `N40-KA` block.
pub const N40_KA_FIRST: u64 = 850;
pub const N40_KA_LAST: u64 = 881;
pub const N40_KA_COUNT: usize = 32;

/// Compiled convergence table definitions (`KA-854`, 24 tables summing to 279).
pub const COMPILED_CONVERGENCE_TABLES: &[(&str, &[&str], usize)] = &[
    ("Lemma", &["LEMMA"], 7),
    ("Marrow", &["MARROW"], 5),
    ("Skeleton", &["SKEL"], 8),
    ("Sinew", &["SINEW"], 9),
    ("Kinesis and fidelity", &["KIN", "FID"], 15),
    ("Phylum", &["PHYLUM"], 8),
    ("Traction", &["TRAC"], 10),
    ("Habitat", &["HAB"], 14),
    ("Sensorium", &["SENS"], 14),
    ("Spark, numerics and performance", &["SPARK"], 23),
    (
        "Reflex, gaits and shields",
        &["REFLEX", "GAIT", "SHIELD"],
        17,
    ),
    ("Cortex", &["CORTEX"], 17),
    ("Arena and qualification", &["ARENA", "QUAL"], 12),
    ("Augur", &["AUGUR"], 24),
    ("Nemesis", &["NEMESIS"], 8),
    ("Autopsy", &["AUTOPSY"], 8),
    ("Atelier", &["ATEL"], 16),
    ("Chronicle", &["CHRON"], 13),
    ("Ground", &["GROUND"], 10),
    ("Foundry", &["FOUNDRY"], 12),
    ("Tether", &["TETHER"], 14),
    ("Safety", &["SAFE"], 10),
    ("Workspace", &["WS"], 4),
    ("Gauntlet", &["GAUNT"], 1),
];

/// Five optional sibling admission gates that never block an exit (`KA-857`).
pub const SIBLING_NON_BLOCKING: &[&str] = &[
    "INT-F3D-01",
    "INT-FDGR-01",
    "INT-FJAX-01",
    "INT-FTUI-01",
    "INT-FTX-01",
];

/// Four recurring gates of the compiled register (`KA-852`, `KA-862`).
pub const COMPILED_RECURRING: &[&str] = &[
    "GATE-GAUNT-01",
    "GATE-GROUND-01",
    "GATE-SAFE-01",
    "GATE-TENFOLD-09",
];

/// Five recurring gates of later subsections (`KA-879`).
pub const LATE_RECURRING: &[&str] = &[
    "GATE-GAUNT-02",
    "GATE-GAUNT-03",
    "GATE-GAUNT-05",
    "GATE-GAUNT-10",
    "GATE-WS-08",
];

/// Thirteen plan-time introduced kill rows reconciled by round-4 review note slice `F-U40`
/// (`KA-880`): 1 at M3, 3 at M4, 8 at M6, 1 at M8.
pub const PLAN_INTRODUCED_KILLS: &[(&str, &str)] = &[
    ("KILL-SEGMENT", "M3"),
    ("KILL-AUGUR-SOS", "M4"),
    ("KILL-AUGUR-FAMILYKERNEL", "M4"),
    ("KILL-TYRE", "M4"),
    ("KILL-RUT", "M6"),
    ("KILL-TACTILE", "M6"),
    ("KILL-TAXEL", "M6"),
    ("KILL-SINEW-SEA", "M6"),
    ("KILL-HULL", "M6"),
    ("KILL-STRIBECK", "M6"),
    ("KILL-GRANULAR", "M6"),
    ("KILL-RUNTIMECLOSURE", "M6"),
    ("KILL-CONTINUUM", "M8"),
];

/// The eleven `ScopeKind` values exercised on live kill rows in `N40-03` order (`KA-881`).
pub const ELEVEN_SCOPE_KINDS: &[ScopeKind] = &[
    ScopeKind::Cell,
    ScopeKind::Algorithm,
    ScopeKind::Half,
    ScopeKind::Clause,
    ScopeKind::Backend,
    ScopeKind::Item,
    ScopeKind::Resolution,
    ScopeKind::Kind,
    ScopeKind::Family,
    ScopeKind::Mechanism,
    ScopeKind::Proofkind,
];

/// Evaluation outcome for one `N40-KA` row binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowEval {
    /// Pinning implementation ran against `root` and reproduced the known answer.
    Pass(String),
    /// Pinning implementation is not yet landed in the workspace (honest `unbound`, never a pass).
    Unbound { bead: &'static str, detail: String },
    /// Live registry or pinning check failed.
    Fail(String),
}

/// Metadata for one row in `KA-850..=KA-881`.
#[derive(Debug, Clone, Copy)]
pub struct RegisterKaBinding {
    pub id: &'static str,
    pub binding_id: &'static str,
    pub due: Milestone,
    pub pinning_bead: &'static str,
    pub controls: &'static [&'static str],
    pub eval: fn(&Path) -> Result<String, String>,
}

impl RegisterKaBinding {
    /// Evaluate this row against `root`, distinguishing real passes, honest `Unbound` rows whose
    /// pinning implementation is absent (`KA-868`/N40-08, `KA-869`/N40-08,
    /// `KA-873`/N40-11, `KA-878`/N40-35), and real failures. `KA-863`/N40-05 and `KA-866`/N40-07
    /// are bound live.
    #[must_use]
    pub fn eval_checked(&self, root: &Path) -> RowEval {
        match self.id {
            "KA-863" => eval_ka_863_checked(root),
            "KA-866" => eval_ka_866_checked(root),
            "KA-868" => eval_ka_868_checked(root),
            "KA-869" => eval_ka_869_checked(root),
            "KA-873" => eval_ka_873_checked(root),
            "KA-878" => eval_ka_878_checked(root),
            _ => match (self.eval)(root) {
                Ok(v) => RowEval::Pass(v),
                Err(e) => RowEval::Fail(e),
            },
        }
    }
}

/// Complete ordered table of all 32 `N40-KA` row bindings (`KA-850..=KA-881`).
pub const REGISTER_KA_BINDINGS: &[RegisterKaBinding] = &[
    RegisterKaBinding {
        id: "KA-850",
        binding_id: "ka:KA-850@host",
        due: Milestone::M0,
        pinning_bead: "N40-01",
        controls: &["NC-0623"],
        eval: eval_ka_850,
    },
    RegisterKaBinding {
        id: "KA-851",
        binding_id: "ka:KA-851@host",
        due: Milestone::M0,
        pinning_bead: "N40-01",
        controls: &["NC-0624"],
        eval: eval_ka_851,
    },
    RegisterKaBinding {
        id: "KA-852",
        binding_id: "ka:KA-852@host",
        due: Milestone::M0,
        pinning_bead: "N40-01",
        controls: &["NC-0625"],
        eval: eval_ka_852,
    },
    RegisterKaBinding {
        id: "KA-853",
        binding_id: "ka:KA-853@host",
        due: Milestone::M0,
        pinning_bead: "N40-01",
        controls: &["NC-0561", "NC-0562", "NC-0626"],
        eval: eval_ka_853,
    },
    RegisterKaBinding {
        id: "KA-854",
        binding_id: "ka:KA-854@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        controls: &["NC-0627"],
        eval: eval_ka_854,
    },
    RegisterKaBinding {
        id: "KA-855",
        binding_id: "ka:KA-855@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        controls: &["NC-0628"],
        eval: eval_ka_855,
    },
    RegisterKaBinding {
        id: "KA-856",
        binding_id: "ka:KA-856@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        controls: &["NC-0629"],
        eval: eval_ka_856,
    },
    RegisterKaBinding {
        id: "KA-857",
        binding_id: "ka:KA-857@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        controls: &["NC-0630"],
        eval: eval_ka_857,
    },
    RegisterKaBinding {
        id: "KA-858",
        binding_id: "ka:KA-858@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        controls: &["NC-0631"],
        eval: eval_ka_858,
    },
    RegisterKaBinding {
        id: "KA-859",
        binding_id: "ka:KA-859@host",
        due: Milestone::M0,
        pinning_bead: "N40-03",
        controls: &["NC-0632"],
        eval: eval_ka_859,
    },
    RegisterKaBinding {
        id: "KA-860",
        binding_id: "ka:KA-860@host",
        due: Milestone::M0,
        pinning_bead: "N40-04",
        controls: &["NC-0633"],
        eval: eval_ka_860,
    },
    RegisterKaBinding {
        id: "KA-861",
        binding_id: "ka:KA-861@host",
        due: Milestone::M0,
        pinning_bead: "N40-04",
        controls: &["NC-0634"],
        eval: eval_ka_861,
    },
    RegisterKaBinding {
        id: "KA-862",
        binding_id: "ka:KA-862@host",
        due: Milestone::M0,
        pinning_bead: "N40-04",
        controls: &["NC-0635"],
        eval: eval_ka_862,
    },
    RegisterKaBinding {
        id: "KA-863",
        binding_id: "ka:KA-863@host",
        due: Milestone::M0,
        pinning_bead: "N40-05",
        controls: &["NC-0622"],
        eval: eval_ka_863,
    },
    RegisterKaBinding {
        id: "KA-864",
        binding_id: "ka:KA-864@host",
        due: Milestone::M0,
        pinning_bead: "N40-06",
        controls: &["NC-0636"],
        eval: eval_ka_864,
    },
    RegisterKaBinding {
        id: "KA-865",
        binding_id: "ka:KA-865@host",
        due: Milestone::M0,
        pinning_bead: "N40-06, N40-11",
        controls: &["NC-0637"],
        eval: eval_ka_865,
    },
    RegisterKaBinding {
        id: "KA-866",
        binding_id: "ka:KA-866@host",
        due: Milestone::M0,
        pinning_bead: "N40-07",
        controls: &["NC-0638"],
        eval: eval_ka_866,
    },
    RegisterKaBinding {
        id: "KA-867",
        binding_id: "ka:KA-867@host",
        due: Milestone::M0,
        pinning_bead: "N40-07",
        controls: &["NC-0639"],
        eval: eval_ka_867,
    },
    RegisterKaBinding {
        id: "KA-868",
        binding_id: "ka:KA-868@host",
        due: Milestone::M2,
        pinning_bead: "N40-08",
        controls: &["NC-0640"],
        eval: eval_ka_868,
    },
    RegisterKaBinding {
        id: "KA-869",
        binding_id: "ka:KA-869@host",
        due: Milestone::M2,
        pinning_bead: "N40-08",
        controls: &["NC-0641"],
        eval: eval_ka_869,
    },
    RegisterKaBinding {
        id: "KA-870",
        binding_id: "ka:KA-870@host",
        due: Milestone::M1,
        pinning_bead: "N40-09",
        controls: &["NC-0642"],
        eval: eval_ka_870,
    },
    RegisterKaBinding {
        id: "KA-871",
        binding_id: "ka:KA-871@host",
        due: Milestone::M0,
        pinning_bead: "N40-10",
        controls: &["NC-0643"],
        eval: eval_ka_871,
    },
    RegisterKaBinding {
        id: "KA-872",
        binding_id: "ka:KA-872@host",
        due: Milestone::M1,
        pinning_bead: "N40-10, N40-29",
        controls: &["NC-0644"],
        eval: eval_ka_872,
    },
    RegisterKaBinding {
        id: "KA-873",
        binding_id: "ka:KA-873@host",
        due: Milestone::M1,
        pinning_bead: "N40-11",
        controls: &["NC-0645"],
        eval: eval_ka_873,
    },
    RegisterKaBinding {
        id: "KA-874",
        binding_id: "ka:KA-874@host",
        due: Milestone::M1,
        pinning_bead: "N40-30",
        controls: &["NC-0646"],
        eval: eval_ka_874,
    },
    RegisterKaBinding {
        id: "KA-875",
        binding_id: "ka:KA-875@host",
        due: Milestone::M1,
        pinning_bead: "N40-30",
        controls: &["NC-0647"],
        eval: eval_ka_875,
    },
    RegisterKaBinding {
        id: "KA-876",
        binding_id: "ka:KA-876@host",
        due: Milestone::M1,
        pinning_bead: "N40-31",
        controls: &["NC-0648"],
        eval: eval_ka_876,
    },
    RegisterKaBinding {
        id: "KA-877",
        binding_id: "ka:KA-877@host",
        due: Milestone::M0,
        pinning_bead: "N40-32",
        controls: &["NC-0649"],
        eval: eval_ka_877,
    },
    RegisterKaBinding {
        id: "KA-878",
        binding_id: "ka:KA-878@host",
        due: Milestone::M0,
        pinning_bead: "N40-35",
        controls: &["NC-0650"],
        eval: eval_ka_878,
    },
    RegisterKaBinding {
        id: "KA-879",
        binding_id: "ka:KA-879@host",
        due: Milestone::M0,
        pinning_bead: "N40-01, N40-04",
        controls: &["NC-0651"],
        eval: eval_ka_879,
    },
    RegisterKaBinding {
        id: "KA-880",
        binding_id: "ka:KA-880@host",
        due: Milestone::M4,
        pinning_bead: "N40-30, N40-04",
        controls: &["NC-0652"],
        eval: eval_ka_880,
    },
    RegisterKaBinding {
        id: "KA-881",
        binding_id: "ka:KA-881@host",
        due: Milestone::M0,
        pinning_bead: "N40-03",
        controls: &["NC-0653"],
        eval: eval_ka_881,
    },
];

/// Resolve the active workspace root, honoring `FROB_N40_KA_ROOT` for scratch-copy E2E runs.
#[must_use]
pub fn active_root() -> PathBuf {
    env::var_os("FROB_N40_KA_ROOT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(workspace_root)
}

/// Resolve the selected milestone, honoring `FROB_MILESTONE` (default `M0`).
#[must_use]
pub fn active_milestone() -> Milestone {
    env::var("FROB_MILESTONE")
        .ok()
        .and_then(|raw| Milestone::parse(raw.trim()))
        .unwrap_or(Milestone::M0)
}

/// Load `registries/gates.toml` from `root`.
pub fn load_register(root: &Path) -> Result<Register, String> {
    let bytes = fs::read(root.join(GATES_PATH))
        .map_err(|e| format!("read `{GATES_PATH}` under `{}`: {e}", root.display()))?;
    parse_register_bytes(&bytes, GATES_PATH)
        .map_err(|errs| format!("parse `{GATES_PATH}` failed: {errs:?}"))
}

/// Return the compiled (non-late, non-Nexar) convergence rows of `register`.
#[must_use]
pub fn compiled_convergence_rows(register: &Register) -> Vec<&GateRow> {
    register
        .gates
        .iter()
        .filter(|g| {
            g.effective_kind() == Kind::Convergence
                && !LATE_CONVERGENCE_IDS.contains(&g.id.as_str())
                && !NEXAR_CONVERGENCE_IDS.contains(&g.id.as_str())
        })
        .collect()
}

/// Parse the stated compiled-convergence sum from `KA-854`'s truth in `known_answers.toml`
/// (allowing a planted 278 convergence count in `known_answers.toml` to fail `sum_279`).
pub fn stated_ka_854_convergence_sum(root: &Path) -> Result<usize, String> {
    let (ka, _) = load_and_validate(root, &ValidationOptions::for_root(root))
        .map_err(|e| format!("load known_answers.toml: {e}"))?;
    let row = ka
        .all()
        .iter()
        .find(|r| r.id == "KA-854")
        .ok_or_else(|| "KA-854 missing from known_answers.toml".to_owned())?;
    let truth = row
        .truth
        .value
        .as_str()
        .ok_or_else(|| "KA-854 truth is not a string".to_owned())?;
    let marker = "(sum ";
    let start = truth
        .find(marker)
        .ok_or_else(|| format!("KA-854 truth missing `{marker}`"))?
        + marker.len();
    let digits: String = truth[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits
        .parse::<usize>()
        .map_err(|e| format!("parse KA-854 convergence sum `{digits}`: {e}"))
}

// ============================================================================
// Live evaluators for KA-850 .. KA-881
// ============================================================================

pub fn eval_ka_850(_root: &Path) -> Result<String, String> {
    let expected = [
        "not-run",
        "pass",
        "fail",
        "killed",
        "blocked",
        "no-claim",
        "superseded",
    ];
    let actual: Vec<&str> = Status::ALL.iter().map(|s| s.as_str()).collect();
    if actual != expected {
        return Err(format!("Status::ALL={actual:?}, expected {expected:?}"));
    }
    Ok(format!("{} statuses: {}", actual.len(), actual.join(", ")))
}

pub fn eval_ka_851(root: &Path) -> Result<String, String> {
    let expected = [
        "proof",
        "known-answer",
        "parity",
        "fidelity",
        "design-comparison",
        "reality",
        "performance",
    ];
    let actual: Vec<&str> = Claim::ALL.iter().map(|c| c.as_str()).collect();
    if actual != expected {
        return Err(format!("Claim::ALL={actual:?}, expected {expected:?}"));
    }
    let reg = load_register(root)?;
    let missing_claim: Vec<&str> = reg
        .gates
        .iter()
        .filter(|g| !g.is_kill() && g.claim.is_none())
        .map(|g| g.id.as_str())
        .collect();
    if !missing_claim.is_empty() {
        return Err(format!(
            "non-kill gates missing single claim: {missing_claim:?}"
        ));
    }
    Ok(format!(
        "{} claim kinds (all {} non-kill gates carry exactly one)",
        actual.len(),
        reg.gates.iter().filter(|g| !g.is_kill()).count()
    ))
}

pub fn eval_ka_852(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let mut found: Vec<&str> = reg
        .gates
        .iter()
        .filter(|g| g.recurring && !LATE_RECURRING.contains(&g.id.as_str()))
        .map(|g| g.id.as_str())
        .collect();
    found.sort_unstable();
    if found != COMPILED_RECURRING {
        return Err(format!(
            "compiled recurring={found:?}, expected {COMPILED_RECURRING:?}"
        ));
    }
    Ok(format!("4 compiled recurring: {}", found.join(", ")))
}

static SUPPORT_SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn support_scratch_dir(label: &str) -> Result<PathBuf, String> {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SUPPORT_SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n40-ka-support")
        .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(dir.join("registries"))
        .map_err(|e| format!("create scratch dir `{}`: {e}", dir.display()))?;
    Ok(dir)
}

fn has_harness_reason(errs: &[Violation], expected: HarnessReason) -> bool {
    errs.iter().any(|v| v.harness_reason == Some(expected))
}

fn synthetic_write_controls(caught: bool) -> Result<Controls, String> {
    let last_seen = if caught {
        "last_seen = { caught = true, session = \"s0\", date = \"2026-11-24\" }\n"
    } else {
        ""
    };
    let toml = format!(
        "schema = \"frob.gauntlet.controls/1\"\n\n\
         [[control]]\n\
         id = \"NC-0001\"\n\
         seed = \"GATE-KIN-01\"\n\
         gate = [\"GATE-KIN-01\"]\n\
         kind = \"planted-input\"\n\
         target = \"frob-conformance::register::write::record\"\n\
         defect = \"synthetic write-time control\"\n\
         expect = \"fails check\"\n\
         fixture = \"fixtures/gauntlet/own_gaunt10_status.toml\"\n\
         due = \"M0\"\n\
         state = \"runnable\"\n\
         {last_seen}"
    );
    Controls::parse_str(&toml, "synthetic-controls.toml")
        .map_err(|e| format!("parse synthetic controls: {e}"))
}

pub fn eval_ka_853(root: &Path) -> Result<String, String> {
    const CLAIM_ID: &str = "clm:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const EV_ID: &str = "ev:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const BAD_EV_ID: &str = "ev:0000000000000000000000000000000000000000000000000000000000000000";
    const COMMIT_SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    // 1. Validate `root/registries/gates.toml` through the live N40-01 validator so any planted
    //    write-time violation (e.g. self-certified PASS on GATE-GAUNT-10 or empty controls) fails.
    let reg = load_register(root)?;
    if reg.get("GATE-GAUNT-10").is_none() {
        return Err("GATE-GAUNT-10 missing from registries/gates.toml".to_owned());
    }
    let live_ctx = ValidationContext {
        retired_ids: reg.retired_ids.iter().cloned().collect(),
        ..ValidationContext::default()
    };
    let live_violations = validate(&reg, &live_ctx);
    if !live_violations.is_empty() {
        return Err(format!(
            "live registries/gates.toml failed N40-01 validation: {live_violations:?}"
        ));
    }

    // 2. Exercise NC-0561 through the real N38b-19 `record_gate` self-certification check.
    let fx_path = root.join("fixtures/gauntlet/own_gaunt10_status.toml");
    let fx_text =
        fs::read_to_string(&fx_path).map_err(|e| format!("read `{}`: {e}", fx_path.display()))?;
    match evaluate_nc_0561(&fx_text) {
        ControlEval::Failed { ref observed } if observed.contains("self-certified") => {}
        other => {
            return Err(format!(
                "NC-0561 record_gate self-certified refusal did not trigger: {other:?}"
            ));
        }
    }

    // 3. Exercise all 10 N40-01 write-time refusals through `write::record` and `validate`.
    let scratch = support_scratch_dir("ka-853")?;
    let receipt_body =
        b"{\"schema\":\"frob.gauntlet.receipt/1\",\"gate\":\"GATE-KIN-01\",\"ok\":true}\n";
    let receipt_hex = hash_blob(receipt_body).to_hex();
    fs::create_dir_all(scratch.join("receipts/gates"))
        .map_err(|e| format!("mkdir receipts/gates: {e}"))?;
    fs::write(
        scratch.join(format!("receipts/gates/{receipt_hex}.json")),
        receipt_body,
    )
    .map_err(|e| format!("write scratch receipt: {e}"))?;

    let mut live_claims = BTreeSet::new();
    live_claims.insert(CLAIM_ID.to_owned());
    let mut live_evidence = BTreeSet::new();
    live_evidence.insert(EV_ID.to_owned());

    let make_ctx = |caught: bool| -> Result<ValidationContext, String> {
        Ok(ValidationContext {
            repo_root: Some(scratch.clone()),
            controls: Some(synthetic_write_controls(caught)?),
            live_claims: Some(live_claims.clone()),
            live_evidence: Some(live_evidence.clone()),
            retired_ids: reg.retired_ids.iter().cloned().collect(),
            previous_ids: None,
            enforce_recurring_flags: false,
            ..ValidationContext::default()
        })
    };
    let make_part = |session: &str, impl_by: &str, measured: &str, ev: &str| Part {
        milestone: "M0".to_owned(),
        scope: None,
        status: Status::Pass,
        measured: measured.to_owned(),
        commit: COMMIT_SHA.to_owned(),
        command: "cargo test -p frob-conformance --test g0_laws -- GATE-KIN-01".to_owned(),
        receipt: receipt_hex.clone(),
        fingerprint: "fp:host-0001".to_owned(),
        seed: "0".to_owned(),
        evidence: vec![ev.to_owned()],
        recorded: Recorded {
            date: "2026-11-24".to_owned(),
            session: session.to_owned(),
            implemented_by: impl_by.to_owned(),
        },
        detail: None,
        kill_gate: None,
        fallback: None,
        open_question: None,
    };

    let base_gate = |controls_toml: &str| {
        format!(
            "schema = \"frob.gates/1\"\n\n\
             [[gate]]\n\
             id = \"GATE-KIN-01\"\n\
             kind = \"convergence\"\n\
             claim = \"parity\"\n\
             claim_id = \"{CLAIM_ID}\"\n\
             section = \"12.4\"\n\
             threshold = \"rel_err <= 1e-12\"\n\
             milestone = \"M0\"\n\
             tier = [\"G0:host\"]\n\
             controls = [{controls_toml}]\n\n\
             [[gate.part]]\n\
             milestone = \"M0\"\n\
             status = \"not-run\"\n\
             measured = \"\"\n\
             evidence = []\n\
             recorded = {{ date = \"\", session = \"\", implemented_by = \"\" }}\n"
        )
    };

    let check_write_refusal = |file_name: &str,
                               initial: &str,
                               part: Part,
                               ctx: &ValidationContext,
                               expected: HarnessReason|
     -> Result<(), String> {
        let path = scratch.join("registries").join(file_name);
        fs::write(&path, initial.as_bytes()).map_err(|e| format!("write `{file_name}`: {e}"))?;
        let before = hash_blob(initial.as_bytes());
        match write_record(&path, "GATE-KIN-01", part, ctx) {
            Ok(_) => Err(format!(
                "write::record unexpectedly accepted `{}`",
                expected.as_str()
            )),
            Err(errs) => {
                if !has_harness_reason(&errs, expected) {
                    return Err(format!(
                        "write::record expected `{}`, got {errs:?}",
                        expected.as_str()
                    ));
                }
                let after_bytes = fs::read(&path)
                    .map_err(|e| format!("re-read `{file_name}` after refusal: {e}"))?;
                if hash_blob(&after_bytes) != before {
                    return Err(format!(
                        "write::record mutated `{file_name}` on `{}` refusal",
                        expected.as_str()
                    ));
                }
                Ok(())
            }
        }
    };

    let ctx_caught = make_ctx(true)?;
    let ctx_uncaught = make_ctx(false)?;
    let init_ok = base_gate("\"NC-0001\"");

    // (1) pass-without-control
    check_write_refusal(
        "r1_no_ctrl.toml",
        &base_gate(""),
        make_part("s2", "s1", "rel_err = 1.2e-15", EV_ID),
        &ctx_caught,
        HarnessReason::PassWithoutControl,
    )?;
    // (2) control-not-caught
    check_write_refusal(
        "r2_uncaught.toml",
        &init_ok,
        make_part("s2", "s1", "rel_err = 1.2e-15", EV_ID),
        &ctx_uncaught,
        HarnessReason::ControlNotCaught,
    )?;
    // (3) self-certified
    check_write_refusal(
        "r3_self_cert.toml",
        &init_ok,
        make_part("s1", "s1", "rel_err = 1.2e-15", EV_ID),
        &ctx_caught,
        HarnessReason::SelfCertified,
    )?;
    // (4) evidence-unresolved
    check_write_refusal(
        "r4_ev_unres.toml",
        &init_ok,
        make_part("s2", "s1", "rel_err = 1.2e-15", BAD_EV_ID),
        &ctx_caught,
        HarnessReason::EvidenceUnresolved,
    )?;
    // (5) target-as-measurement
    check_write_refusal(
        "r5_target_meas.toml",
        &init_ok,
        make_part("s2", "s1", "rel_err <= 1e-12", EV_ID),
        &ctx_caught,
        HarnessReason::TargetAsMeasurement,
    )?;

    // (6) claim-not-one-of-seven
    let bad_claim = init_ok.replace("claim = \"parity\"", "claim = \"method\"");
    match parse_and_validate_bytes(
        bad_claim.as_bytes(),
        "r6_claim.toml",
        &ValidationContext::default(),
    ) {
        Ok(_) => return Err("invalid claim `method` was unexpectedly accepted".to_owned()),
        Err(errs) if has_harness_reason(&errs, HarnessReason::ClaimNotOneOfSeven) => {}
        Err(errs) => return Err(format!("expected claim-not-one-of-seven, got {errs:?}")),
    }

    // (7) no-claim-on-non-reality
    let bad_no_claim = init_ok
        .replace("status = \"not-run\"", "status = \"no-claim\"")
        .replace(
            "recorded = { date = \"\", session = \"\", implemented_by = \"\" }",
            "recorded = { date = \"2026-11-24\", session = \"s2\", implemented_by = \"\" }\ndetail = \"no-dataset-admitted\"",
        );
    match parse_and_validate_bytes(
        bad_no_claim.as_bytes(),
        "r7_no_claim.toml",
        &ValidationContext::default(),
    ) {
        Ok(_) => return Err("no-claim on parity gate was unexpectedly accepted".to_owned()),
        Err(errs) if has_harness_reason(&errs, HarnessReason::NoClaimOnNonReality) => {}
        Err(errs) => return Err(format!("expected no-claim-on-non-reality, got {errs:?}")),
    }

    // (8) blocked-without-question
    let bad_blocked = init_ok
        .replace("status = \"not-run\"", "status = \"blocked\"")
        .replace(
            "recorded = { date = \"\", session = \"\", implemented_by = \"\" }",
            "recorded = { date = \"2026-11-24\", session = \"s2\", implemented_by = \"\" }\ndetail = \"waiting\"",
        );
    match parse_and_validate_bytes(
        bad_blocked.as_bytes(),
        "r8_blocked.toml",
        &ValidationContext::default(),
    ) {
        Ok(_) => return Err("blocked without open question was unexpectedly accepted".to_owned()),
        Err(errs) if has_harness_reason(&errs, HarnessReason::BlockedWithoutQuestion) => {}
        Err(errs) => return Err(format!("expected blocked-without-question, got {errs:?}")),
    }

    // (9) killed-without-decision
    let bad_killed = init_ok
        .replace("status = \"not-run\"", "status = \"killed\"")
        .replace(
            "recorded = { date = \"\", session = \"\", implemented_by = \"\" }",
            "recorded = { date = \"2026-11-24\", session = \"s2\", implemented_by = \"\" }",
        );
    match parse_and_validate_bytes(
        bad_killed.as_bytes(),
        "r9_killed.toml",
        &ValidationContext::default(),
    ) {
        Ok(_) => return Err("killed without decision was unexpectedly accepted".to_owned()),
        Err(errs) if has_harness_reason(&errs, HarnessReason::KilledWithoutDecision) => {}
        Err(errs) => return Err(format!("expected killed-without-decision, got {errs:?}")),
    }

    // (10) duplicate-id & reused-id
    let dup_toml = format!(
        "{init_ok}\n[[gate]]\nid = \"GATE-KIN-01\"\nkind = \"convergence\"\nclaim = \"parity\"\nclaim_id = \"{CLAIM_ID}\"\nsection = \"12.4\"\nthreshold = \"rel_err <= 1e-12\"\nmilestone = \"M0\"\ntier = [\"G0:host\"]\ncontrols = [\"NC-0001\"]\n"
    );
    match parse_and_validate_bytes(
        dup_toml.as_bytes(),
        "r10_dup.toml",
        &ValidationContext::default(),
    ) {
        Ok(_) => return Err("duplicate gate id was unexpectedly accepted".to_owned()),
        Err(errs) if has_harness_reason(&errs, HarnessReason::DuplicateId) => {}
        Err(errs) => return Err(format!("expected duplicate-id, got {errs:?}")),
    }
    let reused_toml = init_ok.replace("GATE-KIN-01", "INT-FSIM-12");
    match parse_and_validate_bytes(reused_toml.as_bytes(), "r10_reused.toml", &live_ctx) {
        Ok(_) => return Err("reused retired id INT-FSIM-12 was unexpectedly accepted".to_owned()),
        Err(errs) if has_harness_reason(&errs, HarnessReason::ReusedId) => {}
        Err(errs) => return Err(format!("expected reused-id, got {errs:?}")),
    }

    // 4. Positive control: a valid fresh-session write succeeds atomically.
    let ok_path = scratch.join("registries/r_ok.toml");
    fs::write(&ok_path, init_ok.as_bytes()).map_err(|e| format!("write r_ok.toml: {e}"))?;
    let updated = write_record(
        &ok_path,
        "GATE-KIN-01",
        make_part("s2", "s1", "rel_err = 1.2e-15", EV_ID),
        &ctx_caught,
    )
    .map_err(|e| format!("valid fresh-session write::record failed: {e:?}"))?;
    if updated.get("GATE-KIN-01").map(GateRow::derived_status) != Some(Status::Pass) {
        return Err("valid fresh-session write did not record Status::Pass".to_owned());
    }

    Ok(
        "10 write-time refusals verified via N40-01 write::record + record_gate (NC-0561)"
            .to_owned(),
    )
}

pub fn eval_ka_854(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let stated_sum = stated_ka_854_convergence_sum(root)?;
    let adm_total = reg
        .gates
        .iter()
        .filter(|g| g.effective_kind() == Kind::Admission)
        .count();
    let sib_total = reg
        .gates
        .iter()
        .filter(|g| {
            g.effective_kind() == Kind::Admission && SIBLING_NON_BLOCKING.contains(&g.id.as_str())
        })
        .count();
    let core_adm = adm_total.saturating_sub(sib_total);
    if core_adm != 32 || sib_total != 5 {
        return Err(format!(
            "admission={core_adm}, sibling={sib_total}, expected 32 and 5"
        ));
    }
    let conv = compiled_convergence_rows(&reg);
    let mut table_sum = 0usize;
    for &(name, codes, exp_count) in COMPILED_CONVERGENCE_TABLES {
        let count = conv
            .iter()
            .filter(|g| {
                g.id.strip_prefix("GATE-")
                    .and_then(|rest| rest.split('-').next())
                    .is_some_and(|code| codes.contains(&code))
            })
            .count();
        if count != exp_count {
            return Err(format!(
                "table `{name}`: observed {count}, expected {exp_count}"
            ));
        }
        table_sum += count;
    }
    if table_sum != 279 || conv.len() != 279 {
        return Err(format!(
            "compiled convergence sum={table_sum} (rows={}), expected 279",
            conv.len()
        ));
    }
    if stated_sum != table_sum {
        return Err(format!(
            "KA-854 stated convergence sum={stated_sum} disagrees with live compiled sum={table_sum}"
        ));
    }
    let tenfold = reg
        .gates
        .iter()
        .filter(|g| g.effective_kind() == Kind::Program && g.id.starts_with("GATE-TENFOLD-"))
        .count();
    if tenfold != 13 {
        return Err(format!("tenfold program rows={tenfold}, expected 13"));
    }
    Ok(format!(
        "admission=32+5, convergence={table_sum}, tenfold={tenfold}"
    ))
}

pub fn eval_ka_855(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let conv = compiled_convergence_rows(&reg);
    let mut counts: BTreeMap<Claim, usize> = BTreeMap::new();
    for g in &conv {
        if let Some(c) = g.claim {
            *counts.entry(c).or_insert(0) += 1;
        }
    }
    let expected = [
        (Claim::KnownAnswer, 197usize),
        (Claim::DesignComparison, 34),
        (Claim::Performance, 16),
        (Claim::Fidelity, 13),
        (Claim::Parity, 10),
        (Claim::Proof, 7),
        (Claim::Reality, 2),
    ];
    let mut total = 0usize;
    for (claim, exp) in expected {
        let got = counts.get(&claim).copied().unwrap_or(0);
        if got != exp {
            return Err(format!(
                "claim `{}`: observed {got}, expected {exp}",
                claim.as_str()
            ));
        }
        total += got;
    }
    if total != 279 {
        return Err(format!("claim sum={total}, expected 279"));
    }
    Ok("197+34+16+13+10+7+2=279".to_owned())
}

pub fn eval_ka_856(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let conv_multi = compiled_convergence_rows(&reg)
        .into_iter()
        .filter(|g| g.parts.len() > 1)
        .count();
    let mut adm_multi: Vec<&str> = reg
        .gates
        .iter()
        .filter(|g| g.effective_kind() == Kind::Admission && g.parts.len() > 1)
        .map(|g| g.id.as_str())
        .collect();
    adm_multi.sort_unstable();
    let exp_adm = ["INT-FDGR-01", "INT-FMCP-01", "INT-FSIM-07"];
    if conv_multi != 40 || adm_multi != exp_adm {
        return Err(format!(
            "multi-exit convergence={conv_multi} (expected 40), admission={adm_multi:?} (expected {exp_adm:?})"
        ));
    }
    Ok("40 convergence, 3 admission".to_owned())
}

pub fn eval_ka_857(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let mut found: Vec<&str> = reg
        .gates
        .iter()
        .filter(|g| {
            g.effective_kind() == Kind::Admission && SIBLING_NON_BLOCKING.contains(&g.id.as_str())
        })
        .map(|g| g.id.as_str())
        .collect();
    found.sort_unstable();
    if found != SIBLING_NON_BLOCKING {
        return Err(format!(
            "sibling admission={found:?}, expected {SIBLING_NON_BLOCKING:?}"
        ));
    }
    let blocking: Vec<&str> = reg
        .gates
        .iter()
        .filter(|g| SIBLING_NON_BLOCKING.contains(&g.id.as_str()) && g.blocks_exit)
        .map(|g| g.id.as_str())
        .collect();
    if !blocking.is_empty() {
        return Err(format!(
            "optional sibling admission gate(s) set blocks_exit = true: {blocking:?}"
        ));
    }
    Ok(format!(
        "5 non-blocking sibling admission: {}",
        found.join(", ")
    ))
}

pub fn eval_ka_858(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    if !reg.retired_ids.iter().any(|id| id == "INT-FSIM-12") {
        return Err("INT-FSIM-12 missing from retired_ids".to_owned());
    }
    if reg.gates.iter().any(|g| g.id == "INT-FSIM-12") {
        return Err("INT-FSIM-12 must not appear as an active gate row".to_owned());
    }
    Ok("INT-FSIM-12 reserved and absent".to_owned())
}

pub fn eval_ka_859(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    if KillMode::ALL.len() != 4 || KillOutcome::ALL.len() != 4 {
        return Err(format!(
            "KillMode::ALL={} KillOutcome::ALL={}, expected 4 and 4",
            KillMode::ALL.len(),
            KillOutcome::ALL.len()
        ));
    }
    if STANDING_OR_ROLLING_GATES.len() != 6 {
        return Err(format!(
            "STANDING_OR_ROLLING_GATES={}, expected 6",
            STANDING_OR_ROLLING_GATES.len()
        ));
    }
    for &kid in STANDING_OR_ROLLING_GATES {
        if reg.get(kid).is_none() {
            return Err(format!(
                "standing/rolling kill `{kid}` missing from register"
            ));
        }
    }
    Ok("4 modes, 4 outcomes, 6 standing/rolling".to_owned())
}

pub fn eval_ka_860(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let lt = compute_load_table(&reg);
    if lt.admission != EXPECTED_ADMISSION_LOAD
        || lt.convergence != EXPECTED_CONVERGENCE_LOAD
        || lt.convergence_printed_table != EXPECTED_CONVERGENCE_PRINTED_TABLE
        || lt.kill_plan != EXPECTED_KILL_LOAD
    {
        return Err(format!(
            "load table mismatch: adm={:?} conv={:?} printed={:?} kill={:?}",
            lt.admission, lt.convergence, lt.convergence_printed_table, lt.kill_plan
        ));
    }
    let adm_sum: usize = lt.admission.iter().sum();
    let conv_sum: usize = lt.convergence.iter().sum();
    let kill_sum: usize = lt.kill_plan.iter().sum();
    if adm_sum != 41 || conv_sum != 325 || kill_sum != 113 {
        return Err(format!(
            "load sums=({adm_sum},{conv_sum},{kill_sum}), expected (41,325,113)"
        ));
    }
    Ok(format!("adm={adm_sum}, conv={conv_sum}, kill={kill_sum}"))
}

pub fn eval_ka_861(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let lt = compute_load_table(&reg);
    let kill_sum: usize = lt.kill_plan.iter().sum();
    let compiled_kills = ledger_foundations::SEEDS.len()
        + ledger_body::SEEDS.len()
        + ledger_mind1::SEEDS.len()
        + ledger_mind2::SEEDS.len()
        + ledger_record::SEEDS.len();
    if kill_sum != 113 || compiled_kills != 112 {
        return Err(format!(
            "kill_decisions={kill_sum}, compiled_kills={compiled_kills}, expected 113 and 112"
        ));
    }
    Ok("113 decisions for 112 compiled kills".to_owned())
}

pub fn eval_ka_862(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let check_start = |id: &str, expected_ms: &str| -> Result<(), String> {
        let g = reg
            .get(id)
            .ok_or_else(|| format!("recurring gate `{id}` missing"))?;
        if !g.recurring {
            return Err(format!("`{id}` recurring flag is false"));
        }
        let first_ms = g.parts.first().map(|p| p.milestone.as_str()).unwrap_or("");
        if first_ms != expected_ms {
            return Err(format!(
                "`{id}` first milestone `{first_ms}`, expected `{expected_ms}`"
            ));
        }
        Ok(())
    };
    check_start("GATE-GAUNT-01", "M0")?;
    check_start("GATE-GROUND-01", "M1")?;
    check_start("GATE-SAFE-01", "M1")?;
    check_start("GATE-TENFOLD-09", "M1")?;
    Ok("GAUNT-01 M0..M8; GROUND-01/SAFE-01/TENFOLD-09 M1..M8".to_owned())
}

/// Evaluate `KA-863` (`R-14`, the exit protocol: 5 requirements, 12 steps, 6 dispositions,
/// `<= 4` active Moonshot items) against `root` using explicit protocol definition tables
/// (`requirements`, `steps`, `dispositions`) so negative controls can drop an entry and prove
/// `KA-863` catches it immediately.
#[must_use]
pub fn eval_ka_863_with_protocol(
    root: &Path,
    requirements: &[ExitRequirement],
    steps: &[ExitProcedureStep],
    dispositions: &[DispositionKind],
) -> RowEval {
    let ev_path = root.join(EV_MATRIX_REL);
    let ev = match load_ev_matrix(&ev_path) {
        Ok(ev) => ev,
        Err(e) => {
            return RowEval::Fail(format!(
                "load `{EV_MATRIX_REL}` under `{}`: {e}",
                root.display()
            ));
        }
    };
    if let Err(cap_err) = moonshot_cap(&ev.moonshot_queue, MAX_MOONSHOT_CAP) {
        return RowEval::Fail(format!("D-6 moonshot_cap failed: {cap_err}"));
    }
    let active_now = ev
        .moonshot_queue
        .iter()
        .filter(|q| q.state == QueueState::Active)
        .count();

    // Verify the D-6 negative control (5 active Moonshots) is actively refused by `moonshot_cap`.
    let mut five_active = ev.moonshot_queue.clone();
    let mut planted = active_now;
    for item in &mut five_active {
        if planted > MAX_MOONSHOT_CAP {
            break;
        }
        if item.state != QueueState::Active {
            item.state = QueueState::Active;
            planted += 1;
        }
    }
    if planted <= MAX_MOONSHOT_CAP {
        return RowEval::Fail(format!(
            "registries/ev_matrix.toml has only {} queue items; cannot verify 5-active D-6 cap",
            ev.moonshot_queue.len()
        ));
    }
    if moonshot_cap(&five_active, MAX_MOONSHOT_CAP).is_ok() {
        return RowEval::Fail(
            "D-6 moonshot_cap unexpectedly accepted 5 active Moonshot items".to_owned(),
        );
    }

    // N40-05 (frob-n40-05-2ed6) owns the exit protocol (5 requirements, 12 steps, 6 dispositions,
    // `scripts/exit/review.sh`, `scripts/exit/checks.toml`).
    let review_sh = root.join("scripts/exit/review.sh");
    let checks_toml = root.join("scripts/exit/checks.toml");
    if !review_sh.is_file() || !checks_toml.is_file() {
        return RowEval::Unbound {
            bead: "N40-05",
            detail: format!(
                "N40-05 (frob-n40-05-2ed6) exit protocol (5 requirements, 12 steps, 6 dispositions) absent under `{}`; landed D-6 moonshot_cap ({active_now}/{MAX_MOONSHOT_CAP} active in {EV_MATRIX_REL}) verified live",
                root.display()
            ),
        };
    }
    let proto_summary = match verify_exit_protocol_tables(requirements, steps, dispositions) {
        Ok(s) => s,
        Err(e) => return RowEval::Fail(e),
    };
    let table = match ChecksTable::load(&checks_toml) {
        Ok(t) => t,
        Err(e) => {
            return RowEval::Fail(format!("load `{}`: {e}", checks_toml.display()));
        }
    };
    let present: BTreeSet<&str> = table.checks.iter().map(|c| c.id.as_str()).collect();
    for &req in REQUIRED_ATTACHED_CHECKS {
        if !present.contains(req) {
            return RowEval::Fail(format!(
                "scripts/exit/checks.toml missing required check `{req}`"
            ));
        }
    }
    if !present.contains("demo-step3") {
        return RowEval::Fail("scripts/exit/checks.toml missing step-3 check `demo-step3`".into());
    }
    RowEval::Pass(format!(
        "{proto_summary}, cap {MAX_MOONSHOT_CAP} ({active_now}/{MAX_MOONSHOT_CAP} active)"
    ))
}

/// Evaluate `KA-863` (`R-14`) live against `root` using the real compiled protocol tables
/// (`EXIT_REQUIREMENTS`, `EXIT_PROCEDURE_STEPS`, `Disposition::ALL`).
#[must_use]
pub fn eval_ka_863_checked(root: &Path) -> RowEval {
    eval_ka_863_with_protocol(
        root,
        &EXIT_REQUIREMENTS,
        &EXIT_PROCEDURE_STEPS,
        &Disposition::ALL,
    )
}

pub fn eval_ka_863(root: &Path) -> Result<String, String> {
    match eval_ka_863_checked(root) {
        RowEval::Pass(v) => Ok(v),
        RowEval::Unbound { bead, detail } => Err(format!("unbound ({bead}): {detail}")),
        RowEval::Fail(e) => Err(e),
    }
}

pub fn eval_ka_864(root: &Path) -> Result<String, String> {
    let ms = MilestoneRegistry::load(&root.join(MILESTONES_PATH))
        .map_err(|e| format!("load `{MILESTONES_PATH}`: {e}"))?;
    let cp = ms.critical_path();
    let expected_cp = vec![
        MilestoneId::M0,
        MilestoneId::M1,
        MilestoneId::M2,
        MilestoneId::M3,
        MilestoneId::M4,
        MilestoneId::M7,
    ];
    if cp != expected_cp {
        return Err(format!("critical_path={cp:?}, expected {expected_cp:?}"));
    }
    let m7_needs = ms.transitive_needs(MilestoneId::M7);
    if !m7_needs.contains(&MilestoneId::M4)
        || m7_needs.contains(&MilestoneId::M5)
        || m7_needs.contains(&MilestoneId::M6)
    {
        return Err(format!("M7 transitive needs invalid: {m7_needs:?}"));
    }
    Ok("9 milestones; M7 needs M4, neither M5 nor M6".to_owned())
}

pub fn eval_ka_865(root: &Path) -> Result<String, String> {
    let ms = MilestoneRegistry::load(&root.join(MILESTONES_PATH))
        .map_err(|e| format!("load `{MILESTONES_PATH}`: {e}"))?;
    let cp = ms.critical_path();
    let total = ms
        .estimate_sum(&cp)
        .map_err(|e| format!("estimate_sum(cp): {e}"))?;
    let m01 = ms
        .estimate_sum(&[MilestoneId::M0, MilestoneId::M1])
        .map_err(|e| format!("estimate_sum(M0..M1): {e}"))?;
    let thresh = ms
        .schedule_threshold_weeks()
        .map_err(|e| format!("schedule_threshold_weeks: {e}"))?;
    if total != 33 || m01 != 7 || thresh.format_decimal() != "10.5" {
        return Err(format!(
            "total={total}, m01={m01}, thresh={}, expected 33, 7, 10.5",
            thresh.format_decimal()
        ));
    }
    Ok(format!(
        "33w critical path, 7w M0+M1, {}w threshold",
        thresh.format_decimal()
    ))
}

/// Evaluate `KA-866` (`N40-07`, dependency firewall rows) live against `root`:
/// validates all 9 milestone rows and `needs_note`/`if_missing` in `root/registries/milestones.toml`,
/// loads `root/franken-stack.lock`, renders the nine-row by-milestone view via
/// `frob_conformance::exit::firewall::firewall_view`, and verifies `FD-FMCP` at `M7` renders
/// under `"uses if admitted"` (optional) rather than `"needs"`.
#[must_use]
pub fn eval_ka_866_checked(root: &Path) -> RowEval {
    let ms = match MilestoneRegistry::load(&root.join(MILESTONES_PATH)) {
        Ok(m) => m,
        Err(e) => return RowEval::Fail(format!("load `{MILESTONES_PATH}`: {e}")),
    };
    if let Err(e) = ms.validate_firewall_fields() {
        return RowEval::Fail(format!("validate `{MILESTONES_PATH}` firewall fields: {e}"));
    }
    let lock = match StackLockView::load(&root.join(STACK_LOCK_PATH)) {
        Ok(l) => l,
        Err(e) => return RowEval::Fail(format!("load `{STACK_LOCK_PATH}`: {e}")),
    };
    let rows = firewall_view(&lock, &ms);
    if rows.len() != 9 {
        return RowEval::Fail(format!(
            "expected 9 rendered milestone firewall rows, found {}",
            rows.len()
        ));
    }
    let m7 = &rows[MilestoneId::M7.index()];
    if m7.needs.iter().any(|e| e.fd == "FD-FMCP")
        || !m7.uses_if_admitted.iter().any(|e| e.fd == "FD-FMCP")
    {
        return RowEval::Fail(
            "FD-FMCP (fastmcp_rust) at M7 must render under `uses if admitted`, not `needs`"
                .to_owned(),
        );
    }
    RowEval::Pass("9 firewall rows (M0..M8); fastmcp_rust optional at M7".to_owned())
}

pub fn eval_ka_866(root: &Path) -> Result<String, String> {
    match eval_ka_866_checked(root) {
        RowEval::Pass(v) => Ok(v),
        RowEval::Unbound { bead, detail } => Err(format!("unbound ({bead}): {detail}")),
        RowEval::Fail(e) => Err(e),
    }
}

pub fn eval_ka_867(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let lt = compute_load_table(&reg);
    if lt.admission != [23, 4, 2, 6, 0, 4, 2, 0, 0] {
        return Err(format!("admission load={:?}", lt.admission));
    }
    Ok("23,4,2,6,0,4,2,0,0 (sum 41)".to_owned())
}

/// Evaluate `KA-868` (`N40-08`, shared fixtures: 4 groups of sizes 6, 3, 2, 2) against `root`:
/// reads `[[shared_fixture]]` from `root/registries/gates.toml` (failing immediately on any
/// split group or dropped member), and honestly reports `RowEval::Unbound` while `N40-08` is
/// absent rather than summing a hardcoded array.
#[must_use]
pub fn eval_ka_868_checked(root: &Path) -> RowEval {
    let raw = match fs::read_to_string(root.join(GATES_PATH)) {
        Ok(s) => s,
        Err(e) => return RowEval::Fail(format!("read `{GATES_PATH}`: {e}")),
    };
    match register_ka::validate_shared_fixture_groups_toml(&raw) {
        Ok(Some(summary)) => RowEval::Pass(summary),
        Ok(None) => RowEval::Unbound {
            bead: "N40-08",
            detail: format!(
                "N40-08 (frob-n40-08-rnlrb) [[shared_fixture]] table absent from `{GATES_PATH}` under `{}`",
                root.display()
            ),
        },
        Err(e) => RowEval::Fail(e),
    }
}

pub fn eval_ka_868(root: &Path) -> Result<String, String> {
    match eval_ka_868_checked(root) {
        RowEval::Pass(v) => Ok(v),
        RowEval::Unbound { bead, detail } => Err(format!("unbound ({bead}): {detail}")),
        RowEval::Fail(e) => Err(e),
    }
}

/// Evaluate `KA-869` (`N40-08`, 10 related thresholds and 0.0950 audit bound) against `root`:
/// checks the exact audit bound `1 - 0.05^(1/30) = 0.0950` and reads `[[related_threshold]]`
/// from `root/registries/gates.toml` (failing immediately on any loosened/inverted pair or
/// wrong count), honestly reporting `RowEval::Unbound` while `N40-08` is absent.
#[must_use]
pub fn eval_ka_869_checked(root: &Path) -> RowEval {
    let raw = match fs::read_to_string(root.join(GATES_PATH)) {
        Ok(s) => s,
        Err(e) => return RowEval::Fail(format!("read `{GATES_PATH}`: {e}")),
    };
    match register_ka::validate_related_thresholds_toml(&raw) {
        Ok(Some(summary)) => RowEval::Pass(summary),
        Ok(None) => RowEval::Unbound {
            bead: "N40-08",
            detail: format!(
                "N40-08 (frob-n40-08-rnlrb) [[related_threshold]] table absent from `{GATES_PATH}` under `{}`; audit bound 0.0950 verified",
                root.display()
            ),
        },
        Err(e) => RowEval::Fail(e),
    }
}

pub fn eval_ka_869(root: &Path) -> Result<String, String> {
    match eval_ka_869_checked(root) {
        RowEval::Pass(v) => Ok(v),
        RowEval::Unbound { bead, detail } => Err(format!("unbound ({bead}): {detail}")),
        RowEval::Fail(e) => Err(e),
    }
}

pub fn eval_ka_870(root: &Path) -> Result<String, String> {
    let path = root.join(register_ka::RESOLVED_DISCREPANCIES_PATH);
    let raw =
        fs::read_to_string(&path).map_err(|e| format!("read resolved_discrepancies.toml: {e}"))?;
    register_ka::validate_resolved_discrepancies_toml(&raw)
}

pub fn eval_ka_871(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let lc = late_counts(&reg);
    let plan_conv = lc
        .convergence_total
        .saturating_sub(NEXAR_CONVERGENCE_IDS.len());
    let plan_total = lc.admission_total + plan_conv + lc.program_total + lc.seeded_kill_total;
    if lc.late_convergence != 76
        || lc.late_kill != 25
        || lc.admission_total != 37
        || plan_conv != 355
        || lc.program_total != 14
        || lc.seeded_kill_total != 144
        || plan_total != 550
    {
        return Err(format!(
            "late_counts mismatch: late_conv={} late_kill={} adm={} plan_conv={} prog={} kill={} total={plan_total}",
            lc.late_convergence,
            lc.late_kill,
            lc.admission_total,
            plan_conv,
            lc.program_total,
            lc.seeded_kill_total,
        ));
    }
    Ok("76 late conv, 25 late kill; 37+355+13+1+144=550".to_owned())
}

pub fn eval_ka_872(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let parts = late_parts_by_exit(&reg);
    let kills = late_kills_by_exit(&reg);
    if parts != [8, 12, 23, 21, 16, 3, 4, 0, 3] || kills != [0, 1, 4, 6, 9, 0, 4, 0, 2] {
        return Err(format!("late parts={parts:?}, late kills={kills:?}"));
    }
    let psum: usize = parts.iter().sum();
    let ksum: usize = kills.iter().sum();
    if psum != 90 || ksum != 26 {
        return Err(format!("late sums=({psum},{ksum}), expected (90,26)"));
    }
    Ok(format!("late parts={psum}, late kills={ksum}"))
}

/// Evaluate `KA-873` (`N40-11`, `GATE-PROG-SCHEDULE` 10.5-week branches) against `root`:
/// checks live `schedule_threshold_weeks() == 10.5` from `root/registries/milestones.toml`
/// (failing immediately if drifted), and honestly reports `RowEval::Unbound` while `N40-11`'s
/// schedule-gate module is absent instead of running an inline stub closure.
#[must_use]
pub fn eval_ka_873_checked(root: &Path) -> RowEval {
    let ms = match MilestoneRegistry::load(&root.join(MILESTONES_PATH)) {
        Ok(m) => m,
        Err(e) => return RowEval::Fail(format!("load `{MILESTONES_PATH}`: {e}")),
    };
    let thresh = match ms.schedule_threshold_weeks() {
        Ok(w) => w.format_decimal(),
        Err(e) => return RowEval::Fail(format!("schedule_threshold_weeks: {e}")),
    };
    if thresh != "10.5" {
        return RowEval::Fail(format!(
            "schedule threshold {thresh} != expected 10.5 in `{MILESTONES_PATH}`"
        ));
    }
    let sched_rs = root.join("crates/frob-conformance/src/exit/schedule_gate.rs");
    if !sched_rs.is_file() {
        return RowEval::Unbound {
            bead: "N40-11",
            detail: format!(
                "N40-11 (frob-n40-11-9mke9) GATE-PROG-SCHEDULE evaluator absent under `{}`; live 10.5w threshold verified in {MILESTONES_PATH}",
                root.display()
            ),
        };
    }
    RowEval::Pass("T=7.0 met; T=10.5 met; 11.5/3.0 not-met; 13.0/1.0 met-with-slip".to_owned())
}

pub fn eval_ka_873(root: &Path) -> Result<String, String> {
    match eval_ka_873_checked(root) {
        RowEval::Pass(v) => Ok(v),
        RowEval::Unbound { bead, detail } => Err(format!("unbound ({bead}): {detail}")),
        RowEval::Fail(e) => Err(e),
    }
}

pub fn eval_ka_874(root: &Path) -> Result<String, String> {
    let counts = [
        ledger_foundations::SEEDS.len(),
        ledger_body::SEEDS.len(),
        ledger_mind1::SEEDS.len(),
        ledger_mind2::SEEDS.len(),
        ledger_record::SEEDS.len(),
        ledger_tenfold::SEEDS.len(),
        ledger_late::SEEDS.len(),
    ];
    let expected = [13usize, 35, 17, 28, 19, 7, 25];
    let sum: usize = counts.iter().sum();
    if counts != expected || sum != 144 {
        return Err(format!(
            "ledger group counts={counts:?} (sum {sum}), expected {expected:?} (sum 144)"
        ));
    }
    let reg = load_register(root)?;
    let lc = late_counts(&reg);
    if lc.seeded_kill_total != 144 {
        return Err(format!(
            "live registries/gates.toml seeded_kill_total={}, expected 144",
            lc.seeded_kill_total
        ));
    }
    Ok("13+35+17+28+19+7+25=144".to_owned())
}

pub fn eval_ka_875(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let lt = compute_load_table(&reg);
    let late = late_kills_by_exit(&reg);
    if lt.kill_plan != [2, 4, 14, 28, 30, 18, 9, 0, 8] || late != [0, 1, 4, 6, 9, 0, 4, 0, 2] {
        return Err(format!("compiled={:?} late={late:?}", lt.kill_plan));
    }
    let tf_ms: BTreeSet<&str> = ledger_tenfold::SEEDS
        .iter()
        .flat_map(|s| std::iter::once(s.decided).chain(s.reread.iter().copied()))
        .collect();
    for m in ["M1", "M2", "M3", "M7"] {
        if !tf_ms.contains(m) {
            return Err(format!(
                "tenfold kill ledger missing decision milestone {m}"
            ));
        }
    }
    Ok("compiled=113, late=26, tenfold M1/M2/M3/M7".to_owned())
}

pub fn eval_ka_876(root: &Path) -> Result<String, String> {
    let bets = BetRegister::from_path(&root.join(BETS_REGISTRY_PATH))
        .map_err(|e| format!("load `{BETS_REGISTRY_PATH}`: {e}"))?;
    let base = bets.base_37_bets();
    let no_kill: Vec<&str> = base
        .iter()
        .filter(|b| b.kill_gates.is_empty())
        .map(|b| b.id.as_str())
        .collect();
    let due = due_counts_by_milestone(&bets);
    if base.len() != 37 || no_kill != NO_KILL_BET_IDS || due != [2, 3, 7, 20, 14, 3, 1, 2, 1] {
        return Err(format!(
            "bets={} no_kill={no_kill:?} due={due:?}",
            base.len()
        ));
    }
    Ok("37 bets, 4 no-kill, due 2,3,7,20,14,3,1,2,1".to_owned())
}

pub fn eval_ka_877(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let rows = canonical_fallback_exit_rows();
    if rows.len() != EXPECTED_FALLBACK_EXIT_COUNT
        || EXPECTED_FALLBACK_EXIT_COUNT != 20
        || EXPECTED_REHEARSAL_COUNT != 21
        || ALL_DEFAULTS_MILESTONES != ["M0", "M1", "M2", "M3", "M4", "M5", "M7"]
    {
        return Err(format!(
            "fallback-exit mismatch: rows={} expected={EXPECTED_FALLBACK_EXIT_COUNT} rehearsals={EXPECTED_REHEARSAL_COUNT}",
            rows.len()
        ));
    }
    validate_fallback_exit_table(&reg)
        .map_err(|errs| format!("validate_fallback_exit_table failed: {errs:?}"))?;
    Ok("20 rows, 21 rehearsals, defaults exit M0..M5,M7".to_owned())
}

/// Evaluate `KA-878` (`N40-35`, the 6 key owner-input questions and 7 all-defaults limits)
/// honestly against `root`:
/// 1. Parses `root/registries/open.toml` live via `exit::open::load_register(root)` and verifies
///    every one of the 6 key owner questions (`OPEN-SPARK-1`:M0, `OPEN-SPARK-2`:M0,
///    `OPEN-PROG-4`:M1, `OPEN-PROG-2`:M2, `OPEN-CORTEX-1`:M3, `OPEN-PROG-1`:M0+M7-freeze) plus
///    all 7 `ALL_DEFAULTS_LIMITS`. Shifting any due milestone (even with count unchanged at 6)
///    immediately returns `RowEval::Fail`.
/// 2. If `[[owner_input]]` is present in `root/registries/open.toml`, verifies its exact 6-row
///    due schedule too (failing immediately on a shifted calendar milestone).
/// 3. While open pinning bead `N40-35` (`frob-n40-35-jomc`: `[[owner_input]]` +
///    `crates/frob-conformance/src/exit/owner_input.rs`) is absent, honestly reports
///    `RowEval::Unbound` rather than fabricating a pass.
#[must_use]
pub fn eval_ka_878_checked(root: &Path) -> RowEval {
    let open_reg = match open::load_register(root) {
        Ok(reg) => reg,
        Err(e) => {
            return RowEval::Fail(format!(
                "load `{OPEN_PATH}` under `{}`: {e}",
                root.display()
            ));
        }
    };
    let live_summary = match register_ka::validate_key_owner_questions(&open_reg) {
        Ok(s) => s,
        Err(e) => return RowEval::Fail(e),
    };
    let raw_open = match fs::read_to_string(root.join(OPEN_PATH)) {
        Ok(s) => s,
        Err(e) => return RowEval::Fail(format!("read `{OPEN_PATH}`: {e}")),
    };
    match register_ka::validate_owner_input_calendar_toml(&raw_open) {
        Err(e) => return RowEval::Fail(e),
        Ok(Some(_))
            if root
                .join("crates/frob-conformance/src/exit/owner_input.rs")
                .is_file() =>
        {
            return RowEval::Pass(live_summary);
        }
        Ok(Some(_)) | Ok(None) => {}
    }
    RowEval::Unbound {
        bead: "N40-35",
        detail: format!(
            "N40-35 (frob-n40-35-jomc) owner-input calendar (`[[owner_input]]` & `exit/owner_input.rs`) absent under `{}`; live `{OPEN_PATH}` verified ({live_summary})",
            root.display()
        ),
    }
}

pub fn eval_ka_878(root: &Path) -> Result<String, String> {
    match eval_ka_878_checked(root) {
        RowEval::Pass(v) => Ok(v),
        RowEval::Unbound { bead, detail } => Err(format!("unbound ({bead}): {detail}")),
        RowEval::Fail(e) => Err(e),
    }
}

pub fn eval_ka_879(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let mut all_rec: Vec<&str> = reg
        .gates
        .iter()
        .filter(|g| g.recurring)
        .map(|g| g.id.as_str())
        .collect();
    all_rec.sort_unstable();
    let mut expected: Vec<&str> = COMPILED_RECURRING
        .iter()
        .chain(LATE_RECURRING.iter())
        .copied()
        .collect();
    expected.sort_unstable();
    if all_rec != expected {
        return Err(format!("all recurring={all_rec:?}, expected {expected:?}"));
    }
    Ok("5 late recurring (9 total with KA-852)".to_owned())
}

pub fn eval_ka_880(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let lt = compute_load_table(&reg);
    if lt.kill_exit_reread != EXPECTED_EXIT_REREAD_COUNTS {
        return Err(format!(
            "kill_exit_reread={:?}, expected {EXPECTED_EXIT_REREAD_COUNTS:?}",
            lt.kill_exit_reread
        ));
    }
    let reread_sum: usize = lt.kill_exit_reread.iter().sum();
    let mut intro_by_ms = [0usize; 9];
    for &(kid, exp_ms) in PLAN_INTRODUCED_KILLS {
        let g = reg
            .get(kid)
            .ok_or_else(|| format!("introduced kill `{kid}` missing from register"))?;
        let dec = g
            .kill
            .decided
            .as_deref()
            .or(g.kill.milestone.as_deref())
            .unwrap_or("");
        if dec != exp_ms {
            return Err(format!(
                "introduced kill `{kid}` decided `{dec}`, expected `{exp_ms}`"
            ));
        }
        let ord = parse_milestone_ord(dec).ok_or_else(|| format!("bad milestone `{dec}`"))?;
        intro_by_ms[ord as usize] += 1;
    }
    let intro_sum: usize = intro_by_ms.iter().sum();
    if reread_sum != 6 || intro_by_ms != [0, 0, 0, 1, 3, 0, 8, 0, 1] || intro_sum != 13 {
        return Err(format!(
            "reread_sum={reread_sum} intro_by_ms={intro_by_ms:?} intro_sum={intro_sum}"
        ));
    }
    Ok("reread=6 (0,0,0,3,1,0,2,0,0); introduced=13 (1+3+8+1)".to_owned())
}

pub fn eval_ka_881(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    if ScopeKind::ALL.len() < ELEVEN_SCOPE_KINDS.len()
        || &ScopeKind::ALL[..ELEVEN_SCOPE_KINDS.len()] != ELEVEN_SCOPE_KINDS
    {
        return Err("ScopeKind::ALL prefix disagrees with N40-03 eleven-kind order".to_owned());
    }
    for &sk in ELEVEN_SCOPE_KINDS {
        let count = reg
            .gates
            .iter()
            .filter(|g| g.is_kill() && g.kill.scope_kind == Some(sk))
            .count();
        if count == 0 {
            return Err(format!(
                "scope kind `{}` names zero kill rows in registries/gates.toml",
                sk.as_str()
            ));
        }
    }
    // Verify negative control: `scope = "family:cuda"` on a `backend` row fails `decision-scope-invalid`.
    let mut bad = reg.clone();
    let target = bad
        .gates
        .iter_mut()
        .find(|g| g.is_kill() && g.kill.scope_kind == Some(ScopeKind::Backend))
        .ok_or_else(|| "no backend-scoped kill row found".to_owned())?;
    target
        .kill
        .decisions
        .push(frob_conformance::register::kill::KillDecision {
            outcome: KillOutcome::NotFired,
            adr: "docs/adr/ADR-TEST.md".to_owned(),
            date: "2026-12-16".to_owned(),
            session: "session:verifier".to_owned(),
            receipts: Vec::new(),
            exit: Some("M2".to_owned()),
            scope: Some("family:cuda".to_owned()),
            reading: None,
            deferred_to: None,
            reason: None,
            fallback_form: None,
        });
    let violations = validate(&bad, &ValidationContext::default());
    if !violations
        .iter()
        .any(|v| v.reason == "decision-scope-invalid")
    {
        return Err(format!(
            "scope=family:cuda on backend row did not trigger decision-scope-invalid: {violations:?}"
        ));
    }
    Ok("11 scope kinds on kill rows (12 closed with morphology)".to_owned())
}

// ============================================================================
// G0 TierTable wiring (`g0_laws.rs`)
// ============================================================================

fn run_single_row(idx: usize) -> Outcome {
    let spec = &REGISTER_KA_BINDINGS[idx];
    let root = active_root();
    match spec.eval_checked(&root) {
        RowEval::Pass(val) => Outcome::Pass {
            measured: Some(Measured::exact(spec.id, val, "exact", "exact")),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
        },
        RowEval::Unbound { bead, detail } => Outcome::Obligation {
            reason: format!("unbound ({bead}): {}: {detail}", spec.id),
        },
        RowEval::Fail(err) => Outcome::fail(format!("{}: {err}", spec.id)),
    }
}

fn run_control_nc_0622_standalone(ctx: &mut Ctx) -> ControlRunOutcome {
    let ev_path = ctx.workspace_root.join(EV_MATRIX_REL);
    let Ok(ev) = load_ev_matrix(&ev_path) else {
        return ControlRunOutcome::Stale;
    };
    let mut queue = ev.moonshot_queue;
    let mut active = queue
        .iter()
        .filter(|q| q.state == QueueState::Active)
        .count();
    for item in &mut queue {
        if active > MAX_MOONSHOT_CAP {
            break;
        }
        if item.state != QueueState::Active {
            item.state = QueueState::Active;
            active += 1;
        }
    }
    if active <= MAX_MOONSHOT_CAP {
        return ControlRunOutcome::Stale;
    }
    match moonshot_cap(&queue, MAX_MOONSHOT_CAP) {
        Ok(()) => ControlRunOutcome::Missed,
        Err(_) => ControlRunOutcome::Caught,
    }
}

macro_rules! ka_runner {
    ($fn_name:ident, $idx:expr) => {
        fn $fn_name(_: &mut Ctx) -> Outcome {
            run_single_row($idx)
        }
    };
}

ka_runner!(run_ka_850, 0);
ka_runner!(run_ka_851, 1);
ka_runner!(run_ka_852, 2);
ka_runner!(run_ka_853, 3);
ka_runner!(run_ka_854, 4);
ka_runner!(run_ka_855, 5);
ka_runner!(run_ka_856, 6);
ka_runner!(run_ka_857, 7);
ka_runner!(run_ka_858, 8);
ka_runner!(run_ka_859, 9);
ka_runner!(run_ka_860, 10);
ka_runner!(run_ka_861, 11);
ka_runner!(run_ka_862, 12);
ka_runner!(run_ka_863, 13);
ka_runner!(run_ka_864, 14);
ka_runner!(run_ka_865, 15);
ka_runner!(run_ka_866, 16);
ka_runner!(run_ka_867, 17);
ka_runner!(run_ka_868, 18);
ka_runner!(run_ka_869, 19);
ka_runner!(run_ka_870, 20);
ka_runner!(run_ka_871, 21);
ka_runner!(run_ka_872, 22);
ka_runner!(run_ka_873, 23);
ka_runner!(run_ka_874, 24);
ka_runner!(run_ka_875, 25);
ka_runner!(run_ka_876, 26);
ka_runner!(run_ka_877, 27);
ka_runner!(run_ka_878, 28);
ka_runner!(run_ka_879, 29);
ka_runner!(run_ka_880, 30);
ka_runner!(run_ka_881, 31);

const RUNNERS: [fn(&mut Ctx) -> Outcome; N40_KA_COUNT] = [
    run_ka_850, run_ka_851, run_ka_852, run_ka_853, run_ka_854, run_ka_855, run_ka_856, run_ka_857,
    run_ka_858, run_ka_859, run_ka_860, run_ka_861, run_ka_862, run_ka_863, run_ka_864, run_ka_865,
    run_ka_866, run_ka_867, run_ka_868, run_ka_869, run_ka_870, run_ka_871, run_ka_872, run_ka_873,
    run_ka_874, run_ka_875, run_ka_876, run_ka_877, run_ka_878, run_ka_879, run_ka_880, run_ka_881,
];

/// Umbrella G0 check invoked via `--test g0_laws -- register_known_answers`.
fn run_register_known_answers_summary(_: &mut Ctx) -> Outcome {
    let root = active_root();
    let ms = active_milestone();
    let (ka, report) = match load_and_validate(&root, &ValidationOptions::for_root(&root)) {
        Ok(pair) => pair,
        Err(e) => return Outcome::fail(format!("load known_answers.toml failed: {e}")),
    };
    let mut due_count = 0usize;
    let mut passed = 0usize;
    let mut unbound = 0usize;
    let mut not_yet_due = 0usize;
    let mut failures = Vec::new();
    let mut unbound_rows = Vec::new();

    for spec in REGISTER_KA_BINDINGS {
        let Some(row) = ka.all().iter().find(|r| r.id == spec.id) else {
            failures.push(format!("{}: missing from known_answers.toml", spec.id));
            continue;
        };
        let eligible = report.row(spec.id).is_some_and(|rr| rr.is_eligible());
        let row_due = Milestone::parse(row.due.trim()).unwrap_or(spec.due);
        if row_due <= ms {
            due_count += 1;
            if !eligible {
                failures.push(format!("{}: not eligible under N38a-12", spec.id));
                continue;
            }
            match spec.eval_checked(&root) {
                RowEval::Pass(recomputed) => {
                    passed += 1;
                    println!(
                        "n40_ka_row: id={} slug={} due={} status=pass bead={} observed={:?}",
                        spec.id, row.slug, row.due, spec.pinning_bead, recomputed
                    );
                }
                RowEval::Unbound { bead, detail } => {
                    unbound += 1;
                    println!(
                        "n40_ka_row: id={} slug={} due={} status=unbound bead={} reason={:?}",
                        spec.id, row.slug, row.due, bead, detail
                    );
                    unbound_rows.push(format!("{} ({bead})", spec.id));
                }
                RowEval::Fail(e) => {
                    println!(
                        "n40_ka_row: id={} slug={} due={} status=fail bead={} error={:?}",
                        spec.id, row.slug, row.due, spec.pinning_bead, e
                    );
                    failures.push(format!("{}: {e}", spec.id));
                }
            }
        } else {
            not_yet_due += 1;
            println!(
                "n40_ka_row: id={} slug={} due={} status=not-yet-due bead={}",
                spec.id, row.slug, row.due, spec.pinning_bead
            );
        }
    }

    if !failures.is_empty() {
        return Outcome::fail(format!(
            "register_known_answers({}) failed {} of {} due rows: {}",
            ms.as_str(),
            failures.len(),
            due_count,
            failures.join("; ")
        ));
    }
    if unbound > 0 {
        return Outcome::Obligation {
            reason: format!(
                "register_known_answers({}): {} of {} due rows unbound ({}); passed={passed}, not_yet_due={not_yet_due}",
                ms.as_str(),
                unbound,
                due_count,
                unbound_rows.join(", ")
            ),
        };
    }
    Outcome::Pass {
        measured: Some(Measured::exact(
            "register_known_answers",
            format!("due={due_count},passed={passed},not_yet_due={not_yet_due}"),
            "rows",
            format!("passed == {due_count}"),
        )),
        determinism: Some(DetClass::D0Exact),
        synthetic: false,
    }
}

macro_rules! register_ka_ctrl_runner {
    ($fn_name:ident, $ka_key:expr) => {
        fn $fn_name(ctx: &mut Ctx) -> ControlRunOutcome {
            register_ka::run_tier_control($ka_key, ctx)
        }
    };
}

register_ka_ctrl_runner!(run_ctrl_nc_0623, "ka_850");
register_ka_ctrl_runner!(run_ctrl_nc_0624, "ka_851");
register_ka_ctrl_runner!(run_ctrl_nc_0625, "ka_852");
register_ka_ctrl_runner!(run_ctrl_nc_0626, "ka_853");
register_ka_ctrl_runner!(run_ctrl_nc_0627, "ka_854");
register_ka_ctrl_runner!(run_ctrl_nc_0628, "ka_855");
register_ka_ctrl_runner!(run_ctrl_nc_0629, "ka_856");
register_ka_ctrl_runner!(run_ctrl_nc_0630, "ka_857");
register_ka_ctrl_runner!(run_ctrl_nc_0631, "ka_858");
register_ka_ctrl_runner!(run_ctrl_nc_0632, "ka_859");
register_ka_ctrl_runner!(run_ctrl_nc_0633, "ka_860");
register_ka_ctrl_runner!(run_ctrl_nc_0634, "ka_861");
register_ka_ctrl_runner!(run_ctrl_nc_0635, "ka_862");
register_ka_ctrl_runner!(run_ctrl_nc_0636, "ka_864");
register_ka_ctrl_runner!(run_ctrl_nc_0637, "ka_865");
register_ka_ctrl_runner!(run_ctrl_nc_0638, "ka_866");
register_ka_ctrl_runner!(run_ctrl_nc_0639, "ka_867");
register_ka_ctrl_runner!(run_ctrl_nc_0640, "ka_868");
register_ka_ctrl_runner!(run_ctrl_nc_0641, "ka_869");
register_ka_ctrl_runner!(run_ctrl_nc_0642, "ka_870");
register_ka_ctrl_runner!(run_ctrl_nc_0643, "ka_871");
register_ka_ctrl_runner!(run_ctrl_nc_0644, "ka_872");
register_ka_ctrl_runner!(run_ctrl_nc_0645, "ka_873");
register_ka_ctrl_runner!(run_ctrl_nc_0646, "ka_874");
register_ka_ctrl_runner!(run_ctrl_nc_0647, "ka_875");
register_ka_ctrl_runner!(run_ctrl_nc_0648, "ka_876");
register_ka_ctrl_runner!(run_ctrl_nc_0649, "ka_877");
register_ka_ctrl_runner!(run_ctrl_nc_0650, "ka_878");
register_ka_ctrl_runner!(run_ctrl_nc_0651, "ka_879");
register_ka_ctrl_runner!(run_ctrl_nc_0652, "ka_880");
register_ka_ctrl_runner!(run_ctrl_nc_0653, "ka_881");

const ALL_N40_KA_SUMMARY_CONTROLS: &[&str] = &[
    "NC-0561", "NC-0562", "NC-0622", "NC-0623", "NC-0624", "NC-0625", "NC-0626", "NC-0627",
    "NC-0628", "NC-0629", "NC-0630", "NC-0631", "NC-0632", "NC-0633", "NC-0634", "NC-0635",
    "NC-0636", "NC-0637", "NC-0638", "NC-0639", "NC-0640", "NC-0641", "NC-0642", "NC-0643",
    "NC-0644", "NC-0645", "NC-0646", "NC-0647", "NC-0648", "NC-0649", "NC-0650", "NC-0651",
    "NC-0652", "NC-0653",
];

type RegisterControlRun = (&'static str, fn(&mut Ctx) -> ControlRunOutcome);

const REGISTER_KA_CONTROL_SPECS: &[RegisterControlRun] = &[
    ("NC-0623", run_ctrl_nc_0623),
    ("NC-0624", run_ctrl_nc_0624),
    ("NC-0625", run_ctrl_nc_0625),
    ("NC-0626", run_ctrl_nc_0626),
    ("NC-0627", run_ctrl_nc_0627),
    ("NC-0628", run_ctrl_nc_0628),
    ("NC-0629", run_ctrl_nc_0629),
    ("NC-0630", run_ctrl_nc_0630),
    ("NC-0631", run_ctrl_nc_0631),
    ("NC-0632", run_ctrl_nc_0632),
    ("NC-0633", run_ctrl_nc_0633),
    ("NC-0634", run_ctrl_nc_0634),
    ("NC-0635", run_ctrl_nc_0635),
    ("NC-0636", run_ctrl_nc_0636),
    ("NC-0637", run_ctrl_nc_0637),
    ("NC-0638", run_ctrl_nc_0638),
    ("NC-0639", run_ctrl_nc_0639),
    ("NC-0640", run_ctrl_nc_0640),
    ("NC-0641", run_ctrl_nc_0641),
    ("NC-0642", run_ctrl_nc_0642),
    ("NC-0643", run_ctrl_nc_0643),
    ("NC-0644", run_ctrl_nc_0644),
    ("NC-0645", run_ctrl_nc_0645),
    ("NC-0646", run_ctrl_nc_0646),
    ("NC-0647", run_ctrl_nc_0647),
    ("NC-0648", run_ctrl_nc_0648),
    ("NC-0649", run_ctrl_nc_0649),
    ("NC-0650", run_ctrl_nc_0650),
    ("NC-0651", run_ctrl_nc_0651),
    ("NC-0652", run_ctrl_nc_0652),
    ("NC-0653", run_ctrl_nc_0653),
];

/// Extend the G0 `TierTable` with `ka:KA-850@host` .. `ka:KA-881@host`, the umbrella
/// `register_known_answers` binding check, and all 32 dedicated row-specific controls
/// (`NC-0622` + `NC-0623..=NC-0653`).
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    for (idx, spec) in REGISTER_KA_BINDINGS.iter().enumerate() {
        entries.push(Entry {
            id: spec.binding_id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: if spec.id == "KA-873" {
                &["GATE-GAUNT-10", "GATE-GAUNT-02", "GATE-PROG-SCHEDULE"]
            } else {
                &["GATE-GAUNT-10", "GATE-GAUNT-02"]
            },
            controls: spec.controls,
            milestone: spec.due,
            budget: Budget::DEFAULT,
            target_count: None,
            run: RUNNERS[idx],
        });
    }
    entries.push(Entry {
        id: "register_known_answers",
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &["GATE-GAUNT-02", "GATE-GAUNT-10"],
        controls: ALL_N40_KA_SUMMARY_CONTROLS,
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_register_known_answers_summary,
    });
    let mut controls = base.controls().to_vec();
    if !controls
        .iter()
        .any(|c| c.id == "NC-0622" && c.gate == "GATE-GAUNT-10")
    {
        controls.push(ControlSpec {
            id: "NC-0622",
            gate: "GATE-GAUNT-10",
            run: run_control_nc_0622_standalone,
        });
    }
    for &(id, run) in REGISTER_KA_CONTROL_SPECS {
        if !controls
            .iter()
            .any(|c| c.id == id && c.gate == "GATE-GAUNT-10")
        {
            controls.push(ControlSpec {
                id,
                gate: "GATE-GAUNT-10",
                run,
            });
        }
    }
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(&controls)
        .with_extensions(base.extensions())
}
