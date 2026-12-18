+++
rows = ["KA-287"]
carrier = "BD-063, N14bp2-01"
+++

# Skeleton Known Answer `KA-287` (`skel-ka-287-incremental-equals-full`)

- **Section:** §14.15
- **Owner gate:** GATE-SKEL-02
- **Tier / sites:** `G3` · host
- **Due:** `M1`
- **Carrying beads:** BD-063, N14bp2-01

## Case and Truth

- **Case:** Incremental compilation after an edit vs full compilation on 10^4 random designs and edits (INV-SKEL-02)
- **Truth:** Bit-for-bit identical to full compilation across all 10^4 random designs and edits
- **Negative control:** BD-063 registers three planted incremental-invalidation defects that diverge from full recompile (BD-063, N14bp2-01)

## Derivation

Exact specification check for `KA-287` (§14.15, `GATE-SKEL-02`): Bit-for-bit identical to full compilation across all 10^4 random designs and edits. Negative control: BD-063 registers three planted incremental-invalidation defects that diverge from full recompile (BD-063, N14bp2-01).
