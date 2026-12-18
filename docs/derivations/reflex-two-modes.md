+++
rows = ["reflex-two-modes"]
carrier = "N22c-41"
pending = "N22c-41"
tests = ["reflex_fixture_pack::pack_hand_values (N22c-04; carrier: N22c-41)"]
+++
# Reflex Hand Case: Two-Mode Switched Stride Instability (§22.24)

- **Fixture:** `assets/fixtures/reflex/23_reflex_two_modes.toml`
- **Owner gate:** `GATE-GAIT-05` | **Due:** `M4` | **Tier / site:** `G1 · host`
- **Negative control:** `CX-518` (`N22c-41:per_mode_multiplier_test`)

## Derivation

With `A = [[1/2, 1], [0, 1/2]]` and `B = A^T`, `B*A = [[1/4, 1/2], [1/2, 5/4]]` has largest
eigenvalue `3/4 + 1/sqrt(2) = 1.457107` and per-stride bound `(1 + sqrt(2))/2 = 1.207107 > 1`,
yielding verdict `unstable-sequence` on word `(A, B)` even though `rho(A) = rho(B) = 1/2`.
