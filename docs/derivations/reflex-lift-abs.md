+++
rows = ["reflex-lift-abs"]
carrier = "N22c-23"
pending = "N22c-23"
tests = ["reflex_fixture_pack::pack_hand_values (N22c-04; carrier: N22c-23)"]
+++
# Reflex Hand Case: Absolute-Value Lift Overfit Refusal (§22.20)

- **Fixture:** `assets/fixtures/reflex/18_reflex_lift_abs.toml`
- **Owner gate:** `GATE-REFLEX-10` | **Due:** `M6` | **Tier / site:** `G1 · host`
- **Negative control:** `CX-513` (`N22c-23:admit_on_training_residual`)

## Derivation

On training samples `{-1, 0, 1}` with dictionary `{1, x, x^2}`, the polynomial `x^2` fits
`|x|` with zero training residual (`1, 0, 1`), but predicts `0.25` against truth `0.5` at
`x = 0.5`; held-out admission must be denied.
