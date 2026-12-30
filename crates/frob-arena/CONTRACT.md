# Crate Contract: `frob-arena`

Layer 4, Rank 6 — Decision plane — Tier Solid (`N24a-01`, §24.1, §24.2, §34.2, §34.3; scope cap 14,000 lines of Rust including tests, scope conversation at 115%).

## Purpose

`frob-arena` owns the Arena evaluation service: the registry of tasks and pre-committed fixtures whose answers are known before any run, metric definitions and scorecards, task batteries and the design corpus, the two study types (anytime-valid and fixed-n), and the blinded qualification lane.

`frob-arena` sits at layer 4, rank 6 — after `frob-spec`, `frob-control`, `frob-gait`, `frob-analyze`, and `frob-learn`, and strictly before `frob-opt` (rank 7; `CX-363`). It receives typed values from `frob-spec`, links no `serde`/`serde_json` (rule L-5), never depends on `frob-opt` or `frob-nemesis` (rule L-1 and `check-deps`), and persists exclusively through `frob_core::ports::{EvidenceSink, TraceSource}` (rule L-10).

### Note on numbers

A value in the Arena chapter (§24) that follows from a stated formula is a derived value and is recomputed by its known-answer test; every other number carries its provenance label (`FACT`, `DESIGN`, `TARGET`, or `HYPOTHESIS`).

## Inputs

- Typed task specifications and pure reward-free `Verdict` values from `frob-spec`.
- Pre-committed fixture definitions whose masses, constants, seeds, rules, and analytic derivations are recorded and content-hashed before any first run (`ADR-ARENA-10`).
- Committed traces and evidence streams accessed through `frob_core::ports::{TraceSource, EvidenceSink}` (rule L-10) and typed SI quantities from `frob_core::qty` (rule L-6).

## Outputs

- Arena scorecards, task/fixture registry records, metric evaluations, anytime-valid or fixed-n study outcomes (`ADR-ARENA-07`), and blinded confirmation verdicts (`ADR-ARENA-08`) keeping every infeasible cell in the denominator (`ADR-ARENA-09`).

- Cells (`cells`, RC2-11): the address of one episode and its id, the record kept of it, a planner that runs only the cells its `CellStore` does not have and stores each as it ends, counts whose denominator holds every cell that ran, and a ranking of designs over common worlds. The engine comes in as a function; `frob-chronicle` implements the store.

## Invariants

- **INV-ARENA-03 (`ADR-ARENA-09`, owned by downstream scorecard beads):** An infeasible scenario is kept and counted as a failed cell, never excluded from the denominator (`GATE-ARENA-07`).
- **INV-ARENA-04 (`ADR-ARENA-10`, owned by downstream fixture beads):** A fixture is complete and content-hashed before its first run, with a derivation on file for each analytic answer (`FROB-REF-530`).
- **INV-ARENA-05 & qualification invariants (`ADR-ARENA-07`, `ADR-ARENA-08`, owned by downstream study/qualification beads):** A study is anytime-valid or fixed-n, never both (`FROB-REF-552`); discovery and confirmation remain separate lanes with separate data rights (`FROB-REF-840`, `GATE-QUAL-01`).
- **Fixed-n rules (`N24b-06`, `GATE-ARENA-05`):** `study::rule` decides every outcome of a study of `n` units in exact integers. An endpoint of an interval is rounded outward to a multiple of 2⁻⁴⁸. `study::preanalysis` turns this into the record `frob.preanalysis/1`, which reads back only if its own inputs give the same bytes again.
- **Acyclic layer-4 boundary (`CX-363`, rule L-1):** `frob-arena` (layer 4, rank 6) never depends on `frob-opt` (layer 4, rank 7) or `frob-nemesis` (layer 5); paired comparison lives in `frob-opt`, calling down into `frob-arena`.
- **Workspace hygiene (L-5, L-6, L-7, L-10):** Zero `serde`/`serde_json` dependency; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing (L-7); zero bare `f64` physical quantities in public signatures (L-6).

## Refusals

At the skeleton (`N24a-01`), `contract.toml` keeps `refusals = []` (each mechanism bead appends its codes once registered in `registries/refusals.toml`). Arena service refusals governed by `ADR-ARENA-07`..`-10` include `FROB-REF-530` (incomplete or unhashed fixture), `FROB-REF-552` (mixed anytime-valid and fixed-n stopping rule), and `FROB-REF-840` (discovery/confirmation lane leakage); budget safe mode returns `FROB-REF-702`.

## Determinism class

`D0` (Exact) for exact-rational level spending, study-type accounting, denominator counting, and registry hashing; `D2` for floating-point telemetry metric aggregations documented per output in downstream beads.

## Evidence class of outputs

`Tested` for empirical scorecards whose every episode was run again with the same result (`runner::issue_tested_scorecard_claim`; rows of a ledger alone give at most `Estimated`), for study evaluations, and qualification lane runs, and for the record of `study::preanalysis`, because it enumerates every outcome of the study in exact arithmetic (`runner::issue_tested_preanalysis_claim`); `Estimated` for other pre-run study plans; never `Certified` or `Proved` without an independent offline checker.

## Validity domain

- Typed `frob-spec` tasks and reward-free verdicts, complete pre-hashed fixtures, declared study plans (either anytime-valid or fixed-n), and disjoint discovery/confirmation scene splits (`GATE-ARENA-02`).

## Oracles

- Ten Architecture Decision Records `docs/adr/ADR-ARENA-01.md` through `docs/adr/ADR-ARENA-10.md`, verified by `adr_enforcers_resolve`.
- Workspace boundary checks in `scripts/e2e/arena_skeleton.sh` (`xtask check-layers`, `check-deps`, `check-contracts`) with planted negative controls: `frob-arena -> frob-opt` (`L-1.rank`, `CX-363`), `frob-spec -> frob-learn` (`L-1.rank`), `serde` in `frob-arena` (`L-5.serde-outside-boundary`), and a 9-section `CONTRACT.md` (`contract.section-missing`).

## Known gaps

### Ownership boundaries (not owned by Arena)

| Concern | Owner | What Arena contributes |
|---|---|---|
| Observation, action and reward terms; reset and bootstrap semantics | Cortex (`frob-learn`) | The task file carries the terms. Arena never reads a reward to decide a verdict |
| Mission queries with quantifiers over designs, policies and worlds | Augur (`frob-mission`) | The acceptance predicate of a mission query is a requirement of this language |
| Search for worlds that break a design; rare-failure bounds | Nemesis (`frob-nemesis`) | The falsification score is the requirement margin; infeasible worlds are counted in Arena's scorecards |
| Attribution of a failure | Autopsy (`frob-autopsy`) | The outcome an intervention flips is a verdict |
| Paired comparison, racing, the ladder of rungs, promotion between tiers | Atelier (`frob-opt`), Kinesis (`frob-dyn`) | The study types and the confirmation lane wrap those mechanisms |
| Telemetry channels, snapshots, the failure taxonomy | Chronicle (`frob-chronicle`) | Requirements read channels by name, kind and clock |
| Scene splits and held-out scene families | Habitat (`frob-scene`) | Arena enforces the split at scoring time (`GATE-ARENA-02`) |

### Deferred mechanisms

- Metric registry and scorecards (`N24a-17`..`N24a-22`), task verbs (`BD-122`), anytime-valid and fixed-n study engines (`SPEC-C-15`, §24.11), and blinded qualification (`N24c-13`, §24.13) land in downstream beads.
- `RISK-15` (scorecard gaming or excluding infeasible cells from the denominator) and `RISK-44` (tuning leakage into confirmation evaluation) are bounded by `ADR-ARENA-01`, `ADR-ARENA-08`, and `ADR-ARENA-09`.
