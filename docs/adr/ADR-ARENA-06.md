# ADR-ARENA-06: Clocks Are Explicit and Rational

- **ID:** `ADR-ARENA-06`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2
- **Enforced-by:** `FROB-REF-525`, `FROB-REF-538`

## Decision

Every requirement specifies an explicit rational evaluation clock rather than relying on an implicit control or physics step index.

## Reason

Sensor, policy, and physics rates are not integer multiples of each other in real robots; a requirement evaluated on an unstated step clock becomes a different requirement on every backend.

## Alternative excluded

An implicit "control step" clock or integer-ratio-only sampling rates.

## Enforced by

- `FROB-REF-525`: refusal for an implicit or missing clock declaration.
- `FROB-REF-538`: refusal for a non-rational or mismatched clock specification.
