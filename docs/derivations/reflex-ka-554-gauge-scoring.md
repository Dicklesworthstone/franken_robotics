+++
rows = ["KA-554"]
tests = ["frob-control::estimator_scoring::gauge_score_two_metre_estimate", "frob-control::estimator_scoring::scale_fit_refused_464"]
carrier = "N22a-02, N22a-04"
+++

# Reflex Known Answer `KA-554` (`reflex-ka-554-gauge-scoring`)

- **Section:** §22.3, §22.16
- **Owner gate:** GATE-REFLEX-03
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** N22a-02, N22a-04

## Case and Truth

- **Case:** Gauge scoring: estimate of 2 m for true motion of 1 m, scored after one translation and one yaw alignment and no scale
- **Truth:** 1
- **Negative control:** Scale-fitted scoring reports zero residual after fitted factor 1/2 and is refused with FROB-REF-464 (N22a-02, N22a-04)

## Derivation

Aligning estimated 2 m trajectory to true 1 m motion via one translation and one yaw (no scale factor) leaves exact residual $|2 - 1| = 1\,\text{m}$. Fitting a scale factor of $1/2$ falsely zeroes the residual (`FROB-REF-464`).
