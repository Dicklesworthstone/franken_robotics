+++
rows = ["KA-ARENA-I1"]
carrier = "N24c-29"
pending = "N24c-29"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24c-29, N24c-31, N24c-32)"]
+++
# Item-Bank Defensive Mixture Variance Known Answer

- **Section:** `§24.21` | **Owner gate:** `GATE-ARENA-12` | **Due:** `M3`
- **Tier / site:** `G1 · host` | **Tolerance:** `printed-digits(4)` (exact rationals; `0.1099` and `0.0085` to 4 digits)
- **Carriers:** `N24c-29`, `N24c-31`, `N24c-32`

## Analytic Derivation

- Let `f = 1/10`, `mu = 1/20` (`mu^2 = 1/400 = 0.0025`), `D^2 = 1` on discriminating fraction `f` and `0` elsewhere.
- Uniform sampling: `Var_unif = f - mu^2 = 39/400 = 0.0975`.
- Oracle `q*` supported on discriminating items: importance weight `w = f = 1/10`, `E[w*D^2] = f^2 = 1/100`, `Var_* = f^2 - mu^2 = 3/400 = 0.0075`, variance reduction ratio `39/3 = 13` (exact).
- Defensive mixture `q = (1 - eps)*q* + eps*p` at `eps = 1/10`: weight on discriminating items `w_def = 1 / (0.9/0.1 + 0.1) = 10/91 = 0.109890... -> 0.1099`; `Var_def = (1/10)*(10/91) - 1/400 = 1/91 - 1/400 = 309/36400 = 0.008489... -> 0.0085`; ratio `0.0975 / (309/36400) = 11.485 -> 11.5`.
