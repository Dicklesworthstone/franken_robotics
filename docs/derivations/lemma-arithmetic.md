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
