+++
rows = ["KA-575"]
tests = ["frob-control::use_group::side_slope", "frob-control::use_group::front_lidar", "frob-control::use_group::off_centre_payload", "frob-control::equivariance_in_law::patch_uses_common_worlds_and_actual_contact"]
carrier = "N22b-37, N22b-38, N22b-39, N22b-41, BD-327"
+++

# Reflex Known Answer `KA-575` (`reflex-ka-575-planted-asymmetries`)

- **Section:** §22.13, §22.16
- **Owner gate:** GATE-REFLEX-07
- **Tier / sites:** `G1` · host
- **Due:** `M4`
- **Carrying beads:** N22b-37, N22b-38, N22b-39, N22b-41, BD-327

## Case and Truth

- **Case:** Planted asymmetries: side slope, off-centre payload, front-only sensor, one-sided patch
- **Truth:** Exact generator removal: side slope removes left-right mirror; front lidar leaves C_2
- **Negative control:** Tying parameters under full mechanical group Gamma_mech loses return on the one-sided patch (N22b-37, N22b-38, N22b-39, N22b-41, BD-327)

## Derivation

Usable symmetry group is the stabilizer intersection of mechanical, task, and sensor symmetries: side slope removes left-right reflection; front-only lidar leaves $C_2$.
