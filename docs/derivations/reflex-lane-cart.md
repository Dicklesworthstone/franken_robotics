+++
rows = ["reflex-lane-cart"]
carrier = "N22c-32"
pending = "N22c-32"
tests = ["reflex_fixture_pack::pack_hand_values (N22c-04; carrier: N22c-32)"]
+++
# Reflex Hand Case: Delivered-Controller Lane Cart (§22.22)

- **Fixture:** `assets/fixtures/reflex/20_reflex_lane_cart.toml`
- **Owner gate:** `GATE-REFLEX-11` | **Due:** `M3` | **Tier / site:** `G1 · host`
- **Negative control:** `CX-516` (`N22c-32:privileged_run_offered`)

## Derivation

At `v_0 = 2 m/s`, `g = 9.81 m/s^2`:
- `d(0.2) = 4/3.924 = 1.019 m`, `d(0.8) = 4/15.696 = 0.255 m`, `d(0.5) = 4/9.81 = 0.408 m`.
- Overrun `d(0.2) - d(0.5) = 0.612 m`; break-even `2.0` and `12.0` GPU-seconds/episode;
  sampling steps `(64, 16, 3) -> 3,072` per tick.
