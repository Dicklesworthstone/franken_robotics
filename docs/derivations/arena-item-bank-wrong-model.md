+++
rows = ["KA-ARENA-I2"]
carrier = "N24c-31"
pending = "N24c-31"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24c-31, N24c-32, N24c-29)"]
+++
# Item-Bank Disjoint Wrong-Model Bound Known Answer

- **Section:** `§24.21` | **Owner gate:** `GATE-ARENA-12` | **Due:** `M3`
- **Tier / site:** `G1 · host` | **Tolerance:** `gate(GATE-ARENA-12)` (exact moments; 10^4 replay mean within MC error)
- **Carriers:** `N24c-31`, `N24c-32`, `N24c-29`

## Analytic Derivation

- When `q*` assigns zero mass to discriminating items, the defensive mixture at `eps = 0.1` gives `q = eps * p`, so `w = p / q = 1 / eps = 10`.
- Second moment: `E_q[(w*D)^2] = f * w = 0.1 * 10 = 1.0`, ratio to uniform second moment `f = 0.1` is exactly `1/eps = 10`.
- Variance: `1.0 - 0.0025 = 399/400 = 0.9975`; ratio to uniform variance `0.0975` is `399/39 = 133/13 = 10.2307... -> 10.23` (`10.2` to 3 digits).
- Estimator remains strictly unbiased (`E_q[w*D] = mu = 0.05`); dropping weights introduces bias.
