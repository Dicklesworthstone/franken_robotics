+++
rows = ["KA-267"]
carrier = "BD-109, BD-033"
+++

# Skeleton Known Answer `KA-267` (`skel-ka-267-diff-drive-chord`)

- **Section:** §14.10
- **Owner gate:** GATE-SKEL-06
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-109, BD-033

## Case and Truth

- **Case:** Differential drive over one step delta = omega*dt (sinc chord + GB-05 sideways cost at half-track 0.20 m)
- **Truth:** dp = v*dt*sinc(delta/2)*(cos(theta+delta/2), sin(theta+delta/2)); half-turn (0, 2/pi); growth vector (2, 3); sideways cost 0.178512 m and 0.553669 m
- **Negative control:** fs-mbd::planar_drive used as oracle near straight-line motion (INT-FSIM-05; BD-109, BD-033)

## Derivation

Exact specification check for `KA-267` (§14.10, `GATE-SKEL-06`): dp = v*dt*sinc(delta/2)*(cos(theta+delta/2), sin(theta+delta/2)); half-turn (0, 2/pi); growth vector (2, 3); sideways cost 0.178512 m and 0.553669 m. Negative control: fs-mbd::planar_drive used as oracle near straight-line motion (INT-FSIM-05; BD-109, BD-033).
