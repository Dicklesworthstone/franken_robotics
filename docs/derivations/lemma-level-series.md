+++
[[row]]
id = "KA-226"
carrier = "CARD-T-26, N12-13"
tests = [
  "frob-conformance::tier_runner::level_series_exact",
  "frob-conformance::compendium_d8::d8_level_series_telescopes",
]
+++

# KA-226 · Level spending

Since 1/[i(i+1)] = 1/i − 1/(i+1), summing from 1 through m leaves
α(1 − 1/(m+1)) = αm/(m+1). The limit is α. The first two partial
sums are α/2 and 2α/3.

For a frozen rule and sample size n, take the image of every integer
count from 0 through n under the exact rational decision rule. The
reachable verdicts must equal the declared set. CARD-T-26 and N12-13
supply that enumeration independently of the series identity.

What the control gives (`N38b-30`, `KA-226`, `NC-1884`, `frob-conformance/nc-1884`): replacing `α/[i·(i+1)]` with `α/i²` gives partial sums approaching `α·π²/6 ≈ 1.645·α` above `α` (failing immediately at `m = 1`: `1/20` against `1/40`, and `1.643·α` at `m = 500`).
