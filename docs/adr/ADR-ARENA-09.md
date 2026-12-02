# ADR-ARENA-09: Infeasible Scenarios Are Kept and Counted

- **ID:** `ADR-ARENA-09`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2, `INV-ARENA-03`, `RISK-15`
- **Enforced-by:** `INV-ARENA-03`, `GATE-ARENA-07`

## Decision

An infeasible scenario is explicitly recorded as `VerdictKind::Infeasible` and counted as a failed cell in every scorecard denominator.

## Reason

A failure is a failed cell, never an excluded cell; a suite that sheds its impossible cases reports a success rate over an undeclared population (`RISK-15`).

## Alternative excluded

Dropping infeasible scenarios from the evaluation denominator.

## Enforced by

- `INV-ARENA-03`: infeasible scenarios remain in the scorecard denominator.
- `GATE-ARENA-07`: Arena denominator-integrity gate verifying infeasible cells are counted.
