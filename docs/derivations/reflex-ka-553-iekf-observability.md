+++
rows = ["KA-553"]
tests = ["frob-control::inekf::laws::unobservable_subspace_dim4", "frob-control::inekf::laws::comparator_gains_spurious_yaw"]
carrier = "BD-114, N22a-05, N22c-02"
+++

# Reflex Known Answer `KA-553` (`reflex-ka-553-iekf-observability`)

- **Section:** §22.3, §22.16
- **Owner gate:** GATE-REFLEX-03
- **Tier / sites:** `G1` · referee
- **Due:** `M1`
- **Carrying beads:** BD-114, N22a-05, N22c-02

## Case and Truth

- **Case:** Observability of contact-aided invariant filter on simulated IMU and leg odometry (PO-REFLEX-01)
- **Truth:** Unobservable subspace has dimension 4: absolute position (3) and yaw (1)
- **Negative control:** Conventional EKF linearized at moving estimate gains a spurious yaw direction (null-space rank drops to 3; BD-114, N22a-05, N22c-02)

## Derivation

The contact-aided invariant extended Kalman filter on $SE_{2+k}(3)$ preserves the exact 4-dimensional unobservable subspace (3D global position + heading yaw, `PO-REFLEX-01`), whereas linearizing at a moving state estimate introduces spurious yaw observability (null-space dimension drops to 3).
