+++
rows = ["KA-600"]
carrier = "N24a-22"
pending = "N24a-22"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24a-22, BD-254, N24b-23)"]
+++
# Scorecard Infeasible-Scenario Accounting Known Answer (KA-600)

- **Section:** `§24.8` (`GATE-ARENA-07`) | **Owner gate:** `GATE-ARENA-07` | **Due:** `M3`
- **Tier / site:** `G1 · host` | **Tolerance:** `exact`
- **Carriers:** `N24a-22`, `BD-254`, `N24b-23`

## Analytic Derivation

- Across 100 random scenario batteries of size `M`, partitioning outcomes into mutually exclusive columns `pass + fail + infeasible + unresolved = M` holds identically.
- Every planted infeasible scenario increments the `infeasible` column and stays in the all-scenario denominator `M`; dropping it shortens the battery and mutates the battery identity hash.
