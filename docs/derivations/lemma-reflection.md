+++
[[row]]
id = "KA-227"
carrier = "BD-382, N12-38"
tests = [
  "frob-cert::lp_farkas::ka208_accepts_with_exact_independently_recomputed_support",
  "frob-cert::rational_ldlt::exact_known_answers_accept_and_recompute_pivots",
]
+++

# KA-227 · Kernel reflection pilot

At b = 1/5 m the stance dual gives 90 + 15/b = 165 N against 160 N.
For a rational 4×4 pseudo-inertia, exact reconstruction as LDLᵀ with
strictly positive diagonal D establishes positive definiteness.

The Rust tests check the arithmetic inputs. BD-382 and N12-38 must
evaluate both reflected checks to true in the Lean kernel on Linux,
including a matrix with 64-bit numerators. No checking tactic or compiled
evaluator is allowed. A blocked import or a specimen exceeding the
60-second target falsifies the pilot. The timing remains a target.
