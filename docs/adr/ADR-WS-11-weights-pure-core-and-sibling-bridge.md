# ADR-WS-11: Pure-Rust D0 `frob-weights` Core and `L-4.foundation-confined` Sibling Bridge Placement

**Status:** Accepted  
**Date:** 2026-12-18  
**Bead:** `RCB-06` (`WP-84`, amending `ADR-WS-09` for `L-4.foundation-confined` compliance)  
**Decision Owner:** Project owner (Jeffrey)

## Context

`ADR-WS-09` admitted `frob-weights` (Layer 4, Rank 8) to `CRATE_MAP` to host Algebraic Weight-Space Programming (`WP-82`). In implementation, `crates/frob-weights/Cargo.toml` was built as a **100% pure-Rust D0 crate depending solely on `frob-core`**, implementing SafeTensors serialization, `.fwpatch` content-addressed surgical operators, Tikhonov null-space and Dual Symmetry projectors, ULP fidelity guards, and the typed `ByteStrides <-> ElementStrides` / `NegativeStridePolicy` converter (`crates/frob-weights/src/stride.rs`, `BD-036` / `INT-FNP-02`).

Meanwhile, `franken-stack.lock` enforces rule `L-4.foundation-confined`:
- `FD-FNP` (`franken_numpy`) is confined strictly to `["frob-chronicle", "frob-conformance", "bindings/frob-gymnasium"]`.
- `FD-FT` (`frankentorch`) is confined strictly to `["spark/frob-spark-metal", "frob-learn"]`.

Neither foundation names `frob-weights` in `confined_to`. Adding direct `franken_numpy` or `frankentorch` dependencies to `crates/frob-weights/Cargo.toml` would immediately fail `cargo xtask check-deps` with `L-4.foundation-confined` AND drag `frob-weights` out of the fast `Surface-Fast` partition (`RCB-03`) into `Airlock-Full`. Conversely, leaving `README.md` L1254 and `ADR-WS-09` claiming that `frob-weights` directly depends on `FrankenTorch` + `FrankenNumPy` creates documentation-vs-code drift.

## Decision

Adopt **Option (b) — Pure-Rust D0 `frob-weights` Core + Already-Confined Boundary Adapters**:

1. **`crates/frob-weights` remains 100% pure-Rust D0 (`frob-core` only in default builds):**
   - `crates/frob-weights/Cargo.toml` takes **zero** sibling dependencies (`frankensim`, `franken_numpy`, `frankentorch`, `asupersync`, etc. are forbidden in `frob-weights`, even behind optional features).
   - Default features remain empty (`default = []`) with default dependencies strictly `frob-core` only; any opt-in non-default feature (such as `offline-orbit = ["dep:frob-learn"]`) may depend solely on pure internal `frob-*` workspace path crates and must keep `frob-weights` in the `Surface-Fast` Merkle partition (`RCB-03`).
   - `frob-weights` compiles cleanly offline with `#![deny(unsafe_code)]`, and preserves all `AU-01a/01b/06a` and `weights.*` pure-Rust proofs and offline `frob-verify` receipts.
   - `frob_weights::stride` (`ByteStrides`, `ElementStrides`, `NegativeStridePolicy::{RefuseZeroCopy, MaterializeCopy}`, `ConvertedBuffer`) is the single canonical pure-Rust implementation of the `BD-036` / `INT-FNP-02` signed-byte-stride to unsigned-element-stride conversion contract (preventing the 2×2 `f32` element-3 vs byte-offset-12 bug and failing closed on negative strides unless explicit copy materialization is requested).
2. **Concrete `FD-FNP` and `FD-FT` bindings stay strictly inside `franken-stack.lock` `confined_to` crates:**
   - `FD-FNP` (`franken_numpy`) array I/O and stride bridging run exclusively in `frob-conformance`, `frob-chronicle`, and `bindings/frob-gymnasium`, calling `frob_weights::stride::ByteStrides::to_element_strides()` and `convert_buffer()` at the boundary (`INT-FNP-01`, `INT-FNP-02`).
   - `FD-FT` (`frankentorch`) tensor round-trip parity (`INT-FT-01`, `INT-FT-02`) runs exclusively in `frob-learn` and `spark/frob-spark-metal`, exchanging weights with `frob-weights` over canonical SafeTensors bytes and `ElementStrides`.
   - Zero `L-4.foundation-confined` findings are emitted by `cargo xtask check-deps`, and zero `franken-stack.lock` confinement widenings are needed during M0/M1.
3. **Sync `README.md`, `ADR-WS-09`, and `docs/provenance/REVIEW_LOG.md`:**
   - `ADR-WS-09` carries an explicit amendment referencing this ADR.
   - `README.md` accurately describes `frob-weights` as a pure-Rust D0 SafeTensors / `.fwpatch` engine bridged to `FrankenTorch` and `FrankenNumPy` strictly through `L-4.foundation-confined` boundary crates (`ADR-WS-11`).
4. **Reopening Rule (if direct in-process sibling adapters are ever desired post-M1):**
   - Any future proposal to add opt-in `franken-numpy-bridge` or `frankentorch-bridge` features directly to `crates/frob-weights/Cargo.toml` requires (i) passing `INT-FNP-01..02` and `INT-FT-01..02` on the unified nightly toolchain, (ii) an explicit owner-ratified amendment to `franken-stack.lock` `confined_to`, and (iii) a superseding ADR proving `Surface-Fast` default builds remain sibling-free.

## Rejected Alternatives

- **Widening `franken-stack.lock` `confined_to` for `frob-weights` immediately during M0:** Unnecessarily weakens `L-4.foundation-confined` before `FD-FNP` / `FD-FT` pass `INT-FNP-01..02` and `INT-FT-01..02`, and couples `frob-weights` to upstream sibling pin churn (`RCB-01`).
- **Duplicating stride conversion logic inside each confined crate:** Violates single-authority design; keeping the typed `ByteStrides`/`ElementStrides` algebra pure in `frob-weights` lets every confined adapter reuse one proven D0 implementation.

## Verification

- `scripts/e2e/bridge_docs_sync.sh` verifies:
  1. `crates/frob-weights/Cargo.toml` default dependencies are strictly `frob-core` only (empty default features, zero sibling edges even behind optional features, optional deps restricted to pure internal `frob-*` path crates) and `frob-weights` stays in `Surface-Fast`.
  2. `franken-stack.lock` confines `FD-FNP` to `["frob-chronicle", "frob-conformance", "bindings/frob-gymnasium"]` and `FD-FT` to `["spark/frob-spark-metal", "frob-learn"]`.
  3. `crates/frob-weights/src/stride.rs` implements `ByteStrides`, `ElementStrides`, `NegativeStridePolicy::RefuseZeroCopy`, and `NegativeStridePolicy::MaterializeCopy`.
  4. Planted negative control injecting `franken_numpy` into a scratch `frob-weights/Cargo.toml` is caught as an `L-4.foundation-confined` violation.
