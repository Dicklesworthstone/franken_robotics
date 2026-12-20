+++
rows = ["KA-566"]
tests = ["frob-conformance::cx_reflex::cx_242_skill_refinement_universal_successors"]
pending = "N22b-04"
carrier = "N22b-04, N22b-05, BD-336"
+++

# Reflex Known Answer `KA-566` (`reflex-ka-566-skill-refinement`)

- **Section:** §22.10, §22.16
- **Owner gate:** GATE-REFLEX-08
- **Tier / sites:** `G1` · host
- **Due:** `M4`
- **Carrying beads:** N22b-04, N22b-05, BD-336

## Case and Truth

- **Case:** Skill refinement: concrete target successors {stable, fall} against abstract transition whose sole successor is {stable}
- **Truth:** Refused (FROB-REF-444) naming uncovered successor fall
- **Negative control:** Mutation selecting only the stable branch must be refused with FROB-REF-444 (N22b-04, N22b-05, BD-336)

## Derivation

Concrete target successor set $\{\text{stable}, \text{fall}\}$ is not contained in abstract successor set $\{\text{stable}\}$; refinement fails closed with `FROB-REF-444` naming `fall`.
