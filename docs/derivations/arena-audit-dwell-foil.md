+++
rows = ["KA-ARENA-A1"]
carrier = "N24c-22"
pending = "N24c-22"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24c-22, N24c-28, N24a-12, N24a-33)"]
+++
# Task Audit Sled-Foil Dwell Known Answer

- **Section:** `§24.20` | **Owner gate:** `GATE-ARENA-11` | **Due:** `M3`
- **Tier / site:** `G1 · host` | **Tolerance:** `exact`
- **Carriers:** `N24c-22`, `N24c-28`, `N24a-12`, `N24a-33`

## Analytic Derivation

- Sled trajectory `x(t) = 1.0 * t` enters `[4.9, 5.1] m` at `t = 4.9 s` and exits at `t = 5.1 s`, yielding dwell `5.1 - 4.9 = 0.2 s`.
- `(F (0 s 10 s) in_goal)` evaluates `satisfied`; adding 2 s dwell `(F (0 s 10 s) (H (0 s 2 s) in_goal))` yields `violated` (`0.2 s < 2.0 s`), whereas a body resting at `x = 5 m` from `t = 6 s` holds `in_goal` for 2 s starting at `t = 8 s`.
