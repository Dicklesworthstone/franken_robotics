# ADR-GROUND-03: Identification Order Is Fixed Across Five Stages

- **ID:** `ADR-GROUND-03`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3, `INV-GROUND-04`
- **Enforced-by:** `N30a-09, N30a-11, N30a-20, N30b-23`

## Decision

Physical identification proceeds in one fixed five-stage order: (1) clocks, (2) actuators, (3) contact and surface, (4) inertia and geometry, (5) sensors.

## Reason

Empirical sim-to-real literature places the dominant gap in actuators, and error in any earlier stage aliases directly into parameters estimated in later stages.

## Alternative excluded

One joint optimization fitting all physical parameters simultaneously.

## Enforced by

- `N30a-09` (ten-step procedure stage-ordering guard).
- `N30a-11`..`N30a-13` (clock stage) and `N30a-20`..`N30a-25` (ordered identification stages).
- `N30b-23` (`INV-GROUND-04` invariant battery).
