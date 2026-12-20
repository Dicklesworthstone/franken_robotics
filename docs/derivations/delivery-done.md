+++
rows = [
  "KA-915",
  "KA-916",
  "KA-917",
  "KA-918",
  "KA-919",
  "KA-920",
  "KA-921",
]
tests = [
  "known_answers_delivery::every_row_bound (N41-KA)",
  "known_answers_delivery::ws07_and_ws08_agree_with_gate_register (N41-KA)",
]
reread = { receipt = "blake3:2a29c80634cbe43066ccf8a8c8ff8a09b3551f51d74e9a91288e12cdbd04c4e9", session = "N41-KA", date = "2026-12-16" }
+++

# Definition of Done and Release Rubric Known Answers (KA-915 to KA-921)

- **Allocation block:** `KA-915`–`KA-921` (`N41-KA`, `§47.1`–`§47.4`, `§45.12`)
- **Owner gate:** `GATE-WS-08` (`KA-920`, checked against `registries/gates.toml` `blake3:2a29c80634cbe43066ccf8a8c8ff8a09b3551f51d74e9a91288e12cdbd04c4e9`)
- **Tier / site:** `G0 · host` (determinism class `D0`)
- **Tolerance:** `exact` — **rule 1 of N38b-27: integers, sets and verdicts**
- **Labels:** `FACT plan register tables` (`KA-915`–`KA-917`); `DESIGN` (`KA-918`–`KA-921`)
- **Due:** `M1` (`N41-26`–`N41-30`)

## Provenance and Counting Rules

- **`KA-915` (§47.1, pinned by `N41-26`, `N41-KA`):** Definition of done: `16` clauses; three things explicitly not required (no Moonshot item; no particular speedup ratio; no calibration against hardware). Controls: `CX-652`, `CX-660`.
- **`KA-916` (§47.2, pinned by `N41-27`, `N41-KA`):** Rules for any release: `9` rules; "implemented" is `8` conditions per capability; a demo's commands finish in under `60 s` on the CPU tier. Controls: `CX-654`–`CX-657`.
- **`KA-917` (§47.3, pinned by `N41-28`, `N41-KA`):** Release rubric: `9` cumulative rows (`M0` to `M8`); a withdrawn capability stays visible as `withdrawn` with its ADR. Controls: `CX-658`, `CX-659`.
- **`KA-918` (§47.4, pinned by `N41-29`, `N41-KA`):** Four kinds of evidence in order: (1) authorable at once (from `M0`), (2) pinned external comparison (from the `M0` phase ledger), (3) operator or dataset (when the import lane has an admitted dataset), (4) native device (when that device ran it, with no fallback on any claimed stage). Controls: `CX-616`, `CX-617`.
- **`KA-919` (§47.4, pinned by `N41-29`, `N41-KA`):** Four complete dispositions beside `settled`: `tied`, `infeasible`, `incomparable`, `inconclusive`. Control: `CX-619`.
- **`KA-920` (§47.4, §45.12, `GATE-WS-08`, pinned by `N41-29`, `N41-30`, `N41-KA`):** Four planted release-manifest cells, each rejected; the corrected manifest passes; recorded at `M1` and re-run at every release (`recurring = true`). Agrees with `GATE-WS-08` in `registries/gates.toml`. Controls: `CX-616`–`CX-619`.
- **`KA-921` (§47.1, §47.3, pinned by `N41-26`, `N41-28`, `N41-KA`):** Wording thresholds repeated by the done clauses: "ten-fold" only where the decision rule confirms it; ratio between `3` and `10` described by its value; under `3` by what a reader can audit; referee coverage under `80%` names an adjudicator. Control: `CX-652`.
