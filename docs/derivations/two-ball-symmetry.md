+++
[[row]]
id = "KA-094"
carrier = "SPEC-C-16, N10b-02"
tests = ["frob-gait::laws_c16_symmetry::s14_identity_equal_restitution", "frob-gait::laws_c16_symmetry::s15_identity_broken_by_asymmetry"]
+++

# Relabeling a two-ball impact

Swapping labels permutes the two state blocks. When the restitutions
agree, the same reset and event-time correction follow the impacting
ball in either ordering. Holding unequal coefficients fixed under
the swap changes the impacting block by a term proportional to r_L − r_R.

KA-094 TARGET (N10b-02). Check the commuting identity exactly for
rational inputs. On the referee, use a relative Frobenius residual
of at most 10⁻⁹ to accommodate rounding in the event calculation.
