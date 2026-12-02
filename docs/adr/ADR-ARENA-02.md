# ADR-ARENA-02: Bounded Time Only

- **ID:** `ADR-ARENA-02`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2, `INV-ARENA-02`
- **Enforced-by:** `FROB-REF-536`

## Decision

Every temporal operator in the Arena requirement language carries an explicit finite time window.

## Reason

A requirement monitor needs fixed memory, a verdict needs a finite horizon, and formulas with unbounded time admit no learning guarantee except where decidable within a finite horizon (FACT, source register).

## Alternative excluded

Admitting unbounded "always" and "eventually" temporal operators.

## Enforced by

- `FROB-REF-536`: parser and checker refusal for any temporal operator lacking a finite window.
