# Crate Contract: `frob-ground`

Layer 5, Rank 4 — Decision plane — Crate map tier **Frontier (`F`)** with **two Solid (`S`) parts** (`N30a-01`, §30 preamble, §30.1, §30.3, §30.20, §30.23, §34.2; scope cap 10,000 lines of Rust including tests, scope conversation at 115%).

## Purpose

`frob-ground` owns calibration against measured reality (`ClaimKind::Reality`): the Reality claim statuses, cell scope key, `reality:` report line, refusal guards stopping a simulated number from being read as a measured one, real-data admission, the ten-step file-in file-out sim-to-real procedure, and the synthetic rehearsal / replication kit.

### Tier labels (Solid parts vs Frontier parts)

Although `crates/xtask/src/crate_map.rs` marks `frob-ground` as Frontier (`F`), **two parts of this crate are Solid (`S`)** so their gates are never read as Frontier pilots (`N30a-01`):

- **Solid (`S`) part 1 — Real-data admission lane** (`dataset.rs`, `seal.rs`, `BD-387`): admits logs from a robot or bench rig, single bench measurements, and scans of built parts with licence, provenance, measurement uncertainty, and privacy mark.
- **Solid (`S`) part 2 — The `reality:` report line and status guard** (`status.rs`, `reality.rs`, `records.rs`, `N30a-02`, `BD-139`): prints the Reality claim line on every report from M1 onward and enforces the refusals preventing simulated numbers from masquerading as measured ones.
- **Frontier (`F`) parts** (`cell.rs`, `instrument.rs`, `clock.rs`, `excite/`, `identify/`, `card.rs`, `predict.rs`, `score.rs`, `band.rs`, `drift.rs`, `asbuilt/`, `procedure.rs`, `sibling/`, `kit.rs`): identification, Bayesian card updates, frozen predictions, sealed trials, conformal reality bands per calibrated cell, rank/miss drift monitoring, as-built ingestion, and airlock sibling adapters.

`frob-ground` does **not** own hardware (no driver, no bus, no real-time loop, no hardware-in-the-loop mode; `NONGOAL-04`, `ADR-GROUND-01`) and does **not** own scans of real places (`frob-scene`'s lane). Ground handles robots, parts, and rigs exclusively as file-in, file-out jobs.

## Inputs

- Committed files read strictly through the workspace chunk store and artifact reader (`ADR-GROUND-01`, `INV-GROUND-07`): real robot/rig logs, single bench measurements, built-part scans, frozen parameter cards, and committed simulation traces.
- Typed evidence products (`frob_core::evidence::ClaimProduct`) and typed SI quantities (`frob_core::qty`, rule L-6).
- Downstream mechanism beads add lower-layer model, actuator, sensing, dynamics, and chronicle crates plus the `frob-fsim` airlock crate restricted strictly to Ground's listed feature groups.

## Outputs

- Typed [`GroundResult<T>`] values carrying a `ClaimProduct` whose claim kind is `ClaimKind::Reality`, whose evidence class is unconditionally `EvidenceClass::Estimated` (`ADR-GROUND-08`), and whose tier and determinism class are the weakest meet across all inputs.
- Reality status lines (`reality:`), admitted dataset records, frozen prediction artifacts, new immutable `measured` card versions (`ADR-GROUND-06`), per-cell conformal reality bands (`ADR-GROUND-02`), drift verdicts (`ADR-GROUND-09`), and synthetic rehearsal receipts.

## Invariants

- **INV-GROUND-01** (tested by `N30a-02`, `BD-139`, `N30b-23`): Every report prints a `reality:` line derived from admitted records; no simulated value is ever presented as a measured reality claim.
- **INV-GROUND-02** (tested by `BD-387`, `N30b-23`): Every admitted real dataset carries licence, provenance, measurement uncertainty, and privacy mark before entering any procedure step.
- **INV-GROUND-03** (tested by `N30a-07`, `N30a-36`, `N30b-23`): Every reality band belongs to exactly one calibrated cell (`ADR-GROUND-02`); bands are never pooled across cells or extrapolated outside their cell.
- **INV-GROUND-04** (tested by `N30a-09`, `N30a-20`..`N30a-25`, `N30b-23`): Identification runs in fixed stage order (clocks, actuators, contact/surface, inertia/geometry, sensors; `ADR-GROUND-03`) only after identifiability analysis passes (`ADR-GROUND-04`, never silently regularized).
- **INV-GROUND-05** (tested by `N30a-31`..`N30a-34`, `N30b-23`): Predictions are content-hashed and frozen before trial data is readable, refits open new prediction versions, and scored holdouts are retired (`ADR-GROUND-05`).
- **INV-GROUND-06** (tested by `N30a-27`..`N30a-30`, `N30b-23`): Posteriors emit a new immutable card version with provenance `measured` and a new `ModelId` (`ADR-GROUND-06`); randomization width narrows only after validation (`ADR-GROUND-07`).
- **INV-GROUND-07** (tested by `N30a-01`, `N30b-23`, `xtask check-deps`, `scripts/e2e/ground_firewall.sh`): Ground performs zero device input or output (`ADR-GROUND-01`). Its `--all-features` resolved dependency graph contains no crate from `registries/deny/ground-io.toml` (`INV-GROUND-07.io-crate`), and its source and tests contain no `std::net`, `std::os::unix::net`, or `std::process::Command` use (`INV-GROUND-07.io-source`).
- **Workspace hygiene (`L-1`, `L-5`, `L-6`, `L-7`, `L-10`):** `#![forbid(unsafe_code)]`; zero `serde`/`serde_json`; zero stdout/stderr printing; zero bare `f64` physical quantities in public signatures; file access through chunk store and artifact reader only.

## Refusals

At the skeleton (`N30a-01`), `contract.toml` keeps `refusals = []` until `N30-REF` registers the chapter's eleven refusal codes in `registries/refusals.toml`. The eleven Ground chapter refusal codes governed by §30 are:

- `FROB-REF-812`, `FROB-REF-814`, `FROB-REF-873`, `FROB-REF-876`, `FROB-REF-879`, `FROB-REF-883`, `FROB-REF-886`, `FROB-REF-889`, `FROB-REF-895`, `FROB-REF-897`, `FROB-REF-899`.

Budget safe mode returns `FROB-REF-702`.

## Determinism class

- **Admission and arithmetic:** `D0` (exact deterministic hashing, status guards, cell keys, and exact accounting).
- **Fits on the referee:** `D2` (deterministic per platform/backend).
- **Ensemble lane:** no cross-machine determinism claim (`D3`/`D4` propagated by weakest-input meet on `GroundResult::estimated`).

## Evidence class of outputs

**Unconditionally `Estimated`** (`ADR-GROUND-08`). `frob-ground` exposes exactly one constructor, `GroundResult<T>::estimated(value, inputs)`, which builds `ClaimProduct::estimated(ClaimKind::Reality, ...)` with the weakest `TierMeet` and `DetClass` among `inputs`. There is no constructor accepting an `EvidenceClass`, and compile-fail tests prove no `Tested`, `Certified`, or `Proved` value can be constructed in this crate.

Open question **`OPEN-GROUND-5`** (who is the authenticated authority that could promote a sibling's estimated candidate; owner: proof-subsystem lead) keeps its **fail-closed default: nobody**, so every Ground output stays `Estimated`.

## Validity domain

Inside a calibrated cell only (`ADR-GROUND-02`). Any query outside a calibrated cell carries no reality band and must not borrow or extrapolate coverage from another cell.

## Oracles

- **Synthetic rehearsal** (`kit.rs`, §30): every Ground gate is decided on the deterministic synthetic rehearsal without requiring physical hardware.
- **Ten Architecture Decision Records:** `docs/adr/ADR-GROUND-01.md` through `docs/adr/ADR-GROUND-10.md`.
- **Static firewall and boundary checks:** `scripts/e2e/ground_firewall.sh` (`xtask check-deps`, independent `cargo tree -p frob-ground --all-features -e normal,build` audit against `registries/deny/ground-io.toml`, `xtask check-contracts`, `xtask check-layers`, and three planted negative-control mutants catching `INV-GROUND-07.io-crate` and `INV-GROUND-07.io-source`).

## Known gaps

- **No real data admitted yet:** real robot/rig datasets are optional, packaged separately (`ADR-GROUND-10`), and block no milestone; work beyond the synthetic rehearsal waits if no dataset has been admitted at M5 exit (the skeleton and the two Solid parts are unaffected).
- **Sibling caps:** sibling estimators accessed through the airlock (`sibling/`) expose estimated candidates only and require an external authenticated authority (`OPEN-GROUND-5`, fail-closed default: nobody) for promotion; sibling crates with nightly-toolchain coupling are isolated behind whole-job airlock boundaries.
- **Deferred mechanisms:** status transitions (`N30a-02`), `reality:` guard and record tables (`BD-139`), admission (`BD-387`), cell keys (`N30a-07`), instrument calibration (`N30a-08`), procedure driver (`N30a-09`), clock fitting (`N30a-11`..`-13`), excitation (`BD-390`, `N30a-15`..`-18`), identification (`N30a-20`..`-25`), Bayesian card updates (`N30a-27`..`-30`), frozen predictions and scoring (`N30a-31`..`-34`), conformal bands (`N30a-36`..`-38`), drift monitoring (`N30a-40`..`-43`), as-built ingestion (`N30a-45`..`-47`), sibling adapters (`N30a-05`, `N30a-06`), and the full invariant battery (`N30b-23`) land in downstream beads.
