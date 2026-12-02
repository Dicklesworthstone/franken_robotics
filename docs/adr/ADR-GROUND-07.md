# ADR-GROUND-07: Randomization Width Narrows Only After Validation, Never From a Fit Alone

- **ID:** `ADR-GROUND-07`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3, `INV-GROUND-06`
- **Enforced-by:** `N30a-29, N30a-30, N30b-23`

## Decision

Domain-randomization width derived from a parameter card narrows only after held-out validation succeeds, never from an identification fit alone.

## Reason

Shrinking uncertainty bounds from a fit without held-out validation overstates what is known and induces brittle policies.

## Alternative excluded

Narrowing randomization intervals directly from posterior variance immediately after identification.

## Enforced by

- `N30a-29` and `N30a-30` (validation-gated width-narrowing check on card updates).
- `N30b-23` (`INV-GROUND-06` invariant battery).
