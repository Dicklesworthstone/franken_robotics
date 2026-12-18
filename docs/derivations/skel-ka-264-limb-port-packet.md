+++
rows = ["KA-264"]
carrier = "N14a-22, N14a-23"
+++

# Skeleton Known Answer `KA-264` (`skel-ka-264-limb-port-packet`)

- **Section:** §14.6
- **Owner gate:** GATE-SKEL-06
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** N14a-22, N14a-23

## Case and Truth

- **Case:** Limb port packet eliminating joint axis s from articulated inertia I (fixture I = I_6, s = e_1)
- **Truth:** I - I*s*(s^T*I*s)^-1*s^T*I = diag(0, 1, 1, 1, 1, 1): symmetric PSD, 27 scalars (21 inertia + 6 bias, 108 bytes f32)
- **Negative control:** Port packet typed as positive definite or inverted at the port fails singular-axis elimination (N14a-22, N14a-23)

## Derivation

Exact specification check for `KA-264` (§14.6, `GATE-SKEL-06`): I - I*s*(s^T*I*s)^-1*s^T*I = diag(0, 1, 1, 1, 1, 1): symmetric PSD, 27 scalars (21 inertia + 6 bias, 108 bytes f32). Negative control: Port packet typed as positive definite or inverted at the port fails singular-axis elimination (N14a-22, N14a-23).
