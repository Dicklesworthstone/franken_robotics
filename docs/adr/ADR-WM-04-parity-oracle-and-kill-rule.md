# ADR-WM-04: Track-A G2 Parity Oracle and `KILL-WM-NATIVE` Fallback Discipline

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-worldmodel` (`UWM-01`, `UWM-05`, `WP-83`)
- **Cross-references:** `ADR-WM-01`, `NWM-REF` (`FROB-REF-517`), `BET-WM-01`

## Context

Porting a 1B video world model to native Rust/Metal/CUDA (`FrankenTorch`, `UWM-05`) carries real engineering risk: numerical drift in LayerNorm/RoPE/attention kernels (`FROB-REF-517`) or latency worse than the <50 ms edge target.

## Decision

1. **Track A is the pinned G2 parity oracle** for Track B (`UWM-05`): every native layer and head output must match Track A within declared cosine similarity ($\ge 0.999$) and max-abs tolerances, or refuse with `FROB-REF-517`.
2. **Explicit kill switch (`KILL-WM-NATIVE`):** If Track B cannot meet <= 2× Track A latency or fails G2 parity after optimization, `KILL-WM-NATIVE` is recorded and Track A remains the permanent backbone backend while `frob-weights` and `frob-worldmodel` run all physics auditing, latent probing, and head surgery natively in Rust.

## Consequences

- Eliminates schedule risk: partner value and scientific results never depend on native GPU compiler maturity.
