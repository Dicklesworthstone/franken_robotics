# Spark Subsystem Ownership and Decision Record

Spark owns everything between a derived kernel and a device result: the kernel library and manifests, the kernel intermediate representation (`frob-kir`) and emitters, the two GPU device backends (CUDA and Metal), the device arena and epoch-fenced leases, the placement planner, the content-addressed binary kernel cache, the hardware fingerprint, the CPU-versus-device numerical check with its divergence ledger, and the device side of the two-machine division of labour.

Spark does **not** own stage physics, body-family semantics, determinism-class definitions, or performance targets; it implements them and reports receipts against them (`N21a-03`, §21.1).

## Ownership Table

| Item | Where |
|---|---|
| Crates | `frob-kir` (layer 1), `frob-kernels` (layer 3); annexes `derive/frob-derive`, `spark/frob-spark-cuda`, `spark/frob-spark-metal` |
| Verbs | `spark.devices`, `spark.fingerprint`, `spark.probe`, `spark.check`, `spark.precompile`, `spark.place`, `spark.cache`; `fleet.status`, `fleet.plan` |
| Records | kernel manifest `frob.kernel/1`, kernel IR `frob.kir/1`, step plan `frob.stepplan/1`, fingerprint `frob.fingerprint/1`, placement receipt `frob.placement/1` |
| Admission | `INT-CUDA-01` (`cudarc`) and `INT-FT-01` (`ft-kernel-metal`), both at M0 |

## Verb Schedule

Each verb named in the ownership table enters `registries/verbs.toml` by its target milestone (rows for later milestones may be marked `planned` until implemented):

| Verb | Cluster | Milestone |
|---|---|---|
| `spark.devices` | `spark` | M0 |
| `spark.fingerprint` | `spark` | M0 |
| `spark.probe` | `spark` | M0 |
| `spark.check` | `spark` | M0 |
| `spark.place` | `spark` | M2 |
| `spark.precompile` | `spark` | M2 |
| `spark.cache` | `spark` | M2 |
| `fleet.status` | `fleet` | M4 |
| `fleet.plan` | `fleet` | M4 |

## Architecture Decisions and Registers

- Machine-readable decision registry: `registries/decisions.toml` (`frob.decisions/1`), schema `schemas/registries/decisions.schema.json`.
- Architecture Decision Records: `docs/adr/ADR-SPARK-01.md` through `docs/adr/ADR-SPARK-10.md`.
  - `ADR-SPARK-01` carries status `unratified` until owner decision `OPEN-SPARK-1` (`N21c-34`); until ratified, GPU results are labelled `exploratory`.
- Mechanism tier register: `docs/spark/MECHANISMS.md` (nineteen mechanisms with tier, kill gate, pilot, and beads).
- Gate-derived Spark mechanism register: `crates/frob-kernels/CONTRACT.md` (`N21c-32`).
- Kill-gate decisions at M2 (`KILL-KIR`, `KILL-METAL`, `KILL-BUCKET`, `KILL-D1`) are appended as `docs/adr/ADR-<gate>-M2.md` using the same seven-heading ADR format together with the mandatory `N40-03` kill-decision fields (`docs/adr/TEMPLATE-KILL-DECISION.md`).
