# Crate Contract: `frob-autopsy`

Layer 5, Rank 2 — Decision plane — Tier Solid (`RCB-18`, §27, Lever M16; scope cap 8,000 lines of Rust including tests).

## Purpose

`frob-autopsy` implements a truncated Level-3 Rough-Path Signature engine (`rough_sig.rs`) using Chen's exact algebraic identity over piecewise-linear multi-axis trajectories ($d \le 6$), extracting reparameterization-invariant iterated integrals and signed Lévy areas to diagnose coupled multi-axis phase chatter that is invisible to pointwise mean/variance checks.

## Inputs

- Normalized multi-channel discrete trajectories (`&[Vec<f64>]`, channel count $1 \le d \le 6$).

## Outputs

- Truncated Level-3 `RoughSignature { dim, s1, s2, s3 }`, antisymmetric signed Lévy area matrix `levy_area(i, j)`, and L2 signature distance `signature_distance`.

## Invariants

- **Dimension budget ($d \le 6$):** Rejects $d = 0$ or $d > 6$ cleanly via `RoughSigError::DimensionOutOfBounds` so tensor storage stays bounded ($6 + 36 + 216 = 258$ scalars).
- **Exact Chen identity & reparameterization invariance:** Concatenating path segments via `chen_multiply` equals the full-path signature to `< 1e-11`, and monotone time reparameterizations preserve the signature identically.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 5, rank 2, decision plane (zero dependency on Layer-6 `frob-chronicle`); zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); invalid channel dimensions or ragged trajectories return `RoughSigError`.

## Determinism class

`D1` (deterministic IEEE-754) for Chen tensor products and signature distances.

## Evidence class of outputs

`Tested` for verified Chen identity, reparameterization invariance, and mean/variance-matched chatter detection.

## Validity domain

- Finite piecewise-linear paths with `1 <= dim <= 6` and `len >= 2`.

## Oracles

- Reparameterization invariance + Chen identity + mean/variance-matched phase-chatter vs in-phase oscillation separation (`tests/rough_sig_chatter.rs`).

## Known gaps

- Log-signature Hall-basis compression for high-frequency streaming windows lands in follow-on Autopsy beads.
