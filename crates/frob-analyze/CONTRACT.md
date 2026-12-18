# Crate Contract: `frob-analyze`

Layer 4, Rank 4 — Decision plane — Tier Solid (`RCB-07D`, §6.3, §14, §28; scope cap 20,000 lines of Rust including tests).

## Purpose

`frob-analyze` executes the 8-stage `design check` pipeline (`<= 2.0s` p95 on `cart-2wd` and `quadruped-12dof`), classifies run traces via `explain run` failure taxonomy, synthesizes verified typed-edit `next_actions[]` repairs through bounded CEGIS (`cegis_repair.rs`, `<= 16` iterations with `AnalyticalFallback`), and computes lightweight $H_0$ / $H_1$ persistent-homology reachability invariants (`tda_reach.rs`).

## Inputs

- `.fbot` documents (`frob-design`), actuator envelopes (`frob-actuate`), lip-climb/mission parameters, Layer-0 energy/trace telemetry, and sampled workspace point clouds.

## Outputs

- `DesignCheckReport` with all 8 stage verdicts, typed `next_actions[]` repair commands, `FailureClassification` records, and exact Betti numbers `(beta_0, beta_1)` for Vietoris–Rips complexes.

## Invariants

- **Bounded CEGIS (`§6.3`):** Search strictly halts within `<= 16` iterations; every returned `VerifiedRepair` is re-checked against the exact climb/actuator predicate, and unrepairable tasks return `CegisStatus::AnalyticalFallback`.
- **Exact $H_0 / H_1$ mod-2 topology (`36-TOPOLOGICAL-DATA-ANALYSIS.md`):** Union-find computes exact connected components $\beta_0$ and Euler–rank mod-2 boundary reduction computes exact independent 1-cycles $\beta_1$ (distinguishing a contractible disk $\beta_1 = 0$ from a loop/annulus $\beta_1 = 1$).
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 4, rank 4, decision plane (zero dependency on Layer-5/6 crates); zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); parse or model failures surface cleanly as Stage 1/2 `StageVerdict::Fail` diagnostics.

## Determinism class

`D0` (Exact) for stage ordering, CEGIS candidate search, and topological Betti calculations.

## Evidence class of outputs

`Tested` for verified 8-stage checks, CEGIS repairs, and $H_0/H_1$ topological tests.

## Validity domain

- Valid `.fbot` designs, positive lip heights and normal loads, finite friction coefficients, and finite point clouds.

## Oracles

- 8-stage `design check` latency & CEGIS repair test on Threshold Cart (`75mm` stall -> verified repair) plus $H_0/H_1$ circle-vs-disk homology oracle (`tests/design_check.rs`).

## Known gaps

- Higher-order persistence diagrams ($H_2$ voids) and full multi-body workspace collision sweeps integrate in downstream Atelier beads.
