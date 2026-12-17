+++
rows = ["KA-597"]
carrier = "BD-121"
pending = "BD-121"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: BD-121, BD-122, N24a-42)"]
+++
# Differential Requirement Evaluator Agreement Known Answer (KA-597)

- **Section:** `§24.5` (`GATE-ARENA-03`, `PO-ARENA-01`) | **Owner gate:** `GATE-ARENA-03` | **Due:** `M1`
- **Tier / site:** `G5 · host` | **Tolerance:** `exact`
- **Carriers:** `BD-121`, `BD-122`, `N24a-42`

## Analytic Derivation

- Three independent implementations (definitional evaluator, online deque monitor, block kernel) evaluate each past-time operator across `10^6` seeded traces including multi-rate streams and rounded window endpoints, matching bit for bit.
- All nine requirement-language refusal codes (`FROB-REF-520`, `-523`, `-525`, `-526`, `-528`, `-535`, `-536`, `-538`, `-539`) fire deterministically on their planted invalid task files.
