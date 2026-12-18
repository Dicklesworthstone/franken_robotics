# Crate Contract: `frob-gait`

Layer 4, Rank 3 — Decision plane — Tier Frontier (§22, `N22a`/`N22c`; scope cap 8,000 lines of Rust including tests).

## Purpose

`frob-gait` implements periodic and switched gait stability analysis for legged robots: full isotypic Floquet monodromy assembly across both symmetric (`Fix(K)`) and antisymmetric blocks (`PO-GAIT-01`), simultaneous coupled multi-contact plastic impact LCP resolution, phase-source classification refusing fixed-period stroboscopic fold tests on autonomous limit cycles with `FROB-REF-802`, and switched stride-sequence cycle-product spectral radius verification.

## Inputs

- Isotypic monodromy block eigenvalues (`Fix(K)` and antisymmetric complement), coupled 2-contact impact parameters (`beta`, pre-impact velocities), periodic orbit phase-source descriptors (`Driven` vs `Autonomous`), and 2x2 switched mode transition matrices `(A, B)`.

## Outputs

- `FloquetReport`, `ImpactResolution`, `AutonomousSectionReport`, and `StrideSequenceReport`, each embedding `frob_core::auth::NoAuthorization::VALUE` (`INV-SAFE-05`) and explicit completeness/stability verdicts.

## Invariants

- **Complete isotypic assembly (`PO-GAIT-01`, `N22a-32`):** Omitting the antisymmetric block marks the report `Incomplete` and never certifies orbital stability.
- **Simultaneous multi-contact LCP (`N22a-34`):** Simultaneous bar impacts solve the coupled Delassus system rather than imposing an arbitrary sequential support order.
- **Autonomous phase-source guard (`N22c-36`):** Fixed-period stroboscopic shooting on an autonomous limit cycle fails closed with `FROB-REF-802`; transverse Poincaré section multipliers are required.
- **Switched cycle-product stability (`N22c-41`):** Per-mode spectral radii `rho(A) < 1, rho(B) < 1` never suffice when `rho(A * B) >= 1`.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 4, rank 3, decision plane; `#![forbid(unsafe_code)]`; zero stdout/stderr printing.

## Refusals

- `FROB-REF-802` when fixed-period stroboscopic shooting is requested for an autonomous limit cycle (`autonomous::evaluate_orbit_stability`).

## Determinism class

`D1` (Replay-exact IEEE-754 floating-point linear algebra across identical targets).

## Evidence class of outputs

`Tested` (verified against analytical counterexamples `N22a-32`, `N22a-34`, `N22c-36`, and `N22c-41`; carries `reality: no-claim`).

## Validity domain

- Finite monodromy blocks, positive dimensionless bar inertia parameter `beta > 0`, positive orbit period / radial contraction `mu`, and finite 2x2 stride matrices.

## Oracles

- `crates/frob-gait/tests/conformance.rs`: verifies `exp(-1)` vs `exp(+1)` antisymmetric instability (`N22a-32`), uniform bar `beta = 1/3` simultaneous rest vs sequential `v/4` rocking (`N22a-34`), `FROB-REF-802` autonomous refusal and `exp(-2*pi*mu)` section multiplier (`N22c-36`), and alternating `(A, B)` cycle-product growth `1.457107` (`N22c-41`).

## Known gaps

- Full high-dimensional articulated multi-body shooting with event-located referee integration is deferred to downstream §22 beads (`N22c-36..N22c-38`).
