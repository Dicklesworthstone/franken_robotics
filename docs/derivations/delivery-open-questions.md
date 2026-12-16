+++
rows = [
  "KA-892",
  "KA-893",
  "KA-894",
  "KA-895",
  "KA-896",
  "KA-897",
  "KA-898",
  "KA-899",
]
tests = [
  "known_answers_delivery::every_row_bound (N41-KA)",
  "known_answers_delivery::arithmetic_rows_recomputed (N41-KA)",
  "known_answers_delivery::owner_table_22_rows_32_questions (N41-KA)",
  "open_register_complete::owner_table_questions_resolve (N41-04)",
  "exit_open::check_complete_161_rows (N41-03)",
]
reread = { receipt = "blake3:ef893e80be47c73a10f2549f5c61e84185c7f23ec0845161282cef5504af0545", session = "N41-KA", date = "2026-12-16" }
+++

# Delivery Open-Question Register Known Answers (KA-892 to KA-899)

- **Allocation block:** `KA-892`–`KA-899` (`N41-KA`, `§42.1`–`§42.4`)
- **Source registry:** `registries/open.toml` (`blake3:ef893e80be47c73a10f2549f5c61e84185c7f23ec0845161282cef5504af0545`)
- **Tier / site:** `G0 · host` (determinism class `D0`)
- **Tolerance:** `exact` — **rule 1 of N38b-27: integers, sets and verdicts**
- **Labels:** `FACT plan register tables` (`KA-892`–`KA-897`, re-counted by the pinning test); `DESIGN` (`KA-898`, `KA-899`)
- **Due:** `M0` (`KA-892`–`KA-897`, `KA-899`), `M2` (`KA-898`, blocking-default part in `N41-15`; naming check at `M0` in `N40-35`)

## Provenance and Counting Rules

- **`KA-892` (§42.3, pinned by `N41-03`, `N41-KA`):** 161 open questions = `147 + 14`; `147 = 141` subsystem + `6` program (`OPEN-PROG-1..5` + `OPEN-GAUNT-1`); `14` adopted (`OPEN-GAUNT-2..8`, `OPEN-TENFOLD-3..9`); `OPEN-TENFOLD-1` and `OPEN-TENFOLD-2` are aliases of `OPEN-PROG-2`. Control: `X41-21`.
- **`KA-893` (§42.3, pinned by `N41-OPEN1`–`N41-OPEN8`, `N41-KA`):** 26 subsystem counts summing to 141 (`Lemma 6, Marrow 3, Skeleton 4, Sinew 4, Kinesis 6, Phylum 5, Traction 5, Habitat 8, Sensorium 5, Spark 6, Reflex/gaits/shields 8, Cortex 6, Arena 5, Augur 11, Nemesis 5, Autopsy 4, Atelier 6, Chronicle 5, Ground 5, Foundry 6, Tether 5, suite consumption 6, workspace 5, numerics 4, performance 4, safety 4`), plus 6 program = 147; eight register parts sum `17 + 16 + 19 + 19 + 20 + 27 + 23 + 20 = 161`. Control: `X41-21`.
- **`KA-894` (§42.3, pinned by `N41-03`, `N41-14`, `N41-KA`):** Four closed/decided rows: `OPEN-SKEL-1` (closed by `ADR-SKEL-02`), `OPEN-AUGUR-6` (settled by `ADR-WS-02`), `OPEN-SUITE-2` and `OPEN-TETHER-1` (decided by owner on 2026-11-22). Control: `X41-21`.
- **`KA-895` (§42.3, pinned by `N41-03`, `N41-KA`):** Four defaults confirmed by the gate register: `OPEN-NUM-3` (cell side 8 m, offset in `[−4, 4)` m), `OPEN-PERF-1` (tolerance 0.67; `KILL-PARITY` below 0.33), `OPEN-REFLEX-2` (pair 0.7 and 0.5), `OPEN-ATEL-4` (two verbs, one engine). Control: `X41-20`.
- **`KA-896` (§42.2, pinned by `known_answers_delivery::owner_table_22_rows_32_questions` and `N41-04`'s `crates/frob-conformance/tests/open_register_complete.rs::owner_table_questions_resolve` per Round-4 review note slice `F-U41`):** 22 owner-table rows naming 32 questions: 17 single rows + 5 grouped rows of `2, 3, 4, 2, 4` (`17 + 2 + 3 + 4 + 2 + 4 = 32`); 1 recorded decision (`OPEN-SUITE-2`); all 32 resolve to `owner-decision` beads (`15` in unit U41 packets + `17` in chapter units = `32`). Control: `X41-19`.
- **`KA-897` (§42.2, pinned by `N41-03`, `N41-KA`):** Six questions that matter most in due order: `OPEN-SPARK-1` and `OPEN-SPARK-2` at `M0`; `OPEN-PROG-4` at `M1`; `OPEN-PROG-2` at `M2`; `OPEN-CORTEX-1` at `M3`; `OPEN-PROG-1` before `M7` pins freeze. Control: `X41-19`.
- **`KA-898` (§42.4, pinned by `N41-03`, `N40-35`, `N41-15`, `N41-KA`):** All-defaults product: seven limits; exits `M0`–`M5` and `M7` reachable; `OPEN-TENFOLD-4` can hold `M3` until strata fitting the default class are recorded and the rest carry `not run` with reason. Control: `X41-24`.
- **`KA-899` (§42.1, pinned by `N41-03`, `N41-KA`):** Asked-at rule: one milestone before deadline (`Mn` -> `M(n-1)`), with `M0` deadline asked at `M0`. Control: `X41-19`.
