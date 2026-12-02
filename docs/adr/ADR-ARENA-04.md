# ADR-ARENA-04: Past Time Online, Future Time Offline

- **ID:** `ADR-ARENA-04`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2, `INV-ARENA-02`
- **Enforced-by:** `FROB-REF-523`

## Decision

Past-time temporal operators evaluate online in streaming monitors; future-time temporal operators evaluate strictly offline over complete traces.

## Reason

An online value of a future-time operator silently truncates its lookahead window, violating `INV-ARENA-02` (no requirement value computed from a truncated or incomplete window).

## Alternative excluded

Truncated online evaluation of future-time temporal operators.

## Enforced by

- `FROB-REF-523`: refusal when a caller requests online evaluation of a future-time operator.
