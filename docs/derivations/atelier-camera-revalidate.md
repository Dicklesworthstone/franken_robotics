+++
rows = ["KA-699"]
pilot = "PILOT-PT-11"
carrier = "BD-292, BD-347, BD-043"
+++

# KA-699: atelier-camera-revalidate (§28.13, §28.22)

- **Owner gate:** `GATE-ATEL-11` | **Due:** `M3` | **Tier:** `G1` | **Label:** `FACT: planning pilot BD-043 four-state camera revalidation (to be re-run before a gate cites it)`
- **Case:** Revalidation, four-state camera fixture: decisions commit at ticks 2 and 4, packet at tick 1; states: initial, label renamed, delayed to tick 2, delayed to tick 3
- **Truth:** 2, 0, 0, 1 scene-pair evaluations and 1, 0, 0, 1 verdict recomputations, each verdict equal to fresh replay
- **Negative control:** The key without delivery time keeps a stale promotion (BD-292, BD-347)

BD-043 records the totals in `PILOT-PT-11`. The per-edit counts are in
`information/reuse_check.txt` in the [reproduction archive](../../planning/astra-10x-reproduction.zip),
`sha256:868d30b7ca83d1612e8280db8a8f25eb7ef0bf8b3192e9032f1ce27ef53c7f27`.
Both implementations do two pair evaluations and one reduction initially.
Renaming the packet and delaying delivery to tick 2 each reuse both decisions.
Moving delivery to tick 3 invalidates the tick 2 decision alone and flips the verdict.
