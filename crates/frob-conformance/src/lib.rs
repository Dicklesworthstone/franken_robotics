//! Gauntlet verification crate for FrankenRobotics (`BD-025`, `STD-E2E`).
//!
//! - `bets`: bet register (`registry/bets.toml`, `frob.bets/1`), pre-registration check,
//!   pure exact verdict function, decision record writer/validator, owner report, and README
//!   bets table generator (`N00-28`, §4, §40.5, §43.12).
//! - `cards`: worked-card golden loader (`registries/cards/GB-nn.toml`, `frob.card/1`),
//!   exact rational parsing, round-half-to-even printed-value verification, tolerance kinds,
//!   two-lane milestone-gated status reporting (`status()`), and `cards_registry_complete`
//!   coverage lint (`NEG-01`, Appendix E).
//! - `compendium`: exact mathematical oracle library, registry validator, and doc renderer (`N12-41`).
//! - `constructions`: mathematical construction register (`registry/constructions.toml`,
//!   `frob.constructions/1`, `C-01`..`C-40`), contract template shape & reading-rule validators,
//!   D-2 four-obligation & grace-rule check, exit-template check, and G0 receipt writer (`N10a-01`).
//! - `e2e`: `std`-only end-to-end log tooling (`STD-E2E`).
//! - `exit`: milestone exit tooling and open-question register (`registries/open.toml`, `N41-03`).
//! - `fixtures`: frozen conformance fixtures and independent exact evaluators (`gate07`, `N25a-14`).
//! - `gates_v0`: v0 reader for `registries/gates.toml` (`frob.gates/1`, `BD-025`).
//! - `goals`: program goal register (`registries/goals.toml`, `frob.goals/1`, `GOAL-01`..`GOAL-43`),
//!   traceability validator, pure D0 status computation (`goals::status`), and README goal-status
//!   block generator (`goals::print::goal_table`) (`N00-22`, §6.1).
//! - `golden`: golden files of Appendix L (`fixtures/golden/appendix-l/`), their identity map, field
//!   classes and story facts, behind `frob-golden` (`NJL-07`).
//! - `hypotheses`: hypothesis verdict register (`registry/hypotheses.toml`, `frob.hypothesis/1`),
//!   append-only change rule, wording lint, scope binding, open disagreements, and
//!   `frob.prove.effects.out/1` certificate-effect read-out (`N00-10`).
//! - `identifiers`: stable identifier prefix table (`registries/identifiers.toml`),
//!   subsystem-to-crate map (`registries/subsystems.toml`), append-only tombstone lint,
//!   and citation resolver (`N00-03`).
//! - `incumbent_audit`: incumbent capability register (`registry/incumbent_audit.toml`,
//!   `frob.incumbent-audit/1`, `IA-01`..`IA-21`), figure consistency checker, and prior-art
//!   novelty-claim detector (`N00-13`, `GATE-TENFOLD-01`).
//! - `invariants`: shared invariant and proof-obligation ledger (`registries/invariants.toml`,
//!   `frob.invariants/1`), Habitat `INV-HAB-01..10` and `PO-HAB-01..07` binding audit and
//!   downgrade detector (`N19c-27`).
//! - `kill`: kill-gate trigger ledgers and evaluators (`kill::fsim`, `N33a-10`, `KILL-FSIM`).
//! - `known_answers`: known-answer registry validator, five rules, derivation files,
//!   eligibility states, carried v0.2 list audit, and D0 Markdown printouts (`N38a-12`,
//!   `GATE-GAUNT-02`).
//! - `external_review`: external review rounds on the specification and bead set
//!   (`docs/provenance/external_review.toml`, `N00-30`).
//! - `late_review`: independent mathematical and coherence review records for the sixty-six
//!   late-added mechanisms (`docs/provenance/late_review.toml`, `N00-32`).
//! - `controls`: negative-control registry validator, serializer, and `GATE-GAUNT-01`
//!   registry check (`BD-025`, `N38b-04`).
//! - `counterexamples`: counterexample catalogue validation (`counterexamples::validate`),
//!   rule-to-gate resolution (`registry/rule_gates.toml`), deterministic negative-control
//!   seeding (`registry/seed_map.toml`, `registry/seed_findings.toml`), and PO-GAUNT-03 join
//!   (`N38b-05`, `GATE-GAUNT-01`).
//! - `control_matrix`: all-controls matrix measurement (`frob.gauntlet.control-matrix/1`),
//!   milestone gate selection, crate-group checkpoint/resume, ritual-run guard, and
//!   `GATE-GAUNT-01` G1 entry (`N38b-09`, `GATE-GAUNT-01`).
//! - `control_runner`: negative-control runner for all five control kinds (`mutation`,
//!   `planted-input`, `planted-design`, `planted-world`, `a-a`), annex driver hook
//!   `DRIVERS`, run history (`control_history.ndjson`), suspect-control review
//!   (`control_reviews.toml`), permanent-control procedure, and mutation guard (`N38b-04`).
//! - `design_golden`: independent golden corpus harness for `frob.design/1` canonical
//!   bytes and `DesignId` (`N14a-26`).
//! - `doctrine`: doctrine rules D-6 (Moonshot cap of four, single-file queue, critical-path
//!   isolation), D-10 (pilot register & speedup ceilings via `thesis::general_bound`), and
//!   D-17 (generic comparator; ties ship generic) (`N10a-02`, `GATE-GAUNT-08`, `GATE-GAUNT-09`).
//! - `obligations`: shared proof-obligation registry (`registry/obligations.toml`,
//!   `frob.gauntlet.obligations/1`), exact acceptance-bound recomputation, and
//!   decision-core lookup (`N28cp2-01`).
//! - `oracles`: oracle register (`registry/oracles.toml`), role grammar, pin-move audit,
//!   pinned fixtures, and disagreement findings (`N38a-04`).
//! - `perf`: performance-program conformance lints and KA-815 workload checks (`N36-02`).
//! - `pilots`: pilot register (`registry/pilots.toml`, `frob.gauntlet.pilot/1`), seed list
//!   (`registry/pilots_expected.toml`), frozen protocols, funding rule, completeness check,
//!   Moonshot cap, and `docs/delivery/pilots.md` printout (`N38a-09`, `GATE-GAUNT-08`).
//! - `reasons`: closed Gauntlet harness refusal vocabulary (`registry/reasons.toml`),
//!   existing public `FROB-REF-nnn` code references, and source/log scanners (`N38-REF`).
//! - `register`: base gate-register record types (`Claim`, `Status`, `GateBase`, `PartBase`),
//!   D0 TOML printer, and plan-time/revision count assertions (`N38b-18`; `frob-core`-only).
//! - `register_agreement`: gate-register vs chapter-declaration agreement lint, 25 recorded
//!   discrepancy resolutions (`R-21`), and `RC-28`..`RC-32` checks (`N40-09`, `GATE-GAUNT-10`).
//! - `review_log`: specification provenance record (`docs/provenance/review_log.toml`),
//!   deterministic `REVIEW_LOG.md` generator, pinned count checks, and append-only/discharge
//!   verifier (`N00-05`).
//! - `shield_levels`: calibration level, violation budget and confidence of runtime shields
//!   (`registries/shield_levels.toml`, `frob.shield-levels/1`), their arithmetic, and the lint against
//!   a second definition (`N22b-27`, `OPEN-SHIELD-2`).
//! - `sibling_facts`: sibling fact registry (`registry/sibling_facts.toml`,
//!   `frob.sibling-facts/1`), twelve probe kinds reading at pinned commits via `git show`,
//!   report (`frob.sibling-facts.report/1`), `stale_fact` marking, posture reviews, and
//!   pin-move disposition audit (`N33a-09`).
//! - `status_accounting`: `GATE-GAUNT-10` status-accounting G0 entry, committed-view equality
//!   check, scratch-repo self-certification and uncaught-control verifiers, and `NC-0004`/
//!   `NC-0561`/`NC-0562` planted-input evaluators (`N38b-21`, `GATE-GAUNT-10`).
//! - `tenfold`: ten-fold comparative benchmark harness skeleton, five harness records,
//!   canonical bytes, append-only store, and dependency-free scorer boundary (`N39a-01`).
//! - `thesis`: exact rational thesis ceiling calculators (`src/thesis/calc.rs`, strictly
//!   `std` + `frob_cert`), phase-ledger reader, and canonical ceilings report (`N00-17`).
//! - `tier_matrix`: milestone-aware coverage of the nine subsystem tier rows (`N38a-03`).
//! - `tiers`: Gauntlet conformance tiers `G0`–`G5`, execution sites, deterministic selection
//!   with tier filter extensions, same-run control execution, and hash-named canonical receipts
//!   (`frob.gauntlet.receipt/1`, `N38a-02`).
//! - `utility_bracket`: exact-rational utility-bracket pilot on the 576-pair synthetic
//!   ramp-and-carrier family with complete/incomplete relaxations and DP truth (`N25e-13`).

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!(
    "frob-conformance: feature `conformance` / `planted` (negative-control defects) \
     is forbidden in release builds (`not(debug_assertions)`); see N38b-04, RC2-43"
);

#[cfg(all(feature = "planted", not(feature = "gauntlet-mutations")))]
compile_error!(
    "frob-conformance: feature `planted` requires `gauntlet-mutations` in a debug build"
);

pub mod admission;
pub mod alloc;
pub mod bets;
pub mod cards;
pub mod catalogue;
pub mod compendium;
pub mod constructions;
pub mod control_matrix;
pub mod control_runner;
pub mod controls;
pub mod controls_print;
pub mod counterexamples;
#[path = "../pilots/coupling_budget/mod.rs"]
pub mod coupling_budget;
pub mod design_golden;
pub mod doctrine;
pub mod e2e;
pub mod ev_matrix;
pub mod exit;
pub mod external_review;
pub mod fixtures;
pub mod gates_v0;
pub mod goals;
pub mod golden;
pub mod harness;
pub mod hypotheses;
pub mod identifiers;
pub mod incumbent_audit;
pub mod invariants;
pub mod kill;
pub mod known_answers;
pub mod late_review;
#[cfg(feature = "launch")]
pub mod launch;
pub mod nongoals;
pub mod obligations;
pub mod oracle;
pub mod oracles;
pub mod origin;
pub mod parity;
pub mod perf;
pub mod pilots;
#[cfg(feature = "planted")]
pub mod planted;
pub mod principles;
pub mod reasons;
pub mod reflex_fixtures;
pub mod register;
pub mod register_agreement;
/// Registry-scoped view exposing `registry::alloc::validate` (`N38a-40`).
pub mod registry {
    pub use crate::alloc;
}
pub mod relations;
pub mod review_log;
pub mod session_record;
pub mod shield_levels;
pub mod sibling_facts;
pub mod status_accounting;
pub mod suite;
pub mod tenfold;
pub mod thesis;
pub mod tier_matrix;
pub mod tiers;
#[path = "../pilots/utility_bracket/mod.rs"]
pub mod utility_bracket;
pub mod verbs;
