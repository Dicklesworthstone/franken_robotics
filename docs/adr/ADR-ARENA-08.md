# ADR-ARENA-08: Separate Discovery and Confirmation Lanes

- **ID:** `ADR-ARENA-08`
- **Status:** `accepted`
- **Governing bead:** `N24a-01`
- **First milestone:** `M1`
- **Plan references:** §24.1, §24.2, §24.13, `RISK-44`
- **Enforced-by:** `FROB-REF-840`, `GATE-QUAL-01`

## Decision

Discovery and blinded confirmation operate as separate lanes with separate data rights and sealed world families.

## Reason

An optimizing agent that may resubmit iteratively to the same held-out worlds will eventually pass by chance (`RISK-44`, adaptive overfitting).

## Alternative excluded

Reusing one held-out evaluation set across repeated optimization submissions.

## Enforced by

- `FROB-REF-840`: refusal on discovery/confirmation lane boundary or resubmission violations.
- `GATE-QUAL-01`: qualification gate verifying lane isolation and sealed confirmation accounting.
