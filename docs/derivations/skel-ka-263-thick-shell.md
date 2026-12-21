+++
rows = ["KA-263"]
carrier = "BD-055"
+++

# Skeleton Known Answer `KA-263` (`skel-ka-263-thick-shell`)

- **Section:** §14.5
- **Owner gate:** GATE-SKEL-04
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-055

## Case and Truth

- **Case:** Shell thickness exceeding half the Region's smallest dimension
- **Truth:** Refused as a solid written as a shell (FROB-REF-105)
- **Negative control:** Mutant shell-thickness check comparing against the largest dimension instead of smallest dimension fails to raise FROB-REF-105 (BD-055)

## Derivation

Exact specification check for `KA-263` (§14.5, `GATE-SKEL-04`): Refused as a solid written as a shell (FROB-REF-105). Negative control: Mutant shell-thickness check comparing against the largest dimension instead of smallest dimension fails to raise FROB-REF-105 (BD-055).

What the control gives (`N38b-30`): `NC-1899` (owner `BD-055`, comparing against largest dimension `0.42 m`) and `NC-1900` (second record, thickness check removed) both admit a `0.06 m` shell on a `0.42 × 0.20 × 0.10 m` region (`inner_z = −0.02 m < 0`) instead of raising `FROB-REF-105`.
