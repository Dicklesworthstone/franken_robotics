+++
rows = ["KA-ARENA-E2"]
carrier = "N24c-37"
pending = "N24c-37"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24c-37, N24c-38)"]
+++
# Exposure Domain Event-Retiming Known Answer

- **Section:** `§24.22` | **Owner gate:** `GATE-ARENA-14` | **Due:** `M2`
- **Tier / site:** `G1 · host` | **Tolerance:** `exact`
- **Carriers:** `N24c-37`, `N24c-38`

## Analytic Derivation

- Keying a disturbance by the tenth footfall fires at `10 * 0.5 = 5.0 s` for a 0.5 s gait period vs `10 * 0.4 = 4.0 s` for a 0.4 s gait period, allowing an arm to game exposure timing by changing cadence (check 4 violation).
- Declaring the push in the `event` domain at a spatial gate crossing triggers at each arm's own geometric crossing.
