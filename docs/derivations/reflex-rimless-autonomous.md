+++
rows = ["reflex-rimless-autonomous"]
carrier = "N22c-36"
pending = "N22c-36"
tests = ["reflex_fixture_pack::pack_hand_values (N22c-04; carrier: N22c-36)"]
+++
# Reflex Hand Case: Autonomous Rimless Wheel (§22.23)

- **Fixture:** `assets/fixtures/reflex/22_reflex_rimless_autonomous.toml`
- **Owner gate:** `GATE-GAIT-04` | **Due:** `M4` | **Tier / site:** `G1 · host, referee`
- **Negative control:** `CX-517` (`N22c-36:stroboscopic_on_autonomous_loop`)

## Derivation

Through the autonomous limit-cycle path, the rimless wheel monodromy matrix has eigenvalues
`1` (along flow) and `cos^2(2*alpha)` (section multiplier), which equals `1/2` for eight
spokes (`alpha = pi/8`).
