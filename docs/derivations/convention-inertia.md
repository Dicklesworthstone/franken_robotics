+++

[[row]]
id = "KA-197"
tests = ["frob-model::spherical_shell_thin_limit (N13-04)", "frob-model::shell_box_18_8 (N13-04)"]
carrier = "N13-04"

[[row]]
id = "KA-198"
tests = ["frob-model::pseudo_inertia_round_trip_exact (N13-04)", "frob-model::pseudo_inertia_negative_eigenvalue_rejected (N13-04)"]
carrier = "N13-04"

[[row]]
id = "KA-199"
tests = ["frob-model::mass_support_thin_shell_equality (N13-04)", "frob-model::mass_support_refuses_0_012_of_0_010 (N13-04)"]
carrier = "N13-04"
+++

# Shells, second moments and mass support

Subtract the inner solid from the outer solid. With u = 1 − t/r, the ratio I/(mr²) is (2/5)(1−u⁵)/(1−u³). Factoring out 1−u gives (2/5)(5/3) = 2/3 at u = 1. At u = 9/10 the ratio is 40951/67750, which rounds to 0.604443. The solid limit is 2/5. The finite-precision tolerance remains open.

The outer volume is 0.4 × 0.3 × 0.2 m³. Subtract 0.395 × 0.295 × 0.195 m³ for a 2.5 mm wall. At 2700 kg/m³ the two masses are 64.8 kg and 3.4495875 kg, a factor of 18.8 to three significant digits.

Take the trace of Ī = tr(Σ)I − Σ to obtain tr(Ī) = 2 tr(Σ). Inverting gives Σ = tr(Ī)I/2 − Ī. Appending the first moments h and mass m gives the pseudo-inertia. For m > 0 its Schur complement is the centred second moment. A negative pivot excludes positive definiteness.

Expand the mean squared distance about the centre of mass c. The cross term vanishes and the mean is ‖c−o‖² + tr(I_C)/(2m). Each point lies within radius ρ, so the mean is at most ρ². A thin shell centred at o attains equality.

What the control gives (`N38b-30`, `KA-198`, `NC-1872`, `frob-conformance/nc-1872`): omitting the trace term (`Σ = Ī` instead of `½ tr(Ī) I − Ī`) returns `diag(7, 6, 5)` on the round trip for `Ī = diag(2, 3, 4)` instead of `diag(2, 3, 4)`.
