+++
rows = ["KA-274"]
carrier = "BD-244"
+++

# Skeleton Known Answer `KA-274` (`skel-ka-274-beacon-alias`)

- **Section:** §14.13
- **Owner gate:** GATE-SKEL-04
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-244

## Case and Truth

- **Case:** Two range beacons at (-1, 0) and (1, 0), robots at (0, 1) and (0, -1); third beacon at (0, 2)
- **Truth:** Both read sqrt(2) with local info matrix I_2 (aliased despite local observability); third beacon reads 1 and 3 separating worlds when range error < 1
- **Negative control:** Local observability test mistaken for global non-aliasing misses the (-1,0)/(1,0) mirror alias (BD-244)

## Derivation

Exact specification check for `KA-274` (§14.13, `GATE-SKEL-04`): Both read sqrt(2) with local info matrix I_2 (aliased despite local observability); third beacon reads 1 and 3 separating worlds when range error < 1. Negative control: Local observability test mistaken for global non-aliasing misses the (-1,0)/(1,0) mirror alias (BD-244).
