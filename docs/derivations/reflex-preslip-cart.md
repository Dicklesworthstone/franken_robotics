+++
rows = ["reflex-preslip-cart"]
carrier = "N22c-27"
pending = "N22c-27"
tests = ["reflex_fixture_pack::pack_speed_limit_rounding (N22c-04; carrier: N22c-27)"]
+++
# Reflex Hand Case: Pre-Slip Cart Stopping, Shield Trigger, and Speed Limit (§22.21)

- **Fixture:** `assets/fixtures/reflex/19_reflex_preslip_cart.toml`
- **Owner gate:** `GATE-SHIELD-06` | **Due:** `M4` | **Tier / site:** `G1 · host, referee`
- **Negative controls:** `CX-514` (`N22c-27:list_untimely_assumption_as_monitored`), `CX-515` (`N22c-27:drop_intersample_term`)

## Derivation

With `v_0 = 2.0 m/s`, `a_nom = 5.0 m/s^2`, `mu in {0.8, 0.3}`, `g = 9.81 m/s^2`, `dt = 0.02 s`:
- `d(0.8) = 4 / 10 = 0.400 m` exact; `d(0.3) = 4 / 5.886 = 0.67957866... m` (`0.6796 m`).
- At trigger `0.45 m` on `mu = 0.3`: crossing speed `sqrt(4 - 5.886 * 0.45) = 1.16245 m/s` (`1.162 m/s`), overshoot `0.2296 m`.
- Discrete shield trigger `4/5.886 + 0.04 = 0.719579 m`, rounded up to `0.7196 m`.
- Safe speed limit solving `v^2/5.886 + 0.02*v = 0.45`: `1.569687 m/s`, rounded down to `1.5696 m/s` (`1.5696` gives `<= 0.45`; `1.5697` gives `0.4500073 > 0.45`).
- Inter-sample mutant overshoot from `0.70 m`: `0.0196 m <= 0.04 m`.
