+++
[[row]]
id = "KA-395"
carrier = "BD-085"
pending = "BD-085"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-085)"]
+++

# Ring on an Inclined Cone (KA-395)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-01` | **Due:** `M1`
- **Tier / sites:** `G1` · `referee, strict, lockstep`
- **Carriers:** `BD-085`

## Derivation

An axisymmetric ring on a circular friction cone of angle $\alpha$ and coefficient $\mu = 0.4$ stays at $\tan\alpha = 0.38 < \mu$ and slides at $\tan\alpha = 0.42 > \mu$ regardless of azimuth.
TARGET tolerance (set: BD-085, GATE-TRAC-01): exact stay/slide verdict at $\tan\alpha \in \{0.38, 0.42\}$.
Owner-set negative control (N18b-32): a four-facet pyramid cone gives diagonal friction $\sqrt{2}\mu = 0.566 > 0.42$, wrongly holding the ring at $\tan\alpha = 0.42$.
