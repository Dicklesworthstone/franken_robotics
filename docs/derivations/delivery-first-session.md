+++
rows = ["KA-908", "KA-909", "KA-910", "KA-911"]
tests = [
  "known_answers_delivery::every_row_bound (N41-KA)",
  "known_answers_delivery::arithmetic_rows_recomputed (N41-KA)",
]
reread = { receipt = "blake3:2a29c80634cbe43066ccf8a8c8ff8a09b3551f51d74e9a91288e12cdbd04c4e9", session = "N41-KA", date = "2026-12-16" }
+++

# Delivery First Implementation Session Known Answers (KA-908 to KA-911)

- **Allocation block:** `KA-908`–`KA-911` (`N41-KA`, `§46`)
- **Tier / site:** `G0 · host` (determinism class `D0`)
- **Tolerance:** `exact` — **rule 1 of N38b-27: integers, sets and verdicts**
- **Labels:** `FACT plan register tables` (`KA-908`), `DESIGN` (`KA-909`, `KA-910`), `FACT external published benchmark` (`KA-911`, published context ~410 s / ~45 s compilation; re-read at pinned source before any gate cites it, never a value to reproduce)
- **Due:** `M0`

## Provenance and Counting Rules

- **`KA-908` (§46, pinned by `N41-18`–`N41-25`, `N41-KA`):** Eight ordered steps (1–5 and 8 carried; 6 and 7 new); six rows of "what each observation decides" over seven observations; ends with four measurements, two sets of exact known answers with a control caught, and a two-second rollout. Control: `CX-647`.
- **`KA-909` (§46, pinned by `N41-18`, `N41-KA`):** Default machine envelope: `16 GiB` RAM, `8` cores, `1` hour wall time (`3,600 s`), `1` device; every Cargo build runs through the offload shim (`rch`). Control: `CX-646`.
- **`KA-910` (§46, pinned by `N41-21`, `N41-22`, `N41-KA`):** Kernel steps: `10^6` quaternions through a twenty-line Cayley step, bit-for-bit against a Rust loop on Metal and both CUDA cards; square-root comparison over all `2^32` inputs (same sweep clause as `KA-540` in `§21.24`, kept as its own first-session fixture). Control: `CX-664`.
- **`KA-911` (§46, pinned by `N41-23`, `N41-KA`):** Incumbent step: four phases on one RTX 4090; disclosure block of six fields (`revision`, `driver`, `card`, `host load`, `cache warmth`, `repetition count`); published context ~410 s to threshold, ~45 s compilation (published FACT, not a target to reproduce). Control: `CX-651`.
