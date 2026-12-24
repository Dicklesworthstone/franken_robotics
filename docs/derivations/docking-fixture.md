+++
pilot = "PILOT-PT-07"

[[row]]
id = "KA-023"
tests = ["ka_part0_8::docking_rows_recompute (N00-KA)", "docking_packet_on_time (NS-22)", "docking_bundle_verify (BD-129)"]
carrier = "NS-22, BD-129"
owing = "N00p1-13"

[[row]]
id = "KA-024"
tests = ["ka_part0_8::docking_rows_recompute (N00-KA)", "docking_tolerable_sensor_error (NS-22)", "docking_sensor_error_verify (BD-129)"]
carrier = "NS-22, BD-129"
owing = "N00p1-13"

[[row]]
id = "KA-025"
tests = ["docking_packet_late_infeasible (NS-22)", "docking_late_packet_verify (BD-134)"]
carrier = "NS-22, BD-134"
owing = "N00p1-13"

[[row]]
id = "KA-026"
tests = ["ka_part0_8::docking_rows_recompute (N00-KA)", "docking_third_gain_aliasing (NS-22)", "docking_third_gain_verify (BD-129)"]
carrier = "NS-22, BD-129"
owing = "N00p1-13"

[[row]]
id = "KA-036"
tests = ["ka_doctrine::ka036_hand_bound (N09-KA)", "docking_third_gain_aliasing (N10b-08)"]
carrier = "N10b-08, BD-041"

[[row]]
id = "KA-098"
carrier = "SPEC-C-17"
tests = ["frob-conformance::laws_c17::s10_per_world_evidence_rejected"]

[[row]]
id = "KA-099"
carrier = "SPEC-C-17"
tests = ["frob-conformance::laws_c17::s5_strict_boundary", "frob-conformance::laws_c17::s5_infimum_not_attained"]

[[row]]
id = "KA-103"
carrier = "SPEC-C-18"
tests = ["frob-conformance::laws_c18::s2_twelve_moves_docking"]

[[row]]
id = "KA-104"
carrier = "SPEC-C-18"
tests = ["frob-conformance::laws_c18::s1_monotonicity_finite", "frob-conformance::laws_c18::s2_twelve_moves_docking"]

[[row]]
id = "KA-105"
carrier = "SPEC-C-18"
tests = ["frob-conformance::laws_c18::s4_per_world_not_joint"]

[[row]]
id = "KA-108"
carrier = "SPEC-C-19, N10b-08"
tests = ["frob-conformance::laws_c19_docking::d1_terminal_identities"]

[[row]]
id = "KA-109"
carrier = "SPEC-C-19, N10b-08"
tests = ["frob-conformance::laws_c19_docking::d2_probe_interval"]

[[row]]
id = "KA-110"
carrier = "SPEC-C-19, N10b-08"
tests = ["frob-conformance::laws_c19_docking::d3_reading_sets", "frob-conformance::laws_c19_docking::d4_boundary_strict"]

[[row]]
id = "KA-111"
carrier = "SPEC-C-19, N10b-08"
tests = ["frob-conformance::laws_c19_docking::d5_late_packet"]

[[row]]
id = "KA-912"
carrier = "N41-24, N41-KA"
tests = ["known_answers_delivery::docking_grid_count_by_parity (N41-KA)", "known_answers_delivery::arithmetic_rows_recomputed (N41-KA)"]

[[row]]
id = "KA-913"
carrier = "N41-24, N41-KA"
tests = ["known_answers_delivery::every_row_bound (N41-KA)"]

[[row]]
id = "KA-503"
carrier = "BD-190, N20b-14"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-conformance::registry_ka_sens::shared_fixture_links"]

[[row]]
id = "KA-209"
carrier = "BD-132, N12-03"
tests = [
  "frob-conformance::ka_registry_lemma::docking_policy_replays_only_with_original_quantifiers",
  "frob-cert::finite_game::exact_equality_reading_cannot_receive_two_different_commands",
]

[[row]]
id = "KA-210"
carrier = "BD-132"
tests = [
  "frob-conformance::ka_registry_lemma::ka210_added_control_rejects",
  "frob-conformance::compendium_d6::d6_quantifier_order_late_packet",
]
+++

# North-Star Active-Probing Docking Fixture (`docking-fixture`, KA-023 to KA-026)

- **Authority:** §7 `NS-22`, Appendix M.5, `N00-KA`, `N10b-08`.

## Construction checks on the same docking fixture

- KA-098 and KA-105. The late reading leaves the first two commands
  common to both gains. They cannot satisfy both terminal equations.
  Separate successful policies do not establish joint feasibility.
- KA-099 and KA-110. At U = 3/4 and ε = 5/16 the largest allowed probe
  is 5/8. The closed observation intervals meet at 15/16. Their two
  possible worlds require different second commands, −1/4 and −3/4.
- KA-103 TARGET (SPEC-C-18). Decreasing error or increasing available
  control preserves inclusion. Exchanging inclusion and exclusion
  columns incorrectly preserves a witness when its assumptions weaken.
- KA-104. Adding the hidden gain 33/32 preserves exclusions. An
  inclusion needs a new check because compatible readings may overlap.
- KA-108 TARGET (N10b-08). At p = 1/4 the last command must cancel
  velocity. Reversing its sign doubles the remaining velocity.
- KA-109 TARGET (N10b-08). The gain-two bound on the second command
  yields p ≤ (U + 1/2)/2. Using U alone permits p = 3/4 at U = 3/4
  and would require a second command of −1.
- KA-111 TARGET (N10b-08). Reading the packet before committing the
  second command changes the information available to the policy.
  Such a witness cannot establish feasibility with a late packet.

## Dynamics and exact rational solution (DESIGN arithmetic)

A 1-D cart starts at `(x_0, v_0) = (0, 0)` and advances for three one-second ticks under
`x_{k+1} = x_k + v_k + (1/2) g u_k`, `v_{k+1} = v_k + g u_k` with unknown gain `g ∈ {1, 2}` and
bounded commands `|u_k| ≤ U`. Exact terminal docking `(x_3, v_3) = (1, 0)` requires:

```text
v_3 = g·(u_0 + u_1 + u_2) = 0             ⇒  u_2 = −u_0 − u_1
x_3 = g·((5/2) u_0 + (3/2) u_1 + (1/2) u_2) = g·(2 u_0 + u_1) = 1
```

Therefore, once `g` is identified after tick 1, the unique terminal commands are:

```text
u_1(g) = 1/g − 2 u_0,    u_2(g) = u_0 − 1/g.
```

## Exact truths (`KA-023` to `KA-026`)

- **`KA-023` (packet on time, `U = 3/4`):** Choosing `u_0 = 1/4` produces distinct velocity readings
  `v_1 = 1/4` (`g = 1`) and `v_1 = 1/2` (`g = 2`), followed by:
  - `g = 1`: `(u_0, u_1, u_2) = (1/4, 1/2, −3/4)`, giving `(x_3, v_3) = (1, 0)` with `max |u_k| = 3/4 ≤ U`.
  - `g = 2`: `(u_0, u_1, u_2) = (1/4, 0, −1/4)`, giving `(x_3, v_3) = (1, 0)` with `max |u_k| = 1/4 ≤ U`.
- **`KA-024` (tolerable sensor error `ε`):** Separating `v_1(1) = u_0` and `v_1(2) = 2 u_0` under
  bounded sensor error `|e| ≤ ε` requires `2 ε < |2 u_0 − u_0| = u_0`, i.e., `ε < u_0 / 2`.
  Actuator feasibility `|u_1(2)| = |1/2 − 2 u_0| ≤ U` restricts `u_0 ≤ (U + 1/2)/2`, and
  `|u_2(1)| = |u_0 − 1| ≤ U` requires `u_0 ≥ 1 − U`. The two leave a probe exactly when `U ≥ 1/2`, and there
  `ε < (U + 1/2)/4` is necessary and sufficient. For `U < 1/2` gain 1 cannot dock at all, since `u_0 ≤ U < 1 − U`,
  so the formula's positive value there has no meaning. At `U = 3/4`:
  - Fixed probe `u_0 = 1/4` tolerates `ε < 1/8`.
  - Jointly chosen probe `u_0 = (3/4 + 1/2)/2 = 5/8` (`g=1: (5/8, −1/4, −3/8)`, `g=2: (5/8, −3/4, 1/8)`)
    raises the tolerable error from `1/8` to `5/16`.
- **`KA-025` (packet late):** Without `v_1`, any causal controller emits identical `(u_0, u_1, u_2)` in
  both worlds, forcing `x_3(2) = 2·x_3(1)`, which cannot satisfy `x_3(1) = x_3(2) = 1`.
- **`KA-026` (third gain `g = 33/32` admitted):** The velocity gap between `g = 1` and `g = 33/32`
  is `|v_1(33/32) − v_1(1)| = (1/32) u_0`. At any error radius `ε ≥ 1/64`, `2 ε ≥ 1/32 ≥ (1/32) u_0`
  for every `u_0 ≤ 1`, which is every feasible probe when `U ≤ 3/2`. Then `g = 1` and `g = 33/32` alias on
  `v_1`, exact docking becomes impossible, and every label that was feasible reverses. With `ε = 0` nothing
  aliases and no label reverses.

## The third gain on two grids (KA-036)

Where readings overlap, a common command sequence ending at rest gives final positions
`c = 2p + u_1` and `33c/32`. For `c ≤ 64/65` the first misses by at least `1/65 m`,
and for `c ≥ 64/65` the second does. Equality holds at `c = 64/65`, with opposite
signed errors. Exact docking is infeasible. Reusing the two-gain inclusions is unsound.

BD-041's pilot reports 34,590 reversals among 34,590 positives on each integer grid.
On the 561-cell grid below, all 327 positive-error admissions reverse because
`2ε ≥ 1/32 ≥ |p|/32`. The other 17 of the 344 admissions have `ε = 0` and distinguish
the three gains using a nonzero probe. These counts, bounds and verdicts are exact.
N10b-08 owns the full G1 binding. N09-KA checks the bound and the distinction between grids.

## Obligation status

- `KA-023` to `KA-026` have `control = none stated`; `N00p1-13` supplies their controls at M1.

## Plan-time pilot re-derivation (`BD-041`, `PILOT-PT-06`, `PILOT-PT-07`, `GATE-GAUNT-08`)

- **Closed-form boundary:** Write `p = u_0`. With `v_3 = 0`, `x_3 = g·(2p + u_1)`, so terminal
  conditions force `u_1 = 1/g − 2p` and `u_2 = p − 1/g`. Bounds `|u_k| ≤ U` for both `g ∈ {1, 2}`
  hold iff `1 − U ≤ p ≤ (U + 1/2)/2`. Velocity reading intervals `[p − ε, p + ε]` and `[2p − ε, 2p + ε]`
  are disjoint iff `ε < p/2`. Maximizing `p` gives `ε < (U + 1/2)/4`, equality excluded (`2j < 32 + i`
  on `U = 1/2 + i/32`, `ε = j/64`, `i = 0..16`, `j = 0..32`: 561 cells → 344 admitted, 217 excluded,
  9 exact boundary cells `(2m, 16 + m)` for `m = 0..8`; 561 late-packet cells excluded).
- **Standalone exact program:** `tools/pilots/docking_exact` (standard library only, reduced `i128`
  rationals, zero floating-point types, called directly by `crates/frob-conformance/tests/pilot_docking.rs`;
  mutation feature `non-strict-docking-classifier` implies `conformance`, release-guarded by `compile_error!`).
- **Archive verification:** Both `a635b91` (cited, `sha256:0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f`)
  and `47e8e89` (working tree, `sha256:9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980`)
  reproduced all three archived drivers (`P04-docking.py`, `P05-docking-family.py`, `followups/docking_support.py`)
  with zero discrepancy (recorded in `docs/pilots/P05-docking.md`).
- **Cart-sill-dock arithmetic rows (`fixtures/pilots/cart_sill_dock_constants.toml`):** Total masses
  `8.000 kg` (A) and `8.225 kg` (B); tread force caps `40 N` (A) and `32 N` (B); lip levers
  `√1296 = 36.000 mm` (A, exact) and `√1656 = 40.694 mm` (B); friction demands `36/48 = 0.7500` (A, exact)
  and `√1656 / 63 = 0.6459` (B).
- **Limits (`synthetic`):** Scalar 1-D zero-order-hold model; uses no FrankenSim dynamics, contact, or
  sensor pipeline, and makes no speed or physical product claim.

## First-session delivery rows (`KA-912`, `KA-913`, `§46`, `N41-24`, `N41-KA`)

- **`KA-912` (`same_as = "KA-024"`, DESIGN, `exact`, rule 1 of N38b-27):** Parity check on the 17 × 33 = 561 grid (`U = 1/2 + k/32`, `k = 0..=16`; `ε = j/64`, `j = 0..=32`; admitted iff `2j < 32 + k`):
  - Even `k ∈ {0, 2, …, 16}` (9 values): `16 + k/2` admitted cells each (`16 + 17 + … + 24 = 180`) and exactly one boundary cell `2j = 32 + k` each (`9` boundary cells total).
  - Odd `k ∈ {1, 3, …, 15}` (8 values): `17 + (k − 1)/2` admitted cells each (`17 + 18 + … + 24 = 164`) and zero boundary cells.
  - Total: `180 + 164 = 344` admitted, `561 − 344 = 217` excluded, `9` boundary cells. Control: `CX-648`.
- **`KA-913` (`same_as = "KA-023"`, DESIGN, `exact`, rule 1 of N38b-27):** Witness sequences `(1/4, 1/2, −3/4)` (`g = 1`) and `(1/4, 0, −1/4)` (`g = 2`) reach `(x_3, v_3) = (1, 0)` exactly; at `U = 3/4, ε = 5/16` both gains can read `15/16`; all `561` late-packet cells are excluded; the three-gain amendment's worst-case value is `1/65 m`. Control: `CX-648`.

What the control gives (`N38b-30`, `KA-210`):
- `NC-1878` (owner `N12-KA` first control, `planted-input`): a late-packet exclusion bundle whose two worlds' received histories differ in one packet (`["[]", "[reading=5/4]", "[]"]` vs `["[]", "[]", "[]"]`) is rejected (`packet histories differ`).
- `NC-1879` (`N38b-30` second record, `planted-input`): the same exclusion bundle with its arrival field edited to `"on time"` (`packet_on_time = true`) and hashes recomputed is rejected because a feasible policy exists (`feasible = true`).

