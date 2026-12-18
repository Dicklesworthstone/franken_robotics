+++
[[row]]
id = "KA-483"
carrier = "N20a-21"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::glass_pane_fresnel_return"]
+++

# KA-483: Glass pane

- **Section:** §20.6, §20.20
- **Owner gate:** `GATE-SENS-07`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-21
- **Stated truth:** R(theta) = r0 + (1 - r0)*(1 - cos theta)^5; a direct return only within the card's acceptance angle of normal incidence; otherwise the surface behind, or the mirror direction, whichever return is stronger
- **Negative control:** Treating glass as diffuse

## Derivation

Schlick Fresnel reflectance `R(theta) = r0 + (1 - r0) * (1 - cos theta)^5`. Tolerance (set: `N20a-21`, Round-4 Note #2): each reported range within 1 mm plus the ray kernel's bound; echo count, echo order and mask reasons exact (`GATE-SENS-07`). Control: treating `glass` as `diffuse` reports direct surface hits outside the normal-incidence acceptance cone.
