+++
rows = [
  "KA-900",
  "KA-901",
  "KA-902",
  "KA-903",
  "KA-904",
  "KA-905",
  "KA-906",
  "KA-907",
]
tests = [
  "known_answers_delivery::every_row_bound (N41-KA)",
  "known_answers_delivery::arithmetic_rows_recomputed (N41-KA)",
  "known_answers_delivery::exit_chain_is_cumulative_sizes (N41-KA)",
]
reread = { receipt = "blake3:2a29c80634cbe43066ccf8a8c8ff8a09b3551f51d74e9a91288e12cdbd04c4e9", session = "N41-KA", date = "2026-12-16" }
+++

# Delivery Seed-Graph and Bead Lifecycle Known Answers (KA-900 to KA-907)

- **Allocation block:** `KA-900`–`KA-907` (`N41-KA`, `§45.10`, `§45.11`)
- **Tier / site:** `G0 · host` (determinism class `D0`)
- **Tolerance:** `exact` — **rule 1 of N38b-27: integers, sets and verdicts**
- **Labels:** `FACT plan register tables` (`KA-900`–`KA-906`, seed-graph self-test counts of the 442 seed beads); `DESIGN` (`KA-907`, `N41-17` lifecycle close-reason set and burst rule)
- **Due:** `M0` (`KA-900`–`KA-906`, `N41-16`), `M1` (`KA-907`, `N41-17`)

## Provenance and Counting Rules

- **`KA-900` (§45.10, pinned by `N41-16`, `N41-KA`):** Seed graph size: `442 = 406` tasks `+ 27` epics `+ 9` exit reviews; by milestone `[44, 103, 77, 95, 59, 34, 15, 7, 8]` (sum `442`); `1,091` dependency edges; single root `BD-001`; every dependency points to a lower bead number. Control: `CX-639`.
- **`KA-901` (§45.10, pinned by `N41-16`, `N41-KA`):** Cumulative exit chain `BD-044 -> BD-147 -> BD-224 -> BD-319 -> BD-378 -> BD-412 -> BD-427 -> BD-434 -> BD-442` matching cumulative milestone sums `[44, 147, 224, 319, 378, 412, 427, 434, 442]`; `BD-442` has `441` ancestors. Control: `CX-639`.
- **`KA-902` (§45.10, pinned by `N41-16`, `N41-KA`):** Beads with no consumer other than exit reviews: `44`, by milestone `[3, 1, 0, 5, 10, 5, 12, 1, 7]` (sum `44`). Control: `CX-663`.
- **`KA-903` (§45.10, pinned by `N41-16`, `N41-KA`):** Longest chains: `37` beads with exit reviews (`BD-001` to `BD-442`); `33` without, ending `BD-317 -> BD-428 -> BD-430 -> BD-432 -> BD-433`. Control: `CX-639`.
- **`KA-904` (§45.10, pinned by `N41-16`, `N41-KA`):** Widest beads: `BD-312` and `BD-376`, `24` dependencies each; exit reviews between `2` and `16`. Control: `CX-667` (`N41-16:widest-by-dependents` mutant computing width on reversed edge direction / dependents instead of dependencies).
- **`KA-905` (§45.10, pinned by `N41-16`, `N41-KA`):** Seed gate coverage: `421 = 278` convergence `+ 111` kill `+ 32` admission, each cited by a bead, plus the 5 sibling admission gates and `GATE-GAUNT-01`; `118` beads cite none. Control: `CX-642`.
- **`KA-906` (§45.10, pinned by `N41-16`, `N41-KA`):** Gates that close in parts: `20` table rows covering `32` gate identifiers, each with a bead per part. Control: `CX-642`.
- **`KA-907` (§45.11, pinned by `N41-17` `close_audit_findings_merged` and the six lifecycle types per Round-4 review note slice `M1-3`, `N41-KA`):** Closed set of six close reasons (`pass`, `recorded`, `fallback`, `superseded`, `duplicate`, `withdrawn`); burst rule flags more than 5 closes by one session in 60 s (recorded incident: 87 closes in 12 s with one reason). Control: `CX-641`.
