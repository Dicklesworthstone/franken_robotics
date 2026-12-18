+++
rows = ["KA-289"]
carrier = "BD-063, BD-077, N14bp2-01"
+++

# Skeleton Known Answer `KA-289` (`skel-ka-289-influence-record`)

- **Section:** §14.15
- **Owner gate:** GATE-SKEL-02
- **Tier / sites:** `G3` · host
- **Due:** `M1`
- **Carrying beads:** BD-063, BD-077, N14bp2-01

## Case and Truth

- **Case:** Influence record of a compiled product on 10^4 random edits (PO-SKEL-03, INV-SKEL-06)
- **Truth:** Mutating fields outside influence record leaves product bit-identical; invalidation covers every differing product
- **Negative control:** Reused product differing from its recompiled value trips KILL-SKEL-SUBST (BD-063, BD-077, N14bp2-01)

## Derivation

Exact specification check for `KA-289` (§14.15, `GATE-SKEL-02`): Mutating fields outside influence record leaves product bit-identical; invalidation covers every differing product. Negative control: Reused product differing from its recompiled value trips KILL-SKEL-SUBST (BD-063, BD-077, N14bp2-01).
