+++
[[row]]
id = "KA-495"
carrier = "BD-242, N20b-05"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::pose_graph_complete_residual"]
+++

# KA-495: Pose graph with scalar offsets, unit weights and one edge biased by beta

- **Section:** §20.14, §20.20
- **Owner gate:** `GATE-SENS-11`
- **Tier / sites:** `G1` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-242, N20b-05
- **Stated truth:** Three sensors, three edges: residual beta/3 on every edge. Four sensors, six edges: beta/2 on the bad edge, beta/4 on the four edges that share a node with it, zero on the opposite edge
- **Negative control:** The Euclidean projector with anisotropic weights

## Derivation

For the complete graph `K_n` with unit weights and incidence matrix `B`, the range-space projector onto `im(B)` is `P = (1/n) * B * B^T` and orthogonal residual projector is `P_perp = I - (1/n) * B * B^T`. A bias `beta` on one edge `(u, v)` produces residual `beta * (1 - 2/n)` on `(u, v)`, `+-beta/n` on the `2(n-2)` incident edges, and `0` on all disjoint edges. For `n = 3`: `1 - 2/3 = 1/3` and `1/3` on all three edges. For `n = 4`: `1 - 2/4 = 1/2` on the biased edge, `1/4` on the 4 adjacent edges, `0` on the opposite edge. Tolerance (set: `N20b-05`): exact in rational arithmetic, `10^-12` in `f64` (`GATE-SENS-11`). Control: applying the Euclidean projector under anisotropic weights fails.
