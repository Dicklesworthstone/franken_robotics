+++
rows = ["KA-290"]
carrier = "BD-066, N14a-31"
+++

# Skeleton Known Answer `KA-290` (`skel-ka-290-import-fk-parity`)

- **Section:** §14.15
- **Owner gate:** GATE-SKEL-01
- **Tier / sites:** `G2` · host
- **Due:** `M1`
- **Carrying beads:** BD-066, N14a-31

## Case and Truth

- **Case:** Import of each reference robot over 10^4 configurations (GATE-SKEL-01)
- **Truth:** FK parity within 1e-9 m and 1e-9 rad over 10^4 configurations; loss report lists every dropped field
- **Negative control:** BD-066 registers planted importer defects: half-sizes read as full sizes, armature silently dropped, wrong Euler sequence (BD-066, N14a-31)

## Derivation

Exact specification check for `KA-290` (§14.15, `GATE-SKEL-01`): FK parity within 1e-9 m and 1e-9 rad over 10^4 configurations; loss report lists every dropped field. Negative control: BD-066 registers planted importer defects: half-sizes read as full sizes, armature silently dropped, wrong Euler sequence (BD-066, N14a-31).
