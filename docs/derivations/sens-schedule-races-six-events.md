+++
[[row]]
id = "KA-478"
carrier = "N20a-09, N20a-10"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::schedule_race_equivalence_classes"]
+++

# KA-478: Schedule races: six events with three independent conflicting pairs

- **Section:** §20.4.7
- **Owner gate:** `GATE-SENS-04`
- **Tier / sites:** `G3` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-09, N20a-10
- **Stated truth:** 720 orderings fall in 2^3 = 8 equivalence classes; one representative per class is replayed and digests are compared
- **Negative control:** One planted stale read and one planted watchdog-against-latch race must both be found (KILL-SCHED)

## Derivation

Six events admit `6! = 720` total linearizations. With three independent conflicting pairs, each pair has 2 relative orders while commuting events collapse, yielding `2^3 = 8` Mazurkiewicz trace equivalence classes (`720 / 8 = 90` orderings per class). Control: one planted stale-read race and one planted watchdog-vs-latch race must both be detected (`KILL-SCHED`).
