+++
[[row]]
id = "KA-491"
carrier = "N20a-40"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::sequential_reads_deadline"]
+++

# KA-491: Sequential reads (each right with probability 3/4) under a deadline

- **Section:** §20.12, §20.20
- **Owner gate:** `GATE-SENS-09`
- **Tier / sites:** `G1` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-40
- **Stated truth:** No read: 1/2. A rule that stops when one class leads by two reads is right 90% of the time with 3.2 reads on average; it is still undecided after six reads with probability 27/512; forcing a guess then yields 225/256, below 90%
- **Negative control:** none stated

## Derivation

Each pair of reads resolves correctly with probability `p^2 = 9/16`, incorrectly with `q^2 = 1/16`, and ties with `2pq = 6/16 = 3/8`. Conditioning on resolution gives accuracy `(9/16) / (10/16) = 9/10 = 90%` and expected reads `2 / (1 - 3/8) = 16/5 = 3.2`. After 3 pairs (6 reads), undecided probability is `(3/8)^3 = 27/512`. Forcing a fair guess on undecided ties gives total accuracy `(9/10)*(1 - 27/512) + (1/2)*(27/512) = (9/10)*(485/512) + 27/1024 = (873 + 27)/1024 = 900/1024 = 225/256 = 0.87890625 < 9/10`. Control remains `none stated` (open obligation for `N38b-32`).
