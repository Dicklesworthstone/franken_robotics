# ADR-ARENA-05: Exact Boundary Decisions

- **ID:** `ADR-ARENA-05`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2
- **Enforced-by:** `KA-615`

## Decision

The declared comparator (`<`, `<=`, `=`, `>=`, `>`) decides pass/fail at the boundary in exact arithmetic.

## Reason

A strict and a non-strict inequality differ exactly at the boundary, and single-precision floating-point subtraction misclassifies near-boundary cases in bulk.

## Alternative excluded

Deciding requirement satisfaction by taking the sign of a floating-point margin.

## Enforced by

- `KA-615`: known-answer check verifying strict vs non-strict exact boundary classification.
