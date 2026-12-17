+++
rows = ["KA-620"]
carrier = "N24b-18"
pending = "N24b-18"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24b-18, BD-260, N24a-34)"]
+++
# Constant-Level Independent Retries Known Answer (KA-620)

- **Section:** `§24.13` | **Owner gate:** `GATE-QUAL-01` | **Due:** `M3`
- **Tier / site:** `G0 · host` | **Tolerance:** `printed-digits(2)`
- **Carriers:** `N24b-18`, `BD-260`, `N24a-34`

## Analytic Derivation

- Across 14 independent null submissions each tested at constant `alpha = 0.05`, the probability of at least one false promotion is `1 - (19/20)^14 = 0.512325... -> 51%`.
