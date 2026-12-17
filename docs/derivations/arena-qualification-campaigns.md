+++
rows = ["KA-622"]
carrier = "BD-260"
pending = "BD-260"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: BD-260, N24b-18, N24a-34, N24b-24, BD-259)"]
+++
# Adaptive Qualification Campaigns Known Answer (KA-622)

- **Section:** `§24.13` (`GATE-QUAL-01`) | **Owner gate:** `GATE-QUAL-01` | **Due:** `M3`
- **Tier / site:** `G0 · daemon` | **Tolerance:** `gate(GATE-QUAL-01)`
- **Carriers:** `BD-260`, `N24b-18`, `N24a-34`, `N24b-24`, `BD-259`

## Analytic Derivation

- Under `X ~ Binomial(2000, 0.05)`:
  - `P(X >= 123) = 0.012282 -> 0.0123 > 0.01`.
  - `P(X >= 124) = 0.009533 -> 0.0095 < 0.01`.
- Thus 123 is the exact largest count not rejecting `p <= 0.05` at the 1% one-sided level.
