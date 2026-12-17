+++
rows = ["KA-ARENA-A2"]
carrier = "N24c-27"
pending = "N24c-27"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24c-27, N24c-28)"]
+++
# Task Audit Idleness Foil Known Answer

- **Section:** `§24.23` | **Owner gate:** `GATE-ARENA-15` | **Due:** `M3`
- **Tier / site:** `G1 · host` | **Tolerance:** `exact`
- **Carriers:** `N24c-27`, `N24c-28`

## Analytic Derivation

- A parked robot (`v = 0 m/s`) maintains positive safety margins for all `t in [0, 60] s` and collects full online reward, triggering `rewards-idleness`.
- Adding the normalized progress atom `(v - 0.15) / 0.50` assigns the parked robot exact margin `-0.15 / 0.50 = -3/10 = -0.3 < 0`, flipping the parked verdict to `violated`.
