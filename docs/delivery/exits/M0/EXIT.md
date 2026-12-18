# M0 Exit Review Dossier (`docs/delivery/exits/M0/EXIT.md`)

> Honest pre-exit convergence record compiled under `RCB-05` (`WP-84` Reality-Check Bridge) following `docs/delivery/exits/TEMPLATE.md` (`N40-05` §4, `N10a-01` §8). **Verdict is honestly `not exited`** until the blocking items in Section 12 are cleared by independent fresh-context verification, owner decisions `DEC-01..DEC-08`, and upstream sibling `FD-*` admissions. Zero unverified `accepted-pass` rows are fabricated.

## 1. Session and commit provenance

- Milestone: `M0`
- Candidate commit: `0ab4ff709d1d444fbe6185466f963d8699826d40` (pre-exit convergence checkpoint; refreshed at final `BD-044` independent review)
- Fresh-context reviewer session: `pending-independent-bd044-reviewer` (this convergence dossier is authored by `AntigravityImpl` and MUST be independently re-verified and re-signed by a fresh-context session excluded from all M0 `implemented_by` rows per `KNOWN_DRIFTS.md` C18)
- Gate report digest: `pending` (`0/577` recorded `pass` rows in `registries/gates.toml`; `control_history.ndjson` has `0` independent `record_gate` records)
- Reality line (`GATE-GROUND-01`): `reality: no-claim`

## 2. Exit observable and receipts

- Milestone exit observable (`registries/milestones.toml`): Workspace compiles cleanly under unified lock, six `xtask` checks pass, first referee simulation (`sim.run`), `K-cay-step` 3-backend parity + 3 zero-dep `frob-verify` bundles, hermetic MuJoCo `f64` oracle parity (`RCB-05C`), `surface/frob-mcp` (`BD-023`), and first independent-session `record_gate` receipts.
- Demonstration receipts (collected so far in Wave 0 / Wave 1):
  - `RCB-05C` MuJoCo `3.2.7` `f64` hermetic oracle (`scripts/admission/mujoco_env.sh` + `scripts/e2e/rcb_05c_mujoco_oracle.sh`, commit `764b3adf`): 19/19 admission tests incl. 7/7 `test_robot_dynamics.py` (`104.3k FK states/s`, `144.4k FD states/s`); links to `NH-03` (`N00-14` `trj` incumbent benchmark pending E1/trj execution).
  - `RCB-04` 23-bead shadow-implementation audit (`tools/oracle/shadow_audit.py`, commit `18bf784b`): `ready=15`, `delta=8`, `0` live `todo!()`/`unimplemented!()`, exact-6 `CHECK_OWNERS`, honest `gates_pass=0/577`, `control_history_records=0`.
  - `RCB-09A` fired pilot fallback ADRs (`73b31ac2`): `PILOT-FOUNDRY-01` (`blake3:8a1ed395...`), `PILOT-FARFIELD-01` (`blake3:165c381a...`), `PILOT-FOUNDRY-03` (`blake3:f6f8f85e...`).
  - `RCB-03` / `RCB-T03` fast-lane closure partition & `.rch/config.toml` (`a142c83f`, `4ae78105`): 16 `Surface-Fast` vs 4 `Airlock-Full`, transfer reduced `5.5 GB -> ~3.8 MB`.
  - `RCB-01` / `RCB-11` / `RCB-T01` MaxSAT stack solver + non-mutating sibling drift canary (`e56483b1`, `39e0c0d9`, `fca51465`).

## 3. Gate dispositions

| Gate | Part milestone | Receipt / receipt set | Disposition | Notes |
|---|---|---|---|---|
| `GATE-WS-01` | `M0` | `pending` (independent `record_gate` session required) | `not-run: awaiting independent record_gate` | Exact-6 `CHECK_OWNERS` verified statically (`RCB-04`, `RCB-T03`); `Airlock-Full` crates blocked by upstream `FD-FSIM` / `FD-ASUP-01`. |
| `GATE-WS-04` | `M0` | `pending` (independent `record_gate` session required) | `not-run: awaiting independent record_gate` | `scripts/precommit.sh` + `rcb_fast_lane_isomorphism.sh` verified; full workspace build blocked by upstream sibling pins. |
| `GATE-GAUNT-01` | `M0` | `pending` | `not-run: control_history_records=0` | `frob-conformance` registry & negative controls implemented; requires first independent-session `record_gate` pass. |
| `GATE-GAUNT-10` | `M0` | `pending` | `not-run: awaiting independent record_gate` | `N40-03` fired-pilot ADRs enacted (`RCB-09A`), `KILL-FSIM`/`KILL-MCP` ADRs drafted (`RCB-05`). |
| `GATE-SPARK-00` | `M0` | `pending` | `not-run: spark/frob-spark-{cuda,metal} & derive/frob-derive not yet admitted` | `frob-kir` Lever M9 64-byte SoA + fixed-shape pairwise reduction implemented (`RCB-05B` batch-cpu); CUDA `trj` & Metal M5 Ultra crates pending `E1/E2` hardware approval (`DEC-02`) and crate admission. |
| `GATE-LEMMA-00` | `M0` | `pending` | `not-run: 3 offline .frobcert bundles pending frob-verify` | Zero-dep `frob-cert` / `frob-verify` (`cargo tree --locked -p frob-cert` = 0 ext deps) verified (`RCB-070`). |
| `GATE-SAFE-02` | `M0` | `pending` | `not-run: surface/frob-mcp blocked on FD-FMCP-01/FD-ASUP-01` | CLI Fallback 2 action-validator & `<= 7`-tool cluster cap verified (`RCB-13`). |
| `GATE-GROUND-01` | `M0` | `no-claim` | `no-claim` | M0 carries strictly `reality: no-claim`. |

## 4. Kill decisions and variants in force

- Kill decisions decided/assessed at M0:
  - `KILL-FSIM` -> `docs/adr/ADR-KILL-FSIM-M0.md` (`deferred` pending `DEC-01` / `FD-FSIM` / `FD-ASUP-01`; Fallback (a) worker-process isolation ready under `INT-FSIM-18`).
  - `KILL-MCP` -> `docs/adr/ADR-KILL-MCP-M0.md` (`deferred` pending `DEC-01`/`DEC-06`/`FD-FMCP-01`/`FD-ASUP-01`; Fallback 2 complete CLI live, Fallback 1 isolated NDJSON socket workspace specified).
- Early fired M5/M6 pilot kill decisions enacted in Wave 1 (`RCB-09A`):
  - `KILL-TOLERANCE` -> `docs/adr/ADR-KILL-TOLERANCE-M5.md` (`fired`, fallback: `Worst-case boxes per interface`).
  - `KILL-FARFIELD` -> `docs/adr/ADR-KILL-FARFIELD-M6.md` (`fired`, fallback: `the full-replay forks of §27.3, which are exact and need no dependency tracking.`).
  - `KILL-TOPOPT` -> `docs/adr/ADR-KILL-TOPOPT-M5.md` (`fired` fail-closed from `inconclusive: tool`, fallback: `Beam-rung sizing supplies mass and inertia feedback...`).
- Variants currently in force: `Surface-Fast` / `Airlock-Full` closure split (`RCB-03`), `ADR-WS-10` Kitchen Maintained Showcase freeze (`RCB-06`), `ADR-WS-11` pure-Rust D0 `frob-weights` (`RCB-06`), `E0` machine envelope (`registries/compute_envelope.toml`).

## 5. Foundations (`firewall` attached check)

- Live upstream obstructions verified by `scripts/admission/fsim_candidate.py --solve-stack` and `scripts/admission/canary_drift.py`:
  - `FD-ASUP-01`: 3-way `asupersync` version split across `frankensim`, `frankensqlite`, `fastmcp_rust`.
  - `FD-FSIM-*`: `frankensim` local HEAD `08e9195c` has `api-breaking` drift on `fs-mbd`/`fs-contact`; 7 of 14 local siblings currently classify `api-breaking` against `franken-stack.lock`.
  - `FD-FMCP-01`: `fastmcp_rust` not yet aligned to unified nightly `T` + single `asupersync`.
  - Rule 10 compliance: zero sibling checkouts were modified or rewound.

## 6. Risk review (`risk-review` attached check)

- `RISK-33` (swarm drift into Kitchen/registry churn): mitigated by `RCB-10` Lengauer-Tarjan + CELF product-first frontier selector (`scripts/lib/swarm_frontier.py`, `w_prod = 0` for quarantined Kitchen & M2–M8 registries) and `ADR-WS-10`.
- `RISK-01` / `BET-04` (sibling API churn & `rch` transfer bloat): mitigated by `RCB-01` MaxSAT solver, `RCB-03` `.rch/config.toml` (`5.5 GB -> 3.8 MB`), and `RCB-11` non-mutating drift canary.
- `NH-01` / `NH-02` / `NH-03` (`docs/provenance/review_log.toml`): **NOT yet discharged** — `NH-01`/`NH-02` discharge strictly when `BD-044` closes with independent `record_gate` receipts (`N00-05` rule: items leave `[[not_happened]]` only citing a closed bead and artifact); `NH-03` discharges when `N00-14` runs the `trj` incumbent benchmark (seeded by `RCB-05C`'s hermetic MuJoCo `3.2.7` `f64` environment).

## 7. Open questions and defaults (`owner-calendar` attached check)

- 8 owner decisions compiled with exact dominator/CELF unblock scores and fail-closed `E0` defaults in `docs/adr/OWNER_DECISION_PACKET_WP84.md` (`docs/adr/ADR-DEC-*.md`: `N13-09`, `N20a-49`, `N21c-35`, `N34-27`, `N36-25`, `N37-31`, `N38b-35`, `N44-01`) — all awaiting explicit owner sign-off (`registries/compute_envelope.toml` remains `in_force = "E0"`).

## 8. Active Moonshot `[M]` items (`moonshot-cap` attached check)

- Active `[M]` count: `0 <= 4` (compliant; no unapproved Moonshot on M0/M1 critical path).

## 9. D-2 Obligation Summary and Vocabulary Review (`N10a-01`)

### D-2 Obligation Summary

- Construction register path: `crates/frob-conformance/registry/constructions.toml`
- Constructions total: `40` (`C-01`..`C-40`)
- Active / Pending / Parked / Failing: pending live `cargo test -p frob-conformance --test g0_doctrine -- d2` run on final `BD-044` candidate commit.

### D-2 Vocabulary Review

| Sampled crate / doc | Public identifier or heading | Is a theorem of the named theory used here? | Action / rename bead |
|---|---|---|---|
| `crates/frob-lie/src/so2.rs` | `So2`, `So2Tangent`, `LieGroup`, `LieAlgebra` | `yes (SO(2) group axioms, half-angle tangent Cayley chart, abelian adjoint/coadjoint)` | `keep` |
| `crates/frob-core/src/envelope_escrow.rs` | `EscrowLedger`, `MacaroonToken` | `yes (Balegas et al. Bounded-Counter Escrow CRDT conservation invariant + Birgisson et al. chained HMAC/keyed-BLAKE3 caveat attenuation)` | `keep` |
| `crates/frob-kir/src/pairwise_reduce.rs` | `pairwise_sum_f32`, `tiled_pairwise_sum_f32` | `yes (fixed-shape binary reduction tree associativity invariance across power-of-two tiles)` | `keep` |

## 10. Attached checks and warnings

- Attached checks run so far: `rcb_swarm_frontier` (PASS + 2/2 plants), `rcb_02_decision_packet` (PASS), `rcb_03_fast_lane_precommit` (PASS), `rcb_fast_lane_isomorphism` (PASS), `rcb_01_stack_solver` (PASS), `rcb_canary_worker` (PASS), `rcb_stack_admission` (PASS), `rcb_05c_mujoco_oracle` (PASS), `rcb_04_shadow_audit` (PASS), `rcb_fired_pilot_fallbacks` (PASS), `bridge_docs_sync` (PASS).
- Warnings (non-blocking): `verification_debt` currently at `16/16` capacity in `br` tracker; work-ahead commits await central orchestrator verification sweep.

## 11. Stop-or-re-plan rule reading

- Milestone `stop_rule` (`registries/milestones.toml`): Any unmitigated `BET-04` / `KILL-FSIM` or `KILL-MCP` obstruction triggers its registered fallback before continuing M1 work.
- Reading: `triggered -> provisional fallback readiness active via ADR-KILL-FSIM-M0.md and ADR-KILL-MCP-M0.md; Surface-Fast M0/M1 work proceeds cleanly without waiting on Airlock-Full sibling pins`.

## 12. Beads opened during review and verdict

- Beads opened during review: `none` (all bridge work tracked under `WP-84` `frob-wp-84-rc-bridge-se9as`).
- Verdict: **`not exited`** — blocking items remaining before `BD-044` independent sign-off and `NH-01`/`NH-02` discharge:
  1. Owner ratification of `docs/adr/OWNER_DECISION_PACKET_WP84.md` (`DEC-01`..`DEC-08`, including `E1`/`E2` approval in `registries/compute_envelope.toml` for `trj` CUDA and M5 Ultra Metal parity).
  2. Upstream sibling resolution of `FD-ASUP-01`, `FD-FSIM-*`, and `FD-FMCP-01` (or formal enactment of `KILL-FSIM` Fallback (a) `worker/` binary + `KILL-MCP` Fallback 1).
  3. Admission of `surface/frob-mcp` (`BD-023`), `spark/frob-spark-cuda` (`BD-015`), `spark/frob-spark-metal` (`BD-016`), and `derive/frob-derive` (`BD-019`) + 3 offline `.frobcert` bundles passing `frob-verify`.
  4. First independent fresh-context `record_gate` pass populating `receipts/gates/` and `control_history.ndjson` (`>= 1` non-self-certified gate receipt).
