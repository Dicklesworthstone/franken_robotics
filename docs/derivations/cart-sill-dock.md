+++
rows = ["KA-914"]
tests = [
  "known_answers_delivery::every_row_bound (N41-KA)",
  "known_answers_delivery::shared_fixtures (N41-KA)",
]
+++

# Cart, Sill, and Dock Analytic Constants Known Answer (KA-914)

- **Allocation block:** `KA-914` (`N41-KA`, `§46`, `N41-24`)
- **Fixture:** `cart-sill-dock` (restates fixture 1 constants of `§24.10` / `KA-602`, `KA-603`, `KA-605`; `same_as = "KA-602"` is set by `N24-KA` now that `KA-602` is in `known_answers.toml`; `docs/derivations/fixture-cart-sill-dock/ka-602.md` also lists `KA-914` in its front matter)
- **Tier / site:** `G0 · host` (determinism class `D0`)
- **Tolerance:** `printed-digits(4)` — **rule 2 of N38b-27: printed digits**
- **Label:** `DESIGN`
- **Due:** `M0` (`N41-24`)

## Analytic Derivation

- **Total masses:** Design A `8.000 kg`, Design B `8.225 kg`.
- **Tread force caps:** Design A `40 N`, Design B `32 N`.
- **Lip levers at a 12 mm sill:** Design A `√(60^2 − 48^2) = √1296 = 36.000 mm` (exact); Design B `√(75^2 − 63^2) = √1656 = 40.69398... mm` -> `40.694 mm`.
- **Friction demands at front lift-off:** Design A `36 / 48 = 3 / 4 = 0.7500` (exact); Design B `√1656 / 63 = 0.645936...` -> `0.6459`.
- Cross-checked against `fixtures/pilots/cart_sill_dock_constants.toml` and `docs/derivations/docking-fixture.md`. Protected by planted control `CX-665` (`N41-CX`).
