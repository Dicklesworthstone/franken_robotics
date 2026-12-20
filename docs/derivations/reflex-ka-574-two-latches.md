+++
rows = ["KA-574"]
tests = ["frob-control::equivariance_in_law::latch_in_law_succeeds", "frob-control::equivariance_in_law::latch_pathwise_fails"]
carrier = "N22b-39, N22b-41, BD-327"
+++

# Reflex Known Answer `KA-574` (`reflex-ka-574-two-latches`)

- **Section:** §22.13, §22.16
- **Owner gate:** GATE-REFLEX-07
- **Tier / sites:** `G1` · referee
- **Due:** `M4`
- **Carrying beads:** N22b-39, N22b-41, BD-327

## Case and Truth

- **Case:** Two identical latches of which exactly one must close, observation fixed by the mirror exchanging them
- **Truth:** In-law stochastic controller (uniform over the two choices) succeeds; tied deterministic controller fails
- **Negative control:** Tied deterministic equivariant controller fails the two-latch symmetry-breaking benchmark (N22b-39, N22b-41, BD-327)

## Derivation

Two mirror-symmetric latches with invariant observation require stochastic symmetry breaking (in-law controller succeeds); any deterministic equivariant controller commands identical actions and fails.
