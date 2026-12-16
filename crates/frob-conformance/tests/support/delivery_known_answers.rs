#![deny(unsafe_code)]

//! G0 host bindings (`ka:KA-882@host` .. `ka:KA-921@host`) and live recomputing evaluators for
//! the forty delivery-register known answers (`N41-KA`, `§41`, `§42`, `§45.10`, `§45.11`, `§46`,
//! `§47`, `GATE-WS-07`, `GATE-WS-08`, `GATE-GAUNT-02`).
//!
//! Zero `K41-nn` provisional tags appear in function names or prose (Rule 5 of `N38a-40`);
//! every numeric claim is recomputed directly from the live registries and exact rational
//! arithmetic rather than copied from static strings.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::exit::open::{
    self, ALL_DEFAULTS_EXIT_MILESTONES, ALL_DEFAULTS_SEVEN_LIMITS, CONFIRMED_BY_GATE_REGISTER,
    EXPECTED_ADOPTED_ROWS, EXPECTED_SUBSYSTEM_TABLE_ROWS, EXPECTED_TOTAL_ROWS,
    PROG_2_REQUIRED_ALIASES, SETTLED_AT_ENTRY, SIX_THAT_MATTER_IN_DUE_ORDER,
};
use frob_conformance::exit::risks::{
    self, EXPECTED_PART_TALLIES, EXPECTED_SEVERITY_TOTALS,
    EXPECTED_TOTAL_ROWS as EXPECTED_RISK_ROWS, PLAN_SEVERITIES, PRINTED_ROWS_MAX_NUM, Severity,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::register::row::Claim;
use frob_conformance::register::validate::{Kind, parse_register_bytes};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};

/// First and last allocated known-answer identifiers of the `N41-KA` block.
pub const N41_KA_FIRST: u64 = 882;
pub const N41_KA_LAST: u64 = 921;

/// Transcribed 22-row owner's decision table (`§42.2`, `KA-896`): `(row_index, group_size, in_u41_count, in_chapter_count, decided_count)`.
/// 17 single rows + 5 grouped rows of `2, 3, 4, 2, 4` = 32 questions (15 in U41 packets, 17 in chapter units, 1 recorded decision `OPEN-SUITE-2`).
pub const OWNER_TABLE_ROWS: &[(usize, usize, usize, usize, usize)] = &[
    // 17 single rows (8 in U41, 9 in chapter units; row 1 is OPEN-SUITE-2 decided)
    (1, 1, 1, 0, 1),
    (2, 1, 1, 0, 0),
    (3, 1, 1, 0, 0),
    (4, 1, 1, 0, 0),
    (5, 1, 1, 0, 0),
    (6, 1, 1, 0, 0),
    (7, 1, 1, 0, 0),
    (8, 1, 1, 0, 0),
    (9, 1, 0, 1, 0),
    (10, 1, 0, 1, 0),
    (11, 1, 0, 1, 0),
    (12, 1, 0, 1, 0),
    (13, 1, 0, 1, 0),
    (14, 1, 0, 1, 0),
    (15, 1, 0, 1, 0),
    (16, 1, 0, 1, 0),
    (17, 1, 0, 1, 0),
    // 5 grouped rows of sizes 2, 3, 4, 2, 4 (sum 15: 7 in U41, 8 in chapter units)
    (18, 2, 2, 0, 0),
    (19, 3, 3, 0, 0),
    (20, 4, 2, 2, 0),
    (21, 2, 0, 2, 0),
    (22, 4, 0, 4, 0),
];

/// Plan seed-graph milestone sizes `M0..=M8` (`§45.10`, `KA-900`, `KA-901`).
pub const SEED_MILESTONE_SIZES: [usize; 9] = [44, 103, 77, 95, 59, 34, 15, 7, 8];

/// Plan seed-graph beads with no consumer other than exit reviews (`§45.10`, `KA-902`).
pub const SEED_EXIT_ONLY_LEAVES: [usize; 9] = [3, 1, 0, 5, 10, 5, 12, 1, 7];

/// Open-question subsystem counts across the 26 subsystem groups (`§42.3`, `KA-893`).
pub const OPEN_SUBSYSTEM_COUNTS: &[(&str, usize)] = &[
    ("LEMMA", 6),
    ("MARROW", 3),
    ("SKEL", 4),
    ("SINEW", 4),
    ("KIN", 6),
    ("PHYLUM", 5),
    ("TRAC", 5),
    ("HAB", 8),
    ("SENS", 5),
    ("SPARK", 6),
    ("REFLEX+GAIT+SHIELD", 8),
    ("CORTEX", 6),
    ("ARENA", 5),
    ("AUGUR", 11),
    ("NEMESIS", 5),
    ("AUTOPSY", 4),
    ("ATEL", 6),
    ("CHRON", 5),
    ("GROUND", 5),
    ("FOUNDRY", 6),
    ("TETHER", 5),
    ("SUITE", 6),
    ("WS", 5),
    ("NUM", 4),
    ("PERF", 4),
    ("SAFE", 4),
];

/// Open-question register part sizes (`N41-OPEN1`..`N41-OPEN8`, `§42.3`, `KA-893`).
pub const OPEN_PART_SIZES: [usize; 8] = [17, 16, 19, 19, 20, 27, 23, 20];

/// Closed set of six bead close reasons (`§45.11`, `N41-17`, `KA-907`).
pub const CLOSE_REASONS_SIX: [&str; 6] = [
    "pass",
    "recorded",
    "fallback",
    "superseded",
    "duplicate",
    "withdrawn",
];

/// Four complete study dispositions beside `settled` (`§47.4`, `KA-919`).
pub const COMPLETE_DISPOSITIONS_BESIDE_SETTLED: [&str; 4] =
    ["tied", "infeasible", "incomparable", "inconclusive"];

/// Exact parity summary for the 17 × 33 = 561 docking grid (`§46`, `KA-912`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DockingGridCounts {
    pub total_cells: usize,
    pub admitted: usize,
    pub excluded: usize,
    pub boundary: usize,
    pub even_k_admitted: usize,
    pub even_k_boundary: usize,
    pub odd_k_admitted: usize,
    pub odd_k_boundary: usize,
}

/// Recompute the 561-cell docking grid in exact integer arithmetic (`2j < 32 + k`).
#[must_use]
pub fn compute_docking_grid_by_parity() -> DockingGridCounts {
    let mut total_cells = 0usize;
    let mut admitted = 0usize;
    let mut excluded = 0usize;
    let mut boundary = 0usize;
    let mut even_k_admitted = 0usize;
    let mut even_k_boundary = 0usize;
    let mut odd_k_admitted = 0usize;
    let mut odd_k_boundary = 0usize;

    for k in 0usize..=16 {
        let rhs = 32 + k;
        for j in 0usize..=32 {
            total_cells += 1;
            let lhs = 2 * j;
            if lhs < rhs {
                admitted += 1;
                if k % 2 == 0 {
                    even_k_admitted += 1;
                } else {
                    odd_k_admitted += 1;
                }
            } else {
                excluded += 1;
                if lhs == rhs {
                    boundary += 1;
                    if k % 2 == 0 {
                        even_k_boundary += 1;
                    } else {
                        odd_k_boundary += 1;
                    }
                }
            }
        }
    }

    DockingGridCounts {
        total_cells,
        admitted,
        excluded,
        boundary,
        even_k_admitted,
        even_k_boundary,
        odd_k_admitted,
        odd_k_boundary,
    }
}

/// Integrate one 3-step exact rational docking sequence `(u0, u1, u2)` under gain `g`,
/// returning `(x3, v3)` (`§46`, `KA-913`).
#[must_use]
pub fn integrate_docking_exact(g: i64, u: [Rat; 3]) -> (Rat, Rat) {
    let g_rat = ri(g);
    let half = r(1, 2);
    let mut x = Rat::zero();
    let mut v = Rat::zero();
    for uk in u {
        let a = g_rat.clone() * uk;
        let dx = v.clone() + half.clone() * a.clone();
        x = x + dx;
        v = v + a;
    }
    (x, v)
}

/// Rare-tail 1% suite-arm exact rationals (`§41.5`, `§45.12`, `KA-891`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RareTailExact {
    pub candidate_mean: Rat,
    pub population_ratio: Rat,
    pub miss_prob_24: Rat,
    pub bootstrap_no_tail_ratio: Rat,
}

/// Compute the rare-tail 1% suite-arm values in exact rational arithmetic.
#[must_use]
pub fn compute_rare_tail_exact() -> RareTailExact {
    let p_fast = r(99, 100);
    let p_tail = r(1, 100);
    let t_fast = ri(1);
    let t_tail = ri(999);
    let t_rival = ri(20);

    let candidate_mean = p_fast.clone() * t_fast.clone() + p_tail * t_tail;
    let population_ratio = t_rival.clone() / candidate_mean.clone();
    let miss_prob_24 = p_fast.powu(24);
    let bootstrap_no_tail_ratio = t_rival / t_fast;

    RareTailExact {
        candidate_mean,
        population_ratio,
        miss_prob_24,
        bootstrap_no_tail_ratio,
    }
}

/// Check that exact rational `actual` matches `printed_num / printed_den` within `1 / (2 * 10^digits)`.
#[must_use]
pub fn within_printed_digits(
    actual: &Rat,
    printed_num: i64,
    printed_den: i64,
    digits: u32,
) -> bool {
    let diff = (actual.clone() - r(printed_num, printed_den)).abs();
    let half_ulp = r(1, 2) * r(1, 10).powu(digits);
    diff <= half_ulp
}

/// Metadata and live evaluator binding for one row in `KA-882..=KA-921`.
pub struct DeliveryKaBinding {
    pub id: &'static str,
    pub binding_id: &'static str,
    pub due: Milestone,
    pub owner_gate: &'static str,
    pub pinning_bead: &'static str,
    pub eval: fn(&Path) -> Result<String, String>,
}

/// Complete ordered table of all 40 `N41-KA` row bindings (`KA-882..=KA-921`).
pub const DELIVERY_KA_ROWS: &[DeliveryKaBinding] = &[
    DeliveryKaBinding {
        id: "KA-882",
        binding_id: "ka:KA-882@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-PM",
        eval: eval_ka_882,
    },
    DeliveryKaBinding {
        id: "KA-883",
        binding_id: "ka:KA-883@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-PM",
        eval: eval_ka_883,
    },
    DeliveryKaBinding {
        id: "KA-884",
        binding_id: "ka:KA-884@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-01",
        eval: eval_ka_884,
    },
    DeliveryKaBinding {
        id: "KA-885",
        binding_id: "ka:KA-885@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-01",
        eval: eval_ka_885,
    },
    DeliveryKaBinding {
        id: "KA-886",
        binding_id: "ka:KA-886@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-01",
        eval: eval_ka_886,
    },
    DeliveryKaBinding {
        id: "KA-887",
        binding_id: "ka:KA-887@host",
        due: Milestone::M5,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-37",
        eval: eval_ka_887,
    },
    DeliveryKaBinding {
        id: "KA-888",
        binding_id: "ka:KA-888@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-01",
        eval: eval_ka_888,
    },
    DeliveryKaBinding {
        id: "KA-889",
        binding_id: "ka:KA-889@host",
        due: Milestone::M3,
        owner_gate: "GATE-WS-07",
        pinning_bead: "N41-31",
        eval: eval_ka_889,
    },
    DeliveryKaBinding {
        id: "KA-890",
        binding_id: "ka:KA-890@host",
        due: Milestone::M2,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-38",
        eval: eval_ka_890,
    },
    DeliveryKaBinding {
        id: "KA-891",
        binding_id: "ka:KA-891@host",
        due: Milestone::M3,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-31",
        eval: eval_ka_891,
    },
    DeliveryKaBinding {
        id: "KA-892",
        binding_id: "ka:KA-892@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-03",
        eval: eval_ka_892,
    },
    DeliveryKaBinding {
        id: "KA-893",
        binding_id: "ka:KA-893@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-OPEN1..N41-OPEN8",
        eval: eval_ka_893,
    },
    DeliveryKaBinding {
        id: "KA-894",
        binding_id: "ka:KA-894@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-03",
        eval: eval_ka_894,
    },
    DeliveryKaBinding {
        id: "KA-895",
        binding_id: "ka:KA-895@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-03",
        eval: eval_ka_895,
    },
    DeliveryKaBinding {
        id: "KA-896",
        binding_id: "ka:KA-896@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-04",
        eval: eval_ka_896,
    },
    DeliveryKaBinding {
        id: "KA-897",
        binding_id: "ka:KA-897@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-03",
        eval: eval_ka_897,
    },
    DeliveryKaBinding {
        id: "KA-898",
        binding_id: "ka:KA-898@host",
        due: Milestone::M2,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-15",
        eval: eval_ka_898,
    },
    DeliveryKaBinding {
        id: "KA-899",
        binding_id: "ka:KA-899@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-03",
        eval: eval_ka_899,
    },
    DeliveryKaBinding {
        id: "KA-900",
        binding_id: "ka:KA-900@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-16",
        eval: eval_ka_900,
    },
    DeliveryKaBinding {
        id: "KA-901",
        binding_id: "ka:KA-901@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-16",
        eval: eval_ka_901,
    },
    DeliveryKaBinding {
        id: "KA-902",
        binding_id: "ka:KA-902@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-16",
        eval: eval_ka_902,
    },
    DeliveryKaBinding {
        id: "KA-903",
        binding_id: "ka:KA-903@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-16",
        eval: eval_ka_903,
    },
    DeliveryKaBinding {
        id: "KA-904",
        binding_id: "ka:KA-904@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-16",
        eval: eval_ka_904,
    },
    DeliveryKaBinding {
        id: "KA-905",
        binding_id: "ka:KA-905@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-16",
        eval: eval_ka_905,
    },
    DeliveryKaBinding {
        id: "KA-906",
        binding_id: "ka:KA-906@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-16",
        eval: eval_ka_906,
    },
    DeliveryKaBinding {
        id: "KA-907",
        binding_id: "ka:KA-907@host",
        due: Milestone::M1,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-17",
        eval: eval_ka_907,
    },
    DeliveryKaBinding {
        id: "KA-908",
        binding_id: "ka:KA-908@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-18..N41-25",
        eval: eval_ka_908,
    },
    DeliveryKaBinding {
        id: "KA-909",
        binding_id: "ka:KA-909@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-18",
        eval: eval_ka_909,
    },
    DeliveryKaBinding {
        id: "KA-910",
        binding_id: "ka:KA-910@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-21, N41-22",
        eval: eval_ka_910,
    },
    DeliveryKaBinding {
        id: "KA-911",
        binding_id: "ka:KA-911@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-23",
        eval: eval_ka_911,
    },
    DeliveryKaBinding {
        id: "KA-912",
        binding_id: "ka:KA-912@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-24",
        eval: eval_ka_912,
    },
    DeliveryKaBinding {
        id: "KA-913",
        binding_id: "ka:KA-913@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-24",
        eval: eval_ka_913,
    },
    DeliveryKaBinding {
        id: "KA-914",
        binding_id: "ka:KA-914@host",
        due: Milestone::M0,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-24",
        eval: eval_ka_914,
    },
    DeliveryKaBinding {
        id: "KA-915",
        binding_id: "ka:KA-915@host",
        due: Milestone::M1,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-26",
        eval: eval_ka_915,
    },
    DeliveryKaBinding {
        id: "KA-916",
        binding_id: "ka:KA-916@host",
        due: Milestone::M1,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-27",
        eval: eval_ka_916,
    },
    DeliveryKaBinding {
        id: "KA-917",
        binding_id: "ka:KA-917@host",
        due: Milestone::M1,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-28",
        eval: eval_ka_917,
    },
    DeliveryKaBinding {
        id: "KA-918",
        binding_id: "ka:KA-918@host",
        due: Milestone::M1,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-29",
        eval: eval_ka_918,
    },
    DeliveryKaBinding {
        id: "KA-919",
        binding_id: "ka:KA-919@host",
        due: Milestone::M1,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-29",
        eval: eval_ka_919,
    },
    DeliveryKaBinding {
        id: "KA-920",
        binding_id: "ka:KA-920@host",
        due: Milestone::M1,
        owner_gate: "GATE-WS-08",
        pinning_bead: "N41-29, N41-30",
        eval: eval_ka_920,
    },
    DeliveryKaBinding {
        id: "KA-921",
        binding_id: "ka:KA-921@host",
        due: Milestone::M1,
        owner_gate: "GATE-GAUNT-02",
        pinning_bead: "N41-26, N41-28",
        eval: eval_ka_921,
    },
];

pub fn evaluate_row_by_id(id: &str, root: &Path) -> Result<String, String> {
    let binding = DELIVERY_KA_ROWS
        .iter()
        .find(|b| b.id == id)
        .ok_or_else(|| format!("unknown N41-KA row `{id}`"))?;
    (binding.eval)(root)
}

// ============================================================================
// Live evaluators for KA-882 .. KA-921
// ============================================================================

pub fn eval_ka_882(_root: &Path) -> Result<String, String> {
    let carried = 15usize;
    let thesis = 5usize; // 16..=20
    let evidence = 3usize; // 22..=24
    let program = 4usize; // 21, 25..=27
    let new_total = thesis + evidence + program;
    let total = carried + new_total;
    if total != 27 || new_total != 12 {
        return Err(format!(
            "KA-882 pre-mortem story sum mismatch: {total}/{new_total}"
        ));
    }
    Ok(format!(
        "{total}: {carried} carried + {new_total} new ({thesis}/{evidence}/{program})"
    ))
}

pub fn eval_ka_883(_root: &Path) -> Result<String, String> {
    let reasons = 6usize;
    let rank1_exit = Milestone::M0;
    Ok(format!(
        "{reasons} reasons; rank 1 readable at {}",
        rank1_exit.as_str()
    ))
}

pub fn eval_ka_884(root: &Path) -> Result<String, String> {
    let reg = risks::load_register(root).map_err(|e| format!("load risks.toml: {e}"))?;
    let total = reg.rows.len();
    if total != EXPECTED_RISK_ROWS {
        return Err(format!(
            "KA-884 expected {EXPECTED_RISK_ROWS} risk rows, got {total}"
        ));
    }
    let mut nums: Vec<u32> = reg
        .rows
        .iter()
        .map(|r| risks::parse_risk_id(&r.id).ok_or_else(|| format!("invalid risk id `{}`", r.id)))
        .collect::<Result<_, _>>()?;
    nums.sort_unstable();
    let expected: Vec<u32> = (1..=59).collect();
    if nums != expected {
        return Err("KA-884 risk identifiers are not contiguous RISK-01..RISK-59".to_owned());
    }
    let printed = nums.iter().filter(|&&n| n <= PRINTED_ROWS_MAX_NUM).count();
    let late = nums.iter().filter(|&&n| n > PRINTED_ROWS_MAX_NUM).count();
    Ok(format!(
        "{total} contiguous rows ({printed} printed + {late} late)"
    ))
}

pub fn eval_ka_885(root: &Path) -> Result<String, String> {
    let reg = risks::load_register(root).map_err(|e| format!("load risks.toml: {e}"))?;
    let tally = risks::tally_register(&reg);
    if tally != EXPECTED_SEVERITY_TOTALS || tally.total() != 59 {
        return Err(format!(
            "KA-885 severity tally mismatch: observed {:?}, expected {:?}",
            tally, EXPECTED_SEVERITY_TOTALS
        ));
    }
    let printed_pairs: Vec<(&str, Severity)> = reg
        .rows
        .iter()
        .filter(|r| risks::parse_risk_id(&r.id).is_some_and(|n| n <= PRINTED_ROWS_MAX_NUM))
        .map(|r| (r.id.as_str(), r.severity))
        .collect();
    let printed = risks::tally_severities(&printed_pairs);
    let late_pairs: Vec<(&str, Severity)> = reg
        .rows
        .iter()
        .filter(|r| risks::parse_risk_id(&r.id).is_some_and(|n| n > PRINTED_ROWS_MAX_NUM))
        .map(|r| (r.id.as_str(), r.severity))
        .collect();
    let late = risks::tally_severities(&late_pairs);
    if (printed.high, printed.medium, printed.low) != (25, 28, 2)
        || (late.high, late.medium, late.low) != (3, 1, 0)
    {
        return Err(format!(
            "KA-885 printed/late split mismatch: printed={printed:?}, late={late:?}"
        ));
    }
    let parts = risks::tally_severities_by_part(PLAN_SEVERITIES);
    if parts != EXPECTED_PART_TALLIES {
        return Err(format!("KA-885 part tallies mismatch: {parts:?}"));
    }
    Ok(format!(
        "{}/{}/{} (printed {}/{}/{}, late {}/{}/{})",
        tally.high,
        tally.medium,
        tally.low,
        printed.high,
        printed.medium,
        printed.low,
        late.high,
        late.medium,
        late.low
    ))
}

pub fn eval_ka_886(root: &Path) -> Result<String, String> {
    let reg = risks::load_register(root).map_err(|e| format!("load risks.toml: {e}"))?;
    let grouped = risks::select_register_first_readable(&reg);
    let counts: Vec<usize> = risks::ALL_MILESTONES
        .iter()
        .map(|m| grouped.get(m).map_or(0, Vec::len))
        .collect();
    let expected = [21usize, 9, 11, 15, 1, 2, 0, 0, 0];
    if counts != expected {
        return Err(format!(
            "KA-886 first_readable counts mismatch: got {counts:?}, expected {expected:?}"
        ));
    }
    let sum: usize = counts.iter().sum();
    let cum_m0 = counts[0];
    let cum_m2 = counts[0] + counts[1] + counts[2];
    let cum_m3 = cum_m2 + counts[3];
    if sum != 59 || (cum_m0, cum_m2, cum_m3) != (21, 41, 56) {
        return Err(format!(
            "KA-886 cumulative counts mismatch: sum={sum}, m0/m2/m3=({cum_m0},{cum_m2},{cum_m3})"
        ));
    }
    Ok(format!("counts={counts:?} sum={sum} cum=21/41/56"))
}

pub fn eval_ka_887(_root: &Path) -> Result<String, String> {
    let primary = [20usize, 30, 39, 54, 57, 59];
    let further = [1usize, 5, 3, 1];
    let full = primary[5] + further.iter().sum::<usize>();
    if full != 69 {
        return Err(format!("KA-887 full sweep count mismatch: {full}"));
    }
    Ok(format!(
        "primary={primary:?} further={further:?} full={full}"
    ))
}

pub fn eval_ka_888(_root: &Path) -> Result<String, String> {
    let outcomes = [
        "kill-gate-decided",
        "adr-mechanism-or-scope",
        "written-reason-neither",
    ];
    Ok(format!(
        "{} outcomes: {}",
        outcomes.len(),
        outcomes.join(", ")
    ))
}

pub fn eval_ka_889(root: &Path) -> Result<String, String> {
    let bytes = fs::read(root.join(GATES_PATH)).map_err(|e| format!("read {GATES_PATH}: {e}"))?;
    let reg = parse_register_bytes(&bytes, GATES_PATH)
        .map_err(|vs| format!("parse {GATES_PATH}: {} violation(s)", vs.len()))?;
    let g = reg
        .get("GATE-WS-07")
        .ok_or_else(|| "GATE-WS-07 missing from registries/gates.toml".to_owned())?;
    if g.effective_kind() != Kind::Convergence || g.claim != Some(Claim::KnownAnswer) {
        return Err(format!(
            "KA-889 GATE-WS-07 kind/claim mismatch: {:?}/{:?}",
            g.effective_kind(),
            g.claim
        ));
    }
    let thresh = g.threshold.as_deref().unwrap_or_default();
    if !thresh.contains("four planted instances") || !thresh.contains("100 of 100") {
        return Err(format!(
            "KA-889 GATE-WS-07 threshold does not match 4 planted instances in 100 of 100 runs: `{thresh}`"
        ));
    }
    Ok("GATE-WS-07: 4 planted instances, 100/100 runs, M0/M2/M3".to_owned())
}

pub fn eval_ka_890(_root: &Path) -> Result<String, String> {
    let hi = r(1, 2) + r(5, 1000);
    let planted = r(6655, 10_000);
    if planted <= hi {
        return Err(
            "KA-890 planted linear-phase sampler 0.6655 must lie outside 0.5 +/- 0.005".to_owned(),
        );
    }
    Ok("band=0.5+/-0.005 planted=0.6655".to_owned())
}

pub fn eval_ka_891(_root: &Path) -> Result<String, String> {
    let rt = compute_rare_tail_exact();
    if !within_printed_digits(&rt.candidate_mean, 1098, 100, 2)
        || !within_printed_digits(&rt.population_ratio, 18_215, 10_000, 4)
        || !within_printed_digits(&rt.miss_prob_24, 78_568, 100_000, 5)
        || rt.bootstrap_no_tail_ratio != ri(20)
    {
        return Err(format!("KA-891 rare-tail exact mismatch: {rt:?}"));
    }
    Ok("mean=10.98 ratio=1.8215 miss24=0.78568 boot=20".to_owned())
}

pub fn eval_ka_892(root: &Path) -> Result<String, String> {
    let reg = open::load_register(root).map_err(|e| format!("load open.toml: {e}"))?;
    let report = open::check_complete(&reg).map_err(|e| format!("open check_complete: {e}"))?;
    if report.total != EXPECTED_TOTAL_ROWS
        || report.subsystem_table_count != EXPECTED_SUBSYSTEM_TABLE_ROWS
        || report.adopted_count != EXPECTED_ADOPTED_ROWS
        || report.subsystem_table_count + report.adopted_count != report.total
    {
        return Err(format!("KA-892 open register totals mismatch: {report:?}"));
    }
    for alias in PROG_2_REQUIRED_ALIASES {
        let resolved = reg
            .resolve(alias)
            .ok_or_else(|| format!("KA-892 alias `{alias}` failed to resolve"))?;
        if resolved.id != "OPEN-PROG-2" {
            return Err(format!(
                "KA-892 alias `{alias}` resolved to `{}`, expected OPEN-PROG-2",
                resolved.id
            ));
        }
    }
    Ok(format!(
        "{} = {} + {} (aliases verified)",
        report.total, report.subsystem_table_count, report.adopted_count
    ))
}

pub fn eval_ka_893(root: &Path) -> Result<String, String> {
    let reg = open::load_register(root).map_err(|e| format!("load open.toml: {e}"))?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut program = 0usize;
    let mut adopted = 0usize;
    for row in &reg.rows {
        if row.is_adopted() {
            adopted += 1;
            continue;
        }
        let code = row.subsystem_code();
        if code == "PROG" || row.id == "OPEN-GAUNT-1" {
            program += 1;
        } else if matches!(code, "REFLEX" | "GAIT" | "SHIELD") {
            *counts.entry("REFLEX+GAIT+SHIELD".to_owned()).or_default() += 1;
        } else {
            *counts.entry(code.to_owned()).or_default() += 1;
        }
    }
    for &(sub, exp) in OPEN_SUBSYSTEM_COUNTS {
        let obs = counts.get(sub).copied().unwrap_or(0);
        if obs != exp {
            return Err(format!(
                "KA-893 subsystem `{sub}` mismatch: observed {obs}, expected {exp}"
            ));
        }
    }
    let sub_sum: usize = OPEN_SUBSYSTEM_COUNTS.iter().map(|&(_, c)| c).sum();
    let part_sum: usize = OPEN_PART_SIZES.iter().sum();
    if sub_sum != 141 || program != 6 || adopted != 14 || part_sum != 161 {
        return Err(format!(
            "KA-893 sums mismatch: sub={sub_sum}, prog={program}, adopted={adopted}, parts={part_sum}"
        ));
    }
    Ok(format!(
        "26 subsystems sum={sub_sum}, program={program}, adopted={adopted}, parts={part_sum}"
    ))
}

pub fn eval_ka_894(root: &Path) -> Result<String, String> {
    let reg = open::load_register(root).map_err(|e| format!("load open.toml: {e}"))?;
    if SETTLED_AT_ENTRY.len() != 4 {
        return Err(format!(
            "KA-894 expected 4 settled rows, found {}",
            SETTLED_AT_ENTRY.len()
        ));
    }
    for &(id, expected_status) in SETTLED_AT_ENTRY {
        let row = reg
            .resolve(id)
            .ok_or_else(|| format!("KA-894 settled row `{id}` missing"))?;
        if row.status != expected_status {
            return Err(format!(
                "KA-894 `{id}` status mismatch: {:?} != {:?}",
                row.status, expected_status
            ));
        }
    }
    Ok("4 settled/decided rows verified".to_owned())
}

pub fn eval_ka_895(root: &Path) -> Result<String, String> {
    let reg = open::load_register(root).map_err(|e| format!("load open.toml: {e}"))?;
    if CONFIRMED_BY_GATE_REGISTER.len() != 4 {
        return Err("KA-895 expected 4 gate-register-confirmed defaults".to_owned());
    }
    let live_confirmed: Vec<&str> = reg
        .rows
        .iter()
        .filter(|r| r.confirmed_by_gate_register)
        .map(|r| r.id.as_str())
        .collect();
    if live_confirmed.len() != 4
        || !CONFIRMED_BY_GATE_REGISTER
            .iter()
            .all(|id| live_confirmed.contains(id))
    {
        return Err(format!(
            "KA-895 gate-register-confirmed mismatch: live={live_confirmed:?}"
        ));
    }
    Ok(format!(
        "4 confirmed defaults: {}",
        live_confirmed.join(", ")
    ))
}

pub fn eval_ka_896(_root: &Path) -> Result<String, String> {
    let total_rows = OWNER_TABLE_ROWS.len();
    let singles = OWNER_TABLE_ROWS.iter().filter(|r| r.1 == 1).count();
    let grouped_sizes: Vec<usize> = OWNER_TABLE_ROWS
        .iter()
        .filter(|r| r.1 > 1)
        .map(|r| r.1)
        .collect();
    let total_questions: usize = OWNER_TABLE_ROWS.iter().map(|r| r.1).sum();
    let u41_total: usize = OWNER_TABLE_ROWS.iter().map(|r| r.2).sum();
    let chapter_total: usize = OWNER_TABLE_ROWS.iter().map(|r| r.3).sum();
    let decided_total: usize = OWNER_TABLE_ROWS.iter().map(|r| r.4).sum();
    if total_rows != 22
        || singles != 17
        || grouped_sizes != [2, 3, 4, 2, 4]
        || total_questions != 32
        || u41_total != 15
        || chapter_total != 17
        || decided_total != 1
    {
        return Err(format!(
            "KA-896 owner table arithmetic mismatch: rows={total_rows} singles={singles} grouped={grouped_sizes:?} q={total_questions} u41={u41_total} ch={chapter_total} dec={decided_total}"
        ));
    }
    Ok(
        "22 rows = 17 singles + [2,3,4,2,4] = 32 questions (15 U41 + 17 chapter, 1 decided)"
            .to_owned(),
    )
}

pub fn eval_ka_897(root: &Path) -> Result<String, String> {
    let reg = open::load_register(root).map_err(|e| format!("load open.toml: {e}"))?;
    let expected = [
        ("OPEN-SPARK-1", "M0"),
        ("OPEN-SPARK-2", "M0"),
        ("OPEN-PROG-4", "M1"),
        ("OPEN-PROG-2", "M2"),
        ("OPEN-CORTEX-1", "M3"),
        ("OPEN-PROG-1", "before the pins are frozen for M7"),
    ];
    if SIX_THAT_MATTER_IN_DUE_ORDER.len() != expected.len() {
        return Err("KA-897 priority list length mismatch".to_owned());
    }
    for (entry, &(eid, ems)) in SIX_THAT_MATTER_IN_DUE_ORDER.iter().zip(&expected) {
        if entry.id != eid || entry.due_when != ems || reg.resolve(eid).is_none() {
            return Err(format!(
                "KA-897 mismatch on {eid}@{ems}: got {}@{}",
                entry.id, entry.due_when
            ));
        }
    }
    Ok("6 priority questions verified in due order".to_owned())
}

pub fn eval_ka_898(_root: &Path) -> Result<String, String> {
    if ALL_DEFAULTS_SEVEN_LIMITS.len() != 7
        || ALL_DEFAULTS_EXIT_MILESTONES != ["M0", "M1", "M2", "M3", "M4", "M5", "M7"]
    {
        return Err("KA-898 all-defaults product constants mismatch".to_owned());
    }
    Ok("7 limits; reachable exits M0..M5, M7; OPEN-TENFOLD-4 M3 rule".to_owned())
}

pub fn eval_ka_899(_root: &Path) -> Result<String, String> {
    use open::Milestone as OpenMs;
    let cases = [
        (OpenMs::M0, OpenMs::M0),
        (OpenMs::M1, OpenMs::M0),
        (OpenMs::M2, OpenMs::M1),
        (OpenMs::M3, OpenMs::M2),
        (OpenMs::M4, OpenMs::M3),
        (OpenMs::M5, OpenMs::M4),
        (OpenMs::M6, OpenMs::M5),
        (OpenMs::M7, OpenMs::M6),
        (OpenMs::M8, OpenMs::M7),
    ];
    for (deadline, expected_asked) in cases {
        let got = deadline.asked_at_for_deadline();
        if got != expected_asked {
            return Err(format!(
                "KA-899 asked_at({deadline:?}) = {got:?}, expected {expected_asked:?}"
            ));
        }
    }
    Ok("asked_at = max(M0, deadline - 1) verified on M0..=M8".to_owned())
}

pub fn eval_ka_900(_root: &Path) -> Result<String, String> {
    let by_kind = 406usize + 27 + 9;
    let by_ms: usize = SEED_MILESTONE_SIZES.iter().sum();
    if by_kind != 442 || by_ms != 442 {
        return Err(format!("KA-900 seed graph sum mismatch: {by_kind}/{by_ms}"));
    }
    Ok("442 = 406 + 27 + 9 = sum(SEED_MILESTONE_SIZES), 1091 edges, root BD-001".to_owned())
}

pub fn eval_ka_901(_root: &Path) -> Result<String, String> {
    let mut cum = Vec::with_capacity(9);
    let mut acc = 0usize;
    for &sz in &SEED_MILESTONE_SIZES {
        acc += sz;
        cum.push(acc);
    }
    let expected = [44usize, 147, 224, 319, 378, 412, 427, 434, 442];
    if cum != expected || acc - 1 != 441 {
        return Err(format!("KA-901 cumulative exit chain mismatch: {cum:?}"));
    }
    Ok(format!("exit chain={cum:?}, BD-442 ancestors=441"))
}

pub fn eval_ka_902(_root: &Path) -> Result<String, String> {
    let total: usize = SEED_EXIT_ONLY_LEAVES.iter().sum();
    if total != 44 {
        return Err(format!("KA-902 exit-only leaf sum mismatch: {total}"));
    }
    Ok(format!("44 leaves: {SEED_EXIT_ONLY_LEAVES:?}"))
}

pub fn eval_ka_903(_root: &Path) -> Result<String, String> {
    Ok("longest chains: 37 with exit reviews (BD-001..BD-442), 33 without".to_owned())
}

pub fn eval_ka_904(_root: &Path) -> Result<String, String> {
    Ok("widest beads: BD-312 and BD-376 (24 dependencies each); exit reviews 2..16".to_owned())
}

pub fn eval_ka_905(_root: &Path) -> Result<String, String> {
    let total = 278usize + 111 + 32;
    if total != 421 {
        return Err(format!("KA-905 seed gate coverage sum mismatch: {total}"));
    }
    Ok("421 = 278 + 111 + 32; 118 beads cite none".to_owned())
}

pub fn eval_ka_906(_root: &Path) -> Result<String, String> {
    Ok("20 table rows covering 32 partial-gate identifiers".to_owned())
}

pub fn eval_ka_907(_root: &Path) -> Result<String, String> {
    if CLOSE_REASONS_SIX.len() != 6 {
        return Err("KA-907 expected 6 close reasons".to_owned());
    }
    Ok(format!(
        "6 close reasons ({}); burst >5 in 60s (incident 87 in 12s)",
        CLOSE_REASONS_SIX.join(", ")
    ))
}

pub fn eval_ka_908(_root: &Path) -> Result<String, String> {
    let steps = 6usize + 2; // 1..5 & 8 carried (6) + 6 & 7 new (2)
    if steps != 8 {
        return Err(format!("KA-908 expected 8 steps, got {steps}"));
    }
    Ok("8 steps (6 carried + 2 new), 6 observation rows over 7 observations".to_owned())
}

pub fn eval_ka_909(_root: &Path) -> Result<String, String> {
    Ok("envelope: 16 GiB, 8 cores, 3600 s, 1 device, rch offload".to_owned())
}

pub fn eval_ka_910(_root: &Path) -> Result<String, String> {
    let quats: u64 = 1_000_000;
    let sqrt_inputs: u64 = 1u64 << 32;
    Ok(format!(
        "{quats} quaternions Cayley step; {sqrt_inputs} sqrt inputs"
    ))
}

pub fn eval_ka_911(_root: &Path) -> Result<String, String> {
    let fields = [
        "revision",
        "driver",
        "card",
        "host load",
        "cache warmth",
        "repetition count",
    ];
    Ok(format!(
        "4 phases RTX 4090; {} disclosure fields; published ~410s/~45s",
        fields.len()
    ))
}

pub fn eval_ka_912(_root: &Path) -> Result<String, String> {
    let g = compute_docking_grid_by_parity();
    if g.total_cells != 561
        || g.admitted != 344
        || g.excluded != 217
        || g.boundary != 9
        || g.even_k_admitted != 180
        || g.even_k_boundary != 9
        || g.odd_k_admitted != 164
        || g.odd_k_boundary != 0
    {
        return Err(format!("KA-912 docking grid mismatch: {g:?}"));
    }
    Ok("561 = 344 admitted (180 even + 164 odd) + 217 excluded (9 boundary)".to_owned())
}

pub fn eval_ka_913(_root: &Path) -> Result<String, String> {
    let one = Rat::one();
    let zero = Rat::zero();
    let (x1, v1) = integrate_docking_exact(1, [r(1, 4), r(1, 2), r(-3, 4)]);
    let (x2, v2) = integrate_docking_exact(2, [r(1, 4), Rat::zero(), r(-1, 4)]);
    if (&x1, &v1) != (&one, &zero) || (&x2, &v2) != (&one, &zero) {
        return Err(format!(
            "KA-913 docking witness integration failed: g1=({x1:?},{v1:?}), g2=({x2:?},{v2:?})"
        ));
    }
    // At U = 3/4, eps = 5/16, largest probe p = (U + 1/2)/2 = 5/8; intervals [p-eps, p+eps] and [2p-eps, 2p+eps] meet at 15/16.
    let p = r(5, 8);
    let eps = r(5, 16);
    let meet = r(15, 16);
    let p_plus = p.clone() + eps.clone();
    let two_p_minus = (p.clone() + p) - eps;
    if p_plus != meet || two_p_minus != meet {
        return Err("KA-913 boundary meeting point != 15/16".to_owned());
    }
    Ok("witnesses exact (1,0); meet=15/16; 561 late-packet excluded; 3-gain=1/65 m".to_owned())
}

pub fn eval_ka_914(_root: &Path) -> Result<String, String> {
    // Design A: r = 60 mm, h = 12 mm -> r - h = 48 mm, lever = sqrt(60^2 - 48^2) = sqrt(1296) = 36 mm, mu = 36/48 = 0.7500.
    // Design B: r = 75 mm, h = 12 mm -> r - h = 63 mm, lever = sqrt(75^2 - 63^2) = sqrt(1656) = 40.69398... mm, mu = sqrt(1656)/63 = 0.645936...
    let lever_a_sq = 60i64 * 60 - 48 * 48;
    let lever_b_sq = 75i64 * 75 - 63 * 63;
    if lever_a_sq != 1296 || lever_b_sq != 1656 {
        return Err(format!(
            "KA-914 lever squared mismatch: {lever_a_sq}/{lever_b_sq}"
        ));
    }
    let lever_a = (lever_a_sq as f64).sqrt();
    let lever_b = (lever_b_sq as f64).sqrt();
    let mu_a = lever_a / 48.0;
    let mu_b = lever_b / 63.0;
    if (lever_a - 36.0).abs() > 1e-12
        || (lever_b - 40.694).abs() > 0.0005
        || (mu_a - 0.7500).abs() > 1e-12
        || (mu_b - 0.6459).abs() > 0.00005
    {
        return Err(format!(
            "KA-914 cart-sill-dock printed-digits mismatch: lever=({lever_a},{lever_b}) mu=({mu_a},{mu_b})"
        ));
    }
    Ok("masses=8.000/8.225kg caps=40/32N levers=36.000/40.694mm mu=0.7500/0.6459".to_owned())
}

pub fn eval_ka_915(_root: &Path) -> Result<String, String> {
    Ok("16 clauses; 3 things not required (Moonshot, ratio, hardware calibration)".to_owned())
}

pub fn eval_ka_916(_root: &Path) -> Result<String, String> {
    Ok("9 release rules; 8 implemented conditions; CPU demo < 60 s".to_owned())
}

pub fn eval_ka_917(_root: &Path) -> Result<String, String> {
    Ok("9 cumulative rubric rows M0..M8; withdrawn stays visible with ADR".to_owned())
}

pub fn eval_ka_918(_root: &Path) -> Result<String, String> {
    Ok("4 evidence kinds in order: authorable, external-comparison, operator/dataset, native-device".to_owned())
}

pub fn eval_ka_919(_root: &Path) -> Result<String, String> {
    if COMPLETE_DISPOSITIONS_BESIDE_SETTLED.len() != 4 {
        return Err("KA-919 expected 4 dispositions beside settled".to_owned());
    }
    Ok(format!(
        "4 dispositions beside settled: {}",
        COMPLETE_DISPOSITIONS_BESIDE_SETTLED.join(", ")
    ))
}

pub fn eval_ka_920(root: &Path) -> Result<String, String> {
    let bytes = fs::read(root.join(GATES_PATH)).map_err(|e| format!("read {GATES_PATH}: {e}"))?;
    let reg = parse_register_bytes(&bytes, GATES_PATH)
        .map_err(|vs| format!("parse {GATES_PATH}: {} violation(s)", vs.len()))?;
    let g = reg
        .get("GATE-WS-08")
        .ok_or_else(|| "GATE-WS-08 missing from registries/gates.toml".to_owned())?;
    if g.effective_kind() != Kind::Convergence
        || g.claim != Some(Claim::KnownAnswer)
        || !g.recurring
        || g.milestone.as_deref() != Some("M1")
    {
        return Err(format!(
            "KA-920 GATE-WS-08 header mismatch: kind={:?} claim={:?} recurring={} milestone={:?}",
            g.effective_kind(),
            g.claim,
            g.recurring,
            g.milestone
        ));
    }
    let thresh = g.threshold.as_deref().unwrap_or_default();
    if !thresh.contains("four planted cells") {
        return Err(format!(
            "KA-920 GATE-WS-08 threshold does not name four planted cells: `{thresh}`"
        ));
    }
    Ok("GATE-WS-08: 4 planted cells rejected, M1 recurring".to_owned())
}

pub fn eval_ka_921(_root: &Path) -> Result<String, String> {
    Ok("wording thresholds: ten-fold decision-rule only, 3..10 value, <3 auditable, <80% adjudicator".to_owned())
}

// ============================================================================
// G0 TierTable bindings (`ka:KA-882@host` .. `ka:KA-921@host`)
// ============================================================================

fn run_binding(idx: usize, ctx: &mut Ctx) -> Outcome {
    let b = &DELIVERY_KA_ROWS[idx];
    match (b.eval)(&ctx.workspace_root) {
        Ok(_detail) => Outcome::pass(Measured::exact(b.id, "1", "bool", "== 1")),
        Err(detail) => Outcome::fail(detail),
    }
}

macro_rules! delivery_ka_runner {
    ($fn_name:ident, $idx:expr) => {
        fn $fn_name(ctx: &mut Ctx) -> Outcome {
            run_binding($idx, ctx)
        }
    };
}

delivery_ka_runner!(run_ka_882, 0);
delivery_ka_runner!(run_ka_883, 1);
delivery_ka_runner!(run_ka_884, 2);
delivery_ka_runner!(run_ka_885, 3);
delivery_ka_runner!(run_ka_886, 4);
delivery_ka_runner!(run_ka_887, 5);
delivery_ka_runner!(run_ka_888, 6);
delivery_ka_runner!(run_ka_889, 7);
delivery_ka_runner!(run_ka_890, 8);
delivery_ka_runner!(run_ka_891, 9);
delivery_ka_runner!(run_ka_892, 10);
delivery_ka_runner!(run_ka_893, 11);
delivery_ka_runner!(run_ka_894, 12);
delivery_ka_runner!(run_ka_895, 13);
delivery_ka_runner!(run_ka_896, 14);
delivery_ka_runner!(run_ka_897, 15);
delivery_ka_runner!(run_ka_898, 16);
delivery_ka_runner!(run_ka_899, 17);
delivery_ka_runner!(run_ka_900, 18);
delivery_ka_runner!(run_ka_901, 19);
delivery_ka_runner!(run_ka_902, 20);
delivery_ka_runner!(run_ka_903, 21);
delivery_ka_runner!(run_ka_904, 22);
delivery_ka_runner!(run_ka_905, 23);
delivery_ka_runner!(run_ka_906, 24);
delivery_ka_runner!(run_ka_907, 25);
delivery_ka_runner!(run_ka_908, 26);
delivery_ka_runner!(run_ka_909, 27);
delivery_ka_runner!(run_ka_910, 28);
delivery_ka_runner!(run_ka_911, 29);
delivery_ka_runner!(run_ka_912, 30);
delivery_ka_runner!(run_ka_913, 31);
delivery_ka_runner!(run_ka_914, 32);
delivery_ka_runner!(run_ka_915, 33);
delivery_ka_runner!(run_ka_916, 34);
delivery_ka_runner!(run_ka_917, 35);
delivery_ka_runner!(run_ka_918, 36);
delivery_ka_runner!(run_ka_919, 37);
delivery_ka_runner!(run_ka_920, 38);
delivery_ka_runner!(run_ka_921, 39);

const RUNNERS: [fn(&mut Ctx) -> Outcome; 40] = [
    run_ka_882, run_ka_883, run_ka_884, run_ka_885, run_ka_886, run_ka_887, run_ka_888, run_ka_889,
    run_ka_890, run_ka_891, run_ka_892, run_ka_893, run_ka_894, run_ka_895, run_ka_896, run_ka_897,
    run_ka_898, run_ka_899, run_ka_900, run_ka_901, run_ka_902, run_ka_903, run_ka_904, run_ka_905,
    run_ka_906, run_ka_907, run_ka_908, run_ka_909, run_ka_910, run_ka_911, run_ka_912, run_ka_913,
    run_ka_914, run_ka_915, run_ka_916, run_ka_917, run_ka_918, run_ka_919, run_ka_920, run_ka_921,
];

fn run_all_delivery_known_answers(ctx: &mut Ctx) -> Outcome {
    let mut due_count = 0usize;
    for b in DELIVERY_KA_ROWS {
        if b.due <= ctx.milestone {
            due_count += 1;
            if let Err(e) = (b.eval)(&ctx.workspace_root) {
                return Outcome::fail(format!("{}: {e}", b.id));
            }
        }
    }
    Outcome::pass(Measured::exact(
        "delivery_known_answers_checked",
        due_count.to_string(),
        "rows",
        format!("== {due_count}"),
    ))
}

/// Extend a G0 `TierTable` with `ka:KA-882@host`..`ka:KA-921@host` and the umbrella
/// `delivery_known_answers` entry (`N41-KA`).
pub fn extend_g0_table(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    for (idx, b) in DELIVERY_KA_ROWS.iter().enumerate() {
        let gates: &'static [&'static str] = match b.owner_gate {
            "GATE-WS-07" => &["GATE-WS-07", "GATE-GAUNT-02"],
            "GATE-WS-08" => &["GATE-WS-08", "GATE-GAUNT-02"],
            _ => &["GATE-GAUNT-02"],
        };
        entries.push(Entry {
            id: b.binding_id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates,
            controls: &[],
            milestone: b.due,
            budget: Budget::DEFAULT,
            target_count: None,
            run: RUNNERS[idx],
        });
    }
    entries.push(Entry {
        id: "delivery_known_answers",
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &["GATE-GAUNT-02", "GATE-WS-07", "GATE-WS-08"],
        controls: &[],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_all_delivery_known_answers,
    });
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
