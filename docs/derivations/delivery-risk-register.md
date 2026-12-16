+++
rows = ["KA-884", "KA-885", "KA-886", "KA-887", "KA-888"]
tests = [
  "known_answers_delivery::every_row_bound (N41-KA)",
  "known_answers_delivery::arithmetic_rows_recomputed (N41-KA)",
  "exit_risks::plan_severity_tally_exact (N41-01)",
  "exit_risks::plan_first_readable_exact (N41-01)",
]
reread = { receipt = "blake3:39abd91c2e6661efaf481c6553b94dea7dea09fb2ecaa517a2149d05ee8dd289", session = "N41-KA", date = "2026-12-16" }
+++

# Delivery Risk Register Known Answers (KA-884 to KA-888)

- **Allocation block:** `KA-884`–`KA-888` (`N41-KA`, `§41.3`, `§41.4`, `§41.5`)
- **Source registry:** `registries/risks.toml` (`blake3:39abd91c2e6661efaf481c6553b94dea7dea09fb2ecaa517a2149d05ee8dd289`)
- **Tier / site:** `G0 · host` (determinism class `D0`)
- **Tolerance:** `exact` — **rule 1 of N38b-27: integers, sets and verdicts**
- **Labels:** `FACT plan register tables` (`KA-884`–`KA-887`, re-counted by the pinning test); `DESIGN` (`KA-888`)
- **Due:** `M0` (`KA-884`, `KA-885`, `KA-886`, `KA-888`), `M5` (`KA-887`, `N41-37` full plant sweep)

## Provenance and Counting Rules

- **`KA-884` (§41.3, §41.5, pinned by `N41-01`, `N41-KA`):** 59 contiguous risk rows with no gap (`RISK-01` to `RISK-55` printed, `RISK-56` to `RISK-59` late). Control: `X41-13`.
- **`KA-885` (§41.3, §41.5, pinned by `N41-01`, `N41-RISK1`–`N41-RISK4`, `N41-KA`):** Severity tally `28 High, 29 Medium, 2 Low` (`28 + 29 + 2 = 59`): printed rows `25 High, 28 Medium, 2 Low`, late rows `3 High, 1 Medium`; by register part `7/6/2`, `10/5/0`, `4/11/0`, `7/7/0`. Control: `X41-52` (`N41-01:severity-tally-printed-rows-only` mutant tallying printed rows only as `25/28/2` and dropping the four late rows).
- **`KA-886` (§41.3, §41.4, pinned by `N41-01`, `N41-04`, `N41-KA`):** First-readable counts by exit: `M0: 21`, `M1: 9`, `M2: 11`, `M3: 15`, `M4: 1`, `M5: 2`, `M6..M8: 0` (`21 + 9 + 11 + 15 + 1 + 2 = 59`); cumulative reviewed at `M0`, `M2`, `M3` = `21`, `41`, `56`. Control: `X41-12`.
- **`KA-887` (§41.3, §41.4, pinned by `N41-32`–`N41-37`, `N41-KA`):** Primary plants runnable per exit: `M0: 20`, `M1: 30`, `M2: 39`, `M3: 54`, `M4: 57`, `M5: 59`; further observations due `1, 5, 3, 1` at `M1..M4` (`1 + 5 + 3 + 1 = 10`); full sweep fires `59 + 10 = 69`. Controls: `X41-15`, `X41-17`.
- **`KA-888` (§41.3, §41.4, pinned by `N41-01`, `N41-KA`):** Exactly three admissible outcomes of a fired risk signal: a kill gate decided, an ADR changing a mechanism or scope, or a written reason why neither applies. Control: `X41-11`.
