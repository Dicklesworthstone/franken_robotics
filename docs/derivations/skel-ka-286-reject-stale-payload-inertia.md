+++
rows = ["KA-286"]
carrier = "BD-063, N14a-17"
+++

# Skeleton Known Answer `KA-286` (`skel-ka-286-reject-stale-payload-inertia`)

- **Section:** §14.14
- **Owner gate:** GATE-SKEL-02
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-063, N14a-17

## Case and Truth

- **Case:** Rejection fixture, passive part: payload swap leaving compiled assembly inertia unchanged
- **Truth:** Caught by INV-SKEL-06 (invalidation set covers every product differing after full recompile)
- **Negative control:** Incremental compiler missing passive-part payload dependency leaves stale assembly inertia (BD-063, N14a-17)

## Derivation

Exact specification check for `KA-286` (§14.14, `GATE-SKEL-02`): Caught by INV-SKEL-06 (invalidation set covers every product differing after full recompile). Negative control: Incremental compiler missing passive-part payload dependency leaves stale assembly inertia (BD-063, N14a-17).
