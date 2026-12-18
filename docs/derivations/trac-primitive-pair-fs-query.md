+++
[[row]]
id = "KA-425"
carrier = "BD-079, BD-158"
pending = "BD-079"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-079, BD-158)"]
+++

# Primitive Pair Distance/Normal Parity with fs-query (KA-425)

- **Section:** `§18.17 (GATE-TRAC-02)` | **Owner gate:** `GATE-TRAC-02` | **Due:** `M1`
- **Tier / sites:** `G2` · `host`
- **Carriers:** `BD-079, BD-158`

## Derivation

Over $10^6$ randomized primitive geometry pairs, distance and contact normal outputs agree with `fs-query` within $10^{-9}\,\mathrm{m}$ in `f64` (`GATE-TRAC-02`).
Owner-set negative control (BD-079): its four planted geometry defects plus the M0 probe's `full-extent-as-half` and `unrotated-support` mutants.
