#![deny(unsafe_code)]

//! Plan-time counterexample catalogue chapter counts, reserved control identifiers,
//! thesis fixtures, and shortcut-to-control kind classification (`N38b-05`, Appendix N.1, N.35).
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use frob_core::testkit::registry::ControlKind;

/// Total plan-time counterexample entries (`CX-001` through `CX-384`).
pub const PLAN_TIME_CX_COUNT: usize = 384;

/// Maximum plan-time counterexample numeric identifier (`CX-384`).
pub const PLAN_TIME_CX_MAX_ID: u64 = 384;

/// Plan-time entries stating their refutation in words only (counted by `plan_case = "words"`).
pub const PLAN_TIME_WORD_ONLY_COUNT: usize = 17;

/// Plan-time entries sharing a fixture with an earlier entry (`same_as`, over `CX-001..=CX-384`).
pub const PLAN_TIME_SAME_AS_COUNT: usize = 13;

/// Plan-time known-answer rows that state a negative control (835 total less 325 `none stated`).
pub const PLAN_TIME_KA_STATED_CONTROL_COUNT: usize = 510;

/// Plan-time counterexample entries naming a gate, kill gate, or admission gate directly.
pub const PLAN_TIME_DIRECT_GATE_CX_COUNT: usize = 117;

/// Plan-time counterexample entries resolved through `registry/rule_gates.toml`.
pub const PLAN_TIME_RULE_RESOLVED_CX_COUNT: usize = 267;

/// Reserved negative-control identifiers (`N38b-05` step 2):
/// - `NC-0398`, `NC-0399`: the two controls of `GATE-ARENA-05` (`KA-612`, `KA-613`)
/// - `NC-0412`: the wheel-loop mutation of `CX-262`
pub const RESERVED_NC_IDS: &[(&str, &str)] = &[
    ("NC-0398", "KA-612"),
    ("NC-0399", "KA-613"),
    ("NC-0412", "CX-262"),
];

/// Reserved numeric suffixes (`398`, `399`, `412`) never handed to non-matching seeds.
pub const RESERVED_NC_NUMS: &[u32] = &[398, 399, 412];

/// The five thesis fixtures that must resolve (four runnable plus `CX-012` obligation until supplied).
pub const THESIS_FIXTURES: &[(&str, &str)] = &[
    ("CX-010", "midpoint counterexample"),
    ("CX-011", "coupled-bus fixture"),
    ("CX-012", "pre-slip aliasing fixture"),
    ("CX-013", "omitted-law fixture"),
    ("CX-015", "quantifier-order fixture"),
];

/// The seventeen plan-time word-only counterexample entries (`N38b-05` obligation (a)).
pub const PLAN_TIME_WORD_ONLY_IDS: &[&str] = &[
    "CX-149", "CX-150", "CX-166", "CX-168", "CX-175", "CX-187", "CX-199", "CX-202", "CX-212",
    "CX-215", "CX-243", "CX-269", "CX-301", "CX-312", "CX-322", "CX-337", "CX-339",
];

/// One chapter row of the plan-time counterexample count table (`N38b-05`, FACT).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CxChapter {
    pub name: &'static str,
    pub bead: &'static str,
    pub start: u64,
    pub end: u64,
    pub expected: usize,
}

/// Complete 33-chapter plan-time count table (`CX-001`..=`CX-384`, summing to 384).
pub const PLAN_TIME_CX_CHAPTERS: &[CxChapter] = &[
    CxChapter {
        name: "Document control",
        bead: "N00-CX",
        start: 1,
        end: 2,
        expected: 2,
    },
    CxChapter {
        name: "Ten-fold thesis",
        bead: "N00-CX",
        start: 3,
        end: 9,
        expected: 7,
    },
    CxChapter {
        name: "Bets",
        bead: "N00-CX",
        start: 10,
        end: 13,
        expected: 4,
    },
    CxChapter {
        name: "Seven claims",
        bead: "N00-CX",
        start: 14,
        end: 15,
        expected: 2,
    },
    CxChapter {
        name: "Doctrine",
        bead: "N09-CX",
        start: 16,
        end: 18,
        expected: 3,
    },
    CxChapter {
        name: "Constructions",
        bead: "N10-CX",
        start: 19,
        end: 97,
        expected: 79,
    },
    CxChapter {
        name: "Conventions",
        bead: "N11-CX",
        start: 98,
        end: 105,
        expected: 8,
    },
    CxChapter {
        name: "Lemma",
        bead: "N12-CX",
        start: 106,
        end: 115,
        expected: 10,
    },
    CxChapter {
        name: "Marrow",
        bead: "N13-CX",
        start: 116,
        end: 124,
        expected: 9,
    },
    CxChapter {
        name: "Skeleton",
        bead: "N14-CX",
        start: 125,
        end: 134,
        expected: 10,
    },
    CxChapter {
        name: "Sinew",
        bead: "N15-CX",
        start: 135,
        end: 143,
        expected: 9,
    },
    CxChapter {
        name: "Kinesis",
        bead: "N16-CX",
        start: 144,
        end: 152,
        expected: 9,
    },
    CxChapter {
        name: "Phylum",
        bead: "N17-CX",
        start: 153,
        end: 166,
        expected: 14,
    },
    CxChapter {
        name: "Traction",
        bead: "N18-CX",
        start: 167,
        end: 183,
        expected: 17,
    },
    CxChapter {
        name: "Habitat",
        bead: "N19-CX",
        start: 184,
        end: 199,
        expected: 16,
    },
    CxChapter {
        name: "Sensorium",
        bead: "N20-CX",
        start: 200,
        end: 215,
        expected: 16,
    },
    CxChapter {
        name: "Spark",
        bead: "N21-CX",
        start: 216,
        end: 233,
        expected: 18,
    },
    CxChapter {
        name: "Reflex",
        bead: "N22-CX",
        start: 234,
        end: 245,
        expected: 12,
    },
    CxChapter {
        name: "Cortex",
        bead: "N23-CX",
        start: 246,
        end: 258,
        expected: 13,
    },
    CxChapter {
        name: "Arena",
        bead: "N24-CX",
        start: 259,
        end: 269,
        expected: 11,
    },
    CxChapter {
        name: "Augur",
        bead: "N25-CX",
        start: 270,
        end: 287,
        expected: 18,
    },
    CxChapter {
        name: "Nemesis",
        bead: "N26-CX",
        start: 288,
        end: 295,
        expected: 8,
    },
    CxChapter {
        name: "Autopsy",
        bead: "N27-CX",
        start: 296,
        end: 301,
        expected: 6,
    },
    CxChapter {
        name: "Atelier",
        bead: "N28-CX",
        start: 302,
        end: 318,
        expected: 17,
    },
    CxChapter {
        name: "Chronicle",
        bead: "N29-CX",
        start: 319,
        end: 325,
        expected: 7,
    },
    CxChapter {
        name: "Ground",
        bead: "N30-CX",
        start: 326,
        end: 335,
        expected: 10,
    },
    CxChapter {
        name: "Foundry",
        bead: "N31-CX",
        start: 336,
        end: 344,
        expected: 9,
    },
    CxChapter {
        name: "Tether",
        bead: "N32-CX",
        start: 345,
        end: 351,
        expected: 7,
    },
    CxChapter {
        name: "Suite consumption",
        bead: "N33-CX",
        start: 352,
        end: 357,
        expected: 6,
    },
    CxChapter {
        name: "Workspace",
        bead: "N34-CX",
        start: 358,
        end: 363,
        expected: 6,
    },
    CxChapter {
        name: "Numerics",
        bead: "N35-CX",
        start: 364,
        end: 373,
        expected: 10,
    },
    CxChapter {
        name: "Performance",
        bead: "N36-CX",
        start: 374,
        end: 383,
        expected: 10,
    },
    CxChapter {
        name: "Safety",
        bead: "N37-CX",
        start: 384,
        end: 384,
        expected: 1,
    },
];

/// Parse the positive integer suffix of a `CX-<digits>` identifier.
#[must_use]
pub fn cx_number(id: &str) -> Option<u64> {
    let rest = id.strip_prefix("CX-")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num: u64 = rest.parse().ok()?;
    (num >= 1).then_some(num)
}

/// Locate the plan-time chapter owning `cx_num` (`1..=384`).
#[must_use]
pub fn chapter_for_cx_num(num: u64) -> Option<&'static CxChapter> {
    PLAN_TIME_CX_CHAPTERS
        .iter()
        .find(|ch| num >= ch.start && num <= ch.end)
}

/// Return the reserved `NC-nnnn` identifier for a seed (`CX-262`, `KA-612`, `KA-613`), if any.
#[must_use]
pub fn reserved_nc_for_seed(seed: &str) -> Option<&'static str> {
    RESERVED_NC_IDS
        .iter()
        .find_map(|&(nc, s)| (s == seed).then_some(nc))
}

/// Return `true` when numeric suffix `n` is reserved (`398`, `399`, `412`).
#[must_use]
pub fn is_reserved_nc_num(n: u32) -> bool {
    RESERVED_NC_NUMS.contains(&n)
}

/// The five closed kinds of shortcut in `N38b-05`'s mapping table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutKind {
    /// A wrong formula or implementation choice -> `mutation`.
    WrongFormulaOrImplementation,
    /// A wrong inference from a right computation -> `planted-input`.
    WrongInferenceFromRightComputation,
    /// A wrong screen or prune -> `planted-design`.
    WrongScreenOrPrune,
    /// A wrong assumption about worlds -> `planted-world`.
    WrongWorldAssumption,
    /// A wrong experimental procedure -> `a-a`.
    WrongExperimentalProcedure,
}

/// Map a shortcut category to its negative-control kind (`N38b-05` table).
#[must_use]
pub const fn control_kind_for_shortcut(kind: ShortcutKind) -> ControlKind {
    match kind {
        ShortcutKind::WrongFormulaOrImplementation => ControlKind::Mutation,
        ShortcutKind::WrongInferenceFromRightComputation => ControlKind::PlantedInput,
        ShortcutKind::WrongScreenOrPrune => ControlKind::PlantedDesign,
        ShortcutKind::WrongWorldAssumption => ControlKind::PlantedWorld,
        ShortcutKind::WrongExperimentalProcedure => ControlKind::Aa,
    }
}

/// Classify a shortcut or known-answer control cell text into one of the five
/// `ControlKind` categories according to `N38b-05`'s shortcut table.
///
/// Explicit mutant references (`<BEAD>:M<n>`, `mutant`, `mutation`) always map to `Mutation`.
#[must_use]
pub fn classify_shortcut_text(text: &str) -> ControlKind {
    let lower = text.to_ascii_lowercase();

    // 1. Experimental procedure shortcuts -> `a-a`
    const AA_MARKERS: &[&str] = &[
        "peeking",
        "optional stopping",
        "false-positive rate",
        "after 8 looks",
        "resubmission",
        "reused cluster",
        "audit bits chosen",
        "a/a",
        "a-a",
        "scripted adversary",
    ];
    if AA_MARKERS.iter().any(|m| lower.contains(m)) {
        return ControlKind::Aa;
    }

    // 2. Wrong screen or prune -> `planted-design`
    const DESIGN_MARKERS: &[&str] = &[
        "support-polygon",
        "support polygon",
        "1,596",
        "1596",
        "weak screen",
        "additive peak",
        "add peak demands and prune",
        "prune the task",
        "prunes",
        "wrongly accepted",
        "falsely accepts",
        "wrong screen",
        "screen accepts",
        "discard wrongly",
        "declare the task infeasible",
    ];
    if DESIGN_MARKERS.iter().any(|m| lower.contains(m)) {
        return ControlKind::PlantedDesign;
    }

    // 3. Wrong assumption about worlds -> `planted-world`
    const WORLD_MARKERS: &[&str] = &[
        "t-junction",
        "33/32",
        "third gain",
        "third docking gain",
        "doorway narrower",
        "world pair",
        "two friction worlds",
        "omitted-law",
        "omitted law",
        "aliasing",
        "fidelity envelope",
        "enlarging the world set",
        "plant unmodelled gyro bias",
    ];
    if WORLD_MARKERS.iter().any(|m| lower.contains(m)) {
        return ControlKind::PlantedWorld;
    }

    // 4. Wrong inference from a right computation -> `planted-input`
    const INPUT_MARKERS: &[&str] = &[
        "quantifier",
        "tie verdict",
        "fourth verdict",
        "scale-fitted",
        "fit scale",
        "claimed ratio above the ceiling",
        "submitted for locking",
        "bundle with",
        "certificate offered",
        "certificate that omits",
        "packet that passes",
        "inner set carried",
        "strongest input",
        "attribution cited",
        "concatenated stage",
        "offered as",
        "must be refused",
        "must be rejected",
        "must fail to compile",
        "pruning ratio multiplied",
        "unconverted stride",
        "stale result",
    ];
    if INPUT_MARKERS.iter().any(|m| lower.contains(m)) {
        return ControlKind::PlantedInput;
    }

    // 5. Wrong formula or implementation choice -> `mutation`
    const MUTATION_MARKERS: &[&str] = &[
        "explicit euler",
        "euler order",
        "current before",
        "pyramidal friction",
        "idempotency",
        "mutant",
        "mutation",
        "flip ",
        "reverse ",
        "omit ",
        "drop ",
        "remove ",
        "replace ",
        "skip ",
        "unguarded",
        "without the sign",
        "without a frame",
        "without a density",
        "without diagonal",
        "seed a principal",
        "stop at positivity",
        "accept a solid fill",
        "use the full mass",
        "take the lower",
        "treat the reduced",
        "plant the box",
        "raise only",
        "reuse a column",
        "truncate bracket",
        "return zero",
        "infer reachability",
        "assume ideal rolling",
        "ignore the payload",
        "require only abelian",
        "use the largest entry",
        "miss a root",
        "report the iteration cap",
        "use e₁",
        "use e1",
        "use the mechanical",
        "use the error quaternion",
        "change the half",
        "reported defect",
        "wrong side",
        "zero gradient",
        "zero translation",
        "fixed material witnesses",
        "nominal program",
    ];
    if MUTATION_MARKERS.iter().any(|m| lower.contains(m)) {
        return ControlKind::Mutation;
    }

    ControlKind::PlantedInput
}
