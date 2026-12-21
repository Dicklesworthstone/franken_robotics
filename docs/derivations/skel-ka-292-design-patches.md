+++
rows = ["KA-292"]
carrier = "BD-059, N14a-18, N29ax-01, N14a-29"
+++

# Skeleton Known Answer `KA-292` (`skel-ka-292-design-patches`)

- **Section:** §14.15
- **Owner gate:** GATE-SKEL-08
- **Tier / sites:** `G4` · host
- **Due:** `M1`
- **Carrying beads:** BD-059, N14a-18, N29ax-01, N14a-29

## Case and Truth

- **Case:** Design patches: stale parent (100 trials), repeated idempotency key, schema migration replayability (GATE-SKEL-08)
- **Truth:** 100/100 stale-parent refusals (FROB-REF-112); repeated key returns same DesignId; migration keeps FK/mass bit-identical and runs replayable
- **Negative control:** BD-059/N14a-18/N29ax-01 register non-atomic key binding, non-CAS head move, binary64 migration rewrite, and name-based re-execution (BD-059, N14a-18, N29ax-01, N14a-29)

## Derivation

Exact specification check for `KA-292` (§14.15, `GATE-SKEL-08`): 100/100 stale-parent refusals (FROB-REF-112); repeated key returns same DesignId; migration keeps FK/mass bit-identical and runs replayable. Negative control: BD-059/N14a-18/N29ax-01 register non-atomic key binding, non-CAS head move, binary64 migration rewrite, and name-based re-execution (BD-059, N14a-18, N29ax-01, N14a-29).

What the control gives (`N38b-30`, `NC-1908`, linked `BD-059` two-statement key binding): splitting lookup and insert into two statements lets two concurrent submissions with the same idempotency key allocate two distinct identities (`1` vs `2`).
