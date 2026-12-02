<!-- @generated from registries/risks.toml (frob.risk/1) by frob-conformance::exit::risks; do not edit by hand. -->

# FrankenRobotics Risk Register

Generated from `registries/risks.toml` (`frob.risk/1`); do not edit by hand.

## Summary

- Rows: 30 (open=30, retired=0)
- Severity: High=17, Medium=11, Low=2

## Foundations, toolchain, build and workspace

| ID | Severity | Status | First readable | Owner | Risk | Detector | Detects | Plant | Retired by |
|---|---|---|---|---|---|---|---|---|---|
| RISK-01 | High | open | M0 | Airlock lead | FrankenSim API churn in `fs-mbd` and the `Component` trait. Context (FACT): 409 commits touched `fs-mbd` in thirty days; the component contract version is 0 | `ledger-query:compatibility-train-log` | `KILL-FSIM` | `risk-01-airlock-rename` (M0, declared) | — |
| RISK-02 | High | open | M0 | Build lead | The toolchain train costs more than M0 allows, or breaks a sibling. One toolchain T serves the whole build graph and the siblings start apart: four nightlies and one stable release are in play; fastmcp_rust declares a minimum of 1.100 where FrankenSim pins a 1.99 nightly (FACT) | `admission:INT-TOOLCHAIN-01` | `INT-TOOLCHAIN-01`, `INT-FMCP-01`, `KILL-MCP` | `risk-02-toolchain-cell` (M0, declared) | — |
| RISK-03 | High | open | M0 | Build lead | Two asupersync versions in one build. Three siblings still pin 0.5.0 (FACT) | `admission:INT-ASUP-01` | `INT-ASUP-01`, `GATE-WS-01` | `risk-03-duplicate-asupersync` (M0, declared) | — |
| RISK-16 | Low | open | M5 | Lemma lead | Lean work needs a large-memory Linux host | `admission:INT-FLN-01` | `INT-FLN-01`, `GATE-LEMMA-05` | `risk-16-lemma-memory-cap` (M5, declared) | — |
| RISK-18 | Medium | open | M0 | Project lead | Crate scope caps are exceeded early | `check:xtask check-contracts` | `GATE-WS-01` | `risk-18-crate-cap-overrun` (M0, declared) | — |
| RISK-19 | Low | open | M3 | Viewer lead | The viewer drifts outside FrankenThreeD's admitted subset. FrankenThreeD has no single-file packaging, so the HTML export is ours (FACT) | `admission:INT-F3D-01` | `INT-F3D-01` | `risk-19-viewer-outside-subset` (M3, declared) | — |
| RISK-20 | Medium | open | M0 | Project lead | Upstream work costs more than planned, or is done in the wrong order: an upstream work item that a switch-over needs is still open when its milestone exits | `review-listing:registries/upstream.toml ages` | `review-listing` | `risk-20-stale-upstream-record` (M0, declared) | — |
| RISK-21 | High | open | M0 | Build lead | The `fs-qty` coupling ties the whole build graph to nightlies on which an incomplete compiler feature (`generic_const_exprs`) still builds one crate | `admission:INT-TOOLCHAIN-01` | `INT-TOOLCHAIN-01` | `risk-21-fs-qty-escape-hatch` (M0, declared) | — |
| RISK-22 | High | open | M0 | Airlock lead | The FrankenSim closure makes builds slow and makes the lift expensive: the M1 set compiles 65 crates and about 2.06 million lines (FACT) | `admission:INT-FSIM-01` | `INT-FSIM-01`, `INT-FSIM-18`, `KILL-FSIM` | `risk-22-cold-check-over-envelope` (M0, declared) | — |
| RISK-23 | Medium | open | M0 | Build lead | Dirty or off-pin sibling trees make a receipt unrepeatable | `check:xtask check-stack` | `GATE-WS-01` | `risk-23-dirty-sibling-tree` (M0, declared) | — |
| RISK-24 | High | open | M0 | Airlock lead | A reported foundation defect is relied on before it is rechecked (the PPO update, the planar drive, the stride convention, fixed contact witnesses) | `admission:INT-FSIM-05` | `INT-FSIM-05`, `INT-FSIM-06`, `INT-FSIM-07`, `INT-FNP-02` | `risk-24-unadmitted-module-citation` (M0, declared) | — |
| RISK-54 | Medium | open | M0 | Project lead | The plan and the registries drift apart | `gate:GATE-GAUNT-10` | `GATE-GAUNT-10` | `risk-54-duplicate-id-and-threshold-drift` (M0, declared) | — |
| RISK-55 | Medium | open | M0 | Project lead | An upstream change collides with other agents working in the same sibling repository: overlapping edits to one file, a head that moves under a half-made change, or a reservation conflict that stalls the item | `review-listing:exit-review-upstream-listing` | `review-listing` | `risk-55-mirror-drift-and-unreserved-edit` (M0, declared) | — |
| RISK-56 | High | open | M0 | Workspace lead | A dependency feature changes canonical bytes: a sibling that enters the build graph switches the JSON library to insertion-ordered maps or to another number representation, and digests of unchanged artifacts move | `check:xtask check-deps` | `GATE-WS-07`, `GATE-WS-05` | `risk-56-json-feature-canonical-bytes` (M0, declared) | — |
| RISK-57 | Medium | open | M0 | Suite lead | An exact version pin in a sibling blocks an oracle: two siblings require different exact versions of one package, so they cannot share a build graph | `gate:GATE-WS-07` | `GATE-WS-07`, `INT-FTX-01` | `risk-57-exact-pin-optional-feature` (M0, declared) | — |

## Thesis, ten-fold and program

| ID | Severity | Status | First readable | Owner | Risk | Detector | Detects | Plant | Retired by |
|---|---|---|---|---|---|---|---|---|---|
| RISK-09 | Medium | open | M2 | Performance lead | `trj` (the two-GPU machine) is heavily loaded, so measurements are noisy and compiles slow | `gate:GATE-SPARK-19` | `GATE-SPARK-19` | `risk-09-aa-background-load` (M2, declared) | — |
| RISK-10 | High | open | M0 | Owner | No compute envelope is approved, so the performance gates, the rank-agreement experiment and pretraining cannot run as specified | `review-listing:OPEN-SPARK-2` | `review-listing` | `risk-10-unapproved-e2-envelope` (M0, declared) | — |
| RISK-25 | High | open | M0 | Gauntlet lead | The denominator of the ten-fold ratio is wrong: incumbents are faster, or their loop is shorter, than the composite assumed | `gate:GATE-SPARK-21` | `GATE-SPARK-21`, `GATE-TENFOLD-01`, `GATE-TENFOLD-09` | `risk-25-ceiling-below-claim` (M0, declared) | — |
| RISK-26 | High | open | M3 | Project lead | A short robust program over an incumbent engine reaches the same accepted answers in comparable time | `gate:GATE-TENFOLD-06` | `GATE-TENFOLD-06`, `GATE-TENFOLD-13`, `KILL-AUGUR-TIE`, `KILL-TENFOLD-TIE` | `risk-26-composed-arm-tie` (M3, declared) | — |
| RISK-27 | High | open | M3 | Atelier lead | Rank agreement between rungs is too low for cheap rungs to eliminate designs | `gate:GATE-ATEL-07` | `GATE-CORTEX-12`, `GATE-ATEL-07`, `GATE-REFLEX-04`, `KILL-RANK` | `risk-27-uninformative-rung` (M3, declared) | — |
| RISK-28 | High | open | M4 | Cortex lead | Family policies do not transfer, lose plasticity along lineages, or their pretraining is never approved | `gate:GATE-CORTEX-11` | `GATE-CORTEX-11`, `GATE-CORTEX-13`, `KILL-FAMILY`, `KILL-INHERIT` | `risk-28-family-plasticity-control` (M4, declared) | — |
| RISK-29 | Medium | open | M1 | Phylum lead | Mixed batches lose to per-family templates or to an incumbent's mixed batch | `gate:GATE-PHYLUM-03` | `GATE-PHYLUM-03`, `KILL-PHYLUM`, `KILL-BUCKET` | `risk-29-bucket-fragmentation` (M1, declared) | — |
| RISK-30 | High | open | M2 | Performance lead | Engine throughput or training time lands below the parity band | `gate:GATE-SPARK-03` | `GATE-SPARK-03`, `GATE-CORTEX-05`, `KILL-PARITY`, `KILL-LEARNKERN` | `risk-30-parity-below-033` (M2, declared) | — |
| RISK-33 | High | open | M1 | Project lead | Breadth starves the spine: forty-three crates, nine milestones and more than four hundred gates spread a swarm thin | `gate:GATE-PROG-SCHEDULE` | `GATE-PROG-SCHEDULE`, `GATE-GAUNT-08` | `risk-33-fifth-moonshot-and-unpiloted-funding` (M1, declared) | — |
| RISK-43 | Medium | open | M1 | Owner | Calibration data never arrives | `gate:GATE-GROUND-01` | `GATE-GROUND-10`, `GATE-GROUND-01` | `risk-43-reality-band-without-dataset` (M1, declared) | — |
| RISK-46 | Medium | open | M2 | Spark lead | Scaling across two cards or two machines vanishes under transfer cost, or under vision workloads | `gate:GATE-SPARK-20` | `GATE-SPARK-20`, `KILL-SHARD`, `KILL-FLEET` | `risk-46-scaling-1-1` (M2, declared) | — |
| RISK-51 | High | open | M3 | Gauntlet lead | The tournament cannot confirm a true ratio of ten, for lack of power or because unfinished missions cap the ratio at 1/q (q the unresolved share) | `gate:GATE-TENFOLD-10` | `GATE-TENFOLD-10`, `GATE-TENFOLD-04`, `KILL-TENFOLD-REACH` | `risk-51-unreachable-cell-descriptive` (M3, declared) | — |
| RISK-52 | Medium | open | M3 | Owner | No neutral party or independent evaluator is named, or the repository stays private, so nobody outside can confirm the result | `gate:GATE-TENFOLD-05` | `GATE-TENFOLD-05`, `GATE-TENFOLD-08`, `KILL-TENFOLD-ADJ` | `risk-52-wording-lint-self-adjudicated` (M3, declared) | — |
| RISK-53 | High | open | M0 | Owner | Owner decisions arrive after the gates they block | `review-listing:registries/open.toml` | `review-listing` | `risk-53-overdue-open-question` (M0, declared) | — |
| RISK-59 | High | open | M3 | Gauntlet lead | A rare slow mission is absent from the sealed sample, and a resampling interval certifies a ratio the population does not have | `gate:GATE-TENFOLD-10` | `GATE-WS-07`, `GATE-TENFOLD-10` | `risk-59-rare-tail-bootstrap-rejection` (M3, declared) | — |

