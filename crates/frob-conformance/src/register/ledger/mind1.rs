//! Fallback ledger, group 3 (`N40-25`): the seventeen kill gates of the mind's first part — estimation and
//! control (Reflex, with gaits and shields), learning (Cortex) and tasks and requirements (Arena).
//!
//! [`SEEDS`] is the ledger text of the seventeen rows, byte for byte; [`IDS_PATH`] the `--live --ids` list with
//! their seed hashes. KILL-ALTALGO is the group's one scoped row (`scope_kind = "algorithm"`, one decision per
//! alternative learning algorithm) and its one `pilot-before-funding` row. The trigger functions read the numeric
//! triggers exactly, beside the gates' own tolerances where the two differ (KILL-DISTILL's 70% beside
//! GATE-CORTEX-14's 90%): inside such a gap the gate fails and the kill gate does not fire.
//!
//! Determinism class D0: pure functions over their inputs; prints nothing (rule L-7).

use super::LedgerSeed;
use crate::register::kill::{KillMode, ScopeKind};

/// Repository-relative path of this group's `--live --ids` list (`<KILL-ID> <kill_row_seed_hash>`).
pub const IDS_PATH: &str = "crates/frob-conformance/tests/fixtures/kill_ledger/mind1.ids";

pub const KILL_ALTALGO: &str = "KILL-ALTALGO";
pub const KILL_FAMILY: &str = "KILL-FAMILY";
pub const KILL_DISTILL: &str = "KILL-DISTILL";
pub const KILL_INHERIT: &str = "KILL-INHERIT";
pub const KILL_ENERGY: &str = "KILL-ENERGY";
pub const KILL_SHIELD: &str = "KILL-SHIELD";

/// The seventeen seeded rows of the group (`N40-25` step 1), in ledger order.
pub const SEEDS: &[LedgerSeed] = &[
    LedgerSeed {
        id: "KILL-BASELINE",
        section: "22.18",
        consumers: &[],
        trigger: "GATE-REFLEX-02 fails (BET-06)",
        fallback: "Baseline synthesis is limited to the morphology classes that pass; others report `not-synthesizable` and route to training",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-REFLEX-02"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-ENERGY",
        section: "22.18",
        consumers: &[],
        trigger: "An exceedance under the premises survives one repair cycle at GATE-SHIELD-01",
        fallback: "The claim is withdrawn; the monitor remains as an alarm of class `Estimated`",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-SHIELD-01", "PILOT-C-31"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-GAIT",
        section: "22.18",
        consumers: &[],
        trigger: "GATE-GAIT-03 fails",
        fallback: "Orbits serve stability diagnostics and warm starts only; the atlas keeps supplying clocks and reward references; no design is ranked by an orbit",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-GAIT-03"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-MPC",
        section: "22.18",
        consumers: &[],
        trigger: "GATE-REFLEX-06 fails after one repair cycle",
        fallback: "The sampling controller is kept as a single-world CPU debugging aid; demonstrations come from the baseline and from specialists",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-REFLEX-06"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-RESIDUAL",
        section: "22.18",
        consumers: &[],
        trigger: "The pilot's falsifier holds, or at M4 the residual rung needs more than 50% of a specialist's steps on the corpus",
        fallback: "The residual rung is removed; the baseline remains a behaviour-cloning warm start",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SHIELD",
        section: "22.18",
        consumers: &[],
        trigger: "GATE-SHIELD-03 fails after one repair cycle",
        fallback: "The energy tier stays; barrier rows become reward penalties and alarms; nothing is called a shield",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-SHIELD-03", "PILOT-C-31-shield"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SKILL",
        section: "22.18",
        consumers: &[],
        trigger: "GATE-REFLEX-09 fails",
        fallback: "Keep the exact layer and its witnesses; drop the learned residual",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["GATE-REFLEX-09"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-TUBE",
        section: "22.18",
        consumers: &[],
        trigger: "GATE-SHIELD-05 fails, or the pilot's falsifier holds",
        fallback: "No tables are built; reduced-order barriers cover those subsystems",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["GATE-SHIELD-05", "PILOT-C-31-tube"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-ALTALGO",
        section: "23.23",
        consumers: &[],
        trigger: "For any one of the other algorithms of §23.22, its pilot's falsifier holds",
        fallback: "That algorithm is not built; PPO under the rules of §23.6 remains the trainer",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &[
            "PILOT-ALTALGO-01",
            "PILOT-ALTALGO-02",
            "PILOT-ALTALGO-03",
            "PILOT-ALTALGO-04",
            "PILOT-ALTALGO-05",
            "PILOT-ALTALGO-06",
        ],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-DISTILL",
        section: "23.23",
        consumers: &[],
        trigger: "Students stay below 70% of their teachers' requirement pass rate after one repair cycle",
        fallback: "Distillation is limited to the privileged-teacher case; warm starts come from behaviour cloning only",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-CORTEX-14", "PILOT-DISTILL-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-EQUIV",
        section: "23.23",
        consumers: &[],
        trigger: "GATE-CORTEX-03 fails (BET-07)",
        fallback: "Symmetry is used for augmentation and metamorphic testing only",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-CORTEX-03", "PILOT-EQUIV-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-FAMILY",
        section: "23.23",
        consumers: &[],
        trigger: "At GATE-CORTEX-11, return with no adaptation below 70% of specialists on more than half of the held-out set and fine-tuning above 20% of specialist steps; or the pilot's falsifier holds",
        fallback: "No family policy: specialists with inheritance from the nearest parent, and the baseline screens",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-CORTEX-11", "PILOT-FAMILY-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-GATREE",
        section: "23.23",
        consumers: &[],
        trigger: "GATE-CORTEX-17 fails",
        fallback: "The plain morphology transformer remains; `fs-ga` features are not used in policies",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["GATE-CORTEX-17", "PILOT-C-24"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-GYMADAPT",
        section: "23.23",
        consumers: &[],
        trigger: "GATE-CORTEX-16 fails",
        fallback: "Rival stacks drive the environment through the job interface of §32 in whole rollouts, and the ten-fold test records the added latency in its phase ledger",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-CORTEX-16", "PILOT-GYMADAPT-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-INHERIT",
        section: "23.23",
        consumers: &[],
        trigger: "Median parameter-edit cost above 60% of from-scratch steps, or the inherited arm more than 5% worse in over 20% of edits",
        fallback: "Every child trains from the class prior or from scratch; the mapping table is kept for loading policies",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-CORTEX-13", "PILOT-INHERIT-01"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-LEARNKERN",
        section: "23.23",
        consumers: &[],
        trigger: "GATE-CORTEX-02 fails after one repair cycle, or GATE-CORTEX-05 is missed by more than two times after one optimization pass",
        fallback: "The forward pass stays on the device; rollout storage is read back once per rollout and the learner runs on FrankenTorch on the CPU, with the lost throughput disclosed",
        decided: "M2",
        mode: KillMode::Exit,
        reads: &["GATE-CORTEX-02", "GATE-CORTEX-05"],
        reread: &[],
    },
    LedgerSeed {
        id: "KILL-SPEC-REWARD",
        section: "24.17",
        consumers: &[],
        trigger: "In the training pilot the arm with the added requirement term does not improve success over the shaped reward across five seeds",
        fallback: "Requirements stay acceptance metrics and search scores only; the added-term option leaves the task schema; margin-only training is offered only if it reaches 80% of the shaped arm's success",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &[],
        reread: &[],
    },
];

/// The scoped rows of the group: KILL-ALTALGO (per algorithm) and KILL-SHIELD (per morphology class,
/// `N40-03` Note #3 / `N22c-49` Round-4 Note #2).
pub const SCOPE_KINDS: &[(&str, ScopeKind)] = &[
    (KILL_ALTALGO, ScopeKind::Algorithm),
    (KILL_SHIELD, ScopeKind::Morphology),
];

/// The `scope_kind` a row of the group carries, if any.
#[must_use]
pub fn scope_kind(id: &str) -> Option<ScopeKind> {
    SCOPE_KINDS.iter().find(|(i, _)| *i == id).map(|(_, k)| *k)
}

/// A ratio `num / den` of two non-negative measured quantities (a share, a rate relative to a reference).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ratio {
    pub num: u64,
    pub den: u64,
}

impl Ratio {
    #[must_use]
    pub const fn new(num: u64, den: u64) -> Self {
        Self { num, den }
    }

    /// `self < p / q`, exactly.
    #[must_use]
    pub const fn below(self, p: u64, q: u64) -> bool {
        (self.num as u128) * (q as u128) < (p as u128) * (self.den as u128)
    }

    /// `self > p / q`, exactly.
    #[must_use]
    pub const fn above(self, p: u64, q: u64) -> bool {
        (self.num as u128) * (q as u128) > (p as u128) * (self.den as u128)
    }
}

/// KILL-FAMILY's measured clauses at GATE-CORTEX-11, or the pre-funding pilot's falsifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FamilyReading {
    /// Share of the held-out set on which the return with no adaptation is below 70% of the specialist's.
    pub held_out_below_70: Ratio,
    /// Fine-tuning steps as a share of the specialist's steps.
    pub fine_tune_share: Ratio,
    /// The pilot's falsifier holds.
    pub pilot_falsifier_holds: bool,
}

/// KILL-FAMILY: a conjunction of its two measured clauses (below 70% on more than half of the held-out set *and*
/// fine-tuning above 20% of specialist steps), or the pilot's falsifier. Either clause alone does not fire it
/// (RC-40).
#[must_use]
pub const fn kill_family_fired(r: FamilyReading) -> bool {
    (r.held_out_below_70.above(1, 2) && r.fine_tune_share.above(20, 100)) || r.pilot_falsifier_holds
}

/// GATE-CORTEX-14: students reach at least 90% of their teachers' requirement pass rate.
#[must_use]
pub const fn gate_cortex_14_passes(student_over_teacher: Ratio) -> bool {
    !student_over_teacher.below(90, 100)
}

/// KILL-DISTILL: students stay below 70% of their teachers' requirement pass rate after one repair cycle.
#[must_use]
pub const fn kill_distill_fired(student_over_teacher_after_repair: Ratio) -> bool {
    student_over_teacher_after_repair.below(70, 100)
}

/// KILL-INHERIT: median parameter-edit cost above 60% of from-scratch steps, or the inherited arm more than 5% worse
/// in over 20% of edits (`share_of_edits_worse_by_5` is the share of edits in which it is more than 5% worse).
#[must_use]
pub const fn kill_inherit_fired(median_cost: Ratio, share_of_edits_worse_by_5: Ratio) -> bool {
    median_cost.above(60, 100) || share_of_edits_worse_by_5.above(20, 100)
}

/// KILL-RESIDUAL: the pilot's falsifier holds, or at M4 the residual rung needs more than 50% of a specialist's
/// steps on the corpus.
#[must_use]
pub const fn kill_residual_fired(
    pilot_falsifier_holds: bool,
    steps_over_specialist: Ratio,
) -> bool {
    pilot_falsifier_holds || steps_over_specialist.above(1, 2)
}

/// KILL-LEARNKERN: GATE-CORTEX-02 fails after one repair cycle, or GATE-CORTEX-05 is missed by more than two times
/// after one optimization pass. `wall_clock_over_target` is the measured wall-clock over GATE-CORTEX-05's target
/// (1.25 times the incumbent's): the gate is missed when it exceeds 1, and by more than two times when it exceeds 2.
#[must_use]
pub const fn kill_learnkern_fired(
    cortex_02_fails_after_repair: bool,
    wall_clock_over_target: Ratio,
) -> bool {
    cortex_02_fails_after_repair || wall_clock_over_target.above(2, 1)
}

/// KILL-SPEC-REWARD's fallback: margin-only training is offered only if it reaches 80% of the shaped arm's success.
#[must_use]
pub const fn margin_only_offered(margin_over_shaped: Ratio) -> bool {
    !margin_over_shaped.below(80, 100)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::register::kill::{
        KillDueContext, KillOutcome, SeededKillRow, decisions_in_force, due_kill_gates,
    };
    use crate::register::ledger::seeded_kill_rows;
    use crate::register::validate::{Register, ValidationContext, parse_and_validate_bytes};

    const RHEX: &str = "efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef";

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn gates_text() -> String {
        fs::read_to_string(repo_root().join("registries/gates.toml"))
            .expect("read registries/gates.toml")
    }

    fn load(text: &str, ctx: &ValidationContext) -> Result<Register, Vec<String>> {
        parse_and_validate_bytes(text.as_bytes(), "planted.toml", ctx).map_err(|v| {
            v.iter()
                .map(|x| format!("{} {:?} {}", x.reason, x.gate_id, x.message))
                .collect()
        })
    }

    fn committed() -> Register {
        match load(&gates_text(), &ValidationContext::default()) {
            Ok(r) => r,
            Err(v) => panic!("registries/gates.toml does not load: {v:?}"),
        }
    }

    fn seeded_ids() -> BTreeSet<&'static str> {
        SEEDS.iter().map(|s| s.id).collect()
    }

    fn seed(id: &str) -> &'static LedgerSeed {
        SEEDS.iter().find(|s| s.id == id).expect("seeded row")
    }

    /// Replay base: this group's seeds, and every other kill row of `reg` (other groups) at its current text.
    fn replay_seeds(reg: &Register) -> BTreeMap<String, SeededKillRow> {
        let mut seeds = seeded_kill_rows(SEEDS);
        for g in reg
            .gates
            .iter()
            .filter(|g| g.is_kill() && !seeded_ids().contains(g.id.as_str()))
        {
            seeds.insert(
                g.id.clone(),
                SeededKillRow {
                    trigger: g.kill.trigger.clone().unwrap_or_default(),
                    fallback: g.kill.fallback.clone().unwrap_or_default(),
                    decided: g.kill.decided.clone(),
                    mode: g.kill.mode,
                    reads: g.kill.reads.clone(),
                },
            );
        }
        seeds
    }

    fn seeded_ctx(reg: &Register) -> ValidationContext {
        let mut ctx = ValidationContext::default();
        ctx.kill.seeded_kill_rows = Some(replay_seeds(reg));
        ctx
    }

    fn reasons_for(text: &str, ctx: &ValidationContext, id: &str) -> Vec<String> {
        match parse_and_validate_bytes(text.as_bytes(), "planted.toml", ctx) {
            Ok(_) => Vec::new(),
            Err(v) => v
                .iter()
                .filter(|x| x.gate_id.as_deref() == Some(id))
                .map(|x| x.reason.to_string())
                .collect(),
        }
    }

    fn entry(id: &str, exit: &str, scope: &str, outcome: &str) -> String {
        format!(
            "{{ exit = \"{exit}\", scope = \"{scope}\", outcome = \"{outcome}\", adr = \"docs/adr/ADR-{id}-{exit}.md\", date = \"2027-04-01\", session = \"s-decide\", receipts = [\"{RHEX}\"] }}"
        )
    }

    fn with_decisions(text: &str, id: &str, entries: &[String]) -> String {
        let at = text.find(&format!("id = \"{id}\"\n")).expect("row present");
        let end = text[at..].find("\n\n").map_or(text.len(), |e| at + e + 1);
        format!(
            "{}decision = [\n  {}\n]\n{}",
            &text[..end],
            entries.join(",\n  "),
            &text[end..]
        )
    }

    fn due_ids(reg: &Register, exit: &str) -> Vec<String> {
        due_kill_gates(reg, exit, &KillDueContext::default())
            .into_iter()
            .map(|i| i.gate_id)
            .filter(|g| seeded_ids().contains(g.as_str()))
            .collect()
    }

    #[test]
    fn seventeen_rows() {
        assert_eq!(SEEDS.len(), 17);
        assert_eq!(seeded_ids().len(), 17, "seed identifiers are unique");
        let reg = committed();
        for s in SEEDS {
            let rows: Vec<_> = reg.gates.iter().filter(|g| g.id == s.id).collect();
            assert_eq!(rows.len(), 1, "{} must be one row of the register", s.id);
            let g = rows[0];
            assert!(
                g.is_kill() && g.kill.mode_explicit,
                "{} is a kill record with its mode",
                s.id
            );
            assert!(g.kill.decisions.is_empty(), "{} is undecided", s.id);
            assert!(
                g.consumers.is_empty(),
                "{} has no consumer subsection",
                s.id
            );
            assert!(
                ["22.18", "23.23", "24.17"].contains(&g.section.as_str()),
                "{} owner {}",
                s.id,
                g.section
            );
            assert_eq!(g.kill.scope_kind, scope_kind(s.id), "{} scope_kind", s.id);
            assert!(g.kill.reread.is_empty(), "{} is decided once", s.id);
        }
    }

    #[test]
    fn text_equals_seed() {
        let reg = committed();
        for s in SEEDS {
            let g = reg.get(s.id).expect("row present");
            assert_eq!(
                g.kill.trigger.as_deref(),
                Some(s.trigger),
                "{} trigger",
                s.id
            );
            assert_eq!(
                g.kill.fallback.as_deref(),
                Some(s.fallback),
                "{} fallback",
                s.id
            );
            assert_eq!(
                g.kill.decided.as_deref(),
                Some(s.decided),
                "{} decided",
                s.id
            );
            assert_eq!(g.kill.mode, s.mode, "{} mode", s.id);
            assert_eq!(g.kill.reads, s.reads, "{} reads", s.id);
            assert_eq!(g.section, s.section, "{} owner section", s.id);
        }
        let list = fs::read_to_string(repo_root().join(IDS_PATH)).expect("read the ids list");
        let listed: Vec<(String, String)> = list
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .map(|l| {
                let mut it = l.split_whitespace();
                (
                    it.next().unwrap_or("").to_owned(),
                    it.next().unwrap_or("").to_owned(),
                )
            })
            .collect();
        let want: Vec<(String, String)> = SEEDS
            .iter()
            .map(|s| (s.id.to_owned(), s.seed_hash()))
            .collect();
        assert_eq!(
            listed, want,
            "{IDS_PATH} must list every row with kill_row_seed_hash"
        );
        let ctx = seeded_ctx(&reg);
        let text = gates_text();
        if let Err(v) = parse_and_validate_bytes(text.as_bytes(), "registries/gates.toml", &ctx) {
            let ours: Vec<_> = v
                .iter()
                .filter(|x| {
                    x.gate_id
                        .as_deref()
                        .is_some_and(|i| seeded_ids().contains(i))
                })
                .collect();
            assert!(
                ours.is_empty(),
                "replay from the seeds must be clean: {ours:?}"
            );
        }
        // RC-11: one changed character of a seeded fallback, with no amendment, is caught naming row and field.
        let anchor = "the mapping table is kept for loading policies";
        assert_eq!(text.matches(anchor).count(), 1);
        let edited = text.replacen(anchor, "the mapping table is kept for loading polices", 1);
        let errs = parse_and_validate_bytes(edited.as_bytes(), "rc11.toml", &ctx)
            .expect_err("edit caught");
        assert!(
            errs.iter()
                .any(|v| v.gate_id.as_deref() == Some(KILL_INHERIT)
                    && v.field.as_deref() == Some("fallback")),
            "a hand edit of KILL-INHERIT's fallback must name the row and field: {errs:?}"
        );
    }

    /// AC2 and AC6: the due sets by exit (1, 3, 10, 3 at M2, M3, M4, M8); KILL-ENERGY at M4, not M3.
    #[test]
    fn decided_by_exit() {
        let mut by_decided = [0usize; 9];
        for s in SEEDS {
            by_decided[s.decided[1..].parse::<usize>().expect("milestone")] += 1;
        }
        assert_eq!(by_decided, [0, 0, 1, 3, 10, 0, 0, 0, 3]);
        let reg = committed();
        let counts: Vec<usize> = (0..=8)
            .map(|m| due_ids(&reg, &format!("M{m}")).len())
            .collect();
        assert_eq!(counts, vec![0, 0, 1, 3, 10, 0, 0, 0, 3]);
        assert!(due_ids(&reg, "M4").iter().any(|g| g == KILL_ENERGY));
        assert!(
            !due_ids(&reg, "M3").iter().any(|g| g == KILL_ENERGY),
            "KILL-ENERGY is due at M4, not M3"
        );
        assert_eq!(due_ids(&reg, "M2"), ["KILL-LEARNKERN"]);
    }

    /// AC5 and RC-40: a conjunction of the two measured clauses, or the pilot's falsifier.
    #[test]
    fn family_trigger_is_conjunction() {
        let at = |below: u64, fine: u64, pilot: bool| FamilyReading {
            held_out_below_70: Ratio::new(below, 100),
            fine_tune_share: Ratio::new(fine, 100),
            pilot_falsifier_holds: pilot,
        };
        assert!(
            !kill_family_fired(at(60, 15, false)),
            "below 70% on 60% of the set, fine-tuning at 15%: not fired"
        );
        assert!(kill_family_fired(at(60, 25, false)), "both clauses: fired");
        assert!(
            !kill_family_fired(at(40, 25, false)),
            "fine-tuning clause alone: not fired"
        );
        assert!(
            !kill_family_fired(at(50, 25, false)),
            "half of the set is not more than half"
        );
        assert!(
            !kill_family_fired(at(60, 20, false)),
            "20% is not above 20%"
        );
        assert!(
            kill_family_fired(at(0, 0, true)),
            "the pilot's falsifier alone fires it"
        );
        let t = seed(KILL_FAMILY).trigger;
        assert!(
            t.contains("on more than half of the held-out set and fine-tuning above 20%"),
            "{t}"
        );
        assert!(t.contains("; or the pilot's falsifier holds"), "{t}");
    }

    /// Between GATE-CORTEX-14's 90% and KILL-DISTILL's 70% the gate fails and the kill gate does not fire.
    #[test]
    fn distill_gap() {
        let at80 = Ratio::new(80, 100);
        assert!(!gate_cortex_14_passes(at80) && !kill_distill_fired(at80));
        let at65 = Ratio::new(65, 100);
        assert!(!gate_cortex_14_passes(at65) && kill_distill_fired(at65));
        assert!(
            gate_cortex_14_passes(Ratio::new(90, 100)) && !kill_distill_fired(Ratio::new(70, 100))
        );
        assert!(seed(KILL_DISTILL).trigger.contains("below 70%"));
    }

    #[test]
    fn inherit_two_clauses() {
        assert!(
            kill_inherit_fired(Ratio::new(65, 100), Ratio::new(0, 1)),
            "median cost 65%: fired"
        );
        assert!(
            kill_inherit_fired(Ratio::new(30, 100), Ratio::new(25, 100)),
            "25% of edits worse: fired"
        );
        assert!(
            !kill_inherit_fired(Ratio::new(30, 100), Ratio::new(10, 100)),
            "neither clause: not fired"
        );
        assert!(
            !kill_inherit_fired(Ratio::new(60, 100), Ratio::new(20, 100)),
            "the boundaries are not above"
        );
        let t = seed(KILL_INHERIT).trigger;
        assert!(
            t.contains("above 60%") && t.contains("more than 5% worse in over 20% of edits"),
            "{t}"
        );
    }

    /// AC3: one decision per algorithm under `scope_kind = "algorithm"`; an algorithm never proposed is
    /// `not-reached`; the same entries on a copy of the row without `scope_kind` fail the load.
    #[test]
    fn altalgo_per_algorithm() {
        let reg = committed();
        assert_eq!(
            reg.get(KILL_ALTALGO).expect("row").kill.scope_kind,
            Some(ScopeKind::Algorithm)
        );
        assert_eq!(
            SEEDS.iter().filter(|s| scope_kind(s.id).is_some()).count(),
            2
        );
        let text = gates_text();
        let entries = [
            entry(KILL_ALTALGO, "M4", "algorithm:sac", "fired"),
            entry(KILL_ALTALGO, "M4", "algorithm:td3", "not-fired"),
            entry(
                KILL_ALTALGO,
                "M4",
                "algorithm:async-sharding",
                "not-reached",
            ),
        ];
        let planted = with_decisions(&text, KILL_ALTALGO, &entries);
        let r = load(&planted, &ValidationContext::default()).expect("per-algorithm entries load");
        let force = decisions_in_force(r.get(KILL_ALTALGO).expect("row"), &r);
        assert_eq!(force.len(), 3);
        assert!(!force.contains_key(&None), "no whole-row entry");
        assert_eq!(
            force[&Some("algorithm:sac".to_owned())].outcome,
            KillOutcome::Fired
        );
        assert_eq!(
            force[&Some("algorithm:async-sharding".to_owned())].outcome,
            KillOutcome::NotReached
        );
        let unscoped = planted.replacen("scope_kind = \"algorithm\"\n", "", 1);
        assert_ne!(unscoped, planted);
        let errs = load(&unscoped, &ValidationContext::default())
            .expect_err("scope without scope_kind refused");
        assert!(
            errs.iter().any(|e| e.starts_with("decision-scope-invalid")),
            "{errs:?}"
        );
        // A scope of another kind is refused on the scoped row.
        let other = [entry(KILL_ALTALGO, "M4", "family:sac", "fired")];
        let errs = load(
            &with_decisions(&text, KILL_ALTALGO, &other),
            &ValidationContext::default(),
        )
        .expect_err("family scope refused");
        assert!(
            errs.iter().any(|e| e.starts_with("decision-scope-invalid")),
            "{errs:?}"
        );
    }

    /// `N22c-49` Round-4 Note #2 / `N40-03` Note #3: KILL-SHIELD carries `scope_kind = "morphology"`
    /// so `N22b-28` can record per-class decisions (`morphology:wheeled`, `morphology:legged`).
    #[test]
    fn shield_per_morphology() {
        let reg = committed();
        assert_eq!(
            reg.get(KILL_SHIELD).expect("row").kill.scope_kind,
            Some(ScopeKind::Morphology)
        );
        let text = gates_text();
        let entries = [
            entry(KILL_SHIELD, "M4", "morphology:wheeled", "not-fired"),
            entry(KILL_SHIELD, "M4", "morphology:legged", "fired"),
        ];
        let planted = with_decisions(&text, KILL_SHIELD, &entries);
        let r = load(&planted, &ValidationContext::default())
            .expect("per-morphology KILL-SHIELD entries load");
        let force = decisions_in_force(r.get(KILL_SHIELD).expect("row"), &r);
        assert_eq!(force.len(), 2);
        assert_eq!(
            force[&Some("morphology:wheeled".to_owned())].outcome,
            KillOutcome::NotFired
        );
        assert_eq!(
            force[&Some("morphology:legged".to_owned())].outcome,
            KillOutcome::Fired
        );
        let bad = [entry(KILL_SHIELD, "M4", "morphology:flying", "fired")];
        let errs = load(
            &with_decisions(&text, KILL_SHIELD, &bad),
            &ValidationContext::default(),
        )
        .expect_err("unknown morphology class refused");
        assert!(
            errs.iter().any(|e| e.starts_with("decision-scope-invalid")),
            "{errs:?}"
        );
    }

    /// AC4: KILL-ALTALGO `pilot-before-funding`, the other sixteen `exit`.
    #[test]
    fn modes() {
        let reg = committed();
        for s in SEEDS {
            let want = if s.id == KILL_ALTALGO {
                KillMode::PilotBeforeFunding
            } else {
                KillMode::Exit
            };
            assert_eq!(s.mode, want, "{} seed mode", s.id);
            assert_eq!(reg.get(s.id).expect("row").kill.mode, want, "{} mode", s.id);
        }
        assert_eq!(
            reg.get(KILL_ALTALGO).expect("row").kill.reads.len(),
            6,
            "the six pilot records"
        );
    }

    /// RC-10: KILL-DISTILL's trigger lowered by an amendment dated after GATE-CORTEX-14's first receipt is refused.
    #[test]
    fn trigger_lowered_after_receipt() {
        let text = gates_text();
        let reg = committed();
        let old = seed(KILL_DISTILL).trigger;
        let lowered = old.replacen("below 70%", "below 60%", 1);
        assert_ne!(lowered, old);
        let live = format!("trigger = \"{old}\"");
        assert_eq!(text.matches(&live).count(), 1);
        let planted = |date: &str| {
            format!(
                "{}\n[[amendment]]\nid = \"AMD-9025\"\ngate = \"{KILL_DISTILL}\"\nfield = \"trigger\"\nold = \"{old}\"\nnew = \"{lowered}\"\nreason = \"students closer than expected\"\ndate = \"{date}\"\ncommit = \"2525252525252525252525252525252525252525\"\n",
                text.replacen(&live, &format!("trigger = \"{lowered}\""), 1)
            )
        };
        let mut ctx = seeded_ctx(&reg);
        ctx.kill.gate_earliest_receipt_ts.insert(
            "GATE-CORTEX-14".to_owned(),
            "2027-09-01T12:00:00Z".to_owned(),
        );
        let late = reasons_for(&planted("2027-09-01T13:00:00Z"), &ctx, KILL_DISTILL);
        assert!(
            late.iter().any(|r| r == "amended-after-measurement"),
            "{late:?}"
        );
        assert!(reasons_for(&planted("2027-09-01T11:00:00Z"), &ctx, KILL_DISTILL).is_empty());
    }

    /// The known answers: each threshold on both sides, and stated by the seeded text.
    #[test]
    fn thresholds_known_answers() {
        assert!(
            kill_residual_fired(false, Ratio::new(51, 100))
                && !kill_residual_fired(false, Ratio::new(50, 100))
        );
        assert!(kill_residual_fired(true, Ratio::new(0, 1)));
        assert!(
            kill_learnkern_fired(false, Ratio::new(201, 100))
                && !kill_learnkern_fired(false, Ratio::new(2, 1))
        );
        assert!(kill_learnkern_fired(true, Ratio::new(1, 1)));
        assert!(
            margin_only_offered(Ratio::new(80, 100)) && !margin_only_offered(Ratio::new(79, 100))
        );
        for (id, words) in [
            (
                "KILL-RESIDUAL",
                &["more than 50% of a specialist's steps"][..],
            ),
            (KILL_DISTILL, &["below 70%"][..]),
            (KILL_FAMILY, &["below 70%", "above 20%"][..]),
            (
                KILL_INHERIT,
                &["above 60%", "more than 5% worse", "over 20% of edits"][..],
            ),
            ("KILL-LEARNKERN", &["more than two times"][..]),
        ] {
            for w in words {
                assert!(seed(id).trigger.contains(w), "{id} states {w}");
            }
        }
        assert!(
            seed("KILL-SPEC-REWARD")
                .fallback
                .contains("80% of the shaped arm's success")
        );
    }
}
