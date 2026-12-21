#![deny(unsafe_code)]

//! Late-subsection gates and kill gates folded into `registries/gates.toml` (`N40-10`, §40.8, §40.9).
//!
//! Covers the 76 late convergence gates (73 added here beside `BD-025`'s three: `GATE-GAUNT-05`,
//! `GATE-GAUNT-08`, `GATE-GAUNT-10`), the 25 late kill gates (26 decisions across M0..M8 because
//! `KILL-COUPLING` has an M4 finite clause and an M8 tray clause), the four existing rows amended
//! by late subsections (`GATE-CORTEX-05`, `GATE-TETHER-01`, `GATE-TETHER-13`, `GATE-AUTOPSY-03`),
//! the two-claim reading procedure, the neighbour rule, and the name-collision and non-truncation
//! guards (`RC-33`, `RC-34`, `RC-35`, `RC-43`).

use std::collections::{BTreeMap, BTreeSet};

use crate::register::kill::{AmendmentField, ScopeKind, effective_decided_milestone};
use crate::register::row::{Claim, Status, parse_milestone_ord};
use crate::register::validate::{GateRow, Kind, Register};

/// All 76 late-subsection convergence gate identifiers (`N40-10` step 1, in index order).
pub const LATE_CONVERGENCE_IDS: &[&str] = &[
    // M0 (8)
    "GATE-WS-05",
    "GATE-WS-06",
    "GATE-WS-07",
    "GATE-WS-09",
    "GATE-GAUNT-02",
    "GATE-GAUNT-05",
    "GATE-GAUNT-08",
    "GATE-GAUNT-10",
    // M1 (12)
    "GATE-MARROW-06",
    "GATE-SKEL-11",
    "GATE-SINEW-10",
    "GATE-TRAC-12",
    "GATE-AUGUR-31",
    "GATE-AUGUR-32",
    "GATE-CHRON-14",
    "GATE-WS-08",
    "GATE-FID-09",
    "GATE-GAUNT-04",
    "GATE-GAUNT-09",
    "GATE-GAUNT-11",
    // M2 (17)
    "GATE-KIN-08",
    "GATE-KIN-11",
    "GATE-KIN-12",
    "GATE-KIN-13",
    "GATE-PHYLUM-09",
    "GATE-SENS-15",
    "GATE-SENS-18",
    "GATE-SPARK-23",
    "GATE-CORTEX-18",
    "GATE-CORTEX-19",
    "GATE-CORTEX-20",
    "GATE-ARENA-10",
    "GATE-ARENA-14",
    "GATE-HAB-16",
    "GATE-GAUNT-03",
    "GATE-GAUNT-06",
    "GATE-GAUNT-07",
    // M3 (17)
    "GATE-SKEL-09",
    "GATE-SENS-16",
    "GATE-REFLEX-11",
    "GATE-CORTEX-21",
    "GATE-ARENA-11",
    "GATE-ARENA-12",
    "GATE-ARENA-13",
    "GATE-ARENA-15",
    "GATE-AUGUR-26",
    "GATE-AUGUR-27",
    "GATE-AUGUR-33",
    "GATE-AUTOPSY-09",
    "GATE-ATEL-17",
    "GATE-ATEL-19",
    "GATE-FOUNDRY-15",
    "GATE-TETHER-15",
    "GATE-TETHER-16",
    // M4 (14)
    "GATE-SKEL-10",
    "GATE-TRAC-11",
    "GATE-SENS-17",
    "GATE-SHIELD-06",
    "GATE-SHIELD-07",
    "GATE-GAIT-04",
    "GATE-GAIT-05",
    "GATE-AUGUR-25",
    "GATE-AUGUR-28",
    "GATE-AUGUR-29",
    "GATE-AUGUR-30",
    "GATE-AUGUR-34",
    "GATE-AUGUR-35",
    "GATE-ATEL-18",
    // M5 (3)
    "GATE-FOUNDRY-13",
    "GATE-FOUNDRY-14",
    "GATE-GROUND-11",
    // M6 (4)
    "GATE-KIN-10",
    "GATE-HAB-15",
    "GATE-REFLEX-10",
    "GATE-CORTEX-22",
    // M8 (1)
    "GATE-KIN-09",
];

/// All 25 late-subsection kill gate identifiers (`N40-10` step 3, in exit order).
pub const LATE_KILL_IDS: &[&str] = &[
    // M1 (1)
    "KILL-DEVORACLE",
    // M2 (4)
    "KILL-ROWQUEUE",
    "KILL-LOOPELIM",
    "KILL-ANCESTOR",
    "KILL-LIMBKERNEL",
    // M3 (6)
    "KILL-MPCRECORD",
    "KILL-FOIL",
    "KILL-ITEMBANK",
    "KILL-EXPODOMAIN",
    "KILL-ENSEMBLE",
    "KILL-REPLAYPACK",
    // M4 (9, incl. KILL-COUPLING finite clause)
    "KILL-SKEL-CELL",
    "KILL-VISIBILITY",
    "KILL-AUGUR-BRACKET",
    "KILL-SYNTH-REGRESSOR",
    "KILL-WEAKVAR",
    "KILL-BUDGETCURVE",
    "KILL-FREEPERIOD",
    "KILL-STRIDESEQ",
    "KILL-COUPLING",
    // M6 (4)
    "KILL-STEPADJOINT",
    "KILL-FARFIELD",
    "KILL-SOILLIFT",
    "KILL-SHORTGRAD",
    // M8 (1 + KILL-COUPLING tray clause = 2)
    "KILL-INTERACT",
];

/// The nine adopted known-answer rows of `GATE-GAUNT-11` (§38.18, `N38-KA`): `(ka_id, title, due)`.
///
/// Distribution across exits: M0 (1), M1 (1), M2 (2), M3 (1), M4 (1), M6 (1), M8 (2).
pub const GAUNT_11_ADOPTED_ROWS: &[(&str, &str, &str)] = &[
    ("KA-841", "Moment merge in single precision", "M2"),
    ("KA-842", "Unresolved outcomes in a comparison", "M1"),
    ("KA-843", "Independence of a writable view", "M2"),
    ("KA-844", "Reality of a certified root", "M8"),
    ("KA-845", "The Cayley map on SE(3)", "M0"),
    ("KA-846", "Tube erosion with a one-sided error", "M8"),
    ("KA-847", "Residual bound in single precision", "M4"),
    ("KA-848", "Film front at a dry cell", "M6"),
    ("KA-849", "One edge of the extrinsic graph", "M3"),
];

/// Late two-claim rows whose chapter register bead confirmed the single governing claim (`N40-10` step 2).
const OWNER_CONFIRMED_TWO_CLAIM: &[(&str, Claim)] = &[
    ("GATE-KIN-08", Claim::Performance),
    ("GATE-KIN-10", Claim::DesignComparison),
    ("GATE-KIN-11", Claim::Parity),
    ("GATE-KIN-12", Claim::Performance),
    ("GATE-REFLEX-11", Claim::Fidelity),
    ("GATE-ATEL-19", Claim::KnownAnswer),
    ("GATE-FOUNDRY-15", Claim::KnownAnswer),
    ("GATE-HAB-15", Claim::DesignComparison),
];

/// Late two-claim rows awaiting owner confirmation (`blocked` with `claim-reading: <bead>`).
const UNCONFIRMED_TWO_CLAIM: &[(&str, &str)] = &[
    ("GATE-PHYLUM-09", "N17b-27"),
    ("GATE-ARENA-11", "N24c-25"),
    ("GATE-ARENA-14", "N24c-38"),
    ("GATE-AUTOPSY-09", "N27b-28"),
    ("GATE-AUGUR-28", "N25e-16"),
    ("GATE-AUGUR-29", "N25e-21"),
    ("GATE-AUGUR-30", "N25e-25"),
];

/// Compiled kill gates also named by late mechanisms: must occur once and never as a duplicate late row.
pub const COMPILED_KILLS_NAMED_BY_LATE: &[&str] = &[
    "KILL-AUGUR-PROBE",
    "KILL-RESPONSE",
    "KILL-PACKET",
    "KILL-TREEOP",
];

/// Trailing milestone sentence stripped from 2-column late convergence rows in the plan.
const TWO_COL_MILESTONE_TAILS: &[(&str, &str)] = &[
    ("GATE-WS-05", " M0."),
    ("GATE-WS-06", " M0; the sampler row at M2."),
    (
        "GATE-WS-07",
        " M0 for the two build rows, M2 for the sampler row, M3 for the suite row.",
    ),
    ("GATE-WS-09", " M0, with rows 12 and 14 at M2."),
    ("GATE-MARROW-06", " M1."),
    ("GATE-SKEL-11", " M1."),
    ("GATE-SINEW-10", " M1."),
    (
        "GATE-TRAC-12",
        " M1 on the referee, M2 on the transactional batch profile.",
    ),
    ("GATE-AUGUR-31", " M1."),
    ("GATE-AUGUR-32", " M1."),
    (
        "GATE-CHRON-14",
        " M1 on the referee; M2 on the batch tiers.",
    ),
    ("GATE-WS-08", " M1, and at every release."),
    (
        "GATE-FID-09",
        " Rows 1, 3 and 5 at M1; row 2 at M4; row 4 with the continuation lane.",
    ),
    (
        "GATE-GAUNT-11",
        " Each row lands at the milestone of its owner section.",
    ),
    ("GATE-KIN-13", " M2."),
    ("GATE-SENS-15", " M2."),
    ("GATE-SENS-18", " M2."),
    ("GATE-SPARK-23", " M2."),
    ("GATE-CORTEX-18", " M2."),
    ("GATE-CORTEX-19", " M2; adapter rows at its release."),
    ("GATE-CORTEX-20", " M2."),
    ("GATE-ARENA-10", " M2."),
    ("GATE-HAB-16", " M2."),
    ("GATE-ARENA-15", " M3."),
    ("GATE-AUGUR-26", " M3."),
    (
        "GATE-AUGUR-33",
        " The error-law rows at M3, the label rows at M4.",
    ),
    ("GATE-TETHER-15", " M3."),
    ("GATE-SHIELD-07", " M4."),
    ("GATE-GAIT-04", " M4."),
    ("GATE-GAIT-05", " M4."),
    ("GATE-AUGUR-25", " Finite part M4; tray M8."),
    ("GATE-AUGUR-34", " M4."),
    ("GATE-AUGUR-35", " M4."),
    ("GATE-GROUND-11", " M5."),
];

/// The six Nexar convergence gates entered at M0 by `UWM-11`'s dated registration (`WP-83`, `WP-82`).
pub const NEXAR_CONVERGENCE_IDS: &[&str] = &[
    "GATE-WM-01",
    "GATE-WM-02",
    "GATE-WM-03",
    "GATE-WSP-01",
    "GATE-WSP-02",
    "GATE-WSP-03",
];

/// Seeded and introduced row counts over `registries/gates.toml` (`N40-KA` R-22).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LateCounts {
    pub late_convergence: usize,
    pub late_kill: usize,
    pub admission_total: usize,
    pub convergence_total: usize,
    pub program_total: usize,
    /// Seeded kill rows (compiled + 25 late), excluding rows entered via `introduce` amendments.
    pub seeded_kill_total: usize,
    /// Grand total of seeded identifiers (`admission + convergence + program + seeded_kill`).
    pub seeded_total: usize,
    /// Kill rows entered via an `introduce` amendment (printed beside `seeded_total`).
    pub introduced: usize,
}

/// Output of `N40-10` step 2's single-claim reading procedure for a defining row printing two claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwoClaimDecision {
    pub claim: Claim,
    pub blocked: bool,
    pub reason: String,
}

/// Count seeded and introduced rows across `register` (`N40-KA` R-22).
#[must_use]
pub fn late_counts(register: &Register) -> LateCounts {
    let introduced_ids: BTreeSet<&str> = register
        .amendments
        .iter()
        .filter(|a| a.field == AmendmentField::Introduce)
        .map(|a| a.gate.as_str())
        .collect();

    let mut late_convergence = 0usize;
    let mut late_kill = 0usize;
    let mut admission_total = 0usize;
    let mut convergence_total = 0usize;
    let mut program_total = 0usize;
    let mut seeded_kill_total = 0usize;
    let mut introduced = 0usize;

    for g in &register.gates {
        match g.effective_kind() {
            Kind::Admission => admission_total += 1,
            Kind::Convergence => {
                convergence_total += 1;
                if LATE_CONVERGENCE_IDS.contains(&g.id.as_str()) {
                    late_convergence += 1;
                }
            }
            Kind::Program => program_total += 1,
            Kind::Kill => {
                if introduced_ids.contains(g.id.as_str()) {
                    introduced += 1;
                } else {
                    seeded_kill_total += 1;
                }
                if LATE_KILL_IDS.contains(&g.id.as_str()) {
                    late_kill += 1;
                }
            }
        }
    }

    let seeded_total = admission_total + convergence_total + program_total + seeded_kill_total;
    LateCounts {
        late_convergence,
        late_kill,
        admission_total,
        convergence_total,
        program_total,
        seeded_kill_total,
        seeded_total,
        introduced,
    }
}

/// Count late convergence parts due at each exit M0..M8 (`N40-KA` R-23: `[8, 12, 23, 21, 16, 3, 4, 0, 3]`).
#[must_use]
pub fn late_parts_by_exit(register: &Register) -> [usize; 9] {
    let mut per = [0usize; 9];
    for g in &register.gates {
        if g.effective_kind() != Kind::Convergence || !LATE_CONVERGENCE_IDS.contains(&g.id.as_str())
        {
            continue;
        }
        for p in &g.parts {
            if let Some(ord) = parse_milestone_ord(&p.milestone) {
                per[ord as usize] += 1;
            }
        }
    }
    per
}

/// Count late kill gate decision points due at each exit M0..M8 (`[0, 1, 4, 6, 9, 0, 4, 0, 2]`).
///
/// Counts each late kill gate's `decided` exit plus any later exit of a clause-scoped gate
/// (`scope_kind = "clause"`, i.e. `KILL-COUPLING` at M4 and M8 -> 26 decisions for 25 gates).
#[must_use]
pub fn late_kills_by_exit(register: &Register) -> [usize; 9] {
    let mut per = [0usize; 9];
    for g in &register.gates {
        if !g.is_kill() || !LATE_KILL_IDS.contains(&g.id.as_str()) {
            continue;
        }
        if let Some(dec) = resolve_neighbour_decided(g, register)
            && let Some(ord) = parse_milestone_ord(&dec)
        {
            per[ord as usize] += 1;
        }
        if g.kill.scope_kind == Some(ScopeKind::Clause) {
            for rr in &g.kill.reread {
                if let Some(ord) = parse_milestone_ord(rr) {
                    per[ord as usize] += 1;
                }
            }
        }
    }
    per
}

/// Resolve a late kill row's decision point via its explicit `decided` or neighbour gate (`N40-10` step 3).
///
/// If a neighbour gate has multiple parts, resolves to the latest part's milestone (the exit at
/// which the neighbour gate's last part is due, e.g. `KILL-EXPODOMAIN` beside `GATE-ARENA-14`).
#[must_use]
pub fn resolve_neighbour_decided(kill: &GateRow, register: &Register) -> Option<String> {
    if let Some(ref d) = kill.kill.decided
        && !d.trim().is_empty()
    {
        return Some(d.clone());
    }
    for read_id in &kill.kill.reads {
        if let Some(rg) = register.get(read_id) {
            if let Some(latest) = latest_part_milestone(rg) {
                return Some(latest);
            }
            if let Some(ref m) = rg.milestone {
                return Some(m.clone());
            }
        }
    }
    for other in &register.gates {
        if !other.is_kill() && other.section == kill.section {
            if let Some(latest) = latest_part_milestone(other) {
                return Some(latest);
            }
            if let Some(ref m) = other.milestone {
                return Some(m.clone());
            }
        }
    }
    effective_decided_milestone(kill, register)
}

fn latest_part_milestone(g: &GateRow) -> Option<String> {
    g.parts
        .iter()
        .filter_map(|p| parse_milestone_ord(&p.milestone).map(|o| (o, &p.milestone)))
        .max_by_key(|(o, _)| *o)
        .map(|(_, m)| m.clone())
}

/// Apply `N40-10` step 2's single-claim procedure to a defining row that prints two claims.
///
/// When `owner_confirmed` is `Some(claim)`, that owner reading enters directly as `not-run`
/// (`blocked = false`). Otherwise the procedure selects the governing claim from the defining text
/// and leaves the row `blocked = true` until the defining bead's owner confirms it.
#[must_use]
pub fn classify_two_claim_reading(
    raw_claim_text: &str,
    threshold: &str,
    owner_confirmed: Option<Claim>,
) -> TwoClaimDecision {
    if let Some(claim) = owner_confirmed {
        return TwoClaimDecision {
            claim,
            blocked: false,
            reason: "chapter register bead already states the owner's governing claim".to_owned(),
        };
    }
    let claim_lc = raw_claim_text.to_ascii_lowercase();
    let thr_lc = threshold.to_ascii_lowercase();
    let (claim, reason) = if claim_lc.contains("design comparison")
        || thr_lc.contains("against ")
            && (thr_lc.contains("arm")
                || thr_lc.contains("class templates")
                || thr_lc.contains("static filters"))
    {
        (
            Claim::DesignComparison,
            "governing clause compares two methods or arms with a threshold",
        )
    } else if claim_lc.contains("performance")
        || thr_lc.contains("whole-step")
        || thr_lc.contains("wall time")
    {
        (
            Claim::Performance,
            "governing clause sets a performance figure on named hardware with a threshold",
        )
    } else if claim_lc.contains("fidelity") {
        (
            Claim::Fidelity,
            "governing clause checks cross-tier fidelity against the referee",
        )
    } else if claim_lc.contains("parity") {
        (
            Claim::Parity,
            "governing clause compares against an oracle or another tier",
        )
    } else {
        (
            Claim::KnownAnswer,
            "governing clause checks exact or bounded known-answer fixtures",
        )
    };
    TwoClaimDecision {
        claim,
        blocked: true,
        reason: reason.to_owned(),
    }
}

/// Check the `KILL-EXPODOMAIN` (§24.22) vs `KILL-EXPOSURE` (§20.21) name-collision invariant (`RC-35`).
#[must_use]
pub fn check_name_collisions(register: &Register) -> Vec<String> {
    let mut findings = Vec::new();
    match register.get("KILL-EXPODOMAIN") {
        None => findings.push("KILL-EXPODOMAIN: absent from register (RC-35)".to_owned()),
        Some(g) if g.section != "24.22" => findings.push(format!(
            "KILL-EXPODOMAIN: owner section is `{}`, expected Arena's `24.22` (not Sensorium's KILL-EXPOSURE `20.21`; RC-35)",
            g.section
        )),
        Some(_) => {}
    }
    match register.get("KILL-EXPOSURE") {
        None => findings.push("KILL-EXPOSURE: absent from register (RC-35)".to_owned()),
        Some(g) if g.section != "20.21" => findings.push(format!(
            "KILL-EXPOSURE: owner section is `{}`, expected Sensorium's `20.21` (not Arena's KILL-EXPODOMAIN `24.22`; RC-35)",
            g.section
        )),
        Some(_) => {}
    }
    findings
}

/// Check `N40-10` step 2: every late two-claim row either carries its owner-confirmed reading
/// (not `blocked`) or stays `blocked` with `detail = "claim-reading: <bead>"` on every part.
#[must_use]
pub fn check_one_claim_or_blocked(register: &Register) -> Vec<String> {
    let mut findings = Vec::new();
    for &(id, expected_claim) in OWNER_CONFIRMED_TWO_CLAIM {
        let Some(g) = register.get(id) else {
            findings.push(format!("{id}: absent from register"));
            continue;
        };
        if g.claim != Some(expected_claim) {
            findings.push(format!(
                "{id}: claim is {:?}, expected owner-confirmed `{}`",
                g.claim,
                expected_claim.as_str()
            ));
        }
        for (pidx, p) in g.parts.iter().enumerate() {
            if p.status == Status::Blocked {
                findings.push(format!(
                    "{id}: owner-confirmed row must not be `blocked` on part[{pidx}]"
                ));
            }
        }
    }
    for &(id, bead) in UNCONFIRMED_TWO_CLAIM {
        let Some(g) = register.get(id) else {
            findings.push(format!("{id}: absent from register"));
            continue;
        };
        if g.claim.is_none() {
            findings.push(format!("{id}: missing single governing claim"));
        }
        if g.parts.is_empty() {
            findings.push(format!("{id}: unconfirmed two-claim row has no parts"));
        }
        let expected_detail = format!("claim-reading: {bead}");
        for (pidx, p) in g.parts.iter().enumerate() {
            if p.status != Status::Blocked {
                findings.push(format!(
                    "{id}: unconfirmed two-claim row part[{pidx}] has status `{}` instead of `blocked` with `{expected_detail}`",
                    p.status.as_str()
                ));
                continue;
            }
            let detail = p.detail.as_deref().unwrap_or("").trim();
            if !detail.starts_with("claim-reading:") || detail == "claim-reading:" {
                findings.push(format!(
                    "{id}: unconfirmed two-claim row part[{pidx}] is `blocked` without `claim-reading: <bead>` detail (found `{detail}`)"
                ));
            }
        }
    }
    findings
}

/// Check `N40-10` step 6 & `RC-34`: every late convergence brief and every late kill trigger/fallback
/// equals its full defining declaration in `COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md` (never an
/// abridged §40.9 statement ending in a cut word).
#[must_use]
pub fn check_no_truncated_brief(register: &Register, plan_text: &str) -> Vec<String> {
    let plan_lines: Vec<&str> = plan_text.lines().collect();
    let sec_map = index_plan_sections(&plan_lines);
    let abridged = extract_section_40_9_abridged(&plan_lines, &sec_map);
    let mut findings = Vec::new();

    for &gid in LATE_CONVERGENCE_IDS {
        let Some(g) = register.get(gid) else {
            findings.push(format!("{gid}: absent from register"));
            continue;
        };
        let actual = g.threshold.as_deref().unwrap_or("");
        if let Some(cut) = abridged.get(gid)
            && !cut.is_empty()
            && (actual == cut.as_str()
                || (actual.len() < 340 && cut.ends_with(tail_chars(actual, 24))))
        {
            // Confirm whether the actual string matches the full defining declaration before flagging.
            if let Ok(full) = extract_conv_brief_from_plan(gid, &g.section, &plan_lines, &sec_map)
                && actual != full
            {
                findings.push(format!(
                    "{gid}: threshold matches abridged §40.9 cut text instead of defining §{} statement (RC-34)",
                    g.section
                ));
                continue;
            }
        }
        match extract_conv_brief_from_plan(gid, &g.section, &plan_lines, &sec_map) {
            Ok(expected) => {
                if actual != expected {
                    findings.push(format!(
                        "{gid}: threshold differs from defining §{} statement (RC-34; len {} vs {}, actual tail {:?}, expected tail {:?})",
                        g.section,
                        actual.len(),
                        expected.len(),
                        tail_chars(actual, 32),
                        tail_chars(&expected, 32),
                    ));
                }
            }
            Err(e) => findings.push(format!("{gid}: {e}")),
        }
    }

    for &kid in LATE_KILL_IDS {
        let Some(g) = register.get(kid) else {
            findings.push(format!("{kid}: absent from register"));
            continue;
        };
        let actual_t = g.kill.trigger.as_deref().unwrap_or("");
        let actual_f = g.kill.fallback.as_deref().unwrap_or("");
        match extract_kill_texts_from_plan(kid, &g.section, &plan_lines, &sec_map) {
            Ok((mut exp_t, mut exp_f)) => {
                // Replay any committed trigger/fallback amendments starting from the full defining
                // subsection text (e.g. KILL-LOOPELIM's AMD-0018 adding the pilot clause, N40-29).
                let mut replay_ok = true;
                for amd in register.amendments.iter().filter(|a| a.gate == kid) {
                    match amd.field {
                        AmendmentField::Trigger => {
                            if amd.old != exp_t {
                                findings.push(format!(
                                    "{kid}: trigger amendment `{}` `old` differs from defining §{} statement (RC-34)",
                                    amd.id, g.section
                                ));
                                replay_ok = false;
                                break;
                            }
                            exp_t = amd.new.clone();
                        }
                        AmendmentField::Fallback => {
                            if amd.old != exp_f {
                                findings.push(format!(
                                    "{kid}: fallback amendment `{}` `old` differs from defining §{} statement (RC-34)",
                                    amd.id, g.section
                                ));
                                replay_ok = false;
                                break;
                            }
                            exp_f = amd.new.clone();
                        }
                        _ => {}
                    }
                }
                if replay_ok {
                    if actual_t != exp_t {
                        findings.push(format!(
                            "{kid}: trigger differs from defining §{} statement (RC-34; len {} vs {})",
                            g.section,
                            actual_t.len(),
                            exp_t.len()
                        ));
                    }
                    if actual_f != exp_f {
                        findings.push(format!(
                            "{kid}: fallback differs from defining §{} statement (RC-34; len {} vs {})",
                            g.section,
                            actual_f.len(),
                            exp_f.len()
                        ));
                    }
                }
            }
            Err(e) => findings.push(format!("{kid}: {e}")),
        }
    }

    findings
}

fn tail_chars(s: &str, max_chars: usize) -> &str {
    let mut start = s.len();
    for (n, (idx, _)) in s.char_indices().rev().enumerate() {
        start = idx;
        if n + 1 >= max_chars {
            break;
        }
    }
    &s[start..]
}

fn parse_section_heading(line: &str) -> Option<&str> {
    let rest = line
        .strip_prefix("#### ")
        .or_else(|| line.strip_prefix("### "))
        .or_else(|| line.strip_prefix("## "))?;
    let tok = rest.split_whitespace().next()?;
    if tok.contains('.')
        && tok
            .split('.')
            .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
    {
        Some(tok)
    } else {
        None
    }
}

fn index_plan_sections<'a>(plan_lines: &[&'a str]) -> BTreeMap<&'a str, (usize, usize)> {
    let mut headers: Vec<(&str, usize)> = Vec::new();
    for (idx, &line) in plan_lines.iter().enumerate() {
        if let Some(sec) = parse_section_heading(line) {
            headers.push((sec, idx));
        }
    }
    let mut map = BTreeMap::new();
    for i in 0..headers.len() {
        let (sec, start) = headers[i];
        let end = headers.get(i + 1).map_or(plan_lines.len(), |&(_, e)| e);
        map.entry(sec).or_insert((start, end));
    }
    map
}

fn extract_section_40_9_abridged(
    plan_lines: &[&str],
    sec_map: &BTreeMap<&str, (usize, usize)>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(&(start, end)) = sec_map.get("40.9") else {
        return out;
    };
    for &line in &plan_lines[start..end] {
        if !line.starts_with('|') {
            continue;
        }
        let cols: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if cols.len() == 3 && (cols[0].starts_with("GATE-") || cols[0].starts_with("KILL-")) {
            out.insert(cols[0].to_owned(), cols[2].to_owned());
        }
    }
    out
}

fn extract_conv_brief_from_plan(
    gid: &str,
    sec: &str,
    plan_lines: &[&str],
    sec_map: &BTreeMap<&str, (usize, usize)>,
) -> Result<String, String> {
    let &(start, end) = sec_map
        .get(sec)
        .ok_or_else(|| format!("defining section §{sec} not found in plan"))?;
    let chunk = &plan_lines[start..end];

    // 1. Markdown table row `| GATE-... | ... |`
    for &line in chunk {
        if !line.starts_with('|') {
            continue;
        }
        let cols: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if cols.first().copied() == Some(gid) {
            if cols.len() == 4 {
                return Ok(cols[2].to_owned());
            }
            if cols.len() == 2 {
                let raw = cols[1]
                    .strip_prefix("Known answer. ")
                    .or_else(|| cols[1].strip_prefix("Design comparison. "))
                    .ok_or_else(|| format!("unexpected 2-col claim prefix in §{sec}"))?;
                let tail = TWO_COL_MILESTONE_TAILS
                    .iter()
                    .find(|&&(id, _)| id == gid)
                    .map(|&(_, t)| t)
                    .ok_or_else(|| format!("no 2-col milestone tail spec for {gid}"))?;
                let stripped = raw
                    .strip_suffix(tail)
                    .ok_or_else(|| format!("2-col row in §{sec} missing tail `{tail}`"))?;
                return Ok(stripped.trim().to_owned());
            }
            return Err(format!("unexpected column count {} in §{sec}", cols.len()));
        }
    }

    // 2. Prose paragraph `**Gate.** GATE-... (...). ...`
    let prose_prefix = format!("**Gate.** {gid} (");
    for (i, &line) in chunk.iter().enumerate() {
        if line.starts_with(&prose_prefix) {
            let mut para = vec![line.trim()];
            let mut j = i + 1;
            while j < chunk.len() && !chunk[j].trim().is_empty() {
                para.push(chunk[j].trim());
                j += 1;
            }
            let joined = para.join(" ");
            let after_prefix = &joined[prose_prefix.len()..];
            let close = after_prefix
                .find("). ")
                .ok_or_else(|| format!("malformed prose gate header in §{sec}"))?;
            return Ok(after_prefix[close + 3..].trim().to_owned());
        }
    }

    Err(format!("defining declaration not found in §{sec}"))
}

fn split_trigger_fallback(body: &str, kid: &str, sec: &str) -> Result<(String, String), String> {
    let rest = body
        .strip_prefix("Trigger:")
        .ok_or_else(|| format!("{kid}: missing `Trigger:` in §{sec}"))?
        .trim();
    let (trig, fb) = rest
        .split_once(". Fallback:")
        .ok_or_else(|| format!("{kid}: missing `. Fallback:` in §{sec}"))?;
    Ok((trig.trim().to_owned(), fb.trim().to_owned()))
}

fn extract_kill_texts_from_plan(
    kid: &str,
    sec: &str,
    plan_lines: &[&str],
    sec_map: &BTreeMap<&str, (usize, usize)>,
) -> Result<(String, String), String> {
    let &(start, end) = sec_map
        .get(sec)
        .ok_or_else(|| format!("defining section §{sec} not found in plan"))?;
    let chunk = &plan_lines[start..end];
    let cell_hdr = format!("✖ {kid}");

    for &line in chunk {
        if !line.starts_with('|') {
            continue;
        }
        let cols: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if cols.first().copied() == Some(cell_hdr.as_str()) {
            if cols.len() == 3 {
                return Ok((cols[1].to_owned(), cols[2].to_owned()));
            }
            if cols.len() == 4 {
                return split_trigger_fallback(cols[2], kid, sec);
            }
            if cols.len() == 2 {
                return split_trigger_fallback(cols[1], kid, sec);
            }
            return Err(format!(
                "unexpected kill column count {} in §{sec}",
                cols.len()
            ));
        }
    }

    let p1 = format!("✖ {kid}. Trigger:");
    let p2 = format!("**Kill gate.** ✖ {kid}. Trigger:");
    for (i, &line) in chunk.iter().enumerate() {
        if line.starts_with(&p1) || line.starts_with(&p2) {
            let mut para = vec![line.trim()];
            let mut j = i + 1;
            while j < chunk.len() && !chunk[j].trim().is_empty() {
                para.push(chunk[j].trim());
                j += 1;
            }
            let joined = para.join(" ");
            let body = joined
                .strip_prefix(&format!("**Kill gate.** ✖ {kid}. "))
                .or_else(|| joined.strip_prefix(&format!("✖ {kid}. ")))
                .ok_or_else(|| format!("malformed prose kill header in §{sec}"))?;
            return split_trigger_fallback(body, kid, sec);
        }
    }

    Err(format!("defining kill declaration not found in §{sec}"))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use crate::register::kill::{AmendmentField, ScopeKind};
    use crate::register::late::{
        COMPILED_KILLS_NAMED_BY_LATE, GAUNT_11_ADOPTED_ROWS, LATE_CONVERGENCE_IDS, LATE_KILL_IDS,
        NEXAR_CONVERGENCE_IDS, OWNER_CONFIRMED_TWO_CLAIM, check_name_collisions,
        check_no_truncated_brief, check_one_claim_or_blocked, classify_two_claim_reading,
        late_counts as compute_late_counts, late_kills_by_exit as compute_late_kills_by_exit,
        late_parts_by_exit as compute_late_parts_by_exit, resolve_neighbour_decided,
    };
    use crate::register::print::print_register_bytes;
    use crate::register::row::{Claim, Status};
    use crate::register::validate::{
        Register, ValidationContext, parse_and_validate_bytes, parse_register_bytes, validate,
    };

    const COMPILED_CORTEX_05_BRIEF: &str = "Wall-clock to the return threshold of GATE-CORTEX-01 on one RTX 4090 is at most 1.25 times an incumbent's wall-clock for the comparable task, re-measured on the same card under the disclosure block of §36. Published context: about 410 s. This is parity, not advantage.";
    const COMPILED_AUTOPSY_03_BRIEF: &str = "Planted single causes: the planted factor ranks first in at least 90% of 200 failures in double precision, and in the single-precision lane for windows of at most 1 s, and the top factor changes in at most 30% of cases under 10⁻⁷ perturbation; the agreement between ten one-at-a-time forks and the full coalition table is recorded.";
    const COMPILED_TETHER_01_BRIEF: &str = "A fresh agent given only `robot-docs` completes 20 scripted studio tasks with at least 18 correct and no budget violation.";
    const COMPILED_TETHER_13_BRIEF: &str = "A fresh agent with only `robot-docs` completes 10 scripted tasks of the mission session with at least 9 correct, no budget violation and no instruction taken from a poisoned import. Second arm: with `solve.run`, serial turns per accepted design fall by the pre-registered factor or KILL-SOLVE fires.";

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("crates/frob-conformance sits two levels below repo root")
            .to_path_buf()
    }

    fn gates_bytes() -> Vec<u8> {
        if let Some(path) = std::env::var_os("FROB_GATES_FILE") {
            return fs::read(path).expect("read FROB_GATES_FILE");
        }
        fs::read(repo_root().join("registries/gates.toml")).expect("read registries/gates.toml")
    }

    fn load_register() -> Register {
        let bytes = gates_bytes();
        parse_and_validate_bytes(
            &bytes,
            "registries/gates.toml",
            &ValidationContext::default(),
        )
        .unwrap_or_else(|errs| {
            let lines: Vec<String> = errs
                .iter()
                .map(|v| {
                    format!(
                        "{} [{}]: {}",
                        v.gate_id.as_deref().unwrap_or("-"),
                        v.reason,
                        v.message
                    )
                })
                .collect();
            panic!("registries/gates.toml failed load:\n{}", lines.join("\n"));
        })
    }

    fn row_block<'a>(text: &'a str, id: &str) -> &'a str {
        let hdr = format!("[[gate]]\nid = \"{id}\"\n");
        let start = text
            .find(&hdr)
            .unwrap_or_else(|| panic!("{id}: missing [[gate]] block"));
        let body = start + "[[gate]]".len();
        let end_g = text[body..].find("\n[[gate]]\n").map(|e| body + e + 1);
        let end_a = text[body..].find("\n[[amendment]]\n").map(|e| body + e + 1);
        let end = match (end_g, end_a) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => text.len(),
        };
        &text[start..end]
    }

    #[test]
    fn late_counts() {
        let reg = load_register();
        let missing_conv: Vec<&str> = LATE_CONVERGENCE_IDS
            .iter()
            .copied()
            .filter(|id| reg.get(id).is_none())
            .collect();
        assert!(
            missing_conv.is_empty(),
            "missing late convergence gate(s): {missing_conv:?}"
        );
        let missing_kill: Vec<&str> = LATE_KILL_IDS
            .iter()
            .copied()
            .filter(|id| reg.get(id).is_none())
            .collect();
        assert!(
            missing_kill.is_empty(),
            "missing late kill gate(s): {missing_kill:?}"
        );

        let c = compute_late_counts(&reg);
        let nexar_conv = NEXAR_CONVERGENCE_IDS
            .iter()
            .filter(|id| reg.get(id).is_some())
            .count();
        assert_eq!(c.late_convergence, 76, "76 late convergence rows");
        assert_eq!(c.late_kill, 25, "25 late kill rows");
        assert_eq!(c.admission_total, 37, "32 admission + 5 sibling admission");
        assert_eq!(
            c.convergence_total,
            355 + nexar_conv,
            "279 compiled + 76 late + {nexar_conv} Nexar (UWM-11)"
        );
        assert_eq!(c.program_total, 14, "13 ten-fold + 1 schedule");
        assert_eq!(c.seeded_kill_total, 144, "119 compiled + 25 late");
        assert_eq!(
            c.seeded_total,
            550 + nexar_conv,
            "grand total 550 plan seeded + {nexar_conv} Nexar convergence rows"
        );

        // Synthetic register over the non-introduced rows + one further kill row entered by an
        // `introduce` amendment still gives seeded_total = 550 + nexar_conv, with introduced = 1.
        let intro_ids: BTreeSet<String> = reg
            .amendments
            .iter()
            .filter(|a| a.field == AmendmentField::Introduce)
            .map(|a| a.gate.clone())
            .collect();
        let mut seeded_only = reg.clone();
        seeded_only.gates.retain(|g| !intro_ids.contains(&g.id));
        seeded_only
            .amendments
            .retain(|a| a.field != AmendmentField::Introduce);
        let mut synth_src = seeded_only.print_toml();
        synth_src.push_str(
            "\n[[gate]]\nid = \"KILL-SYNTH-INTRO\"\nkind = \"kill\"\nsection = \"40.8\"\nconsumers = []\ntrigger = \"synthetic pilot falsifier\"\nfallback = \"keep baseline\"\ndecided = \"M3\"\nmode = \"pilot-before-funding\"\nreads = []\n\n[[amendment]]\nid = \"AMD-9901\"\ngate = \"KILL-SYNTH-INTRO\"\nfield = \"introduce\"\nold = \"\"\nnew = \"{ trigger = \\\"synthetic pilot falsifier\\\", fallback = \\\"keep baseline\\\", decided = \\\"M3\\\", mode = \\\"pilot-before-funding\\\", reads = [] }\"\nreason = \"synthetic introduction test\"\ndate = \"2026-12-02T10:00:00Z\"\ncommit = \"69ff5364c5f1c3db1d4b1a02f30cce848ffd5431\"\n",
        );
        let synth = parse_and_validate_bytes(
            synth_src.as_bytes(),
            "synthetic:introduced.toml",
            &ValidationContext::default(),
        )
        .expect("synthetic register with one introduced kill gate must load");
        let sc = compute_late_counts(&synth);
        assert_eq!(sc.seeded_total, 550 + nexar_conv);
        assert_eq!(sc.seeded_kill_total, 144);
        assert_eq!(sc.introduced, 1);

        // Printed register has no "added after the register was compiled" section (AC8).
        let printed =
            print_register_bytes(&gates_bytes()).expect("print_register_bytes must succeed");
        assert!(
            !printed
                .to_ascii_lowercase()
                .contains("added after the register was compiled"),
            "regenerated printout must not contain an 'added after the register was compiled' section"
        );
        assert!(
            printed.contains("### Verification program (§38)"),
            "regenerated printout must emit 'Verification program (§38)' with GATE-GAUNT-01 to -11"
        );
    }

    #[test]
    fn late_parts_by_exit() {
        let reg = load_register();
        let per = compute_late_parts_by_exit(&reg);
        assert_eq!(
            per,
            [8, 12, 23, 21, 16, 3, 4, 0, 3],
            "late convergence parts due at M0..M8"
        );
        assert_eq!(per.iter().sum::<usize>(), 90, "90 parts over 76 late gates");

        let mut three_part: Vec<&str> = Vec::new();
        let mut two_part: Vec<&str> = Vec::new();
        for &id in LATE_CONVERGENCE_IDS {
            let g = reg.get(id).unwrap_or_else(|| panic!("{id}: absent"));
            match g.parts.len() {
                3 => three_part.push(id),
                2 => two_part.push(id),
                1 => {}
                other => panic!("{id}: unexpected part count {other}"),
            }
        }
        three_part.sort_unstable();
        assert_eq!(three_part, ["GATE-FID-09", "GATE-WS-07"]);
        assert_eq!(two_part.len(), 10, "ten 2-part late gates: {two_part:?}");
        assert!(
            two_part.contains(&"GATE-MARROW-06"),
            "GATE-MARROW-06 must have M1 and M2 parts"
        );
        let marrow = reg.get("GATE-MARROW-06").expect("GATE-MARROW-06");
        let marrow_ms: Vec<&str> = marrow.parts.iter().map(|p| p.milestone.as_str()).collect();
        assert_eq!(marrow_ms, ["M1", "M2"]);
        assert_eq!(marrow.milestone.as_deref(), Some("M1"));
    }

    #[test]
    fn gaunt_11_has_one_part() {
        let reg = load_register();
        let g = reg.get("GATE-GAUNT-11").expect("GATE-GAUNT-11");
        assert_eq!(g.milestone.as_deref(), Some("M1"));
        assert!(!g.recurring, "GATE-GAUNT-11 is not recurring");
        assert_eq!(g.parts.len(), 1, "GATE-GAUNT-11 has exactly one part");
        assert_eq!(g.parts[0].milestone, "M1");
        assert_eq!(g.parts[0].scope.as_deref(), Some("first rows"));

        // GATE-GAUNT-02 recurs from M0 and covers every later exit where adopted rows land.
        let gaunt02 = reg.get("GATE-GAUNT-02").expect("GATE-GAUNT-02");
        assert!(gaunt02.recurring);
        assert_eq!(gaunt02.milestone.as_deref(), Some("M0"));

        // The nine adopted rows of §38.18 land at M0, M1, M2 (two), M3, M4, M6, M8 (two).
        assert_eq!(GAUNT_11_ADOPTED_ROWS.len(), 9);
        let mut by_due: BTreeMap<&str, usize> = BTreeMap::new();
        for &(_, _, due) in GAUNT_11_ADOPTED_ROWS {
            *by_due.entry(due).or_default() += 1;
            assert!(
                gaunt02.is_due_at(due),
                "GATE-GAUNT-02 must demand adopted row due at {due}"
            );
        }
        let expected_due: BTreeMap<&str, usize> = [
            ("M0", 1),
            ("M1", 1),
            ("M2", 2),
            ("M3", 1),
            ("M4", 1),
            ("M6", 1),
            ("M8", 2),
        ]
        .into_iter()
        .collect();
        assert_eq!(by_due, expected_due);

        // Verify all nine adopted row titles appear in §38.18 of the plan, and cross-check any
        // already-registered KA-841..KA-849 rows in registry/known_answers.toml.
        let plan =
            fs::read_to_string(repo_root().join("COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md"))
                .expect("read plan");
        for &(ka_id, title, _) in GAUNT_11_ADOPTED_ROWS {
            assert!(
                plan.contains(title),
                "{ka_id}: §38.18 missing adopted row `{title}`"
            );
        }
        let ka_path = repo_root().join("crates/frob-conformance/registry/known_answers.toml");
        if let Ok(ka_text) = fs::read_to_string(&ka_path) {
            for &(ka_id, _, expected_m) in GAUNT_11_ADOPTED_ROWS {
                let marker = format!("id = \"{ka_id}\"");
                if let Some(pos) = ka_text.find(&marker) {
                    // The row runs to the next table header, however long its text fields are.
                    let rest = &ka_text[pos..];
                    let slice = rest.find("\n[[").map_or(rest, |end| &rest[..end]);
                    assert!(
                        slice.contains(&format!("due = \"{expected_m}\""))
                            || slice.contains(&format!("milestone = \"{expected_m}\"")),
                        "{ka_id} in known_answers.toml must be due at {expected_m}"
                    );
                }
            }
        }
    }

    #[test]
    fn owner_readings_entered() {
        let reg = load_register();
        for &(id, expected) in OWNER_CONFIRMED_TWO_CLAIM {
            let g = reg.get(id).unwrap_or_else(|| panic!("{id}: absent"));
            assert_eq!(g.claim, Some(expected), "{id}: owner reading");
            for (pidx, p) in g.parts.iter().enumerate() {
                assert_ne!(
                    p.status,
                    Status::Blocked,
                    "{id}: part[{pidx}] must not be blocked"
                );
            }
        }
    }

    #[test]
    fn late_kills_by_exit() {
        let reg = load_register();
        let per = compute_late_kills_by_exit(&reg);
        assert_eq!(
            per,
            [0, 1, 4, 6, 9, 0, 4, 0, 2],
            "late kill decisions by exit M0..M8"
        );
        assert_eq!(
            per.iter().sum::<usize>(),
            26,
            "26 decisions for 25 late kill gates (KILL-COUPLING at M4 and M8)"
        );
        let coupling = reg.get("KILL-COUPLING").expect("KILL-COUPLING");
        assert_eq!(coupling.kill.decided.as_deref(), Some("M4"));
        assert_eq!(coupling.kill.reread, vec!["M8".to_owned()]);
        assert_eq!(coupling.kill.scope_kind, Some(ScopeKind::Clause));
    }

    #[test]
    fn neighbour_rule() {
        let src = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-X"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-X"
section = "25.99"
threshold = "fixture passes"
milestone = "M4"
tier = ["unassigned"]
controls = []

[[gate.part]]
milestone = "M4"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "KILL-X"
kind = "kill"
section = "25.99"
consumers = []
trigger = "GATE-X fails"
fallback = "keep baseline"
mode = "exit"
reads = ["GATE-X"]
"#;
        let reg = parse_and_validate_bytes(
            src.as_bytes(),
            "synthetic:neighbour.toml",
            &ValidationContext::default(),
        )
        .expect("synthetic kill row beside GATE-X loads");
        let kill = reg.get("KILL-X").expect("KILL-X");
        assert_eq!(
            resolve_neighbour_decided(kill, &reg).as_deref(),
            Some("M4"),
            "late kill row with no decided beside GATE-X at M4 must resolve to M4"
        );
    }

    #[test]
    fn four_amended_gates() {
        let reg = load_register();

        // 1. GATE-CORTEX-05: one threshold amendment, old == compiled brief, consumers contains 23.27.
        let cortex = reg.get("GATE-CORTEX-05").expect("GATE-CORTEX-05");
        assert!(
            cortex.consumers.iter().any(|c| c == "23.27"),
            "GATE-CORTEX-05 consumers must contain 23.27: {:?}",
            cortex.consumers
        );
        let cortex_amds: Vec<_> = reg
            .amendments
            .iter()
            .filter(|a| a.gate == "GATE-CORTEX-05" && a.field == AmendmentField::Threshold)
            .collect();
        assert_eq!(
            cortex_amds.len(),
            1,
            "GATE-CORTEX-05 must have exactly one threshold amendment"
        );
        assert_eq!(cortex_amds[0].old, COMPILED_CORTEX_05_BRIEF);
        assert_eq!(
            cortex.threshold.as_deref(),
            Some(cortex_amds[0].new.as_str())
        );
        assert!(
            cortex_amds[0].new.contains("GATE-CORTEX-20"),
            "GATE-CORTEX-05 amended threshold must cite GATE-CORTEX-20"
        );

        // 2. GATE-AUTOPSY-03: one threshold amendment, old == compiled brief, consumers contains 27.19.
        let autopsy = reg.get("GATE-AUTOPSY-03").expect("GATE-AUTOPSY-03");
        assert!(
            autopsy.consumers.iter().any(|c| c == "27.19"),
            "GATE-AUTOPSY-03 consumers must contain 27.19: {:?}",
            autopsy.consumers
        );
        let autopsy_amds: Vec<_> = reg
            .amendments
            .iter()
            .filter(|a| a.gate == "GATE-AUTOPSY-03" && a.field == AmendmentField::Threshold)
            .collect();
        assert_eq!(
            autopsy_amds.len(),
            1,
            "GATE-AUTOPSY-03 must have exactly one threshold amendment"
        );
        assert_eq!(autopsy_amds[0].old, COMPILED_AUTOPSY_03_BRIEF);
        assert_eq!(
            autopsy.threshold.as_deref(),
            Some(autopsy_amds[0].new.as_str())
        );
        assert!(
            autopsy_amds[0].new.contains("GATE-AUTOPSY-09"),
            "GATE-AUTOPSY-03 amended threshold must cite GATE-AUTOPSY-09"
        );

        // 3. GATE-TETHER-01 and GATE-TETHER-13: zero amendments, byte-unchanged brief, consumers 32.23.
        for (id, expected_brief) in [
            ("GATE-TETHER-01", COMPILED_TETHER_01_BRIEF),
            ("GATE-TETHER-13", COMPILED_TETHER_13_BRIEF),
        ] {
            let g = reg.get(id).unwrap_or_else(|| panic!("{id}: absent"));
            assert!(
                g.consumers.iter().any(|c| c == "32.23"),
                "{id} consumers must contain 32.23: {:?}",
                g.consumers
            );
            assert_eq!(
                g.threshold.as_deref(),
                Some(expected_brief),
                "{id} threshold must remain byte-for-byte unchanged"
            );
            let n_amds = reg.amendments.iter().filter(|a| a.gate == id).count();
            assert_eq!(n_amds, 0, "{id} must have zero amendments");
        }

        // Generated printout names the complement beside all four rows.
        let printed = print_register_bytes(&gates_bytes()).expect("print_register_bytes");
        for (id, sec) in [
            ("GATE-CORTEX-05", "§23.27"),
            ("GATE-TETHER-01", "§32.23"),
            ("GATE-TETHER-13", "§32.23"),
            ("GATE-AUTOPSY-03", "§27.19"),
        ] {
            let row_line = printed
                .lines()
                .find(|l| l.starts_with(&format!("| {id} |")))
                .unwrap_or_else(|| panic!("{id}: missing from printed register"));
            assert!(
                row_line.contains(sec),
                "{id}: printed row must name complement {sec}: {row_line}"
            );
        }
    }

    #[test]
    fn one_claim_or_blocked() {
        let reg = load_register();
        let findings = check_one_claim_or_blocked(&reg);
        assert!(
            findings.is_empty(),
            "two-claim reading violations:\n{}",
            findings.join("\n")
        );

        // Procedure test: "Known answer; Design comparison" with no owner reading -> blocked.
        let decision = classify_two_claim_reading(
            "Known answer; Design comparison",
            "On a held-out battery arm B beats arm A by at least 15%",
            None,
        );
        assert_eq!(decision.claim, Claim::DesignComparison);
        assert!(
            decision.blocked,
            "unconfirmed two-claim row must be blocked"
        );

        // Planted negative control: an unconfirmed two-claim row set to `not-run` with no detail
        // must be caught naming the row.
        let mut planted = reg.clone();
        let g = planted.get_mut("GATE-PHYLUM-09").expect("GATE-PHYLUM-09");
        g.parts[0].status = Status::NotRun;
        g.parts[0].detail = None;
        let bad = check_one_claim_or_blocked(&planted);
        assert!(
            bad.iter().any(|f| f.starts_with("GATE-PHYLUM-09:")),
            "unblocked two-claim row must be caught naming GATE-PHYLUM-09: {bad:?}"
        );
    }

    #[test]
    fn name_collisions() {
        let reg = load_register();
        let findings = check_name_collisions(&reg);
        assert!(
            findings.is_empty(),
            "name-collision check failed:\n{}",
            findings.join("\n")
        );

        // Planted RC-35: KILL-EXPODOMAIN with Sensorium's section fails the load naming it.
        let text = String::from_utf8(gates_bytes()).expect("UTF-8 gates.toml");
        let expo_blk = row_block(&text, "KILL-EXPODOMAIN");
        let sensorium_blk = expo_blk.replacen("section = \"24.22\"", "section = \"20.21\"", 1);
        assert_ne!(expo_blk, sensorium_blk);
        let bad_src = text.replacen(expo_blk, &sensorium_blk, 1);
        let errs = parse_and_validate_bytes(
            bad_src.as_bytes(),
            "planted:expodomain_sensorium.toml",
            &ValidationContext::default(),
        )
        .expect_err("KILL-EXPODOMAIN with Sensorium section must fail the load");
        assert!(
            errs.iter().any(|v| {
                v.gate_id.as_deref() == Some("KILL-EXPODOMAIN") && v.reason == "kill-name-collision"
            }),
            "expected kill-name-collision naming KILL-EXPODOMAIN, got {errs:?}"
        );

        // Second GATE-ARENA-13 row fails the load naming GATE-ARENA-13.
        let arena13 = row_block(&text, "GATE-ARENA-13");
        let dup_src = format!("{text}\n{arena13}");
        let dup_errs = parse_register_bytes(dup_src.as_bytes(), "planted:dup_arena13.toml")
            .expect_err("second GATE-ARENA-13 must fail the load");
        assert!(
            dup_errs.iter().any(|v| {
                v.gate_id.as_deref() == Some("GATE-ARENA-13") && v.reason == "duplicate-id"
            }),
            "expected duplicate-id naming GATE-ARENA-13, got {dup_errs:?}"
        );
    }

    #[test]
    fn no_truncated_brief() {
        let reg = load_register();
        let plan =
            fs::read_to_string(repo_root().join("COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md"))
                .expect("read COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md");
        let findings = check_no_truncated_brief(&reg, &plan);
        assert!(
            findings.is_empty(),
            "truncated or mismatched late briefs:\n{}",
            findings.join("\n")
        );

        // Planted RC-34: §40.9 fixed-width cut ending in "agre" must be caught naming the row.
        let mut planted = reg.clone();
        let g = planted.get_mut("GATE-SKEL-11").expect("GATE-SKEL-11");
        g.threshold = Some(
            "Known answer. On 10³ random trees with fixed joints the folded model's mass, first moment and pseudo-inertia equal the sums over the unfolded links exactly in rationals and to 10⁻¹² relative in double precision; forward dynamics of the folded model and of the unfolded model with the joints held as constraints on the referee agre".to_owned(),
        );
        let bad = check_no_truncated_brief(&planted, &plan);
        assert!(
            bad.iter()
                .any(|f| f.starts_with("GATE-SKEL-11:") && f.contains("RC-34")),
            "planted §40.9 cut brief must be caught naming GATE-SKEL-11 and RC-34: {bad:?}"
        );
    }

    #[test]
    fn gate_named_by_late_mechanism_exists_once() {
        let reg = load_register();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for g in &reg.gates {
            *counts.entry(g.id.as_str()).or_default() += 1;
        }
        for &id in LATE_CONVERGENCE_IDS
            .iter()
            .chain(LATE_KILL_IDS.iter())
            .chain(COMPILED_KILLS_NAMED_BY_LATE.iter())
        {
            assert_eq!(
                counts.get(id).copied().unwrap_or(0),
                1,
                "{id}: must occur in exactly one row"
            );
        }
        let coupling = reg.get("KILL-COUPLING").expect("KILL-COUPLING");
        assert_eq!(coupling.kill.decided.as_deref(), Some("M4"));
        assert_eq!(coupling.kill.reread, vec!["M8".to_owned()]);

        // Scratch copies repeating KILL-AUGUR-PROBE, KILL-RESPONSE, KILL-PACKET, KILL-TREEOP or
        // KILL-COUPLING fail the load naming the duplicate identifier.
        let text = String::from_utf8(gates_bytes()).expect("UTF-8 gates.toml");
        for &dup_id in COMPILED_KILLS_NAMED_BY_LATE
            .iter()
            .chain(["KILL-COUPLING"].iter())
        {
            let dup_blk = row_block(&text, dup_id);
            let planted = format!("{text}\n{dup_blk}");
            let errs = parse_register_bytes(planted.as_bytes(), "planted:dup_kill.toml")
                .expect_err(&format!("duplicate {dup_id} must fail the load"));
            assert!(
                errs.iter()
                    .any(|v| v.gate_id.as_deref() == Some(dup_id) && v.reason == "duplicate-id"),
                "expected duplicate-id naming {dup_id}, got {errs:?}"
            );
        }

        // Planted RC-43: a late kill gate with no `decided` milestone fails `validate` naming it.
        let mut missing_dec = reg.clone();
        missing_dec
            .get_mut("KILL-FOIL")
            .expect("KILL-FOIL")
            .kill
            .decided = None;
        let dec_errs = validate(&missing_dec, &ValidationContext::default());
        assert!(
            dec_errs.iter().any(|v| {
                v.gate_id.as_deref() == Some("KILL-FOIL") && v.reason == "kill-missing-decided"
            }),
            "late kill gate without decided must fail load naming KILL-FOIL: {dec_errs:?}"
        );
    }
}
