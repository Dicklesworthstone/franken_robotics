# Crate Contract: `frob-analyze`

Layer 4, Rank 4 — Decision plane — Tier Solid (`RCB-07D`, §6.3, §14, §28; scope cap 20,000 lines of Rust including tests).

## Purpose

`frob-analyze` executes the 8-stage `design check` pipeline (`<= 2.0s` p95 on `cart-2wd` and `quadruped-12dof`), classifies run traces via `explain run` failure taxonomy, synthesizes verified typed-edit `next_actions[]` repairs through bounded CEGIS (`cegis_repair.rs`, `<= 16` iterations with `AnalyticalFallback`), and computes lightweight $H_0$ / $H_1$ persistent-homology reachability invariants (`tda_reach.rs`).

## Inputs

- A-01 accepts a rooted design with explicit closure edges. It checks the home pose and supplied rational half-angle samples in the same frame. Numeric fallback requires an explicit tolerance.

- `check` (RC2-13) takes a `frob_core::mechanism::Mechanism`, which has links, joints, drives and floor contacts and no family names, a `Site` with the thresholds of the mission (read by `frob-spec`, each at the hard end over all its worlds), and the times of the control loop. A template compiles to one. For an imported robot the engine adapter reads it.

- `.fbot` documents (`frob-design`), actuator envelopes (`frob-actuate`), lip-climb/mission parameters, Layer-0 energy/trace telemetry, and sampled workspace point clouds.

## Outputs

- A-01 reports the smallest first-order mobility over the admitted assemblies, each sample rank, a basis at maximal rank, the spatial count for comparison, redundant rows and stage-3 findings. A moving closure with full column rank at home is locked without requiring additional poses.

- `check::check` returns findings of the severities *fails*, *warns* and *unknown*, each with a margin and its unit, the links concerned, the thresholds used and where each comes from. `check::stages` gives the state of the eight stages. A stage with an open question is undecided and never passed. `check::repair::report` adds the design fields behind a finding and up to three smallest single edits, each applied and checked again.

- `DesignCheckReport` with all 8 stage verdicts, typed `next_actions[]` repair commands, `FailureClassification` records, and exact Betti numbers `(beta_0, beta_1)` for Vietoris–Rips complexes.

## Invariants

- Each shared joint has one column per coordinate across all cycles. Exact rank uses integer Bareiss elimination. Numeric rank uses outward-rounded interval pivots, tests each residual and carries its tolerance. An unresolved pivot or closure has no verdict.

- **Balance of forces (`check`):** friction polygons contain the round cone, and the contact forces chosen are those whose worst joint uses the least of its limit. A refusal for torque therefore holds for every distribution of the load. Dry friction helps to hold a joint that stands still. In a wheel it holds nothing while the robot is under way, and in the joints of a leg that steps it counts for a refusal and not for a warning. Corner solutions of the linear program are recomputed from the original rows; one that misses them is an error, not an answer.
- **What stays undecided (`check`):** a wheel that stands askew to the way by more than 1.7 degrees leaves the torque and the speed under way open, because how much it brakes depends on the path the robot takes. A limb on a joint without a drive, with its weight beside that joint, leaves everything open that depends on where the weight is. Neither gets a number, and the finding names the parts.
- **Delay of a balancing robot (`check`):** the delay is the one from a reading to its command plus half a control period. It *fails* from sqrt(2) time constants of the fastest fall on, because no gains on the angle and its rate hold a second-order fall beyond that, and it *warns* from a third of a time constant on. The third is a design choice. A controller that predicts from a model can hold longer; this check does not count on one.
- **Bounded CEGIS (`§6.3`):** Search strictly halts within `<= 16` iterations; every returned `VerifiedRepair` is re-checked against the exact climb/actuator predicate, and unrepairable tasks return `CegisStatus::AnalyticalFallback`.
- **Exact $H_0 / H_1$ mod-2 topology (`36-TOPOLOGICAL-DATA-ANALYSIS.md`):** Union-find computes exact connected components $\beta_0$ and Euler–rank mod-2 boundary reduction computes exact independent 1-cycles $\beta_1$ (distinguishing a contractible disk $\beta_1 = 0$ from a loop/annulus $\beta_1 = 1$).
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 4, rank 4, decision plane (zero dependency on Layer-5/6 crates); zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

An A-01 locked finding on a declared moving closure is refusing at stage 3 (FROB-REF-110). The analysis command returns that finding and the evidence. Invalid joint geometry belongs to FROB-REF-101.

## Determinism class

`D0` (Exact) for stage ordering, CEGIS candidate search, and topological Betti calculations.

## Evidence class of outputs

`Tested` for verified 8-stage checks, CEGIS repairs, and $H_0/H_1$ topological tests.

## Validity domain

- Valid `.fbot` designs, positive lip heights and normal loads, finite friction coefficients, and finite point clouds.

## Oracles

- 8-stage `design check` latency & CEGIS repair test on Threshold Cart (`75mm` stall -> verified repair) plus $H_0/H_1$ circle-vs-disk homology oracle (`tests/design_check.rs`).

## Known gaps

- `check` judges the robot at rest in its first pose, or its `home` keyframe. It does not cover closed chains, tendons, joint springs and robots fixed to the world, and says so. Heat and battery stay undecided until motor cards and battery cards state their numbers (RC2-16, RC2-22).
- Higher-order persistence diagrams ($H_2$ voids) and full multi-body workspace collision sweeps integrate in downstream Atelier beads.
