+++
[[row]]
id = "KA-088"
tests = ["frob-arena::laws_c15::s1_null_calibration", "frob-arena::laws_c15::s1_predictable_bets"]
carrier = "SPEC-C-15"

[[row]]
id = "KA-089"
tests = ["frob-arena::laws_c15::s2_promotion_table", "frob-arena::laws_c15::s2_rejection_table", "frob-arena::laws_c15::s2_envelope_frozen"]
carrier = "SPEC-C-15"

[[row]]
id = "KA-090"
tests = ["frob-arena::laws_c15::s3_reachability_64", "frob-arena::laws_c15::s3_reachability_86", "frob-arena::laws_c15::s3_reachability_128", "frob-arena::laws_c15::s3_reachability_256", "frob-arena::laws_c15::s3_perfect_concordance", "frob-arena::laws_c15::s6_unreachable_verdict_refused"]
carrier = "SPEC-C-15"

[[row]]
id = "KA-091"
tests = ["frob-arena::laws_c15::s4_level_series"]
carrier = "SPEC-C-15"
+++

# Paired study decisions

**TARGET**

- KA-088 allows the rounded three-standard-error excess of 65 over 500 null crossings. Choosing bets after the outcome violates predictability and can inflate the crossing rate.
- KA-089 inverting the exceedance factor rewards the event that should reduce the evidence. The first promotion index catches that reversal.
- KA-091 spending the full level at each request yields an unbounded sum. The telescoping allocation gives an exact check at each finite horizon.

## KA-088

Use the high bit of SplitMix64 with stream start seed + 500·65537·i
for study i from 0 to 9999. After j pairs with w wins, crossing is
equivalent to 5ʷ3ʲ⁻ʷ ≥ 20·4ʲ. Test every prefix through 500 and count
each study once. The nominal count is 500. Adding three binomial
standard deviations gives 500 + 3√475, whose integer floor is 565.
This allowance is one-sided. A lower crossing count is admissible.

To evaluate the inequality without floating point, tabulate the
least winning count at each look. Carry the boundary product in
outward-rounded units of 2⁻⁹⁶. A loss multiplies it by 3/4. If that
is below 20, the new boundary requires another win instead, so
multiply by 5/4. Until the first possible crossing, carry the
all-win product and report the unreachable count j+1. Afterwards,
one more win always suffices because the previous boundary already
reached 20. One fewer win cannot suffice because a loss only
decreases the product. Stop if a comparison is unresolved.

For the fixed-level control sum the upper tail of Bin(j, 1/2)
at j = 8, 16, …, 64. The first counts with tail at most 1/20 are
7, 12, 17, 22, 26, 31, 35, 40. With hindsight the losing factor
is one. Integer multiplication at seed zero gives 449, 1182 and
10000 crossings for the predictable, repeated and hindsight rules.

## KA-089

Compare 19ⁿ⁻ᵏ against 100·14ⁿ⁻ᵏ·6ᵏ. The first passing n for
k = 0, 1, 2 is 16, 22, 29. The odds grow strictly with each clean
pair at fixed k. The reciprocal at (3, 2) is 504/19 above 20.
Changing only α⁺ to 1/10 or only p₁ to 1/2 gives eight clean pairs.
The fixed fallback probability is the sum for j = 0, 1, 2 of
binom(30,j) pʲ (1−p)³⁰⁻ʲ, giving 0.00211318 and 0.812179 at
p = 0.30 and 0.05 respectively.

## KA-090

Each marginal interval spends 1/80 in each tail. At zero events the
upper endpoint solves (1−U)ⁿ = 1/80. The radius at 64 is 0.06617775.
At 85 and 86 it is 0.05024693 and 0.04967742. Using 1/40 instead
would give 0.05600909 at 64 and cross the margin at 72.

For k positive, bracket the lower endpoint by bisection at p = m/2³².
Divide all binomial masses by the mass at the mode. Starting with
one there, move up by the ratio (n−j)p/((j+1)(1−p)) or down by
j(1−p)/((n−j+1)p). Round the lower recurrence down and the upper
one up in units of 2⁻⁷⁴. Compare 79 times the upper tail to the
remaining mass. The denominator cancels. Refuse overlapping bounds.
Reflect to obtain the upper endpoint. Compare both extremes of the
difference to the exact margin before rounding any displayed number.
Enumerate a from 0 to n and b from 0 to n−a. The counts and boundary
pairs are in [C-15 §6](../math/C-15.md). The exhaustive search from
one pair finds no earlier tie. This is the finite enumeration in T-26.

## KA-091

In units of α, add 1/[i(i+1)] to (i−1)/i to obtain i/(i+1).
The zero-request sum is zero. Reduce each rational sum independently
and cross multiply after every addition through 10000. With α = 1/20,
the first three increments are 1/40, 1/120, 1/240 and sum to 3/80.
The finite identity implies the limit because 1/(i+1) tends to zero.
