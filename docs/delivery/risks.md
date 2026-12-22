<!-- @generated from registries/risks.toml (frob.risk/1) by frob-conformance::exit::risks; do not edit by hand. -->

# FrankenRobotics Risk Register

Generated from `registries/risks.toml` (`frob.risk/1`); do not edit by hand.

## Summary

- Rows: 59 (open=59, retired=0)
- Severity: High=28, Medium=29, Low=2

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

## Physics, numerics and device

| ID | Severity | Status | First readable | Owner | Risk | Detector | Detects | Plant | Retired by |
|---|---|---|---|---|---|---|---|---|---|
| RISK-04 | Medium | open | M0 | Spark lead | Bit equality across backends is unattainable on a device family | `gate:GATE-SPARK-01` | `GATE-SPARK-01`, `GATE-SPARK-15`, `GATE-SPARK-16`, `KILL-D1` | `risk-04-one-ulp-prelude` (M0, declared) | — |
| RISK-05 | High | open | M2 | Traction lead | The convex contact model's creep misleads wheel and stair results | `gate:GATE-TRAC-04` | `GATE-TRAC-04`, `GATE-FID-05`, `GATE-TRAC-09`, `KILL-CONTACT` | `risk-05-diagonal-pyramidal-traction` (M2, declared) | — |
| RISK-06 | Medium | open | M2 | Spark lead | Derived kernels are slower than hand-written ones | `gate:KILL-KIR` | `KILL-KIR`, `KILL-SPECIALIZE` | `risk-06-derived-kernel-1-4x` (M2, declared) | — |
| RISK-07 | Medium | open | M0 | Lemma lead | FrankenSymPy budgets block derivations or certificates, by expression swell on a 29-joint humanoid | `admission:INT-FSYM-01` | `INT-FSYM-01`, `KILL-LEMMA` | `risk-07-whole-robot-derivation-refusal` (M0, declared) | — |
| RISK-08 | Medium | open | M0 | Spark lead | The Metal gateway is synchronous, takes at most 31 buffer arguments, binds at offset zero and compiles from source only (FACT, to re-read at admission) | `admission:INT-FT-01` | `INT-FT-01`, `GATE-SPARK-04`, `KILL-METAL` | `risk-08-metal-32-buffer-refusal` (M0, declared) | — |
| RISK-13 | Medium | open | M1 | Skeleton lead | Reference robot imports hide lossy contact mappings | `gate:GATE-SKEL-01` | `GATE-SKEL-01` | `risk-13-unmapped-contact-field-diff` (M1, declared) | — |
| RISK-31 | High | open | M1 | Kinesis lead | The referee cannot complete the scenes where decisions are made: the upstream contact step runs out of capacity or mishandles witnesses (FACT at a6633996: fs-contact's sustained solve admits 256 contacts; M1 steps contact with fs-runtime, ADR-WS-12) | `gate:GATE-FID-03` | `GATE-FID-03`, `GATE-KIN-04`, `GATE-TRAC-06` | `risk-31-22-contact-refusal` (M1, declared) | — |
| RISK-32 | High | open | M1 | Sinew lead | Common-mode model error: tiers agree with each other and disagree with reality, because they share cards | `gate:GATE-GROUND-01` | `GATE-GROUND-01`, `GATE-TENFOLD-05` | `risk-32-shared-wrong-assumed-card` (M1, declared) | — |
| RISK-40 | Medium | open | M2 | Traction lead | Contact capacity biases a comparison against the morphology with more contacts | `gate:GATE-KIN-07` | `GATE-KIN-07`, `GATE-TRAC-06` | `risk-40-forced-contact-overflow` (M2, declared) | — |
| RISK-41 | Medium | open | M3 | Habitat lead | A scene looks plausible and cannot support a robot | `gate:GATE-HAB-02` | `GATE-HAB-02`, `GATE-HAB-04`, `GATE-HAB-10` | `risk-41-narrow-doorway-impossible` (M3, declared) | — |
| RISK-42 | Medium | open | M5 | Ground lead | A model fits nominal motion for the wrong physical reason | `gate:GATE-GROUND-03` | `GATE-GROUND-03` | `risk-42-unidentifiable-friction-fixture` (M5, declared) | — |
| RISK-45 | Medium | open | M2 | Performance lead | An optimization changes unrelated semantics: the kernel is faster while contact counts or sensor rates fall | `gate:GATE-SPARK-19` | `GATE-SPARK-19`, `GATE-SPARK-16` | `risk-45-halved-contact-samples` (M2, declared) | — |
| RISK-47 | Medium | open | M3 | Kinesis lead | Search or gradients exploit a contact-order or model-form artifact | `gate:GATE-FID-05` | `GATE-FID-05`, `GATE-ATEL-10`, `KILL-FDGRAD` | `risk-47-gradient-across-mode-switch` (M3, declared) | — |
| RISK-48 | Medium | open | M0 | Spark lead | A driver, system or binding update changes kernel results | `gate:GATE-SPARK-07` | `GATE-SPARK-07` | `risk-48-stale-driver-fingerprint` (M0, declared) | — |
| RISK-58 | High | open | M2 | Cortex lead | A sampler has correct marginals and a wrong joint law, so the likelihood ratio is computed for a variable that was not sampled and exploration is correlated across channels | `gate:GATE-CORTEX-18` | `GATE-WS-07`, `GATE-CORTEX-18` | `risk-58-linear-phase-sampler` (M2, declared) | — |

## Evidence, evaluation, privacy and security

| ID | Severity | Status | First readable | Owner | Risk | Detector | Detects | Plant | Retired by |
|---|---|---|---|---|---|---|---|---|---|
| RISK-11 | Medium | open | M2 | Habitat lead | Asset licences restrict what can ship | `gate:GATE-SAFE-05` | `GATE-SAFE-05` | `risk-11-non-redistributable-pack` (M2, declared) | — |
| RISK-12 | High | open | M2 | Chronicle lead | A scan of a private place leaks through a still, a fixture or policy weights | `gate:GATE-SAFE-04` | `GATE-SAFE-04` | `risk-12-stripped-private-still` (M2, declared) | — |
| RISK-14 | Medium | open | M3 | Arena lead | The design corpus is tuned to the analyses | `gate:GATE-ATEL-01` | `GATE-ATEL-01`, `GATE-GAUNT-09` | `risk-14-post-change-label-edit` (M3, declared) | — |
| RISK-15 | Medium | open | M3 | Atelier lead | Agents optimize the scorecard instead of the robot, including by moving failures out of the denominator | `gate:GATE-ARENA-07` | `GATE-ARENA-07`, `GATE-CHRON-08`, `GATE-FID-02` | `risk-15-shrunk-scorecard-denominator` (M3, declared) | — |
| RISK-17 | Medium | open | M1 | Reflex lead | Baseline controllers mask design flaws or create false ones | `gate:GATE-REFLEX-03` | `GATE-REFLEX-03`, `GATE-REFLEX-04`, `KILL-BASELINE` | `risk-17-imu-bias-overconfident` (M1, declared) | — |
| RISK-34 | High | open | M3 | Arena lead | Qualification is gamed by adaptive retries or by a leak from sealed worlds | `gate:GATE-QUAL-01` | `GATE-QUAL-01`, `GATE-QUAL-02`, `GATE-SAFE-03`, `GATE-QUAL-03` | `risk-34-adaptive-500-retries-extra-field` (M3, declared) | — |
| RISK-35 | High | open | M1 | Lemma lead | A certificate is issued for a statement other than the one asked | `gate:GATE-LEMMA-03` | `GATE-LEMMA-03`, `GATE-AUGUR-01`, `GATE-AUGUR-06`, `KILL-AUGUR-FALSECERT` | `risk-35-quantifier-flip-rehashed-bundle` (M1, declared) | — |
| RISK-36 | High | open | M0 | Lemma lead | The proposer and the checker share a defect | `gate:GATE-WS-03` | `GATE-WS-03`, `GATE-AUGUR-06`, `GATE-LEMMA-04` | `risk-36-shared-source-or-cert-dep` (M0, declared) | — |
| RISK-37 | High | open | M3 | Atelier lead | A screen discards the winner | `gate:GATE-ATEL-09` | `GATE-ATEL-09`, `GATE-NEMESIS-07`, `KILL-STATIC` | `risk-37-discarded-planted-winner` (M3, declared) | — |
| RISK-38 | High | open | M1 | Atelier lead | An incomplete memo key serves a stale verdict | `gate:GATE-ATEL-11` | `GATE-ATEL-11`, `GATE-ATEL-12`, `INT-FSIM-16`, `KILL-REUSE` | `risk-38-four-state-camera-stale-memo` (M1, declared) | — |
| RISK-39 | Medium | open | M2 | Chronicle lead | Retention deletes the interval that explains a decision | `gate:GATE-CHRON-12` | `GATE-CHRON-12`, `GATE-CHRON-10` | `risk-39-pinned-vs-unpinned-tombstone` (M2, declared) | — |
| RISK-44 | High | open | M3 | Arena lead | Adaptation or tuning leaks into the final evaluation | `gate:GATE-ARENA-02` | `GATE-ARENA-02`, `GATE-HAB-14` | `risk-44-training-scene-and-policy-hash-drift` (M3, declared) | — |
| RISK-49 | Medium | open | M3 | Tether lead | Imported text carries instructions to an agent | `gate:GATE-SAFE-02` | `GATE-SAFE-02`, `GATE-TETHER-13` | `risk-49-poisoned-model-name-import` (M3, declared) | — |
| RISK-50 | Medium | open | M3 | Autopsy lead | Attribution names a cause where none is stable | `gate:GATE-AUTOPSY-05` | `GATE-AUTOPSY-05`, `KILL-AUTOPSY` | `risk-50-chaotic-failure-abstention` (M3, declared) | — |

