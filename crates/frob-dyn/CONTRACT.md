# Crate Contract: `frob-dyn`

Layer 3, Rank 3 — Compute plane — Tier Solid+Frontier (`RCB-07B`, §16, §4.4; scope cap 20,000 lines of Rust including tests).

## Purpose

`frob-dyn` implements exact $O(n)$ spatial-vector Featherstone Articulated-Body Algorithm (ABA) forward dynamics (`aba.rs`), Discrete Noether work-energy auditing (`noether.rs`, computing $(\Delta T, \Delta V, W_{\text{act}}, D_{\text{fric}}, D_{\text{impact}})$ closing to $< 10^{-9}$ relative on referee tiers), and deterministic referee stepping plus Astra §4.4 Threshold Cart lip-climb dynamics (`step.rs`).

## Inputs

- Serial articulated link descriptions (`PlanarLink`), joint configurations $(q, \dot{q})$, applied joint torques $\tau$, viscous damping coefficients, and gravity.
- Threshold Cart wheel radius, lip height, axle torque, normal load, and tire-lip friction coefficient.

## Outputs

- Exact joint accelerations $\ddot{q}$ from the 3-pass $O(n)$ Featherstone ABA recursion, updated states $(q', \dot{q}')$, per-step `NoetherEnergyStep` ledgers, and `ThresholdCartClimbReport`.

## Invariants

- **Exact $O(n)$ Featherstone ABA equivalence:** Joint accelerations match exact analytical Euler-Lagrange $M(q)\ddot{q} + C(q,\dot{q})\dot{q} + G(q) = \tau$ to $< 10^{-12}$ on 1-link and 2-link pendulums.
- **Discrete Noether energy balance:** Referee trajectories close $|\Delta T + \Delta V - W_{\text{act}} + D_{\text{fric}} + D_{\text{impact}}| / \max(|T|+|V|+|W|, 1) < 10^{-9}$.
- **Threshold Cart analytical law (§4.4):** At `2.4 N*m` front-axle torque (`1.2 N*m`/shaft) and `12 mm` lip, `60 mm` radius yields `40.0 N` tread / `36.0 mm` arm / `0.750` ratio while `75 mm` yields `32.0 N` tread / `40.7 mm` arm / `0.646` ratio.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 3, rank 3, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); invalid lengths, non-positive masses/inertias, or dimension mismatches return `DynError`.

## Determinism class

`D1` (deterministic IEEE-754) for ABA recursion and referee stepping.

## Evidence class of outputs

`Tested` for verified ABA-vs-Lagrange equivalence, Noether energy closure, and Threshold Cart analytical trade-offs.

## Validity domain

- Finite strictly positive link masses, positive link inertias, finite angles/velocities, and finite time steps $\Delta t > 0$.

## Oracles

- Exact 1-link and 2-link Euler-Lagrange oracle (`< 1e-12`), damped-pendulum Noether residual `< 1e-9`, and Astra §4.4 Threshold Cart climb tests (`tests/aba_noether.rs`).

## Known gaps

- Full 6D spatial-vector branched floating-base ABA with coupled multi-contact impulses (`frob-fsim`) integrates downstream when `FD-FSIM` aligns.
