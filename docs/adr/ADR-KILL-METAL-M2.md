# ADR-KILL-METAL-M2: Kill-Gate Assessment and Calibrated-D2 Fallback Envelope for `KILL-METAL`

> Prepared under `RCB-05B` / `N21b-08` (`WP-84` Reality-Check Bridge) obeying `N40-03` schema, `ADR-SPARK-09`, `ADR-REPAIR-CYCLE-M0`, and `AGENTS.md` honesty rules: `outcome` stays strictly `deferred` until the M2 Apple Silicon Metal pilot runs on the M5 Ultra under `OPEN-SPARK-5` / `INT-FT-01` / `GATE-SPARK-04` after at most one bounded optimization pass.

## Metadata

- **Kill gate:** `KILL-METAL`
- **Milestone:** `M2`
- **Reading:** `primary`
- **Scope (if `scope_kind` set):** `whole-row`
- **Date (ISO-8601 UTC):** `2026-12-18T17:45:00Z`
- **Recording session:** `sess-rcb05b-spark-m2-prep-20261218`
- **Implementer sessions excluded:** `sess-frob-spark-metal-author`

## Trigger and Amendments Applied

- **Trigger as registered:** `GATE-SPARK-04 fails after one optimization pass on Apple Silicon Metal, or Metal lacks competitive native f64 / calibrated D2 parity within throughput budget`
- **Amendments applied (`[[amendment]]`):** `none`

## Measured Values and Receipts

| Read Gate / Check | Trigger Bound | Measured Value | Evidence / Artifact |
|---|---|---|---|
| `GATE-SPARK-00` (`K-cay-step` shared-dialect lowering & SoA pairwise reduction) | Strict non-contracted IEEE-754 `f32` arithmetic (`-ffp-contract=off`, zero `mul_add`, zero `atomicAdd`), 64-byte aligned SoA buffers, fixed-shape binary pairwise reduction trees | CPU `batch-cpu` reference kernel & SoA/pairwise lowering verified offline (`frob-kir::soa_layout`, `frob-kir::pairwise_reduce`, `derive/frob-derive`); live Metal device execution on M5 Ultra pending `OPEN-SPARK-5` / `INT-FT-01` | `crates/frob-kir/src/soa_layout.rs`, `crates/frob-kir/src/pairwise_reduce.rs`, `fixtures/spark/nc_0414_prelude_contraction_on.toml`, `scripts/e2e/rcb_05b_spark_kcay.sh` |
| `GATE-SPARK-04` (Metal rollout-tier throughput & precision parity) | `<= 4 ULP` calibrated `D2PerBackend` band on `f32` (or exact `D1` where hardware supports it) within rollout latency budget after at most one bounded repair cycle (`ADR-REPAIR-CYCLE-M0`) | **Pending M2 M5 Ultra pilot (`INT-FT-01` / `BD-016` / `N21b-04`)**; `frob-kir::emit::emit_dialect` already refuses silent `F64` narrowing on Metal (`ADR-SPARK-09`) | `crates/frob-kir/src/emit.rs`, `docs/adr/ADR-SPARK-09.md`, `docs/adr/ADR-REPAIR-CYCLE-M0.md` |

## Outcome

- **Outcome:** `deferred` (pre-pilot calibrated D2 envelope documented; live decision executes at M2 once `N21b-04` Metal pilot receipt lands on M5 Ultra under `OPEN-SPARK-5`)
- **If `deferred`:** Re-evaluated at M2 exit (`N21b-08`) after `BD-016` (`spark/frob-spark-metal` via `ft-kernel-metal` gateway) produces an audited M5 Ultra pilot receipt and, if needed, one bounded optimization pass per `ADR-REPAIR-CYCLE-M0.md`.
- **Fallback in force (if `fired`):** Demote Metal from a rollout tier to a development and calibrated-D2 replay tier (`DetClass::D2PerBackend`, explicit ULP envelope bound per kernel, zero silent `f64` narrowing); keep strict `D1` bit-exact rollout parity on `batch-cpu` + CUDA (`trj` RTX 4090) and keep `batch-cpu` as the replay-teleport oracle.
- **Capability name carried from now on:** `calibrated-D2 Metal development/replay tier (rollout-tier status gated by M2 GATE-SPARK-04 pilot on M5 Ultra; strict D1 bit-exactness preserved on batch-cpu + CUDA)`

## Beads Re-Read

- `BD-016` (`spark/frob-spark-metal`): `carries Metal gateway integration` under `check_deps_spark.rs` (`spark.metal-direct-binding` denies direct `metal`/`objc2-metal` outside `ft-kernel-metal` until `OPEN-SPARK-5` decides otherwise).
- `N21b-04` / `N21b-08` (`KILL-METAL` pilot & decision): `will supersede this deferred preparation record` with measured M5 Ultra hardware receipts when M2 executes.
- `RCB-05B` (`WP-84` Spark/Derive bridge): `establishes deterministic SoA/pairwise lowering, NC-0414 contraction fixture, and honest D2 fallback specification`.

## Downstream Changes

- **Gates becoming `killed` or `superseded`:** `none` while `outcome = "deferred"`. If `KILL-METAL` fires at M2, Metal rollout-tier claims under `GATE-SPARK-04` become `superseded` by the calibrated-D2 development/replay envelope while `GATE-SPARK-00`..`GATE-SPARK-03` remain active for `batch-cpu` + CUDA.
- **Release cells withdrawn:** `none` while `outcome = "deferred"`.
- **Wording removed from README and reports:** None until `outcome` transitions from `deferred` to `fired`; README already separates `batch-cpu`, CUDA, and Metal tiers and records `0/577` gates passed.
- **Rolling re-read line (if `mode = "rolling"` and exit > `decided`):** Re-read at M2 exit (`N21b-08`) and upon any Apple Silicon hardware/Metal compiler toolchain update.
