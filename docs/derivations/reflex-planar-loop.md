+++
rows = ["reflex-planar-loop"]
carrier = "N22c-36"
pending = "N22c-36"
tests = ["reflex_fixture_pack::pack_hand_values (N22c-04; carriers: N22c-36, N22c-37)"]
+++
# Reflex Hand Case: Autonomous Planar Limit Cycle (§22.23)

- **Fixture:** `assets/fixtures/reflex/21_reflex_planar_loop.toml`
- **Owner gate:** `GATE-GAIT-04` | **Due:** `M4` | **Tier / site:** `G1 · host`
- **Negative control:** `CX-517` (`N22c-36:stroboscopic_on_autonomous_loop`)

## Derivation

For `r_dot = r*(mu - r)`, `phi_dot = 1`: orbit `r* = mu`, period `T* = 2*pi`, monodromy
multipliers `1` and `exp(-2*pi*mu)`, Poincare section multiplier `exp(-2*pi*mu)`,
sensitivities `dr*/dmu = 1` and `dT*/dmu = 0`.
