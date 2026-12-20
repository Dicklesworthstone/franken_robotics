+++
rows = ["KA-571"]
tests = ["frob-conformance::compendium_d7::d7_shield_breakpoints_fixture", "frob-conformance::compendium_d7::d7_project_then_clip_is_wrong"]
pending = "N22b-22"
carrier = "N22b-22, N22b-32, BD-338"
+++

# Reflex Known Answer `KA-571` (`reflex-ka-571-shield-projection`)

- **Section:** §22.12, §22.16
- **Owner gate:** GATE-SHIELD-02
- **Tier / sites:** `G1` · host
- **Due:** `M4`
- **Carrying beads:** N22b-22, N22b-32, BD-338

## Case and Truth

- **Case:** Shield projection: R = I, u_pi = (1, 0), box [0, 1]^2, constraint u_1 + u_2 >= 1.5
- **Truth:** Breakpoint solution lambda = 0.5, u = (1, 0.5)
- **Negative control:** Unboxed closed form gives (1.25, 0.25) outside box; clipping gives (1, 0.25) violating u_1 + u_2 >= 1.5 (N22b-22, N22b-32, BD-338)

## Derivation

Projecting $u_\pi = (1, 0)$ onto $[0, 1]^2 \cap \{u_1 + u_2 \ge 3/2\}$: KKT multiplier $\lambda = 1/2$ gives $u = \text{clip}((1, 0) + (1/2, 1/2), [0, 1]^2) = (1, 1/2)$ with $u_1 + u_2 = 3/2$. Unboxed projection gives $(5/4, 1/4) \notin [0, 1]^2$, and post-clipping gives $(1, 1/4)$ with $u_1 + u_2 = 5/4 < 3/2$.
