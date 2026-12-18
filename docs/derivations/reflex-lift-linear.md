+++
rows = ["reflex-lift-linear"]
carrier = "N22c-23"
pending = "N22c-23"
tests = ["reflex_fixture_pack::pack_hand_values (N22c-04; carrier: N22c-23)"]
+++
# Reflex Hand Case: Linear Bilinear-Lift Recovery (§22.20)

- **Fixture:** `assets/fixtures/reflex/17_reflex_lift_linear.toml`
- **Owner gate:** `GATE-REFLEX-10` | **Due:** `M6` | **Tier / site:** `G1 · host`
- **Negative control:** `CX-513` (`N22c-23:admit_on_training_residual`)

## Derivation

For scalar linear dynamics `x^+ = 0.9 * x` and lifted dictionary `{1, x}`, the exact lifted
operator is `diag(1, 0.9)` with nontrivial eigenvalue `9/10 = 0.9` to `10^-9`.
