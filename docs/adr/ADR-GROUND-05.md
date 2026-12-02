# ADR-GROUND-05: Predictions Are Frozen Before Trial Data Is Readable; Scored Holdouts Retire

- **ID:** `ADR-GROUND-05`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3, `INV-GROUND-05`
- **Enforced-by:** `N30a-31, N30a-32, N30b-23`

## Decision

A prediction is content-hashed and frozen before its sealed trial data becomes readable. Any refit opens a new prediction version, and once a holdout trial is scored it is retired permanently.

## Reason

Otherwise the evaluation is an in-sample fit rather than a prospective test, and its error rate is unknown.

## Alternative excluded

Re-scoring a holdout dataset after tuning or mutating an existing prediction record in place.

## Enforced by

- `N30a-31`..`N30a-34` (frozen prediction receipts, sealed trial scoring, and holdout retirement).
- `N30b-23` (`INV-GROUND-05` invariant battery).
