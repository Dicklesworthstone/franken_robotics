+++
rows = [
  "KA-850",
  "KA-851",
  "KA-852",
  "KA-853",
  "KA-854",
  "KA-855",
  "KA-856",
  "KA-857",
  "KA-858",
  "KA-859",
  "KA-860",
  "KA-861",
  "KA-862",
  "KA-863",
  "KA-864",
  "KA-865",
  "KA-866",
  "KA-867",
  "KA-868",
  "KA-869",
  "KA-870",
  "KA-871",
  "KA-872",
  "KA-873",
  "KA-874",
  "KA-875",
  "KA-876",
  "KA-877",
  "KA-878",
  "KA-879",
  "KA-880",
  "KA-881",
]
tests = [
  "register_known_answers::all_rows_pinned (N40-KA)",
  "register_known_answers::all_controls_bite (N40-KA)",
  "register_known_answers::ids_append_only (N40-KA)",
  "register_known_answers::due_counts (N40-KA)",
  "register_known_answers::block_and_tags (N40-KA)",
  "register_known_answers::sum_279 (N40-KA)",
  "register_known_answers::claims_sum_279 (N40-KA)",
  "register_known_answers::kills_sum_112 (N40-KA)",
  "register_known_answers::load_sums (N40-KA)",
  "register_known_answers::late_sums (N40-KA)",
  "register_known_answers::total_550 (N40-KA)",
  "register_known_answers::weeks_33_7_10_5 (N40-KA)",
  "register_known_answers::reread_and_introduced (N40-KA)",
  "register_known_answers::scope_kinds_eleven (N40-KA)",
]
reread = { receipt = "blake3:2a29c80634cbe43066ccf8a8c8ff8a09b3551f51d74e9a91288e12cdbd04c4e9", session = "N40-KA", date = "2026-12-16" }
+++

# Gate Register and Milestone Layer Known Answers (KA-850 to KA-881)

- **Owner gate:** `GATE-GAUNT-10` (with `GATE-GAUNT-02` for known-answer accounting)
- **Allocation block:** `KA-850` through `KA-881` (count 32, owner `N40-KA`, section `§40, §42.4, §43` in `crates/frob-conformance/registry/allocations.toml`)
- **Tier / site:** `G0 · host` (tests of the verification program itself; determinism class `D0`)
- **Tolerance:** `exact` across all 32 rows — **rule 1 of N38b-27: integers, sets and verdicts**
- **Labels:** `DESIGN` for closed sets and planning arithmetic (`KA-850`–`KA-853`, `KA-859`, `KA-863`, `KA-865`, `KA-873`, `KA-881`); `FACT plan register tables` for mechanical counts over the compiled plan register and milestone tables (verified against `registries/gates.toml` digest `blake3:2a29c80634cbe43066ccf8a8c8ff8a09b3551f51d74e9a91288e12cdbd04c4e9`)
- **Due schedule:** 23 rows at `M0` (`KA-850`–`KA-867`, `KA-871`, `KA-877`–`KA-879`, `KA-881`), 6 rows at `M1` (`KA-870`, `KA-872`–`KA-876`), 2 rows at `M2` (`KA-868`–`KA-869`), 1 row at `M4` (`KA-880`).

## Counting Rules and Table Provenance

Every count below is derived mechanically from the plan v1.0 tables in `§40`, `§42.4`, and `§43`, reconciled with the polishing round-4 review notes of slice `F-U40` and verified against the committed registries (`registries/gates.toml`, `registries/milestones.toml`, `crates/frob-conformance/registry/bets.toml`, `crates/frob-conformance/registry/resolved_discrepancies.toml`, and `crates/frob-conformance/src/register/ledger/`).

### 1. Schema Sets and Refusal Rules (`KA-850` to `KA-853`, `§40.1`, `N40-01`)

- **`KA-850` (DESIGN, M0):** Closed set of seven statuses of a gate part (`frob_conformance::register::row::Status`): `not-run`, `pass`, `fail`, `killed`, `blocked`, `no-claim`, `superseded`.
- **`KA-851` (DESIGN, M0):** Closed set of seven claim kinds (`frob_conformance::register::row::Claim`): Proof, Known answer, Parity, Fidelity, Design comparison, Reality, Performance; each gate declares exactly one claim kind.
- **`KA-852` (DESIGN, M0):** Four recurring gates of the compiled register (`§40.1`): `GATE-GROUND-01`, `GATE-SAFE-01`, `GATE-GAUNT-01`, `GATE-TENFOLD-09`.
- **`KA-853` (DESIGN, M0):** Ten write-time refusal reasons (`frob_conformance::register::write`): pass without control, control not caught, self-certified, evidence unresolved, target as measurement, claim not one of seven, no-claim on a non-reality gate, blocked without question, killed without decision, duplicate or reused identifier.

### 2. Compiled Register Table Counts (`KA-854` to `KA-858`, `§40.2`–`§40.4`, `N40-02`)

- **`KA-854` (FACT, M0):** Row counts per compiled register table:
  - Admission: 32; Sibling admission: 5 (total admission = `32 + 5 = 37`).
  - Compiled convergence tables (24 tables): Lemma 7, Marrow 5, Skeleton 8, Sinew 9, Kinesis and fidelity 15, Phylum 8, Traction 10, Habitat 14, Sensorium 14, Spark/numerics/performance 23, Reflex/gaits/shields 17, Cortex 17, Arena and qualification 12, Augur 24, Nemesis 8, Autopsy 8, Atelier 16, Chronicle 13, Ground 10, Foundry 12, Tether 14, Safety 10, Workspace 4, Gauntlet 1.
  - Exact sum: `7 + 5 + 8 + 9 + 15 + 8 + 10 + 14 + 14 + 23 + 17 + 17 + 12 + 24 + 8 + 8 + 16 + 13 + 10 + 12 + 14 + 10 + 4 + 1 = 279` convergence rows.
  - Ten-fold program rows: 13 (plus 1 schedule program row `GATE-PROG-SCHEDULE` in the program totals).
- **`KA-855` (FACT, M0):** Claim distribution across the 279 compiled convergence rows: Known answer 197, Design comparison 34, Performance 16, Fidelity 13, Parity 10, Proof 7, Reality 2 (`197 + 34 + 16 + 13 + 10 + 7 + 2 = 279`).
- **`KA-856` (FACT, M0):** Multi-exit rows (reconciled with round-4 review note slice `F-U40`): 40 convergence rows with parts at more than one exit (the 35 printed in the compiled tables plus the five rows of `N40-02` step 5: `GATE-MARROW-01` M0/M1, `GATE-HAB-01` and `GATE-HAB-13` M2/M3, `GATE-ARENA-01` M2/M3/M4, and `GATE-LEMMA-03` M1/M2/M3/M4/M5/M8) and 3 admission rows (`INT-FSIM-07`, `INT-FMCP-01`, `INT-FDGR-01`).
- **`KA-857` (FACT, M0):** Five sibling admission gates that never block any milestone exit: `INT-FTUI-01`, `INT-F3D-01`, `INT-FDGR-01`, `INT-FJAX-01`, `INT-FTX-01`.
- **`KA-858` (FACT, M0):** Reserved identifier `INT-FSIM-12` is unused; any register row carrying `INT-FSIM-12` is refused by the loader.

### 3. Kill Modes, Load Tables, and Recurring Schedules (`KA-859` to `KA-862`, `§40.3`–`§40.4`, `N40-03`, `N40-04`)

- **`KA-859` (DESIGN, M0):** Four kill-row evaluation modes (`exit`, `pilot-before-funding`, `standing`, `rolling`), four decision outcomes (`not-fired`, `fired`, `not-reached`, `deferred`), and six standing or rolling kill rows across the compiled register and ten-fold test: `KILL-FSIM` (M0, then rolling), `KILL-MCP` (M0, re-read at M1), `KILL-AUGUR-FALSECERT` (from M1), `KILL-AUGUR-REUSE` (from M3), `KILL-TENFOLD-CERT` and `KILL-TENFOLD-LEAK` (from M3).
- **`KA-860` (FACT, M0):** Parts due per exit across compiled tables `M0..M8` (reconciled with round-4 review note slice `F-U40`):
  - Admission: `[23, 4, 2, 6, 0, 4, 2, 0, 0]`, sum = `41`.
  - Convergence: `[11, 60, 81, 81, 51, 26, 7, 0, 8]`, sum = `325` (the printed plan load table shows `[11, 59, 80, 77, 49, 25, 7, 0, 7]`, sum = `315`; the ten later parts of `N40-02` step 5 add `+1` at M1, `+1` at M2, `+4` at M3, `+2` at M4, `+1` at M5, `+1` at M8).
  - Kill decisions: `[2, 4, 14, 28, 30, 18, 9, 0, 8]`, sum = `113`.
- **`KA-861` (FACT, M0):** Compiled kill-decision sum is `113` across `112` compiled kill gates (`13 + 35 + 45 + 19 = 112`; `KILL-MCP` is decided at M0 and re-read at M1, contributing the 113th decision point).
- **`KA-862` (FACT, M0):** Due milestone sets of the four compiled recurring gates: `GATE-GROUND-01` and `GATE-SAFE-01` at `M1..M8`; `GATE-GAUNT-01` at `M0..M8`; `GATE-TENFOLD-09` at `M1..M8`.

### 4. Exit Protocol, Milestones, Planning Arithmetic, and Firewalls (`KA-863` to `KA-869`, `§40.6`, `§43.1`–`§43.2`, `N40-05`–`N40-08`)

- **`KA-863` (DESIGN, M0):** Exit protocol cardinality (`§43.1`): 5 requirements, 12 steps, 6 dispositions, at most 4 active Moonshot items.
- **`KA-864` (FACT, M0):** Nine milestone rows (`M0..M8` in `registries/milestones.toml`) with critical-path flags (`M0, M1, M2, M3, M4, M7` on critical path; `M5, M6, M8` off critical path) and dependency graph where `M7` depends on `M4` and on neither `M5` nor `M6`.
- **`KA-865` (DESIGN, M0):** Planning arithmetic on critical path `M0, M1, M2, M3, M4, M7`: `2 + 5 + 6 + 6 + 8 + 6 = 33` weeks; `M0 + M1 = 2 + 5 = 7` weeks; schedule gate threshold `3/2 * 7 = 21/2 = 10.5` weeks.
- **`KA-866` (FACT, M0):** Nine dependency-firewall rows (`M0..M8`), each specifying `needs`, `uses-if-admitted`, and `if-missing` (`N40-07`).
- **`KA-867` (FACT, M0):** Admission parts first needed per exit `M0..M8`: `[23, 4, 2, 6, 0, 4, 2, 0, 0]` (sum = `41`), matching `KA-860` and `N40-07`.
- **`KA-868` (FACT, M2):** Four shared-fixture groups of sizes `6, 3, 2, 2` (`N40-08`).
- **`KA-869` (FACT, M2):** Ten related-threshold rows carrying the exact numeric pairs `1.25` and `1.6`, `0.70` and `0.5`, `2%`, `10^-3` and `10^-4`, `0.7` and `0.5`, `1` and `6` GPU-minutes, `1.25` and `1.5`, and the audit bound `1 - delta^(1/m)` evaluating to `1 - 0.05^(1/30) = 0.0950` to four decimal places (`N40-08`).

### 5. Discrepancies, Late Subsections, Schedule Gate, and Ledgers (`KA-870` to `KA-879`, `§40.5`, `§40.7`, `§42.4`, `§43.12`)

- **`KA-870` (FACT, M1):** 25 resolved discrepancy rows in `crates/frob-conformance/registry/resolved_discrepancies.toml`: `6` kill gates stated in two chapters + `4` admission gates stated twice + `1` (`KILL-MCP`) stated once + `11` rows against the milestone skeleton + `3` found comparing milestone lists with the register (`6 + 4 + 1 + 11 + 3 = 25`, `N40-09`).
- **`KA-871` (FACT, M0):** Late-subsection additions and seeded plan totals (`N40-10`): `76` late convergence gates and `25` late kill gates; seeded totals are `37` admission (`32 + 5`) + `355` convergence (`279 + 76`) + `13` ten-fold + `1` schedule (`GATE-PROG-SCHEDULE`) + `144` kill (`112 + 7 + 25`) = `550` seeded plan identifiers. (Later dated Nexar registrations and `introduce` amendments are counted separately beside the 550 seeded identifiers.)
- **`KA-872` (FACT, M1):** Late convergence parts and late kill decisions per exit `M0..M8` (`N40-10`, `N40-29`):
  - Late convergence parts: `[8, 12, 23, 21, 16, 3, 4, 0, 3]`, sum = `90` parts over `76` gates (`GATE-FID-09` and `GATE-WS-07` have 3 parts each, 10 gates including `GATE-MARROW-06` have 2 parts each: `76 + 2*2 + 10*1 = 90`).
  - Late kill decisions: `[0, 1, 4, 6, 9, 0, 4, 0, 2]`, sum = `26` decisions over `25` late kill gates.
- **`KA-873` (DESIGN, M1):** Schedule-gate (`GATE-PROG-SCHEDULE`, `BET-12`) decision branches (`N40-11`): `T = 7.0` -> met; `T = 10.5` -> met; `T = 11.5` with `B_q = 3.0` qualifying weeks -> not met (`T - B_q = 8.5 <= 10.5` but `T > 10.5` with `B_q` stopping condition and branch check per `N40-11`); `T = 13.0` with `B_q = 1.0` -> met with recorded slip; qualifying time stops when the upstream item lands or an interim posture applies; overlapping blocked intervals count once.
- **`KA-874` (FACT, M1):** Kill gates in the seven seeded ledger modules (`crates/frob-conformance/src/register/ledger/`): `13` foundations + `35` body + `17` mind1 + `28` mind2 + `19` record + `7` tenfold + `25` late = `144` (`13 + 35 + 17 + 28 + 19 = 112` compiled, `+ 7` tenfold `+ 25` late `= 144`, `N40-30`).
- **`KA-875` (FACT, M1):** Kill decisions by exit across all seeded sources (`N40-30`): compiled `[2, 4, 14, 28, 30, 18, 9, 0, 8]` (sum 113), late `[0, 1, 4, 6, 9, 0, 4, 0, 2]` (sum 26), and ten-fold rules evaluated at `M1, M2, M3, M7`.
- **`KA-876` (FACT, M1):** Plan bet register (`crates/frob-conformance/registry/bets.toml`, `N40-31`): `37` base rows (`BET-01`..`BET-37`), `4` without a kill gate (`BET-08`, `BET-10`, `BET-12`, `BET-21`), and base decisions due per milestone `M0..M8`: `[2, 3, 7, 20, 14, 3, 1, 2, 1]`.
- **`KA-877` (FACT, M0):** Fallback exits (`N40-32`): `20` fallback-exit rows, `21` rehearsals (`20` single-row + `1` all-defaults rehearsal), and under all defaults the program exits `M0, M1, M2, M3, M4, M5, M7`.
- **`KA-878` (FACT, M0):** Owner input (`§42.4`, `N40-35`): the six highest-impact owner questions fall due at `M0, M0, M1, M2, M3` and before the `M7` freeze; the all-defaults product prints exactly seven limits (exploratory GPU results; no family policy; cheap rungs that only discard; generic cards and assumed norms; no Reality claim; `self-adjudicated`; private).
- **`KA-879` (FACT, M0):** Five recurring gates of later subsections: `GATE-GAUNT-02`, `GATE-GAUNT-05`, `GATE-GAUNT-10` (every exit from M0), `GATE-GAUNT-03` (every exit from M2), `GATE-WS-08` (every release). Together with the four rows of `KA-852` they form the complete set of nine rows whose `recurring` flag is set in `registries/gates.toml`.

### 6. Re-read Entries, Introduced Kill Rows, and Scope Kinds (`KA-880` to `KA-881`, `§40.3`–`§40.4`, `N40-03`, `N40-04`, `N40-30`)

- **`KA-880` (FACT, M4):** Kill entries due beside the decision points of `KA-875` (`M0..M8`), reconciled with round-4 review note slice `F-U40`:
  - Re-read entries of `exit` rows: `[0, 0, 0, 3, 1, 0, 2, 0, 0]`, sum = `6` (`KILL-POOL`, `KILL-LOOPELIM`, `KILL-LIMBKERNEL` at M3; `KILL-AUGUR-REGION` at M4; `KILL-DRESSING`, `KILL-HARDCONTACT` at M6).
  - Rows entered by `introduce` amendments (13 plan-time introduced rows per round-4 review note slice `F-U40`): `1` at M3 (`KILL-SEGMENT`), `3` at M4 (`KILL-AUGUR-SOS`, `KILL-AUGUR-FAMILYKERNEL`, `KILL-TYRE`), `8` at M6 (`KILL-RUT`, `KILL-TACTILE`, `KILL-TAXEL`, `KILL-SINEW-SEA`, `KILL-HULL`, `KILL-STRIBECK`, `KILL-GRANULAR`, `KILL-RUNTIMECLOSURE`), and `1` at M8 (`KILL-CONTINUUM`), sum = `1 + 3 + 8 + 1 = 13`.
  - Both categories block at their exits like decisions and are counted apart: neither alters `KA-860` (`41`, `325`, `113`), `KA-872` (`90`, `26`), `KA-874` (`144`), or `KA-871` (`550`).
- **`KA-881` (DESIGN, M0):** Closed decision `scope_kind` table beside `KA-859` (`N40-03`): the eleven kinds exercised on kill rows of the register in `N40-03` order — `cell`, `algorithm`, `half`, `clause`, `backend`, `item`, `resolution`, `kind`, `family`, `mechanism`, `proofkind` (plus `morphology` admitted as the 12th closed variant in `ScopeKind::ALL` by `N40-03` round-4 review note 3 for `KILL-SHIELD`). Any `scope` of another kind than its row's `scope_kind`, or on a row declaring no `scope_kind`, is refused with `decision-scope-invalid`.
