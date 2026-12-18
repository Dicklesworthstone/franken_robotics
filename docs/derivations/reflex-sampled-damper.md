+++
rows = ["reflex-sampled-damper"]
carrier = "N22c-44"
pending = "N22c-44"
tests = ["reflex_fixture_pack::pack_hand_values (N22c-04; carriers: N22c-44, N22c-45)"]
+++
# Reflex Hand Case: Sampled Damper Passivity and Latency (§22.25)

- **Fixture:** `assets/fixtures/reflex/24_reflex_sampled_damper.toml`
- **Owner gate:** `GATE-SHIELD-07` | **Due:** `M4` | **Tier / site:** `G1 · host`
- **Negative controls:** `CX-519` (`N22c-44:damping_gain_above_bound`), `CX-520` (`N22c-45:work_as_initial_power`), `CX-521` (`N22c-44:undelayed_bound_on_delayed_loop`)

## Derivation

On a free `1 kg` slider at `v_0 = +1 m/s` with `h = 10 ms` and `kappa = K_d*h/M_bar`:
- `kappa = 3`: `v_1 = -2 m/s`, `Delta E = +1.5 J` (not naive `-3 J`).
- `kappa = 2`: `v_1 = -1 m/s`, `Delta E = 0 J`.
- `kappa = 1`: `v_1 = 0 m/s`, `Delta E = -0.5 J`.
- `kappa = 3/2` with one tick of latency: companion eigenvalues have modulus `sqrt(3/2) = 1.224745 > 1` (diverges).
