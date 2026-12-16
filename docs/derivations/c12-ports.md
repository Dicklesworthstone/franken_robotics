+++
[[row]]
id = "KA-075"
tests = [
  "frob-conformance::laws_c12::s1_functor_laws_kinematic",
  "frob-conformance::laws_c12::s1_functor_laws_dynamic",
  "frob-conformance::laws_c12::s1_functor_laws_geometric",
  "frob-conformance::laws_c12::s1_functor_laws_budget",
  "frob-conformance::laws_c12::s1_functor_laws_symmetry",
  "frob-conformance::laws_c12::s7_mirror_equals_expanded",
  "frob-conformance::laws_c12::s8_incremental_equals_full",
]
carrier = "SPEC-C-12"

[[row]]
id = "KA-076"
tests = [
  "frob-conformance::laws_c12::s2_wiring_power_zero",
  "frob-conformance::laws_c12::s3_algebraic_loop_refused",
  "frob-conformance::laws_c12::s5_energy_balance_exact",
  "frob-conformance::laws_c12::s6_reversed_port_refused",
]
carrier = "SPEC-C-12"

[[row]]
id = "KA-078"
tests = [
  "frob-conformance::laws_c12::s4_gear_law",
  "frob-conformance::laws_c12::s4_gyrator_law",
]
carrier = "SPEC-C-12"
+++

# Port composition, rational gear law, and step energy balance (`C-12`)

**TARGET**

- KA-075 omitting the mount transform changes the world pose of an attached part and breaks composition.
- KA-076 budgets 10⁻⁹ relative for the referee and 10⁻⁴ per episode for single precision to account for the precision of the accumulated port work.
- KA-078 changing the gear effort sign doubles the transmitted power in the sum of the two port powers.

## KA-075 — Five design functors

Every design term is an operadic tree over six typed leaf components and power-conserving
wirings. For every wiring `w` and child terms `t₁, …, tₙ`, each functor `F ∈ {F_kin, F_dyn,
F_geo, F_bud, F_sym}` must satisfy the canonical-byte identity

`F(compose(w; t₁, …, tₙ)) = F(w)(F(t₁), …, F(tₙ))`.

- `F_kin` composes exact rational rigid mount transforms `(R, p)` along each attach path from
  the root frame to every leaf body. Omitting the child's mount transform breaks associativity
  immediately (`NC-0525`).
- `F_dyn` merges leaf port-Hamiltonian components via internal Dirac wires, verifying kind
  agreement, opposite port orientations, power conservation, and absence of algebraic loops.
- `F_geo` transforms each leaf collision box into the root frame and forms the canonical union
  of placed boxes.
- `F_bud` evaluates monotone `(mass, peak_power, payload_capacity)` resource maps over the tree.
- `F_sym` combines leaf reflection/rotation symmetry subgroups with wiring automorphisms (e.g.
  `mirror` swaps of symmetric leg subtrees).

For the modular quadruped built by applying `mirror` twice to a single leg module, every one of
the five functors matches the hand-expanded four-leg design up to body placement pairing (only
identifiers, source sets, and the kinematic parity tag differ). Over 1,000 random 8-step edit
sequences, memoized incremental evaluation matches full recompilation bit-for-bit.

## KA-076 — Energy balance of a composed design

Consider the motor–gear–link chain with ideal gyrator `k = 1/2`, ideal transformer `r = 4`,
rotational inertia `J = 2`, viscous damping `b = 1/2`, and constant external load torque
`τ_load = 1/4`, driven by electrical current `I = 3` (all values exact rationals, positive power
into each component).

Eliminating the two lossless internal shaft wires under the inward-positive port convention gives:
- Motor (gyrator `k = 1/2`, electrical port `(V, I)`, shaft port `(τ_m, ω_m)`):
  `τ_m = k · I = 3/2` and `V = −k · ω_m`, so `V·I + τ_m·ω_m = 0`.
- Wire 1 (motor shaft to gear input): `e_g1 = τ_m = 3/2`, `f_g1 = −ω_m`, so
  `τ_m·ω_m + e_g1·f_g1 = 0`.
- Gear (transformer `r = 4`, input `(e_g1, f_g1)`, output `(e_g2, f_g2)`):
  `f_g2 = r · f_g1 = −r · ω_m` and `e_g1 = −r · e_g2` gives `e_g2 = −e_g1 / r = −k·I / r = −3/8`,
  so `e_g1·f_g1 + e_g2·f_g2 = 0`.
- Wire 2 (gear output to inertia+load shaft at angular velocity `ω = f_g2`):
  the driving torque applied into the load shaft is `τ_drive = −e_g2 = k·I / r = 3/8`, while
  `ω_m = −ω / r` implies back-EMF `V = −k · ω_m = (k/r) · ω`. Hence electrical power supplied
  into the composite equals shaft driving power identically:
  `P_elec = V · I = (k·I / r) · ω = τ_drive · ω`.
- Driving the rotational inertia `J = 2` with viscous damping `b = 1/2` and external load
  torque `τ_load = 1/4` over an exact rational trapezoidal step `h = 1/5`:
  `ω_{m+1} = (ω_m · (J − b·h/2) + h · (τ_drive − τ_load)) / (J + b·h/2)`.
- At midpoint velocity `ω_mid = (ω_m + ω_{m+1})/2`:
  - `E_supplied = V_mid · I · h = τ_drive · ω_mid · h`
  - `ΔE_stored = ½ J (ω_{m+1}² − ω_m²) = J · (ω_{m+1} − ω_m) · ω_mid`
  - `E_dissipated = b · ω_mid² · h`
  - `E_exported = τ_load · ω_mid · h`
  Since `J (ω_{m+1} − ω_m) = h (τ_drive − b·ω_mid − τ_load)`, multiplying by `ω_mid` yields
  `E_supplied − (ΔE_stored + E_dissipated + E_exported) = 0` identically in `ℚ` on all 10 steps,
  and the composite stored energy equals `½ J ω²` of the inertia alone.
- Adding a thermal storage node receiving `Q̇_store = b · ω_mid²` moves that heat into `ΔE_stored`
  rather than `E_dissipated`, keeping the residual identically zero; double-booking `Q̇_store` as
  both stored and dissipated creates an exact deficit of `−Q̇_store · h`.

## KA-078 — Rational gear law (`T-15`)

For a transformer with ratio `r ∈ ℚ \ {0}` and port-inward sign convention:
- `f₂ = r · f₁` and `e₁ = −r · e₂`
- Total port power: `e₁·f₁ + e₂·f₂ = (−r·e₂)·f₁ + e₂·(r·f₁) = 0` as a polynomial identity in
  `ℚ[r, e₂, f₁]`.
- Control (`NC-0532`): flipping the effort sign to `e₁ = +r · e₂` yields residual power
  `2·r·e₂·f₁ ≠ 0`.

For the two-stage series gear train (`r₁ = 3`, `r₂ = 5/2`) with input `(e₁, f₁) = (2, 7)`:
- Stage 1: `f₁_out = r₁ · f₁ = 3 · 7 = 21`, `e₁_out = −e₁ / r₁ = −2/3`. Stage-1 power:
  `2·7 + (−2/3)·21 = 14 − 14 = 0`.
- Internal shaft wire joins stage 1's output to stage 2's input with opposite flow sign and
  equal effort (`f₂_in = −f₁_out = −21`, `e₂_in = e₁_out = −2/3`), so wire power
  `e₁_out·f₁_out + e₂_in·f₂_in = (−2/3)·21 + (−2/3)·(−21) = 0`.
- Stage 2: `f₂_out = r₂ · f₂_in = (5/2)·(−21) = −105/2`, `e₂_out = −e₂_in / r₂ = 4/15`.
  Stage-2 power: `(−2/3)·(−21) + (4/15)·(−105/2) = 14 − 14 = 0`.
- Composite ratio: `|f₂_out / f₁| = 15/2 = r₁ · r₂`, and external composite power is
  `e₁·f₁ + e₂_out·f₂_out = 2·7 + (4/15)·(−105/2) = 14 − 14 = 0` exact!

For an ideal gyrator with constant `k ∈ ℚ \ {0}`:
- `e₂ = k · f₁` and `e₁ = −k · f₂`
- Total port power: `e₁·f₁ + e₂·f₂ = (−k·f₂)·f₁ + (k·f₁)·f₂ = 0` as a polynomial identity in
  `ℚ[k, f₁, f₂]`.
