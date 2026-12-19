# Crate Contract: `frob-sense`

Layer 3, Rank 5 — Compute plane — Tier Solid (`RCB-08`, §20; scope cap 14,000 lines of Rust including tests).

## Purpose

`frob-sense` provides deterministic, seeded sensor forward models for physical robot simulation:
- 6-axis IMU (`ImuSensorModel`) with constant bias, random-walk bias drift, and seeded Box–Muller Gaussian white noise on accelerometer (`Acceleration`) and gyroscope (`AngularVelocity`);
- quantized joint position/velocity encoder (`EncoderModel`) with configurable bit resolution, zero-offset bias, and deterministic fixed-tick transport delay ring buffer;
- binary foot/wheel contact sensor (`ContactSensorModel`) with normal-force threshold, deterministic hysteresis, and seeded bounce/dropout fault injection.

## Inputs

- True physical state quantities typed via `frob_core::qty` (`Acceleration`, `AngularVelocity`, `Angle`, `Force`, `Time`, `Ratio`) and explicit `u64` deterministic seeds.

## Outputs

- Sampled sensor readings (`ImuReading`, `EncoderReading`, `ContactReading`) strictly typed via `frob_core::qty` (zero bare `f64` in public API).

## Invariants

- INV-SENS-08 requires a current observation group before a closed-loop reduction. The licence checks the full request against the acquired model, ordered sensor and actuator channels, calibration, soles, payload, task and scene family before any finer controller check.
- **Bit-exact seed replay (`D0`):** Identical seed and true-state sequence produce identical readings across invocations with zero ambient RNG or wall-clock entropy.
- **Causal transport delay:** An encoder configured with latency `L` ticks emits the delayed reading from `L` ticks prior (clamped to initial sample during warm-up), never future state.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 3, rank 5, compute plane; zero bare `f64` in public signatures; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

FROB-REF-443 refuses a stale observation tuple or any requested element outside Γ_obs. Its ranked repairs give the licensed set, the restoring edit and the open-loop option.

## Determinism class

`D0` (Exact) via explicit SplitMix64 seeded PRNG and deterministic integer-tick ring buffers.

## Evidence class of outputs

`Tested` (synthetic sensor realizations evaluated against deterministic statistical and quantization oracles).

## Validity domain

- Finite physical inputs, non-negative noise standard deviations, positive encoder bit count (`1..=24`), and finite positive hysteresis thresholds (`release_force <= engage_force`).

## Oracles

- Deterministic replay equality, zero-noise exact pass-through, quantization step-width bound, latency ring-buffer shift check, and contact hysteresis/bounce tests (`tests/conformance.rs`).

## Known gaps

- RGB-D depth cameras, LiDAR ray-casting against `frob-scene`, and temperature-coupled MEMS Allan variance curves are deferred to later §20 beads.
