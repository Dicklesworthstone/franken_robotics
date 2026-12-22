#![deny(unsafe_code)]

//! Reflex chapter gate register audit, pass/threshold-amendment checks, and linkage
//! report (`N22c-49`, §22.18, §22.20–§22.25, §40.1, §40.3, §40.4, §40.7, §40.8).
//!
//! Covers all 23 Reflex convergence gates (`GATE-REFLEX-01`..=`11`, `GATE-GAIT-01`..=`05`,
//! `GATE-SHIELD-01`..=`07`) and all 12 Reflex kill gates (`KILL-BASELINE`, `KILL-RESIDUAL`,
//! `KILL-MPC`, `KILL-GAIT`, `KILL-SKILL`, `KILL-ENERGY`, `KILL-SHIELD`, `KILL-TUBE`,
//! `KILL-SOILLIFT`, `KILL-MPCRECORD`, `KILL-FREEPERIOD`, `KILL-STRIDESEQ`).
//!
//! Creates no gate or kill record: `registries/gates.toml` (`N40-02`, `N40-10`, `N40-25`,
//! `N40-29`) remains the single authoritative store. Owner declarations for the 23 gates live
//! in `crates/frob-control/contract.toml` (`GATE-REFLEX-01`..=`11`),
//! `crates/frob-gait/contract.toml` (`GATE-GAIT-01`..=`05`), and
//! `crates/frob-shield/contract.toml` (`GATE-SHIELD-01`..=`07`), and are read exclusively via
//! `frob_core::contract::read_gate_decls` (`N34x-02`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr writes (rule L-7).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use frob_core::canon::{CanonError, Canonical, CanonicalBytes, Value as CanonValue, to_canonical};
use frob_core::contract::{ClaimKind, GateDecl, GateRole, read_gate_decls};
use frob_core::testkit::registry::Control;

use crate::control_matrix::parse_tier_spec;
use crate::register::kill::{AmendmentField, KillMode, ScopeKind};
use crate::register::milestones::MilestoneId;
use crate::register::row::{Claim, Status};
use crate::register::validate::{GateRow, Kind, Register};
use crate::register_agreement::missing_brief_numbers;

/// Repository-relative paths to Reflex's three crate contracts holding the 23 owner declarations.
pub const REFLEX_CONTRACT_PATHS: [&str; 3] = [
    "crates/frob-control/contract.toml",
    "crates/frob-gait/contract.toml",
    "crates/frob-shield/contract.toml",
];

/// Canonical report schema identifier.
pub const REFLEX_REPORT_SCHEMA: &str = "frob.register.reflex/1";

/// Ordered list of all 23 Reflex convergence gate identifiers.
pub const REFLEX_GATE_IDS: [&str; 23] = [
    "GATE-REFLEX-01",
    "GATE-REFLEX-02",
    "GATE-REFLEX-03",
    "GATE-REFLEX-04",
    "GATE-REFLEX-05",
    "GATE-REFLEX-06",
    "GATE-REFLEX-07",
    "GATE-REFLEX-08",
    "GATE-REFLEX-09",
    "GATE-REFLEX-10",
    "GATE-REFLEX-11",
    "GATE-GAIT-01",
    "GATE-GAIT-02",
    "GATE-GAIT-03",
    "GATE-GAIT-04",
    "GATE-GAIT-05",
    "GATE-SHIELD-01",
    "GATE-SHIELD-02",
    "GATE-SHIELD-03",
    "GATE-SHIELD-04",
    "GATE-SHIELD-05",
    "GATE-SHIELD-06",
    "GATE-SHIELD-07",
];

/// The six late-subsection Reflex gates folded into the main register by `N40-10`.
pub const REFLEX_LATE_GATE_IDS: [&str; 6] = [
    "GATE-REFLEX-10",
    "GATE-REFLEX-11",
    "GATE-SHIELD-06",
    "GATE-SHIELD-07",
    "GATE-GAIT-04",
    "GATE-GAIT-05",
];

/// Ordered list of all 12 Reflex kill-gate identifiers (8 table + 4 late).
pub const REFLEX_KILL_IDS: [&str; 12] = [
    "KILL-BASELINE",
    "KILL-RESIDUAL",
    "KILL-MPC",
    "KILL-GAIT",
    "KILL-SKILL",
    "KILL-ENERGY",
    "KILL-SHIELD",
    "KILL-TUBE",
    "KILL-SOILLIFT",
    "KILL-MPCRECORD",
    "KILL-FREEPERIOD",
    "KILL-STRIDESEQ",
];

/// The four late-subsection Reflex kill gates folded into the main register by `N40-29`.
pub const REFLEX_LATE_KILL_IDS: [&str; 4] = [
    "KILL-SOILLIFT",
    "KILL-MPCRECORD",
    "KILL-FREEPERIOD",
    "KILL-STRIDESEQ",
];

/// All 21 Reflex counterexample IDs seeded by `N22-CX` (`CX-234..=CX-245`, `CX-513..=CX-521`).
pub const REFLEX_CX_IDS: [&str; 21] = [
    "CX-234", "CX-235", "CX-236", "CX-237", "CX-238", "CX-239", "CX-240", "CX-241", "CX-242",
    "CX-243", "CX-244", "CX-245", "CX-513", "CX-514", "CX-515", "CX-516", "CX-517", "CX-518",
    "CX-519", "CX-520", "CX-521",
];

/// Target-wording tokens forbidden in a `pass` part's `measured` field (`N22c-49` AC2).
const FORBIDDEN_TARGET_PHRASES: &[&str] = &[
    "at least", "at most", "target", "not-run", "not run", "tbd", "todo",
];

/// One expected `[[gate.part]]` slot of a Reflex gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReflexPartSpec {
    pub milestone: &'static str,
    pub register_scope: &'static str,
}

/// Static specification of one of the 23 Reflex convergence gates (`N22c-49`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReflexGateSpec {
    pub id: &'static str,
    pub owner_crate: &'static str,
    pub claim: Claim,
    pub section: &'static str,
    pub parts: &'static [ReflexPartSpec],
    pub expected_tiers: &'static [&'static str],
    pub measured_by: &'static [&'static str],
    pub script: &'static str,
    pub kill_gate: Option<&'static str>,
    pub bet_link: Option<&'static str>,
    pub full_criterion: &'static str,
}

/// Static specification of one of the 12 Reflex kill gates (`N22c-49`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReflexKillSpec {
    pub id: &'static str,
    pub section: &'static str,
    pub decided: &'static str,
    pub mode: KillMode,
    pub reads: &'static [&'static str],
    pub scope_kind: Option<ScopeKind>,
    pub decision_bead: &'static str,
    pub allow_receipt_filter_read: bool,
}

/// Authoritative specifications of all 23 Reflex convergence gates (`N22c-49`).
pub const REFLEX_GATE_SPECS: [ReflexGateSpec; 23] = [
    ReflexGateSpec {
        id: "GATE-REFLEX-01",
        owner_crate: "frob-control",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[
            ReflexPartSpec {
                milestone: "M1",
                register_scope: "referee",
            },
            ReflexPartSpec {
                milestone: "M2",
                register_scope: "`batch-cpu`",
            },
            ReflexPartSpec {
                milestone: "M3",
                register_scope: "all but tracked and hybrid",
            },
            ReflexPartSpec {
                milestone: "M4",
                register_scope: "",
            },
        ],
        expected_tiers: &["G1:referee", "G1:lockstep"],
        measured_by: &[
            "BD-118", "N22c-01", "N22c-47", "BD-247", "N22a-21", "N22c-48",
        ],
        script: "scripts/e2e/control_synth_first_archetypes.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "Each archetype stands for 10 s and traverses 5 m of flat ground under its baseline controller: at M1 the first archetypes (`quad-mammal`, `humanoid`, `diff-drive`, `mecanum`) on `referee` only, restricted to those whose contact law exists at M1 and whose contact count fits the referee's 21-contact cap; at M2 the same set on `batch-cpu`; at M3 all eighteen on `batch-cpu`, except tracked and hybrid archetypes, which follow at M4 with their contact laws.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-02",
        owner_crate: "frob-control",
        claim: Claim::DesignComparison,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M3",
            register_scope: "",
        }],
        expected_tiers: &["G1:lockstep"],
        measured_by: &["BD-249"],
        script: "scripts/e2e/reflex_corpus_baseline.sh",
        kill_gate: Some("KILL-BASELINE"),
        bet_link: Some("BET-06"),
        full_criterion: "At least 80% of corpus designs that pass `design check` traverse 5 m, as a paired 95% lower bound. Potency control: every corpus design with a planted control-relevant defect fails.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-03",
        owner_crate: "frob-control",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M1",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:referee"],
        measured_by: &["N22a-05", "BD-114"],
        script: "scripts/e2e/control_estimate.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "Filter consistency inside χ² bounds on the simulated IMU; position drift under 2% of distance on a flat trot, scored by the gauge rule; the filter's linearization has the four-dimensional null space of position and yaw; the comparator's `overconfident` flag fires on a planted bias.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-04",
        owner_crate: "frob-control",
        claim: Claim::DesignComparison,
        section: "22.18",
        parts: &[
            ReflexPartSpec {
                milestone: "M3",
                register_scope: "legged, wheeled",
            },
            ReflexPartSpec {
                milestone: "M4",
                register_scope: "tracked, hybrid",
            },
        ],
        expected_tiers: &["G1:lockstep"],
        measured_by: &["BD-328"],
        script: "scripts/e2e/rank_agreement_rungs.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "Rank agreement of the baseline rung with trained specialists on 30 to 40 designs per morphology class and task family, thresholds fixed before data: a Kendall τ whose lower 95% bound is at least 0.7 lets the rung select; at least 0.5 lets it discard the bottom half; below 0.5 the rung removes only designs that fail outright and its results are labelled `baseline-only: unranked`.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-05",
        owner_crate: "frob-control",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M3",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G5:referee", "G5:strict"],
        measured_by: &["BD-251"],
        script: "scripts/e2e/reflex_control_programs.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "A zero residual reproduces the baseline's digests; every command has a layer record; a planted infeasible program yields a certificate that checks exactly and a fallback event; a run that needs commands beyond the envelope is marked `actuator-infeasible`.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-06",
        owner_crate: "frob-control",
        claim: Claim::DesignComparison,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:cuda"],
        measured_by: &["BD-331"],
        script: "scripts/e2e/reflex_mpc_gate.sh",
        kill_gate: Some("KILL-MPC"),
        bet_link: Some("BET-27"),
        full_criterion: "Sampling controller on the pilot design set: success at least 60% within three episodes; median at most 1 GPU-minute per 20 s quadruped episode and 6 per humanoid episode; Kendall τ against specialists at least 0.5; FROB-REF-817 fires on a planted acceptance request that has no frozen planner record; the controlled world's digest does not change with the fork count.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-07",
        owner_crate: "frob-control",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:referee"],
        measured_by: &["BD-327"],
        script: "scripts/e2e/control_symmetry.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "Planted asymmetries (side slope, off-centre payload, front-only sensor, one-sided patch) remove exactly the expected generators; the two-latch fixture passes in law and fails tied; the event identity holds within tolerance on regular landings and is flagged on grazing ones.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-08",
        owner_crate: "frob-control",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:auditor"],
        measured_by: &["BD-336"],
        script: "scripts/e2e/skill_exact_layer.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "Skill exact layer: both hand fixtures reproduce; 4 of 4 infeasible bodies are refused with certificates that check exactly; feasible witnesses replay; the {stable, fall} refinement is refused.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-09",
        owner_crate: "frob-control",
        claim: Claim::DesignComparison,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M8",
            register_scope: "",
        }],
        expected_tiers: &["G1:lockstep"],
        measured_by: &["N22b-07"],
        script: "scripts/e2e/skill_transport.sh",
        kill_gate: Some("KILL-SKILL"),
        bet_link: None,
        full_criterion: "Learned residual transport: at least 18 of 20 feasible unseen bodies within 3 percentage points of tuned baselines with no adaptation, both cost denominators reported.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-10",
        owner_crate: "frob-control",
        claim: Claim::DesignComparison,
        section: "22.20",
        parts: &[ReflexPartSpec {
            milestone: "M6",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:referee"],
        measured_by: &["N22c-25"],
        script: "scripts/e2e/gate_reflex_10.sh",
        kill_gate: Some("KILL-SOILLIFT"),
        bet_link: None,
        full_criterion: "Linear recovery to 10⁻⁹; the absolute-value control returns 0.25 against 0.5 and that fit is denied admission; empirical coverage of the simultaneous 95% band at least 0.93 on 1,000 held-out trajectories; closed-loop tracking error with the lifted planner within 10% of the compiled-model planner's on 100 episodes paired by world address; planner cost per tick at least ten times lower at that accuracy; every out-of-regime query refused.",
    },
    ReflexGateSpec {
        id: "GATE-REFLEX-11",
        owner_crate: "frob-control",
        claim: Claim::Fidelity,
        section: "22.22",
        parts: &[ReflexPartSpec {
            milestone: "M3",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G2:referee"],
        measured_by: &["N22c-33"],
        script: "scripts/e2e/gate_reflex_11.sh",
        kill_gate: Some("KILL-MPCRECORD"),
        bet_link: None,
        full_criterion: "The cart: the privileged run is refused as evidence, and the nominal-model planner overruns by 0.612 m within 1% on the slippery draws. On the M3 corpus, every delivered-controller verdict on the fast tier survives promotion to the referee plant or is labelled `tier-sensitive`; the measured 99th-percentile planning time fits the control period on the named computer in at least 99% of ticks; the phase ledger prints the lane's cost beside the cost of training once.",
    },
    ReflexGateSpec {
        id: "GATE-GAIT-01",
        owner_crate: "frob-gait",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:referee", "G2:referee"],
        measured_by: &["BD-333", "N22a-38"],
        script: "scripts/e2e/gait_orbit.sh",
        kill_gate: None,
        bet_link: Some("BET-26"),
        full_criterion: "Rimless-wheel fixed point and multiplier within 10⁻⁶; compass-gait multipliers within 10⁻⁶ of an independent high-precision computation; the planted transverse instability is found and the restricted computation is marked incomplete; the monodromy assembled from the twisted factor equals the direct Jacobian of the full stride.",
    },
    ReflexGateSpec {
        id: "GATE-GAIT-02",
        owner_crate: "frob-gait",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:referee", "G1:strict"],
        measured_by: &["BD-334", "N22a-39"],
        script: "scripts/e2e/gait_gradient.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "On a 100-case suite: in at least 72 of 80 regular cases the gradient's cosine against central differences is at least 0.95; all 20 grazing and fold controls are labelled or refused; no case is refused for simultaneity alone; the bar fixture returns rest, v/4 and the sign of the coupling term.",
    },
    ReflexGateSpec {
        id: "GATE-GAIT-03",
        owner_crate: "frob-gait",
        claim: Claim::DesignComparison,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:lockstep"],
        measured_by: &["BD-335"],
        script: "scripts/e2e/gait_orbit_screening_gate.sh",
        kill_gate: Some("KILL-GAIT"),
        bet_link: Some("BET-26"),
        full_criterion: "Continuation succeeds on at least 50% of 10% design perturbations; median solve at most 10 minutes of CPU; Kendall τ of at least 0.5 between orbit cost of transport and specialists on the calibration set; the measured solve cost is recorded beside the published range.",
    },
    ReflexGateSpec {
        id: "GATE-GAIT-04",
        owner_crate: "frob-gait",
        claim: Claim::KnownAnswer,
        section: "22.23",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:referee"],
        measured_by: &["N22c-38"],
        script: "scripts/e2e/gate_gait_04.sh",
        kill_gate: Some("KILL-FREEPERIOD"),
        bet_link: None,
        full_criterion: "On the planar loop the section and bordered forms agree with the closed forms to 10⁻⁹ on the multiplier, on dr*/dμ and on dT*/dμ; a stroboscopic solve of the same loop is refused, and is not reported as a fold. The rimless wheel and the compass gait pass through the autonomous path with the trivial multiplier removed and listed.",
    },
    ReflexGateSpec {
        id: "GATE-GAIT-05",
        owner_crate: "frob-gait",
        claim: Claim::KnownAnswer,
        section: "22.24",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host"],
        measured_by: &["N22c-42"],
        script: "scripts/e2e/gate_gait_05.sh",
        kill_gate: Some("KILL-STRIDESEQ"),
        bet_link: None,
        full_criterion: "The counterexample returns the eigenvalue 3/4 + 1/√2 to 10⁻¹², the per-stride bound 1.2071 and the word (A, B); a pair of commuting contractions returns `stable-under-switching` with a common matrix that the checker verifies in exact rationals; a mutant that tests each mode alone labels the counterexample stable and fails.",
    },
    ReflexGateSpec {
        id: "GATE-SHIELD-01",
        owner_crate: "frob-shield",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:auditor", "G1:referee"],
        measured_by: &["N22b-15", "BD-337"],
        script: "scripts/e2e/gate_shield_01.sh",
        kill_gate: Some("KILL-ENERGY"),
        bet_link: Some("BET-25"),
        full_criterion: "Energy tier: the worked card reproduces; no exceedance over 10⁴ randomized contact sequences with μ in [0, 5], restitution in [0, 1] and every contact law; a budget with a planted unlisted spring is refused; a payload-only budget shows an exceedance.",
    },
    ReflexGateSpec {
        id: "GATE-SHIELD-02",
        owner_crate: "frob-shield",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:referee"],
        measured_by: &["BD-338"],
        script: "scripts/e2e/shield_runtime.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "The single-row projection equals the exact minimizer with zero box violations; the worked example gives (1, 0.5); a planted non-convergent multi-row instance invokes the backup; no command leaves the filter without passing the optimality check or coming from the backup.",
    },
    ReflexGateSpec {
        id: "GATE-SHIELD-03",
        owner_crate: "frob-shield",
        claim: Claim::DesignComparison,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:lockstep"],
        measured_by: &["BD-339"],
        script: "scripts/e2e/gate_shield_03.sh",
        kill_gate: Some("KILL-SHIELD"),
        bet_link: Some("BET-25"),
        full_criterion: "5,000 in-envelope and 5,000 shifted-world episodes with independent breach labels: in-envelope violations within the stated bound; shifted results reported separately; at least 85% of unshielded return; at most 5% added step cost.",
    },
    ReflexGateSpec {
        id: "GATE-SHIELD-04",
        owner_crate: "frob-shield",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:lockstep"],
        measured_by: &["BD-340"],
        script: "scripts/e2e/gate_shield_04.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "Measured margin: empirical coverage at least 1 − α − 0.01 on 10⁴ held-out episodes of the calibrated family; a planted change of policy trips FROB-REF-457; a planted drift trips the alarm.",
    },
    ReflexGateSpec {
        id: "GATE-SHIELD-05",
        owner_crate: "frob-shield",
        claim: Claim::KnownAnswer,
        section: "22.18",
        parts: &[ReflexPartSpec {
            milestone: "M8",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:referee"],
        measured_by: &["N22b-35"],
        script: "scripts/e2e/shield_table_braking.sh",
        kill_gate: Some("KILL-TUBE"),
        bet_link: None,
        full_criterion: "Reachable-set table: zero false admissions in 5,000 in-envelope episodes on the braking fixture; `uncovered` outside the table.",
    },
    ReflexGateSpec {
        id: "GATE-SHIELD-06",
        owner_crate: "frob-shield",
        claim: Claim::KnownAnswer,
        section: "22.21",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host", "G1:referee", "G1:strict"],
        measured_by: &["N22c-29"],
        script: "scripts/e2e/gate_shield_06.sh",
        kill_gate: None,
        bet_link: Some("BET-25"),
        full_criterion: "On the referee and on the `strict` profile, over 1,000 paired episodes with v₀ drawn from [1, 3] m/s and friction pairs from [0.3, 0.8]: the two transcripts are bit-equal before the first braking tick in every pair. Arm 1 violates in the low-friction world in every episode whose stopping distance exceeds its trigger range, with the overshoot within 1 mm of the closed form. Arm 2 has no violation in 10⁴ episodes. The mutant without the inter-sample term produces at least one violation, none larger than v₀·Δt. `shield.fit` refuses Arm 1's monitored-assumption listing and prints both admitting changes.",
    },
    ReflexGateSpec {
        id: "GATE-SHIELD-07",
        owner_crate: "frob-shield",
        claim: Claim::KnownAnswer,
        section: "22.25",
        parts: &[ReflexPartSpec {
            milestone: "M4",
            register_scope: "",
        }],
        expected_tiers: &["G1:host"],
        measured_by: &["N22c-46"],
        script: "scripts/e2e/gate_shield_07.sh",
        kill_gate: None,
        bet_link: None,
        full_criterion: "The four sampled-damping rows are exact. `shield.fit` refuses 300 N·s/m at 10 ms on an inertia of 1 kg and admits 100 N·s/m. Over 10⁴ random triples (M̄, K_d, h) with 2·M̄ − h·K_d ⪰ 0 the ledger's stored energy at ticks never increases, and each of 10³ planted violations shows an increase. The continuous-time identity remains a theorem card.",
    },
];

/// Authoritative specifications of all 12 Reflex kill gates (`N22c-49`).
pub const REFLEX_KILL_SPECS: [ReflexKillSpec; 12] = [
    ReflexKillSpec {
        id: "KILL-BASELINE",
        section: "22.18",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-REFLEX-02"],
        scope_kind: None,
        decision_bead: "N22c-14",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-RESIDUAL",
        section: "22.18",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &[],
        scope_kind: None,
        decision_bead: "N22c-15",
        allow_receipt_filter_read: true,
    },
    ReflexKillSpec {
        id: "KILL-MPC",
        section: "22.18",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-REFLEX-06"],
        scope_kind: None,
        decision_bead: "N22c-16",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-GAIT",
        section: "22.18",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-GAIT-03"],
        scope_kind: None,
        decision_bead: "N22c-17",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-SKILL",
        section: "22.18",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["GATE-REFLEX-09"],
        scope_kind: None,
        decision_bead: "N22b-08",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-ENERGY",
        section: "22.18",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-SHIELD-01", "PILOT-C-31"],
        scope_kind: None,
        decision_bead: "N22b-16",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-SHIELD",
        section: "22.18",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-SHIELD-03", "PILOT-C-31-shield"],
        scope_kind: Some(ScopeKind::Morphology),
        decision_bead: "N22b-28",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-TUBE",
        section: "22.18",
        decided: "M8",
        mode: KillMode::Exit,
        reads: &["GATE-SHIELD-05", "PILOT-C-31-tube"],
        scope_kind: None,
        decision_bead: "N22b-36",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-SOILLIFT",
        section: "22.20",
        decided: "M6",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-SOILLIFT-01", "GATE-REFLEX-10"],
        scope_kind: None,
        decision_bead: "N22c-26",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-MPCRECORD",
        section: "22.22",
        decided: "M3",
        mode: KillMode::Exit,
        reads: &["GATE-REFLEX-11"],
        scope_kind: None,
        decision_bead: "N22c-34",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-FREEPERIOD",
        section: "22.23",
        decided: "M4",
        mode: KillMode::Exit,
        reads: &["GATE-GAIT-04"],
        scope_kind: None,
        decision_bead: "N22c-39",
        allow_receipt_filter_read: false,
    },
    ReflexKillSpec {
        id: "KILL-STRIDESEQ",
        section: "22.24",
        decided: "M4",
        mode: KillMode::PilotBeforeFunding,
        reads: &["PILOT-STRIDESEQ-01", "GATE-GAIT-05"],
        scope_kind: None,
        decision_bead: "N22c-43",
        allow_receipt_filter_read: false,
    },
];

/// One Reflex declaration tagged with its owning crate name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflexCrateDecl {
    pub crate_name: String,
    pub decl: GateDecl,
}

/// One finding emitted by [`check_reflex_gates`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflexFinding {
    pub id: String,
    pub code: String,
    pub detail: String,
}

impl ReflexFinding {
    #[must_use]
    pub fn new(id: impl Into<String>, code: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            code: code.into(),
            detail: detail.into(),
        }
    }
}

/// Summary status of one Reflex gate or kill row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflexRowStatus {
    pub id: String,
    pub is_kill: bool,
    pub claim: String,
    pub milestone: String,
    pub status: String,
    pub control_count: usize,
    pub tiers: Vec<String>,
    pub carriers: Vec<String>,
}

/// Complete Reflex gate-register audit report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReflexGatesReport {
    pub gates_checked: usize,
    pub kills_checked: usize,
    pub rows: Vec<ReflexRowStatus>,
    pub findings: Vec<ReflexFinding>,
}

impl ReflexGatesReport {
    #[must_use]
    pub fn ok(&self) -> bool {
        self.findings.is_empty()
    }

    pub fn canonical_bytes(&self) -> Result<CanonicalBytes, CanonError> {
        to_canonical(self)
    }
}

impl Canonical for ReflexGatesReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.int53(
                "finding_count",
                i64::try_from(self.findings.len()).unwrap_or(0),
            )?;
            o.array("findings", |a| {
                for f in &self.findings {
                    a.push_object(|fo| {
                        fo.str("code", &f.code)?;
                        fo.str("detail", &f.detail)?;
                        fo.str("id", &f.id)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.int53(
                "gates_checked",
                i64::try_from(self.gates_checked).unwrap_or(0),
            )?;
            o.int53(
                "kills_checked",
                i64::try_from(self.kills_checked).unwrap_or(0),
            )?;
            o.bool("ok", self.ok())?;
            o.array("rows", |a| {
                for r in &self.rows {
                    a.push_object(|ro| {
                        ro.array("carriers", |ca| {
                            for c in &r.carriers {
                                ca.push_str(c);
                            }
                            Ok(())
                        })?;
                        ro.str("claim", &r.claim)?;
                        ro.int53("control_count", i64::try_from(r.control_count).unwrap_or(0))?;
                        ro.str("id", &r.id)?;
                        ro.bool("is_kill", r.is_kill)?;
                        ro.str("milestone", &r.milestone)?;
                        ro.str("status", &r.status)?;
                        ro.array("tiers", |ta| {
                            for t in &r.tiers {
                                ta.push_str(t);
                            }
                            Ok(())
                        })?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("schema", REFLEX_REPORT_SCHEMA)?;
            Ok(())
        })
    }
}

/// Load `[[gate]]` declarations from Reflex's three crate contracts (`frob-control`,
/// `frob-gait`, `frob-shield`) strictly via `frob_core::contract::read_gate_decls`.
pub fn load_reflex_declarations(root: &Path) -> Result<Vec<ReflexCrateDecl>, String> {
    let mut out = Vec::new();
    for rel in REFLEX_CONTRACT_PATHS {
        let crate_name = rel
            .strip_prefix("crates/")
            .and_then(|s| s.strip_suffix("/contract.toml"))
            .unwrap_or(rel);
        let path = root.join(rel);
        let decls = read_gate_decls(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
        for decl in decls {
            out.push(ReflexCrateDecl {
                crate_name: crate_name.to_owned(),
                decl,
            });
        }
    }
    Ok(out)
}

fn claim_matches_kind(claim: Claim, kind: ClaimKind) -> bool {
    claim.as_str() == kind.as_str()
}

/// True iff `measured` contains target-spec wording rather than a recorded measurement (`N22c-49` AC2).
#[must_use]
pub fn measured_contains_target_wording(measured: &str) -> bool {
    let lower = measured.to_ascii_lowercase();
    FORBIDDEN_TARGET_PHRASES
        .iter()
        .any(|phrase| lower.contains(phrase))
}

fn check_row_pass_integrity(row: &GateRow, findings: &mut Vec<ReflexFinding>) {
    for (pidx, p) in row.parts.iter().enumerate() {
        let recorded_non_pending =
            !matches!(p.status, Status::NotRun | Status::Blocked | Status::NoClaim);
        if p.status == Status::Pass && row.controls.is_empty() {
            findings.push(ReflexFinding::new(
                &row.id,
                "pass-without-control",
                format!(
                    "{} part[{pidx}] has status=pass with empty controls",
                    row.id
                ),
            ));
        }
        if recorded_non_pending {
            if p.measured.trim().is_empty() {
                findings.push(ReflexFinding::new(
                    &row.id,
                    "pass-without-measured",
                    format!(
                        "{} part[{pidx}] has status={} with empty measured value",
                        row.id,
                        p.status.as_str()
                    ),
                ));
            } else if p.status == Status::Pass && measured_contains_target_wording(&p.measured) {
                findings.push(ReflexFinding::new(
                    &row.id,
                    "pass-with-targets",
                    format!(
                        "{} part[{pidx}] measured field `{}` holds target wording instead of measured values",
                        row.id, p.measured
                    ),
                ));
            }
            if p.commit.trim().is_empty() {
                findings.push(ReflexFinding::new(
                    &row.id,
                    "pass-without-commit",
                    format!(
                        "{} part[{pidx}] has status={} with empty commit",
                        row.id,
                        p.status.as_str()
                    ),
                ));
            }
            if p.command.trim().is_empty() {
                findings.push(ReflexFinding::new(
                    &row.id,
                    "pass-without-command",
                    format!(
                        "{} part[{pidx}] has status={} with empty command",
                        row.id,
                        p.status.as_str()
                    ),
                ));
            }
            if p.receipt.trim().is_empty() && p.evidence.is_empty() {
                findings.push(ReflexFinding::new(
                    &row.id,
                    "pass-without-receipt",
                    format!(
                        "{} part[{pidx}] has status={} with no receipt or evidence",
                        row.id,
                        p.status.as_str()
                    ),
                ));
            }
            let sess = p.recorded.session.trim();
            let impl_by = p.recorded.implemented_by.trim();
            if !sess.is_empty() && sess == impl_by {
                findings.push(ReflexFinding::new(
                    &row.id,
                    "self-certified",
                    format!(
                        "{} part[{pidx}] recorded.session `{sess}` equals recorded.implemented_by",
                        row.id
                    ),
                ));
            }
        }
    }
}

/// Check that a gate's `criterion` was not edited after any part left `not-run` unless a
/// dated `[[amendment]]` (`field = "threshold"`) precedes the measurement (`N22c-49` AC2).
fn check_threshold_amendment_integrity(
    reg: &Register,
    row: &GateRow,
    spec: &ReflexGateSpec,
    decl: &GateDecl,
    findings: &mut Vec<ReflexFinding>,
) {
    let measured_parts: Vec<_> = row
        .parts
        .iter()
        .filter(|p| p.status != Status::NotRun)
        .collect();
    if measured_parts.is_empty() {
        return;
    }

    let declared_criterion = decl.chapter.criterion.as_deref().unwrap_or("").trim();
    if declared_criterion == spec.full_criterion.trim() {
        return;
    }

    let has_preceding_amendment = reg.amendments.iter().any(|a| {
        if a.gate != spec.id || a.field != AmendmentField::Threshold || a.date.trim().is_empty() {
            return false;
        }
        measured_parts.iter().all(|p| {
            let rec_date = p.recorded.date.trim();
            !rec_date.is_empty() && a.date.trim() <= rec_date
        })
    });
    if !has_preceding_amendment {
        findings.push(ReflexFinding::new(
            spec.id,
            "threshold-edit-without-amendment",
            format!(
                "{} criterion edited after a part left `not-run` without a dated threshold amendment preceding measurement",
                spec.id
            ),
        ));
    }
}

/// Run all `N22c-49` invariants across the 23 Reflex gates and 12 Reflex kill gates.
#[must_use]
pub fn check_reflex_gates(
    reg: &Register,
    reflex_decls: &[ReflexCrateDecl],
    all_kill_decls: &[GateDecl],
    controls: &[Control],
    known_beads: Option<&BTreeSet<String>>,
    current_exit: MilestoneId,
) -> ReflexGatesReport {
    let mut findings = Vec::new();
    let mut rows = Vec::with_capacity(REFLEX_GATE_SPECS.len() + REFLEX_KILL_SPECS.len());

    // Reverse control index from controls.toml: gate_id -> set of NC ids.
    let mut reg_controls_by_gate: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for ctrl in controls {
        for gid in &ctrl.gate {
            reg_controls_by_gate
                .entry(gid.as_str())
                .or_default()
                .insert(ctrl.id.as_str());
        }
    }

    // Index Reflex crate declarations by id (owner role).
    let mut owner_decls_by_id: BTreeMap<&str, Vec<&ReflexCrateDecl>> = BTreeMap::new();
    for entry in reflex_decls {
        if entry.decl.role == GateRole::Owner {
            owner_decls_by_id
                .entry(entry.decl.id.as_str())
                .or_default()
                .push(entry);
        }
    }

    // Index workspace-wide kill owner declarations.
    let mut kill_owners_by_id: BTreeMap<&str, Vec<&GateDecl>> = BTreeMap::new();
    for d in all_kill_decls {
        if d.role == GateRole::Owner && d.is_kill {
            kill_owners_by_id.entry(d.id.as_str()).or_default().push(d);
        }
    }

    // Check identifier uniqueness across all 35 Reflex IDs inside `reg.gates`.
    let mut seen_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for g in &reg.gates {
        *seen_counts.entry(g.id.as_str()).or_insert(0) += 1;
    }
    for id in REFLEX_GATE_IDS.iter().chain(REFLEX_KILL_IDS.iter()) {
        if seen_counts.get(id).copied().unwrap_or(0) > 1 {
            findings.push(ReflexFinding::new(
                *id,
                "duplicate-id",
                format!("{id} appears more than once in registries/gates.toml"),
            ));
        }
    }

    // 1. Audit all 23 Reflex convergence gates.
    for spec in &REFLEX_GATE_SPECS {
        let Some(row) = reg.get(spec.id) else {
            findings.push(ReflexFinding::new(
                spec.id,
                "missing-gate-row",
                format!("{} absent from registries/gates.toml", spec.id),
            ));
            continue;
        };

        if row.kind != Some(Kind::Convergence) {
            findings.push(ReflexFinding::new(
                spec.id,
                "wrong-kind",
                format!(
                    "{} expected kind=convergence, found {:?}",
                    spec.id, row.kind
                ),
            ));
        }

        if row.claim != Some(spec.claim) {
            findings.push(ReflexFinding::new(
                spec.id,
                "claim-mismatch",
                format!(
                    "{} claim {:?} != expected {}",
                    spec.id,
                    row.claim,
                    spec.claim.as_str()
                ),
            ));
        }

        if row.section != spec.section {
            findings.push(ReflexFinding::new(
                spec.id,
                "section-mismatch",
                format!(
                    "{} section `{}` != expected `{}`",
                    spec.id, row.section, spec.section
                ),
            ));
        }

        // Check parts match spec milestones and scopes.
        let reg_part_ms: Vec<&str> = row.parts.iter().map(|p| p.milestone.as_str()).collect();
        let spec_part_ms: Vec<&str> = spec.parts.iter().map(|p| p.milestone).collect();
        if reg_part_ms != spec_part_ms {
            findings.push(ReflexFinding::new(
                spec.id,
                "milestone-parts-mismatch",
                format!(
                    "{} part milestones {reg_part_ms:?} != expected {spec_part_ms:?}",
                    spec.id
                ),
            ));
        }
        for (pidx, (rp, sp)) in row.parts.iter().zip(spec.parts.iter()).enumerate() {
            let reg_scope = rp.scope.as_deref().unwrap_or("");
            if !sp.register_scope.is_empty() && reg_scope != sp.register_scope {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "part-scope-mismatch",
                    format!(
                        "{} part[{pidx}] scope `{reg_scope}` != expected `{}`",
                        spec.id, sp.register_scope
                    ),
                ));
            }
            if spec.id == "GATE-REFLEX-11" && rp.status == Status::Blocked {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "claim-reading-blocked",
                    "GATE-REFLEX-11 must carry owner-confirmed claim=fidelity and not remain blocked"
                        .to_owned(),
                ));
            }
        }

        // Controls must be non-empty and match controls.toml bidirectionally.
        let row_ctrls: BTreeSet<&str> = row.controls.iter().map(String::as_str).collect();
        let reg_ctrls: BTreeSet<&str> = reg_controls_by_gate
            .get(spec.id)
            .cloned()
            .unwrap_or_default();
        if row_ctrls.is_empty() {
            findings.push(ReflexFinding::new(
                spec.id,
                "missing-controls",
                format!("{} has empty controls in registries/gates.toml", spec.id),
            ));
        }
        if row_ctrls != reg_ctrls {
            findings.push(ReflexFinding::new(
                spec.id,
                "controls-mismatch",
                format!(
                    "{} controls {row_ctrls:?} != controls.toml {reg_ctrls:?}",
                    spec.id
                ),
            ));
        }

        // Tiers must be concrete, valid, and include every expected tier.
        if row.tier.is_empty() || row.tier.iter().any(|t| t == "unassigned") {
            findings.push(ReflexFinding::new(
                spec.id,
                "unassigned-tier",
                format!(
                    "{} must assign concrete tiers (got {:?})",
                    spec.id, row.tier
                ),
            ));
        } else {
            for tok in &row.tier {
                if parse_tier_spec(tok).is_none() {
                    findings.push(ReflexFinding::new(
                        spec.id,
                        "invalid-tier-spec",
                        format!("{} has invalid tier spec `{tok}`", spec.id),
                    ));
                }
            }
            for &exp_t in spec.expected_tiers {
                if !row.tier.iter().any(|t| t == exp_t) {
                    findings.push(ReflexFinding::new(
                        spec.id,
                        "missing-expected-tier",
                        format!("{} missing expected tier `{exp_t}`", spec.id),
                    ));
                }
            }
        }

        // Pass & measured-value integrity checks.
        check_row_pass_integrity(row, &mut findings);

        // Exactly one owner declaration in the expected Reflex crate contract.
        let decls = owner_decls_by_id
            .get(spec.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if decls.len() != 1 {
            findings.push(ReflexFinding::new(
                spec.id,
                "owner-declaration-count",
                format!(
                    "{} expected 1 owner declaration across Reflex contracts, found {}",
                    spec.id,
                    decls.len()
                ),
            ));
        } else {
            let entry = decls[0];
            let decl = &entry.decl;
            if entry.crate_name != spec.owner_crate {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "owner-crate-mismatch",
                    format!(
                        "{} expected owner crate `{}`, found `{}`",
                        spec.id, spec.owner_crate, entry.crate_name
                    ),
                ));
            }
            if decl
                .claim
                .is_none_or(|ck| !claim_matches_kind(spec.claim, ck))
            {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "decl-claim-mismatch",
                    format!(
                        "{} declaration claim {:?} != register {}",
                        spec.id,
                        decl.claim,
                        spec.claim.as_str()
                    ),
                ));
            }
            let decl_ms: Vec<&str> = decl
                .milestone_parts
                .iter()
                .filter_map(|mp| mp.split_once(':').map(|(m, _)| m.trim()))
                .collect();
            if decl_ms != spec_part_ms {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "decl-milestones-mismatch",
                    format!(
                        "{} declaration milestones {decl_ms:?} != register {spec_part_ms:?}",
                        spec.id
                    ),
                ));
            }
            if decl
                .chapter
                .criterion
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "decl-missing-criterion",
                    format!("{} owner declaration missing prose `criterion`", spec.id),
                ));
            }
            if decl.chapter.criteria.is_empty() {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "decl-missing-criteria",
                    format!(
                        "{} owner declaration missing machine-readable `criteria[]`",
                        spec.id
                    ),
                ));
            } else {
                for (ci, clause) in decl.chapter.criteria.iter().enumerate() {
                    if clause.unit.trim().is_empty() || clause.value.trim().is_empty() {
                        findings.push(ReflexFinding::new(
                            spec.id,
                            "decl-criterion-incomplete",
                            format!("{} criteria[{ci}] missing unit or value", spec.id),
                        ));
                    }
                }
            }
            if let Some(brief) = row.threshold.as_deref() {
                let missing_nums = missing_brief_numbers(brief, &decl.threshold_numbers);
                if !missing_nums.is_empty() {
                    findings.push(ReflexFinding::new(
                        spec.id,
                        "decl-missing-brief-numbers",
                        format!(
                            "{} declaration threshold_numbers missing register brief numbers: {:?}",
                            spec.id, missing_nums
                        ),
                    ));
                }
            }
            if decl.chapter.script.as_deref() != Some(spec.script) {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "decl-script-mismatch",
                    format!(
                        "{} declaration script {:?} != expected `{}`",
                        spec.id, decl.chapter.script, spec.script
                    ),
                ));
            }
            if let Some(exp_kill) = spec.kill_gate
                && decl.chapter.kill.as_deref() != Some(exp_kill)
            {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "decl-kill-mismatch",
                    format!(
                        "{} declaration kill {:?} != expected `{exp_kill}`",
                        spec.id, decl.chapter.kill
                    ),
                ));
            }
            if let Some(exp_bet) = spec.bet_link
                && decl.chapter.bet.as_deref() != Some(exp_bet)
            {
                findings.push(ReflexFinding::new(
                    spec.id,
                    "decl-bet-mismatch",
                    format!(
                        "{} declaration bet {:?} != expected `{exp_bet}`",
                        spec.id, decl.chapter.bet
                    ),
                ));
            }
            for &carrier in spec.measured_by {
                if !decl.chapter.measured_by.iter().any(|m| m == carrier) {
                    findings.push(ReflexFinding::new(
                        spec.id,
                        "decl-missing-carrier",
                        format!("{} declaration measured_by missing `{carrier}`", spec.id),
                    ));
                }
            }
            check_threshold_amendment_integrity(reg, row, spec, decl, &mut findings);
        }

        // Carrier bead existence in bead graph when loaded.
        if let Some(beads) = known_beads {
            for &carrier in spec.measured_by {
                if !beads.contains(carrier) {
                    findings.push(ReflexFinding::new(
                        spec.id,
                        "unknown-carrier-bead",
                        format!(
                            "{} carrier bead `{carrier}` absent from bead graph",
                            spec.id
                        ),
                    ));
                }
            }
        }

        let status_str = row
            .parts
            .first()
            .map_or_else(|| "not-run".to_owned(), |p| p.status.as_str().to_owned());
        rows.push(ReflexRowStatus {
            id: spec.id.to_owned(),
            is_kill: false,
            claim: spec.claim.as_str().to_owned(),
            milestone: row.milestone.clone().unwrap_or_else(|| {
                spec.parts
                    .first()
                    .map_or_else(String::new, |p| p.milestone.to_owned())
            }),
            status: status_str,
            control_count: row.controls.len(),
            tiers: row.tier.clone(),
            carriers: spec.measured_by.iter().map(|s| (*s).to_owned()).collect(),
        });
    }

    // 2. Audit all 12 Reflex kill gates.
    for kspec in &REFLEX_KILL_SPECS {
        let Some(row) = reg.get(kspec.id) else {
            findings.push(ReflexFinding::new(
                kspec.id,
                "missing-kill-row",
                format!("{} absent from registries/gates.toml", kspec.id),
            ));
            continue;
        };

        if row.kind != Some(Kind::Kill) {
            findings.push(ReflexFinding::new(
                kspec.id,
                "wrong-kind",
                format!("{} expected kind=kill, found {:?}", kspec.id, row.kind),
            ));
        }

        if row.section != kspec.section {
            findings.push(ReflexFinding::new(
                kspec.id,
                "section-mismatch",
                format!(
                    "{} section `{}` != expected `{}`",
                    kspec.id, row.section, kspec.section
                ),
            ));
        }

        if row
            .kill
            .trigger
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            findings.push(ReflexFinding::new(
                kspec.id,
                "missing-kill-trigger",
                format!("{} missing kill trigger", kspec.id),
            ));
        }
        if row
            .kill
            .fallback
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            findings.push(ReflexFinding::new(
                kspec.id,
                "missing-kill-fallback",
                format!("{} missing kill fallback", kspec.id),
            ));
        }
        if row.kill.decided.as_deref() != Some(kspec.decided) {
            findings.push(ReflexFinding::new(
                kspec.id,
                "kill-decided-mismatch",
                format!(
                    "{} decided {:?} != expected {}",
                    kspec.id, row.kill.decided, kspec.decided
                ),
            ));
        }
        if row.kill.mode != kspec.mode {
            findings.push(ReflexFinding::new(
                kspec.id,
                "kill-mode-mismatch",
                format!(
                    "{} mode {:?} != expected {:?}",
                    kspec.id, row.kill.mode, kspec.mode
                ),
            ));
        }
        if row.kill.scope_kind != kspec.scope_kind {
            findings.push(ReflexFinding::new(
                kspec.id,
                "kill-scope-kind-mismatch",
                format!(
                    "{} scope_kind {:?} != expected {:?}",
                    kspec.id, row.kill.scope_kind, kspec.scope_kind
                ),
            ));
        }
        for &r in kspec.reads {
            if !row.kill.reads.iter().any(|x| x == r) {
                findings.push(ReflexFinding::new(
                    kspec.id,
                    "kill-missing-read",
                    format!("{} reads {:?} missing `{r}`", kspec.id, row.kill.reads),
                ));
            }
        }
        // Per N22c-49: a kill trigger clause with no gate ID may read a receipt filter
        // carrying a kill-gate identifier (e.g. KILL-RESIDUAL).
        if kspec.allow_receipt_filter_read {
            for r in &row.kill.reads {
                if !r.starts_with("KILL-") && !r.starts_with("GATE-") && !r.starts_with("PILOT-") {
                    findings.push(ReflexFinding::new(
                        kspec.id,
                        "kill-invalid-receipt-filter",
                        format!(
                            "{} reads entry `{r}` must be a gate, pilot, or kill-gate receipt filter",
                            kspec.id
                        ),
                    ));
                }
            }
        }

        // Workspace-wide kill owner declaration uniqueness (max 1; required after decided exit).
        let ws_owners = kill_owners_by_id
            .get(kspec.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if ws_owners.len() > 1 {
            findings.push(ReflexFinding::new(
                kspec.id,
                "duplicate-kill-owner",
                format!(
                    "{} has {} owner declarations across workspace contracts (max 1)",
                    kspec.id,
                    ws_owners.len()
                ),
            ));
        }
        if let Some(dec_ms) = MilestoneId::parse(kspec.decided)
            && current_exit > dec_ms
            && ws_owners.is_empty()
        {
            findings.push(ReflexFinding::new(
                kspec.id,
                "past-due-kill-missing-owner",
                format!(
                    "{} decided at {} is past {} without an owner declaration",
                    kspec.id,
                    kspec.decided,
                    current_exit.as_str()
                ),
            ));
        }

        // Decision bead existence in bead graph when loaded.
        if let Some(beads) = known_beads
            && !beads.contains(kspec.decision_bead)
        {
            findings.push(ReflexFinding::new(
                kspec.id,
                "unknown-decision-bead",
                format!(
                    "{} decision bead `{}` absent from bead graph",
                    kspec.id, kspec.decision_bead
                ),
            ));
        }

        rows.push(ReflexRowStatus {
            id: kspec.id.to_owned(),
            is_kill: true,
            claim: "kill".to_owned(),
            milestone: kspec.decided.to_owned(),
            status: "not-fired".to_owned(),
            control_count: 0,
            tiers: Vec::new(),
            carriers: vec![kspec.decision_bead.to_owned()],
        });
    }

    ReflexGatesReport {
        gates_checked: REFLEX_GATE_SPECS.len(),
        kills_checked: REFLEX_KILL_SPECS.len(),
        rows,
        findings,
    }
}
