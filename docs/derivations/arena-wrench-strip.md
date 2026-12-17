+++
rows = ["KA-ARENA-W2"]
carrier = "N24c-19"
pending = "N24c-19"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24c-19, N24c-17)"]
+++
# Uniform-Pressure Strip Zero-Yaw Wrench Capacity Known Answer

- **Section:** `§24.19` | **Owner gate:** `GATE-ARENA-10` | **Due:** `M2`
- **Tier / site:** `G1 · host, referee` | **Tolerance:** `gate(GATE-ARENA-10)` (`0.525*N` guided and `>= 0.3486*N` free, within `2%` on referee)
- **Carriers:** `N24c-19`, `N24c-17`

## Analytic Derivation

- Strip on `[-1/2, +1/2]` with `mu_L = 0.25` on `[-1/2, 0]` and `mu_H = 0.8` on `[0, 1/2]`.
- Moment-free average: `(0.25 + 0.8)/2 = 0.525`.
- Non-negative longitudinal traction (`tau >= 0`) balancing yaw moment saturates `[-1/2, 0]` at `mu_L` and `[0, x_0]` at `mu_H` with `mu_H * x_0^2/2 = mu_L * (1/8) => x_0 = (1/2)*sqrt(mu_L/mu_H)`, giving capacity `mu_L/2 + mu_H*x_0 = (mu_L + sqrt(mu_L*mu_H))/2 = (0.25 + sqrt(0.2))/2 = 0.348607... -> 0.3486` (width-independent).
- With signed longitudinal traction (`|tau| <= mu`), switching at `x_0 = sqrt(1.05/6.4)` gives `0.25*0.5 + 0.8*x_0 - 0.8*(0.5 - x_0) = 0.373074... -> 0.3731`.
