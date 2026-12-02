# Crate Contract: `frob-spec`

Layer 4, Rank 1 — Decision plane — Tier Solid (`N24a-01`, §24.1, §24.2, §34.2, §34.3; scope cap 8,000 lines of Rust including tests, scope conversation at 115%).

## Purpose

`frob-spec` owns the Arena requirement language and canonical specification forms: the parser, unit and clock checker, scale normalizer, monitor compiler, and pure verdict type (`Verdict`). It owns the canonical form of `.ftask` (`N24a-02`, `BD-122`) and (by `BD-126`, `OPEN-WS-4` default) of `.fmission`, so the learner, Arena, and Augur mission evaluator read one shared requirement grammar with one canonical byte encoding.

`frob-spec` sits at layer 4, rank 1 — the first crate of layer 4 — and depends on no other layer-4 crate (rule L-1). Exact-pinned `serde` and `serde_json` are permitted here as an authored-file boundary crate (rule L-5), while `frob-arena` receives typed values from `frob-spec` without linking `serde`.

### Note on numbers

A value in the Arena chapter (§24) that follows from a stated formula is a derived value and is recomputed by its known-answer test; every other number carries its provenance label (`FACT`, `DESIGN`, `TARGET`, or `HYPOTHESIS`).

## Inputs

- Authored task files (`.ftask`, `frob.task/1`) and mission specifications (`.fmission`) carrying declared requirements, scales, rational clocks, and finite temporal windows.
- Pure verdict inputs (`VerdictInput { task: TaskId, trace_digest: Blake3 }`) derived strictly from committed traces and canonical task identities — never from reward terms (`INV-ARENA-01`).
- Typed SI quantities from `frob_core::qty` (rule L-6; no bare `f64` physical quantities in public signatures).

## Outputs

- Content-addressed `TaskId` (`t:<64 lower-case hex>`) and canonical `.ftask` / `.fmission` representations.
- Reward-free `Verdict` values (`Pass`, `Fail`, `Infeasible`) bound to `(TaskId, trace_digest)` via `Verdict::from_trace`.
- Compiled requirement monitors and lowered `TaskProgram` artifacts (note: `TaskProgram` is declared beside the step plan in layer 3; `frob-spec` compiles into it and does not define it).

## Invariants

- **INV-ARENA-01 (`ADR-ARENA-01`):** A verdict is a pure function of the trace and the `TaskId`; it never depends on a reward term. No reward type is importable from `frob_spec::verdict`.
- **INV-ARENA-02 (`ADR-ARENA-02`, `ADR-ARENA-04`):** No requirement value is computed from a truncated or incomplete window; every temporal operator carries a finite window, past time runs online, and future time runs offline.
- **Scale normalization (`ADR-ARENA-03`):** Every requirement atom is normalized by a declared scale before min/max composition.
- **Exact boundary decisions (`ADR-ARENA-05`):** The declared comparator decides at the boundary in exact arithmetic rather than taking the sign of a floating-point margin.
- **Explicit rational clocks (`ADR-ARENA-06`):** Requirement clocks are explicit and rational across sensor, policy, and physics rates.
- **Workspace hygiene (L-1, L-5, L-6, L-7):** Layer 4, rank 1 (depends on no other layer-4 crate); zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing (L-7); zero bare `f64` physical quantities in public signatures (L-6).

## Refusals

At the skeleton (`N24a-01`), `contract.toml` keeps `refusals = []` (each mechanism bead appends its codes once registered in `registries/refusals.toml`). Arena language refusals governed by `ADR-ARENA-02`..`-06` include `FROB-REF-520` (missing normalization scale), `FROB-REF-523` (online future-time evaluation), `FROB-REF-525` and `FROB-REF-538` (implicit or non-rational clocks), and `FROB-REF-536` (unbounded temporal operator); budget safe mode returns `FROB-REF-702`.

## Determinism class

`D0` (Exact) for parsing, checking, canonical serialization, `TaskId` derivation, and exact boundary decisions (`ADR-ARENA-05`); `D2` for robustness margins computed from floating-point telemetry.

## Evidence class of outputs

`Tested` for evaluated trace verdicts and margins; `Estimated` for unverified authored specifications prior to trace replay; never `Certified` or `Proved` without an independent offline certificate check.

## Validity domain

- Well-formed `.ftask` and `.fmission` documents under the declared requirement grammar, with finite temporal windows, declared normalization scales, explicit rational clocks, and finite SI scalars (`frob_core::qty`).
- Valid 32-byte BLAKE3 task and trace digests (`t:<64 lower-case hex>`).

## Oracles

- Ten Architecture Decision Records `docs/adr/ADR-ARENA-01.md` through `docs/adr/ADR-ARENA-10.md`, each naming its enforcing test, invariant, gate, or refusal code (`KA-594`, `KA-615`, `INV-ARENA-01..04`, `GATE-QUAL-01`, `GATE-ARENA-07`, `FROB-REF-520/523/525/530/536/538/552/840`).
- Compile-fail guard `verdict_module_has_no_reward_type` (`tests/compile_fail/verdict_rejects_reward.rs`) and `xtask` workspace checks (`scripts/e2e/arena_skeleton.sh` with planted upward edges `frob-spec -> frob-learn` and `frob-arena -> frob-opt`, `CX-363`).
- Downstream three-evaluator bit-for-bit agreement oracle over `10^6` traces per operator (`BD-121`).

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

- `TaskProgram` is declared beside the step plan in layer 3 (`frob-spec` compiles into it and does not define it).
- `.ftask` schema and parser (`N24a-02`, `BD-122`), `.fmission` canonical form (`BD-126`, `OPEN-WS-4` default), requirement AST and definitional evaluator (`N24a-04`), and three-evaluator bit-for-bit agreement (`BD-121`) land in downstream beads.
- `RISK-15` (agents optimizing the scorecard or dropping failures from the denominator) and `RISK-44` (tuning leakage into confirmation evaluation) are enforced by `ADR-ARENA-01`, `ADR-ARENA-08`, and `ADR-ARENA-09`.
