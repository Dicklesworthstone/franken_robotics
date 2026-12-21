+++
[[row]]
id = "KA-225"
carrier = "N12-10"
tests = [
  "frob-cert::arithmetic_and_intervals::po_augur_02_differential_1m",
  "frob-cert::arithmetic_and_intervals::interval_encloses_exact",
]
+++

# KA-225 · Arithmetic parity

Evaluate each rational operation on the same reduced operands in both
implementations and compare reduced results. For an interval compare both
outward endpoints. The exact product must enclose the extrema of all four
endpoint products, including negative operands.

The local reference tests exercise arithmetic. N12-10 supplies the shared
FrankenSymPy corpus separately at build time to preserve auditor independence.

What the control gives (`N38b-30`, `KA-225`, `NC-1883`, `frob-cert/nc-interval-mul-nearest`): computing interval products with round-to-nearest instead of outward rounding fails the exact enclosure check on the corpus witness.
