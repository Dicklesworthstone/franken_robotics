+++
rows = ["KA-699"]
carrier = "BD-292, BD-347, BD-043"
+++

# KA-699: atelier-camera-revalidate (§28.13, §28.22)

- **Owner gate:** `GATE-ATEL-11` | **Due:** `M3` | **Tier:** `G1` | **Label:** `FACT: planning pilot BD-043 four-state camera revalidation (to be re-run before a gate cites it)`
- **Case:** Revalidation, four-state camera fixture: decisions commit at ticks 2 and 4, packet at tick 1; states: initial, label renamed, delayed to tick 2, delayed to tick 3
- **Truth:** 2, 0, 0, 1 scene-pair evaluations and 1, 0, 0, 1 verdict recomputations, each verdict equal to fresh replay
- **Negative control:** The key without delivery time keeps a stale promotion (BD-292, BD-347)
