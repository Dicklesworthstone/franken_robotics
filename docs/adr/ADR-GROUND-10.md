# ADR-GROUND-10: Bench Work Is Optional, Packaged Separately, and Blocks No Milestone

- **ID:** `ADR-GROUND-10`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3, `ADR-GROUND-01`, `NONGOAL-04`
- **Enforced-by:** `N30a-01, BD-387, N30b-23`

## Decision

Physical bench capture is optional, lives outside the workspace production dependency graph as a separately packaged import workflow whose only product is a file, and blocks no program milestone. Every Ground gate is decided on the deterministic synthetic rehearsal.

## Reason

Reality is an import lane; coupling milestone exits to physical lab hardware would stall verification and violate `ADR-GROUND-01`.

## Alternative excluded

Requiring physical bench hardware for any Ground gate or bundling bench logger drivers inside the workspace.

## Enforced by

- `N30a-01` (firewall denying hardware/bus/socket crates in `frob-ground` and synthetic rehearsal charter).
- `BD-387` (file-only real-data admission lane).
- `N30b-23` (hardware-free invariant battery).
