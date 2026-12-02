# Frozen Protocol: Plan-Time Pilot Ledger (`PILOT-PT-01..20`, `PILOT-PT-S1..S4`)

- **Bead:** `N38a-10` (§38.5, §0.6, §0.8, §43.3, Appendix H.5, Appendix K.3, K.4)
- **Gate:** `GATE-GAUNT-08` (second clause — plan-time pilots re-run at M0)
- **Schema:** `frob.gauntlet.pilot/1` (`crates/frob-conformance/registry/pilots.toml`)
- **Archive of record:** `SRC-REC-05` (`planning/astra-10x-reproduction.zip`)
  - Cited revision: commit `a635b91`, `241,568` bytes, SHA-256 `0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f`
  - Working-tree revision: commit `47e8e89`, `275,178` bytes, SHA-256 `9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980`

## Statement of Limits

None uses FrankenSim dynamics, contact or a real sensor pipeline. The text of record for all three common limits lives on `SRC-REC-05` in `registries/sources.toml` (`NAB-15`), and is copied verbatim into every appended `[[pilot.result]]` on every plan-time record. Rows `PILOT-PT-01..12`, `PILOT-PT-15`, `PILOT-PT-16`, and `PILOT-PT-S3` additionally carry the fourth limit (`limits_extra`) from the mission-query chapter's plan-time table.

## Reproduction and Status Rules

1. **Cited revision first:** Expected values are compared against the cited archive revision (`a635b91`, SHA-256 `0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f`). A working-tree run (`47e8e89`, SHA-256 `9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980`) is appended as a second result; a record with only a working-tree result stays `not-run` for the cited comparison.
2. **No silent rounding:** `exact` values match only on exact integer/rational/string equality; `printed-digits` match to printed digits; `band` values lie within the inclusive receipt min..max spread; `range` values are contained in the recorded range. A missing expected value never reproduces (`differs`).
3. **Append-only results:** Results are never merged or edited in place. A record is `reproduced` iff every appended result reproduces every expected value (and a cited-revision result is present for archive-backed records); otherwise `differs`, with all values kept.
4. **Single re-run owner:** `append-result` accepts only the record's declared `rerun_owner` (`unexpected-owner` otherwise). Rows `PILOT-PT-19` and `PILOT-PT-20` name `N38a-11` alone; `N00-35` reads their result by receipt hash and appends only to `PILOT-PT-S1` and `PILOT-PT-S2`.
5. **Row 9 timing ceiling:** Recomputed from the re-run's own residual (`composed_full_median / non_solver_residual`), never copied from the recorded `1.4640` (`842.8 / 575.7`).

## Single Recorder for `GATE-GAUNT-08` (Round-4 Review Note 1)

`GATE-GAUNT-08` has one recorder after all plan-time re-run beads (`BD-030`, `BD-041`, `BD-042`, `BD-043`, `N38a-11`, `N00-35`) have appended their results to `crates/frob-conformance/registry/pilots.toml`: the M0 gate-register recording bead (`N38b-23`, invoked through `cargo run -p frob-conformance --example record_gate`) records `GATE-GAUNT-08` from the verified receipt produced by `scripts/e2e/plan_time_pilots.sh` (`target/e2e-logs/plan_time_pilots/<utc>.ndjson`) together with the `pilots fundable --all --json` and `pilots plan-time-report --check-complete --require-all-rerun --json` receipts.
