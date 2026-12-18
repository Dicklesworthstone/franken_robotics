# Crate Contract: `frob-derive`

Annex workspace, Rank 3 — Compute plane — Tier Frontier (`BD-019`, `RCB-05B`, §21, §12; scope cap 14,000 lines of Rust including tests).

## Purpose

`frob-derive` is the standalone build-time symbolic derivation and kernel code-generation annex workspace (`derive/frob-derive/`, excluded from the core workspace per `ADR-WS-01`). It lowers canonical `frob.kir/1` programs (starting with `K-cay-step`) into deterministic `@generated` Rust and shared CUDA/Metal C-dialect units, validates every emitted dialect body through `frob-kir::dialect_lint` under strict safe-math compile options (`--fmad=false` / `MetalMathMode::Safe`), checks symbolic analytic derivatives of the Cayley-map integrator against `frob-kir::soa_layout` batch evaluation, and executes the `NC-0414` IEEE-754 contraction detector probe.

## Inputs

- Canonical `frob_kir::ir::Program` definitions (e.g., `frob_kir::cay_step::k_cay_step_program`), `KCayLaneInput` evaluation points for symbolic Jacobian verification, and contraction-mode flags (`allow_contraction: bool`) plus `NC-0414` TOML fixture payloads.

## Outputs

- `DerivedKernelArtifact` carrying `@generated` Rust and shared-dialect source strings, content-addressed `Blake3` digests for KIR, Rust, and dialect outputs, and lint reports for both CUDA (`sm_89`, `--fmad=false`) and Metal (`Safe`).
- `CayleyJacobianCheck` comparing symbolic analytic derivatives of `q'` and `d = 1 + |a|^2 / 4` against SoA central finite differences.
- `ContractionProbeResult` encoding exact `f32` bit patterns for `(1 + 2^-12)^2 - (1 + 2^-11)` (`0x00000000` strict vs `0x33800000` contracted).

## Invariants

- **Annex isolation (L-3, `ADR-WS-01`):** Lives in its own workspace with its own committed `derive/frob-derive/Cargo.lock`; depends strictly on `frob-core` and `frob-kir` (zero core-to-annex or annex-to-annex edges; zero forbidden core packages).
- **Generated-header discipline (`INV-SPARK-08`):** Every emitted Rust and shared-dialect file starts on line 1 with `@generated` and carries the KIR content hash.
- **No silent `f64` narrowing (`ADR-SPARK-09`):** Dialect emission refuses `Ty::F64` programs explicitly rather than silently narrowing to `f32`.
- **Zero `unsafe` and zero printing (L-7):** `#![forbid(unsafe_code)]`; no stdout/stderr printing.

## Refusals

No crate-local refusal codes (`refusals = []`); dialect lint violations surface `FROB-REF-251` from `frob-kir::dialect_lint`.

## Determinism class

`D0` (Bit-exact deterministic code generation, digesting, and static lint across runs and hosts).

## Evidence class of outputs

`Tested` (verified offline against `K-cay-step` SoA evaluation, dialect lint negative controls, and `NC-0414` contraction probes; carries `reality: no-claim`).

## Validity domain

- Well-typed `frob.kir/1` programs and finite non-singular `KCayLaneInput` test states (`|q| > 0`, `h > 0`).

## Oracles

- `derive/frob-derive/tests/codegen.rs`: deterministic double-emission BLAKE3 parity, CUDA + Metal safe dialect lint pass, Metal `Fast` refusal (`FROB-REF-251`), `F64` dialect refusal, analytic vs SoA Jacobian agreement, and `fixtures/spark/nc_0414_prelude_contraction_on.toml` verification.

## Known gaps

- Direct path integration of `frankensympy` (`fsym-*`) crates awaits `INT-FSYM-01` upstream resolution of absent `../franken_numpy-pin` and `../frankenscipy-pin` directories (`franken-stack.lock`).
