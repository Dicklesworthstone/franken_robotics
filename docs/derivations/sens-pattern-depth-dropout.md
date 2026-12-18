+++
[[row]]
id = "KA-485"
carrier = "N20a-23, N20a-02"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::pattern_depth_mask_reasons"]
+++

# KA-485: Pattern-projecting depth camera dropout

- **Section:** §20.6, §20.21
- **Owner gate:** `GATE-SENS-07`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-23, N20a-02
- **Stated truth:** A pixel is valid only if the projector ray and the camera ray reach the same diffuse point with contrast above ambient; it drops out on glass, mirrors and polished metal, absorbers, floors lit above the pattern's irradiance, beyond range, at grazing incidence and in the projector shadow, each with its own mask reason; a masked value never appears as a number (INV-SENS-05)
- **Negative control:** (set: N20a-23) the single-coin mutant and the camera-ray-only mutant (plan-time: none stated)

## Derivation

Every dropout cause emits its distinct mask reason and never leaks a finite numeric depth (`INV-SENS-05`, `GATE-SENS-07`). Control (set: `N20a-23`): the single-coin dropout mutant and the camera-ray-only mutant (missing projector occlusion shadow).
