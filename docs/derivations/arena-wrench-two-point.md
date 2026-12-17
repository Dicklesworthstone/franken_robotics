+++
rows = ["KA-ARENA-W1"]
carrier = "N24c-17"
pending = "N24c-17"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24c-17, N24c-18, N24c-19)"]
+++
# Two-Point Split-Grip Wrench Capacity Known Answer

- **Section:** `§24.19` | **Owner gate:** `GATE-ARENA-10` | **Due:** `M2`
- **Tier / site:** `G1 · host, referee, lockstep` | **Tolerance:** `gate(GATE-ARENA-10)` (`1e-9` cone program; `2%` referee; fidelity envelope on batch)
- **Carriers:** `N24c-17`, `N24c-18`, `N24c-19`

## Analytic Derivation

- Left point (`y = -0.020 m`, `N = 50 N`, `mu = 0.25`): max longitudinal force `12.5 N`.
- Right point (`y = +0.020 m`, `N = 50 N`, `mu = 0.80`): max longitudinal force `40.0 N`.
- Moment-free forward capacity: `12.5 + 40.0 = 52.5 N` with induced yaw moment `(40.0 - 12.5) * 0.020 = 0.55 N*m`.
- Zero-yaw pure forward command requires `f_L = f_R <= min(12.5, 40.0) = 12.5 N`, so total force is `2 * 12.5 = 25.0 N`.
- Uniform sole (`mu = 0.4`, `50 N` each): `20 + 20 = 40.0 N` both with moment free and at zero yaw.
- Ranking flips between scalar capacity (`52.5 > 40`) and commanded zero-yaw wrench (`25 < 40`).
