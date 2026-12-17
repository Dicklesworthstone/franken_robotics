+++
rows = ["KA-598"]
carrier = "N24a-18"
pending = "N24a-18"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24a-18, N24a-37, N24c-10, BD-254)"]
+++
# Energy Accounting Known Answer (KA-598)

- **Section:** `§24.8`, `§24.16` | **Owner gate:** none (carrying bead `N24a-18` records no gate) | **Due:** `M1`
- **Tier / site:** `G1 · host` | **Tolerance:** `exact`
- **Carriers:** `N24a-18`, `N24a-37`, `N24c-10` (battery row 3), `BD-254`

## Analytic Derivation

- Design A completes 1 of 2 trials: `E_succ(A) = 10 J`, `E_fail(A) = 20 J`.
  - Conditional mean energy on completions: `10 / 1 = 10 J`.
  - Total energy per completion: `(10 + 20) / 1 = 30 J`.
- Design B completes 2 of 2 trials: `E_succ(B) = 12 J + 12 J = 24 J`, `E_fail(B) = 0 J`.
  - Conditional mean energy on completions: `24 / 2 = 12 J`.
  - Total energy per completion: `24 / 2 = 12 J`.
- Both figures are published; dropping failed attempts hides the `30 J vs 12 J` reversal.
