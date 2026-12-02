# ADR-ARENA-07: Anytime-Valid or Fixed-n Studies, Never Both

- **ID:** `ADR-ARENA-07`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2, §24.11
- **Enforced-by:** `FROB-REF-552`

## Decision

Every Arena study declares a single inference family up front — either anytime-valid (test martingale) or fixed-n — and never mixes stopping rules.

## Reason

Each statistical inference method is valid only under its own stopping rule; reading a fixed-n confidence interval at a data-dependent optional stop invalidates its error rate.

## Alternative excluded

Allowing fixed-n intervals to be read and acted on at optional stopping points.

## Enforced by

- `FROB-REF-552`: refusal when a fixed-n study is peeked or stopped optionally, or when stopping rules are mixed.
