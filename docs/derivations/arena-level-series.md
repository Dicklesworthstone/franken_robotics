+++
rows = ["KA-619"]
carrier = "N24b-15"
pending = "N24b-15"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24b-15, N24c-10, BD-259, BD-260)"]
+++
# Qualification Level Series Known Answer (KA-619)

- **Section:** `§24.13`, `§24.16` | **Owner:** `PO-ARENA-02` (gate `GATE-QUAL-01`) | **Due:** `M1`
- **Tier / site:** `G0 · host, auditor` | **Tolerance:** `exact` (rational)
- **Carriers:** `N24b-15`, `N24c-10` (battery row 11), `BD-259`, `BD-260`

## Analytic Derivation

- Partial-fraction identity `1 / [i*(i + 1)] = 1/i - 1/(i + 1)` telescopes:
  `sum_{i=1..m} alpha / [i*(i + 1)] = alpha * (1 - 1/(m + 1)) = alpha * m / (m + 1)`.
- Verified identically in exact rational arithmetic for every `m in 1..=500`, with `sum_{i=1..500} 1/[i*(i+1)] = 500/501 < 1` and limit `alpha`.
