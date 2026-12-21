+++
rows = ["KA-288"]
carrier = "BD-057, N14a-28"
+++

# Skeleton Known Answer `KA-288` (`skel-ka-288-json-sexpr-canonical`)

- **Section:** §14.15
- **Owner gate:** GATE-SKEL-05
- **Tier / sites:** `G3` · host
- **Due:** `M1`
- **Carrying beads:** BD-057, N14a-28

## Case and Truth

- **Case:** JSON and S-expression views of a design on 10^4 random designs and 18 archetypes (INV-SKEL-04, PO-SKEL-01)
- **Truth:** Identical DesignId; round-trip identity on canonical forms; idempotent canonicalization
- **Negative control:** BD-057 registers planted canonicalization and round-trip defects breaking DesignId equality (KILL-SKEL-SEXPR; BD-057, N14a-28)

## Derivation

Exact specification check for `KA-288` (§14.15, `GATE-SKEL-05`): Identical DesignId; round-trip identity on canonical forms; idempotent canonicalization. Negative control: BD-057 registers planted canonicalization and round-trip defects breaking DesignId equality (KILL-SKEL-SEXPR; BD-057, N14a-28).

What the control gives (`N38b-30`): `NC-1905` (owner `BD-057`, unquoted bare symbol / insertion-ordered keys) and `NC-1906` (second record, S-expression printer drops a default-valued field) both produce a canonical digest (`DesignId`) different from the JSON view.
