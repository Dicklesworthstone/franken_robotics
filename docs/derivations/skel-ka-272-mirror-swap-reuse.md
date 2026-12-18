+++
rows = ["KA-272"]
carrier = "BD-077, N14a-30"
+++

# Skeleton Known Answer `KA-272` (`skel-ka-272-mirror-swap-reuse`)

- **Section:** §14.11
- **Owner gate:** GATE-SKEL-02
- **Tier / sites:** `G3` · host
- **Due:** `M1`
- **Carrying beads:** BD-077, N14a-30

## Case and Truth

- **Case:** Mirror swap of a leg module (leaf-local substitution)
- **Truth:** Every sibling compiled product is reused and bit-identical to full recompile
- **Negative control:** Over-wide invalidation rule or reversed port sign accepted without refusal (BD-077, N14a-30)

## Derivation

Exact specification check for `KA-272` (§14.11, `GATE-SKEL-02`): Every sibling compiled product is reused and bit-identical to full recompile. Negative control: Over-wide invalidation rule or reversed port sign accepted without refusal (BD-077, N14a-30).
