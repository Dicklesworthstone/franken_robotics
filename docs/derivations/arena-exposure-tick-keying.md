+++
rows = ["KA-ARENA-E1"]
carrier = "N24c-37"
pending = "N24c-37"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24c-37, N24c-38)"]
+++
# Exposure Domain Rate-Invariance Known Answer

- **Section:** `§24.22` | **Owner gate:** `GATE-ARENA-14` | **Due:** `M2`
- **Tier / site:** `G1 · host` | **Tolerance:** `exact`
- **Carriers:** `N24c-37`, `N24c-38`

## Analytic Derivation

- Keying a disturbance by control tick `k = 1,500` maps to physical time `t = k * dt`: `1500 * 0.002 = 3.0 s` at 500 Hz vs `1500 * 0.001 = 1.5 s` at 1 kHz, violating rate invariance (check 3).
- Declaring the push in the `process` domain keyed by physical time `t = 3.0 s` fires at `3.0 s` under both step sizes.
