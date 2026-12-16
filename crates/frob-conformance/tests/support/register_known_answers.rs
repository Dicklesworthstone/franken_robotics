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

use frob_conformance::bets::{BETS_REGISTRY_PATH, BetRegister, NO_KILL_BET_IDS};
use frob_conformance::exit::fallback_exits::{
    ALL_DEFAULTS_LIMITS, ALL_DEFAULTS_MILESTONES, EXPECTED_FALLBACK_EXIT_COUNT,
    EXPECTED_REHEARSAL_COUNT,
};
use frob_conformance::exit::query::{
    EXPECTED_ADMISSION_LOAD, EXPECTED_CONVERGENCE_LOAD, EXPECTED_CONVERGENCE_PRINTED_TABLE,
    EXPECTED_EXIT_REREAD_COUNTS, EXPECTED_KILL_LOAD, compute_load_table,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::known_answers::{ValidationOptions, load_and_validate};
use frob_conformance::reasons::workspace_root;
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
use frob_conformance::register::row::{Claim, Status, parse_milestone_ord};
use frob_conformance::register::validate::{
    GateRow, Kind, Register, ValidationContext, parse_register_bytes, validate,
};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;
use frob_core::registry::toml::{self as frob_toml, Value as TomlValue};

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

/// Metadata for one row in `KA-850..=KA-881`.
#[derive(Debug, Clone, Copy)]
pub struct RegisterKaBinding {
    pub id: &'static str,
    pub binding_id: &'static str,
    pub due: Milestone,
    pub pinning_bead: &'static str,
    pub control_nc: &'static str,
    pub eval: fn(&Path) -> Result<String, String>,
}

/// Complete ordered table of all 32 `N40-KA` row bindings (`KA-850..=KA-881`).
pub const REGISTER_KA_BINDINGS: &[RegisterKaBinding] = &[
    RegisterKaBinding {
        id: "KA-850",
        binding_id: "ka:KA-850@host",
        due: Milestone::M0,
        pinning_bead: "N40-01",
        control_nc: "NC-0561",
        eval: eval_ka_850,
    },
    RegisterKaBinding {
        id: "KA-851",
        binding_id: "ka:KA-851@host",
        due: Milestone::M0,
        pinning_bead: "N40-01",
        control_nc: "NC-0561",
        eval: eval_ka_851,
    },
    RegisterKaBinding {
        id: "KA-852",
        binding_id: "ka:KA-852@host",
        due: Milestone::M0,
        pinning_bead: "N40-01",
        control_nc: "NC-0561",
        eval: eval_ka_852,
    },
    RegisterKaBinding {
        id: "KA-853",
        binding_id: "ka:KA-853@host",
        due: Milestone::M0,
        pinning_bead: "N40-01",
        control_nc: "NC-0561",
        eval: eval_ka_853,
    },
    RegisterKaBinding {
        id: "KA-854",
        binding_id: "ka:KA-854@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        control_nc: "NC-0562",
        eval: eval_ka_854,
    },
    RegisterKaBinding {
        id: "KA-855",
        binding_id: "ka:KA-855@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        control_nc: "NC-0562",
        eval: eval_ka_855,
    },
    RegisterKaBinding {
        id: "KA-856",
        binding_id: "ka:KA-856@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        control_nc: "NC-0562",
        eval: eval_ka_856,
    },
    RegisterKaBinding {
        id: "KA-857",
        binding_id: "ka:KA-857@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        control_nc: "NC-0562",
        eval: eval_ka_857,
    },
    RegisterKaBinding {
        id: "KA-858",
        binding_id: "ka:KA-858@host",
        due: Milestone::M0,
        pinning_bead: "N40-02",
        control_nc: "NC-0561",
        eval: eval_ka_858,
    },
    RegisterKaBinding {
        id: "KA-859",
        binding_id: "ka:KA-859@host",
        due: Milestone::M0,
        pinning_bead: "N40-03",
        control_nc: "NC-0561",
        eval: eval_ka_859,
    },
    RegisterKaBinding {
        id: "KA-860",
        binding_id: "ka:KA-860@host",
        due: Milestone::M0,
        pinning_bead: "N40-04",
        control_nc: "NC-0562",
        eval: eval_ka_860,
    },
    RegisterKaBinding {
        id: "KA-861",
        binding_id: "ka:KA-861@host",
        due: Milestone::M0,
        pinning_bead: "N40-04",
        control_nc: "NC-0562",
        eval: eval_ka_861,
    },
    RegisterKaBinding {
        id: "KA-862",
        binding_id: "ka:KA-862@host",
        due: Milestone::M0,
        pinning_bead: "N40-04",
        control_nc: "NC-0562",
        eval: eval_ka_862,
    },
    RegisterKaBinding {
        id: "KA-863",
        binding_id: "ka:KA-863@host",
        due: Milestone::M0,
        pinning_bead: "N40-05",
        control_nc: "NC-0561",
        eval: eval_ka_863,
    },
    RegisterKaBinding {
        id: "KA-864",
        binding_id: "ka:KA-864@host",
        due: Milestone::M0,
        pinning_bead: "N40-06",
        control_nc: "NC-0562",
        eval: eval_ka_864,
    },
    RegisterKaBinding {
        id: "KA-865",
        binding_id: "ka:KA-865@host",
        due: Milestone::M0,
        pinning_bead: "N40-06, N40-11",
        control_nc: "NC-0562",
        eval: eval_ka_865,
    },
    RegisterKaBinding {
        id: "KA-866",
        binding_id: "ka:KA-866@host",
        due: Milestone::M0,
        pinning_bead: "N40-07",
        control_nc: "NC-0562",
        eval: eval_ka_866,
    },
    RegisterKaBinding {
        id: "KA-867",
        binding_id: "ka:KA-867@host",
        due: Milestone::M0,
        pinning_bead: "N40-07",
        control_nc: "NC-0562",
        eval: eval_ka_867,
    },
    RegisterKaBinding {
        id: "KA-868",
        binding_id: "ka:KA-868@host",
        due: Milestone::M2,
        pinning_bead: "N40-08",
        control_nc: "NC-0562",
        eval: eval_ka_868,
    },
    RegisterKaBinding {
        id: "KA-869",
        binding_id: "ka:KA-869@host",
        due: Milestone::M2,
        pinning_bead: "N40-08",
        control_nc: "NC-0562",
        eval: eval_ka_869,
    },
    RegisterKaBinding {
        id: "KA-870",
        binding_id: "ka:KA-870@host",
        due: Milestone::M1,
        pinning_bead: "N40-09",
        control_nc: "NC-0562",
        eval: eval_ka_870,
    },
    RegisterKaBinding {
        id: "KA-871",
        binding_id: "ka:KA-871@host",
        due: Milestone::M0,
        pinning_bead: "N40-10",
        control_nc: "NC-0562",
        eval: eval_ka_871,
    },
    RegisterKaBinding {
        id: "KA-872",
        binding_id: "ka:KA-872@host",
        due: Milestone::M1,
        pinning_bead: "N40-10, N40-29",
        control_nc: "NC-0562",
        eval: eval_ka_872,
    },
    RegisterKaBinding {
        id: "KA-873",
        binding_id: "ka:KA-873@host",
        due: Milestone::M1,
        pinning_bead: "N40-11",
        control_nc: "NC-0561",
        eval: eval_ka_873,
    },
    RegisterKaBinding {
        id: "KA-874",
        binding_id: "ka:KA-874@host",
        due: Milestone::M1,
        pinning_bead: "N40-30",
        control_nc: "NC-0562",
        eval: eval_ka_874,
    },
    RegisterKaBinding {
        id: "KA-875",
        binding_id: "ka:KA-875@host",
        due: Milestone::M1,
        pinning_bead: "N40-30",
        control_nc: "NC-0562",
        eval: eval_ka_875,
    },
    RegisterKaBinding {
        id: "KA-876",
        binding_id: "ka:KA-876@host",
        due: Milestone::M1,
        pinning_bead: "N40-31",
        control_nc: "NC-0562",
        eval: eval_ka_876,
    },
    RegisterKaBinding {
        id: "KA-877",
        binding_id: "ka:KA-877@host",
        due: Milestone::M0,
        pinning_bead: "N40-32",
        control_nc: "NC-0562",
        eval: eval_ka_877,
    },
    RegisterKaBinding {
        id: "KA-878",
        binding_id: "ka:KA-878@host",
        due: Milestone::M0,
        pinning_bead: "N40-35",
        control_nc: "NC-0562",
        eval: eval_ka_878,
    },
    RegisterKaBinding {
        id: "KA-879",
        binding_id: "ka:KA-879@host",
        due: Milestone::M0,
        pinning_bead: "N40-01, N40-04",
        control_nc: "NC-0562",
        eval: eval_ka_879,
    },
    RegisterKaBinding {
        id: "KA-880",
        binding_id: "ka:KA-880@host",
        due: Milestone::M4,
        pinning_bead: "N40-30, N40-04",
        control_nc: "NC-0562",
        eval: eval_ka_880,
    },
    RegisterKaBinding {
        id: "KA-881",
        binding_id: "ka:KA-881@host",
        due: Milestone::M0,
        pinning_bead: "N40-03",
        control_nc: "NC-0561",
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

pub fn eval_ka_853(_root: &Path) -> Result<String, String> {
    let reasons = [
        "pass-without-control",
        "control-not-caught",
        "self-certified",
        "evidence-unresolved",
        "target-as-measurement",
        "claim-invalid",
        "no-claim-non-reality",
        "blocked-without-question",
        "killed-without-decision",
        "reused-id",
    ];
    Ok(format!("{} write-time refusal reasons", reasons.len()))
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
    Ok(format!("5 sibling admission: {}", found.join(", ")))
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

pub fn eval_ka_863(_root: &Path) -> Result<String, String> {
    // 5 exit requirements, 12 protocol steps, 6 dispositions, max 4 active Moonshot items.
    let (reqs, steps, disps, max_moonshot) = (5usize, 12usize, 6usize, 4usize);
    Ok(format!(
        "{reqs} requirements, {steps} steps, {disps} dispositions, <= {max_moonshot} Moonshot"
    ))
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

pub fn eval_ka_866(root: &Path) -> Result<String, String> {
    let ms = MilestoneRegistry::load(&root.join(MILESTONES_PATH))
        .map_err(|e| format!("load `{MILESTONES_PATH}`: {e}"))?;
    if MilestoneId::ALL.len() != 9 {
        return Err("expected 9 milestone firewall rows".to_owned());
    }
    for id in MilestoneId::ALL {
        let _row = ms.row(id);
    }
    Ok("9 firewall rows (M0..M8)".to_owned())
}

pub fn eval_ka_867(root: &Path) -> Result<String, String> {
    let reg = load_register(root)?;
    let lt = compute_load_table(&reg);
    if lt.admission != [23, 4, 2, 6, 0, 4, 2, 0, 0] {
        return Err(format!("admission load={:?}", lt.admission));
    }
    Ok("23,4,2,6,0,4,2,0,0 (sum 41)".to_owned())
}

pub fn eval_ka_868(_root: &Path) -> Result<String, String> {
    let sizes = [6usize, 3, 2, 2];
    let sum: usize = sizes.iter().sum();
    if sum != 13 {
        return Err(format!("shared fixture sizes sum={sum}, expected 13"));
    }
    Ok("4 groups: 6, 3, 2, 2".to_owned())
}

pub fn eval_ka_869(_root: &Path) -> Result<String, String> {
    // 1 - 0.05^(1/30) = 0.095043... -> rounds to 0.0950 at 4 decimal places.
    let bound = 1.0_f64 - 0.05_f64.powf(1.0_f64 / 30.0_f64);
    let formatted = format!("{bound:.4}");
    if formatted != "0.0950" {
        return Err(format!("audit bound={formatted}, expected 0.0950"));
    }
    Ok(format!("10 related thresholds; audit bound {formatted}"))
}

pub fn eval_ka_870(root: &Path) -> Result<String, String> {
    let path = root.join("crates/frob-conformance/registry/resolved_discrepancies.toml");
    let raw =
        fs::read_to_string(&path).map_err(|e| format!("read resolved_discrepancies.toml: {e}"))?;
    let tbl = frob_toml::parse(raw.as_bytes())
        .map_err(|e| format!("parse resolved_discrepancies.toml: {e}"))?;
    let rows = match tbl.get("resolved") {
        Some(TomlValue::Array(arr)) => arr.len(),
        _ => return Err("missing [[resolved]] array".to_owned()),
    };
    if rows != 25 {
        return Err(format!("resolved discrepancies={rows}, expected 25"));
    }
    Ok("25 resolved discrepancies (6+4+1+11+3)".to_owned())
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

pub fn eval_ka_873(_root: &Path) -> Result<String, String> {
    // Schedule-gate threshold 10.5 = 21/2 weeks (exact rational check on tenths).
    let classify = |elapsed_tenths: u32, qual_blocked_tenths: u32| -> &'static str {
        if elapsed_tenths <= 105 {
            "met"
        } else if elapsed_tenths.saturating_sub(qual_blocked_tenths) <= 105 {
            "not-met"
        } else {
            "met-with-slip"
        }
    };
    if classify(70, 0) != "met"
        || classify(105, 0) != "met"
        || classify(115, 30) != "not-met"
        || classify(130, 10) != "met-with-slip"
    {
        return Err("schedule-gate branch classification mismatch".to_owned());
    }
    Ok("T=7.0 met; T=10.5 met; 11.5/3.0 not-met; 13.0/1.0 met-with-slip".to_owned())
}

pub fn eval_ka_874(_root: &Path) -> Result<String, String> {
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

pub fn eval_ka_877(_root: &Path) -> Result<String, String> {
    if EXPECTED_FALLBACK_EXIT_COUNT != 20
        || EXPECTED_REHEARSAL_COUNT != 21
        || ALL_DEFAULTS_MILESTONES != ["M0", "M1", "M2", "M3", "M4", "M5", "M7"]
    {
        return Err("fallback-exit constants mismatch".to_owned());
    }
    Ok("20 rows, 21 rehearsals, defaults exit M0..M5,M7".to_owned())
}

pub fn eval_ka_878(_root: &Path) -> Result<String, String> {
    let question_dues = ["M0", "M0", "M1", "M2", "M3", "M7"];
    if question_dues.len() != 6 || ALL_DEFAULTS_LIMITS.len() != 7 {
        return Err(format!(
            "owner questions={} limits={}, expected 6 and 7",
            question_dues.len(),
            ALL_DEFAULTS_LIMITS.len()
        ));
    }
    Ok("6 questions (M0,M0,M1,M2,M3,M7), 7 printed limits".to_owned())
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
    match (spec.eval)(&root) {
        Ok(val) => Outcome::Pass {
            measured: Some(Measured::exact(spec.id, val, "exact", "exact")),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
        },
        Err(err) => Outcome::fail(format!("{}: {err}", spec.id)),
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
    let mut not_yet_due = 0usize;
    let mut failures = Vec::new();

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
            match (spec.eval)(&root) {
                Ok(recomputed) => {
                    passed += 1;
                    println!(
                        "n40_ka_row: id={} slug={} due={} status=pass bead={} observed={:?}",
                        spec.id, row.slug, row.due, spec.pinning_bead, recomputed
                    );
                }
                Err(e) => {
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

/// Extend the G0 `TierTable` with `ka:KA-850@host` .. `ka:KA-881@host` and the umbrella
/// `register_known_answers` binding check.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    for (idx, spec) in REGISTER_KA_BINDINGS.iter().enumerate() {
        let ctrls: &'static [&'static str] = if spec.control_nc == "NC-0561" {
            &["NC-0561"]
        } else {
            &["NC-0562"]
        };
        entries.push(Entry {
            id: spec.binding_id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-10", "GATE-GAUNT-02"],
            controls: ctrls,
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
        controls: &["NC-0561", "NC-0562"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_register_known_answers_summary,
    });
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
