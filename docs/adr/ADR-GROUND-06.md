# ADR-GROUND-06: Posteriors Are New Immutable Card Versions With New ModelId

- **ID:** `ADR-GROUND-06`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3, `INV-GROUND-06`, `INV-SKEL-01`
- **Enforced-by:** `N30a-27, N30a-28, N30b-23`

## Decision

A Bayesian posterior update emits a new immutable card version carrying provenance `measured`. Cards are never mutated in place. The new card version produces a new `ModelId`, and evidence attached to the old `ModelId` does not carry over.

## Reason

Preserves the immutability invariant of design data (`INV-SKEL-01`) and the model-identity rule of the decision cores.

## Alternative excluded

Mutating an existing parameter card in place or carrying old verification evidence across an updated parameter card.

## Enforced by

- `N30a-27`..`N30a-30` (immutable posterior card updates and `ModelId` invalidation).
- `N30b-23` (`INV-GROUND-06` invariant battery).
