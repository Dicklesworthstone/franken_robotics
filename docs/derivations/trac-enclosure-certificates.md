+++
[[row]]
id = "KA-411"
carrier = "N18a-03, BD-233"
pending = "N18a-03"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18a-03, BD-233)"]
+++

# Enclosure Certificate Soundness on 10⁴ Pairs (KA-411)

- **Section:** `§18.3, §18.17 (GATE-TRAC-07)` | **Owner gate:** `GATE-TRAC-07` | **Due:** `M3`
- **Tier / sites:** `G1` · `host, auditor`
- **Carriers:** `N18a-03, BD-233`

## Derivation

Across $10^4$ generated shape pairs with known ground truth, certified interval/enclosure queries produce zero false `clear` and zero false `penetrates`, and every certificate passes offline auditor verification (`exact` counts, `GATE-TRAC-07`).
Owner-set negative control (N18a-03): swapping inner and outer enclosures or using an `f32` boundary sign check causes unsound verdicts.
