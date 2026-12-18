# ADR-WS-09: Admit `frob-weights` (Layer 4, Rank 8) and `frob-worldmodel` (Layer 4, Rank 9) and `Controller` Inversion

**Status:** Accepted  
**Date:** 2026-11-29  
**Bead:** `UBR-01` (`WP-81`, enabling `WP-82` and `WP-83`)  
**Decision Owner:** Project owner (Jeffrey)

## Context

FrankenRobotics is integrating two cohesive new capabilities backed by `FrankenTorch` (`ft-serialize`, `ft-nn`, `ft-autograd`, `ft-kernel-metal`, `ft-kernel-cuda`), `FrankenNumPy` (`fnp-linalg`, `fnp-io`), and the Nexar 1B open-weights video World Model partnership:

1. **`frob-weights` (`crates/frob-weights`, `WP-82`):** Algebraic Weight-Space Programming studio — content-addressed SafeTensors checkpoint and `.fwpatch` store, `BD-036` stride-safe `FrankenTorch`↔`FrankenNumPy` bridge, dtype/ULP fidelity guard, counterfactual latent X-Ray, stratified multi-regime neuron dormancy scanner, Tikhonov Soft Null-Space Projector $P_\lambda$ with incremental protected-anchor bank, Dual Symmetry Projector (`Marrow` + empirical Procrustes intertwiner $R_{\text{flip}}$ / output anti-symmetrization), five typed surgical edit operators (including zero-data `AnalyticalWeightCompile` physics barriers), and 5-stage anti-bricking acceptance gauntlet paired with std-only `frob-cert` `weight-patch-audit`.
2. **`frob-worldmodel` (`crates/frob-worldmodel`, `WP-83`):** Video World Model airlock and native runtime — `WorldModelBackend` trait, license/checksum/zero-PII quarantine gate, hermetic Track-A out-of-process inference worker (`frob.wm.ipc/1`), content-addressed latent activation cache, exact Ackermann (`KA-266`/`KA-270`) + friction-circle physics-lawfulness scorer, SVD/ridge latent-physics decodability probe, closed-loop visual `Controller` adapter, latent-to-video cosmetic/causal disentanglement, proprioceptive active-probing fusion head, Track-B native `FrankenTorch` Metal/CUDA parity port, and Nexar Physical Agentic Arena ↔ `frob-ground` Reality Band calibration.

Under `ADR-WS-01`, every crate outside the original 43 requires a distinct dependency, device target, or proof boundary plus a recorded ADR.

## Decision

1. **Admit `frob-weights` to `CRATE_MAP`** (`crates/xtask/src/crate_map.rs`):
   - `dir = "crates/frob-weights"`, `layer = Layer::Core(4)`, `rank = 8`, `tiers = &[Tier::Frontier]`, `reason = Reason::Dependency`, `adr = Some("docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md")`.
   - **Boundary justification:** Isolates `FrankenTorch` (`ft-serialize`/`ft-nn`/`ft-autograd`) and `FrankenNumPy` (`fnp-linalg`/`fnp-io`) weight-algebra dependencies away from `frob-core`, `frob-dyn`, `frob-control`, and std-only `frob-cert`.
2. **Admit `frob-worldmodel` to `CRATE_MAP`** (`crates/xtask/src/crate_map.rs`):
   - `dir = "crates/frob-worldmodel"`, `layer = Layer::Core(4)`, `rank = 9`, `tiers = &[Tier::Frontier]`, `reason = Reason::Dependency`, `adr = Some("docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md")`.
   - **Boundary justification:** Isolates external video world-model IPC (`frob.wm.ipc/1`), model-card license/PII quarantine, and native 1B ViT/V-JEPA GPU kernels behind a clean Layer 4 rank 9 boundary strictly above `frob-weights` (rank 8), `frob-learn` (rank 5), `frob-control` (rank 2), and `frob-arena` (rank 6), and strictly below Layer 5 (`frob-shield`, `frob-autopsy`, `frob-nemesis`, `frob-ground`, `frob-mission`) and Layer 6 (`frob-chronicle`, `frob-verbs`).
3. **L-10 `Controller` inversion authorization:** When `N22a-01` registers the `controller` row (`frob_dyn::loop_traits::Controller`) in `crates/xtask/src/inversions.rs`, `frob-worldmodel` is authorized as an `allowed_implementor` alongside `frob-control` and `frob-learn`, citing this ADR (`UWM-03`), so Nexar world-model + action-head policies share the exact `Proposed<Command>` → `ActionFilter` → `Checked<Command>` safety boundary and `save`/`load` replay contract.
4. **Strict doctrine preservation:** Neither crate sits in Layers 1–3 (`L-11` satisfied); neither links Python into Rust (§34.3); neither runs an LLM in any control loop (§6.3); `frob-cert` stays 100% std-only; all authorization flags stay constant `false`.

## Rejected Alternatives

- **Stuffing weight-space programming and video world models into `frob-learn`:** Conflates RL training/VecEnv semantics with standalone SafeTensors surgical weight editing and external video-model airlocks, forcing `frob-learn` dependencies onto `frob-worldmodel` audits needed at M0 before `frob-learn` (M2) exists.
- **Placing `frob-weights` or `frob-worldmodel` in Layer 5:** Prevents Layer 5 crates (`frob-shield`, `frob-autopsy`, `frob-nemesis`, `frob-ground`) from consuming world-model controllers and surgical patches without violating `L-1`.

## Verification

- `cargo test -p xtask --test crate_map --test check_layers` verifies `CRATE_MAP` has 45 valid counted rows with contiguous Layer 4 ranks `1..=9`, `frob-worldmodel -> frob-weights` is admitted, and `frob-weights -> frob-worldmodel` is refused with `L-1.rank`.

## Amendment (`ADR-WS-11`, 2026-12-18)

Per [`ADR-WS-11`](ADR-WS-11-weights-pure-core-and-sibling-bridge.md) (`RCB-06`), `crates/frob-weights` remains a **100% pure-Rust D0 crate (`frob-core` only)** inside the `Surface-Fast` build partition, exporting canonical SafeTensors I/O and the typed `ByteStrides <-> ElementStrides` converter (`crates/frob-weights/src/stride.rs`). Concrete `FD-FNP` (`franken_numpy`) and `FD-FT` (`frankentorch`) sibling bindings remain strictly inside their `franken-stack.lock` `L-4.foundation-confined` boundary crates (`frob-chronicle`, `frob-conformance`, `bindings/frob-gymnasium`, `frob-learn`, and `spark/frob-spark-metal`), keeping `cargo xtask check-deps` at zero `L-4.foundation-confined` findings.
