# ADR-ARENA-03: Every Atom Is Normalized by a Declared Scale

- **ID:** `ADR-ARENA-03`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2
- **Enforced-by:** `FROB-REF-520`, `KA-594`

## Decision

Every requirement atom declares a positive physical scale in its own SI unit before min/max composition across atoms.

## Reason

The minimum of a clearance in metres and a thermal margin in kelvins has no physical meaning, and requirement composition rules take minima and maxima across atoms.

## Alternative excluded

Composing raw dimensional margins directly without declared normalization scales.

## Enforced by

- `FROB-REF-520`: refusal for an atom missing a valid declared normalization scale.
- `KA-594`: known-answer check for normalized margin composition.
