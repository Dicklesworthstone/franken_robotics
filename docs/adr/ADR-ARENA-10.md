# ADR-ARENA-10: Fixtures Are Complete and Hashed Before First Run

- **ID:** `ADR-ARENA-10`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2, §24.9, `INV-ARENA-04`
- **Enforced-by:** `INV-ARENA-04`, `FROB-REF-530`

## Decision

A fixture is complete before its first run: every mass, constant, seed, and rule is recorded and content-hashed before either design runs, with an analytic derivation on file for each known answer.

## Reason

A fixture whose constants can move after outcomes are observed ceases to be an evaluation oracle and becomes a tuning harness.

## Alternative excluded

Tuning or amending fixture constants after seeing initial design results.

## Enforced by

- `INV-ARENA-04`: pre-run completeness and content hashing of every fixture.
- `FROB-REF-530`: refusal for an incomplete, unhashed, or post-run-mutated fixture.
