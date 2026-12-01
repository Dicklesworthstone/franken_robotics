# FrankenRobotics Open-Question Register

Generated from `registries/open.toml` (`frob.open/1`); do not edit by hand.

## Summary

- Rows: 52 (open=51, decided=0, defaulted=0, closed=1)

## HAB

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-HAB-1 | Which published building and workplace norms supply the dimension distributions | Generic ranges labelled assumed; realism claims refused | Project lead | blocks GATE-HAB-02; decided by owner: Owner building and workplace norms decision (N19c-30; decided with OPEN-NEMESIS-1, N26b-19) | open | N19c-30 |
| OPEN-HAB-2 | Whether bricks carry a one-sample apron, which removes neighbour lookups and costs 42% more memory | No apron; up to eight directory lookups for a query in a boundary cell (avoids 42% memory cost) | Spark lead | nothing; decided by measurement: The M2 profile | open | N19c-31 |
| OPEN-HAB-3 | Default spacings and truncation distance (2 cm fine and 16 cm coarse, truncation 8 cm) against 1 cm interiors | 2 cm fine and 16 cm coarse spacings, truncation 8 cm (as stated) | Habitat lead | blocks M3 interior field memory and fidelity ledger; decided by measurement: Measured memory and the fidelity ledger at M3 | open | N19c-32 |
| OPEN-HAB-4 | Sources for retrofit prices and legality constraints | Prices assumed; constraints marked unchecked in every report | Project lead | blocks Any claim about cost in a published report; decided by owner: Owner retrofit price and legality source decision (N19b-43) | open | N19b-43 |
| OPEN-HAB-5 | Which reconstruction package and version is the import contract | The walkthrough twin package; the drone route when it publishes geometry | Habitat lead | blocks GATE-HAB-03; decided by owner: Owner reconstruction import contract decision for GATE-HAB-03 (N19c-09) | open | N19c-09 |
| OPEN-HAB-6 | Whether contact with unknown space degrades the world or refuses the run | Degrade, exclude from metrics, count | Habitat lead | blocks M5 first real place; decided by measurement: M5 real-place ingestion review (N19c-10) | open | N19c-10 |
| OPEN-HAB-7 | Whether scene breadth in training improves held-out success | The world bank serves evaluation | Habitat lead | blocks KILL-BANK-BREADTH; decided by measurement: The breadth experiment (16, 160 and 1,600 distinct homes at a fixed step budget) | open | N19c-26 |
| OPEN-HAB-8 | Sources for film roughness, carried thickness and transfer fraction | assumed; outputs Estimated; Reality no-claim | Habitat lead | blocks Any Reality claim about slip on films; decided by measurement: Spill-pad import lane and film source verification (N19b-22) | open | N19b-22 |

## KIN

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-KIN-1 | The default physics step and Newton iteration budget | 2 ms; 4 iterations with warm start | Kinesis lead | blocks M2 fidelity-throughput frontier; decided by measurement: The fidelity-throughput frontier at M2 | open | N16a-16 |
| OPEN-KIN-2 | Whether sleeping and islands are worth their complexity for single-robot worlds on lockstep tiers | No; islands are always formed under a transactional profile | Kinesis lead | blocks M2 profile; decided by measurement: The M2 profile | open | N16c-07 |
| OPEN-KIN-3 | Final contact and row capacities per workload | The capacity table of the batched step (quadruped C = 32, R = 160; humanoid C = 64, R = 320; and the other reference workloads); overflow is flagged and the caller chooses refuse, reset or continue-flagged | Kinesis lead | blocks GATE-KIN-07; decided by gate: GATE-KIN-07 | open | N16a-15 |
| OPEN-KIN-4 | Which law the strict profile runs by default once the hard-contact law is admitted | The compliant default law with located events; the hard-contact law as a named variant | Kinesis lead | nothing; decided by gate: GATE-TRAC-09 | open | N16c-09 |
| OPEN-KIN-5 | L_max (event bracketing depth), E_max (events per physics interval) and the retry budget of the transactional step | 16, 64 and 3; exhaustion refuses | Kinesis lead | blocks M1 transactional step battery; decided by measurement: The refusal rate on the standard battery at M1 | open | N16a-09 |
| OPEN-KIN-6 | The created-energy bound per law and step | 1% of actuator work per episode | Kinesis lead | blocks GATE-FID-01; decided by gate: GATE-FID-01 | open | N16c-11 |

## LEMMA

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-LEMMA-1 | Memory and time to re-check one theorem's closure with FrankenLean | Measure before any claim | Lemma lead | blocks INT-FLN-01; decided by gate: INT-FLN-01 | open | N12-23 |
| OPEN-LEMMA-2 | Whether the reflectors' soundness theorems have closures that avoid the blocked Mathlib modules | Specifications are stated in elementary form, without analysis modules | Lemma lead | blocks GATE-LEMMA-05; decided by gate: GATE-LEMMA-05 | open | N12-26 |
| OPEN-LEMMA-3 | The cost of kernel evaluation on exact rationals at specimen size | Reflection is limited to specimens that fit the budget | Lemma lead | blocks GATE-LEMMA-05; decided by gate: GATE-LEMMA-05 | open | N12-27 |
| OPEN-LEMMA-4 | Whether one auditor is enough, or a family certificate needs a second independent checker (FrankenSim's fs-checker, or FrankenSymPy's capsule consumer for polynomial kinds) | One auditor with the mutation suite of GATE-LEMMA-03 | Lemma lead | blocks GATE-LEMMA-04; decided by gate: GATE-LEMMA-04 | open | N12-29 |
| OPEN-LEMMA-5 | Whether certificates change any design decision | Counted in the phase ledger of the ten-fold test; if the count is zero, Lemma is evidence quality only and stays off the critical path | Lemma lead | blocks M7 tournament; decided by measurement: M7 tournament phase ledger | open | N12-12 |
| OPEN-LEMMA-6 | Whether the Mathlib module that holds the orbit-counting lemma of theorem card T-24 re-checks in FrankenLean at the pinned commit | Cited only after a recorded re-check; until then the count is Tested | Lemma lead | blocks GATE-LEMMA-02; decided by gate: GATE-LEMMA-02 | open | N12-25 |

## MARROW

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-MARROW-1 | Whether to canonicalize quaternion sign in stored state | No; state stays continuous and observations use sign-invariant features | Marrow lead | blocks GATE-MARROW-01; decided by gate: GATE-MARROW-01 | open | N13-09 |
| OPEN-MARROW-2 | Whether exact field arithmetic extends to radial designs with n above 12 | No; such designs are symmetric by construction, and imported ones use the tolerance route with a Tested label | Marrow lead | nothing; decided by measurement: exact arithmetic benchmark | open | carried in considerations |
| OPEN-MARROW-3 | Whether the exact fallback of guarded predicates may use 64-bit integers where a backend offers them | 32-bit limbs everywhere, so the three backends run the same integer program | Marrow lead | blocks GATE-MARROW-05; decided by gate: GATE-MARROW-05 | open | N13-31 |

## PHYLUM

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-PHYLUM-1 | The registered default bucket set and the padding-waste limit | Buckets {12, 18, 24, 36, 48, 64} degrees of freedom and 25% waste; beyond that the planner refuses (FROB-REF-741) | Phylum lead | blocks M2 bucket set; decided by pilot: The M1 pilot of padding overhead and bucket count | open | N17b-11 |
| OPEN-PHYLUM-2 | Run length per model, 16 or 32 worlds | 32 on CUDA; the device's reported execution width on Metal | Phylum lead | blocks M2 profile; decided by measurement: The M2 profile | open | N17b-11 |
| OPEN-PHYLUM-3 | The compute envelope for the head-to-head and for pretraining populations | The one-device, one-hour rule, which admits the pilot and not the full experiment | Owner | blocks GATE-PHYLUM-03; decided by owner: Owner compute-envelope decision for GATE-PHYLUM-03 (N17b-07) | open | N17b-07 |
| OPEN-PHYLUM-4 | Which incumbents and versions fill arms C and D of the head-to-head | None; the arms report not run | Gauntlet lead | blocks Phylum head-to-head arms C and D; decided by measurement: Frozen with the rival audit of the ten-fold test before any run | open | N17b-08 |
| OPEN-PHYLUM-5 | Whether contact capacity needs its own bucket axis | No; one axis on degrees of freedom, with capacities from the largest member | Phylum lead | blocks M2 overflow and padding review; decided by measurement: Overflow and padding statistics at M2 | open | N17b-11 |

## SENS

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-SENS-1 | The default policy for clock events inside a step on throughput tiers | hold, with recorded lateness | Kinesis and Sensorium leads | blocks GATE-SENS-04; decided by gate: GATE-SENS-04 | open | N20a-12 |
| OPEN-SENS-2 | The limit on the clock lattice and the menu of declared rationals for common device rates | Lattice denominator Q at most 2⁴⁰ | Sensorium lead | blocks M2 sensor clock lattice; decided by measurement: M2 clock-lattice review (N20b-24) | open | N20b-24 |
| OPEN-SENS-3 | Whether observation age is a default policy input | Always in telemetry; given to a policy only when its schema declares it | Sensorium lead | blocks M3 latency-randomizing tasks; decided by measurement: M3 latency-randomizing tasks review (N20b-25) | open | N20b-25 |
| OPEN-SENS-4 | Which sensor and optical cards ship with datasheet or measured fields | All assumed; Reality no-claim (FROB-REF-447) | Project lead | blocks Any Reality claim that depends on sensing; decided by owner: Owner sensor and optical card provenance decision (N20a-32) | open | N20a-32 |
| OPEN-SENS-5 | Whether glass reports the stronger return or draws between returns | The stronger return, deterministic | Sensorium lead | blocks M5 optical glass return calibration; decided by measurement: A measured card for one depth camera and one lidar | open | N20b-27 |

## SINEW

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-SINEW-1 | Which real actuator parts ship in the catalogue, and under what data licence | Generic classes only | Project lead | blocks M4 actuator catalogue; decided by owner: Owner actuator catalogue decision (N15b-25) | open | N15b-25 |
| OPEN-SINEW-2 | The default Stribeck shape and stiction velocity ε on batched tiers | The rational shape and ε = 10⁻³ rad/s, both overridable by a card | Sinew lead | blocks GATE-SINEW-04; decided by gate: GATE-SINEW-04 | open | N15b-26 |
| OPEN-SINEW-3 | Whether iron loss is on by default at actuator level L2 | On when the card gives coefficients; otherwise zero, with the flag iron loss not modelled on every result | Sinew lead | blocks GATE-SINEW-05; decided by gate: GATE-SINEW-05 | open | N15b-27 |
| OPEN-SINEW-4 | Whether the second polarization pair of the battery model on the referee is composed from existing FrankenSim circuit elements or needs an upstream change | Open the upstream work item (FD-FSIM-21); an in-house f64 reference until it lands | Airlock lead | blocks fs-phs admission test; decided by measurement: admission test for fs-phs | open | N15b-28 |

## SKEL

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-SKEL-1 | A text syntax for designs | Closed by architecture decision ADR-SKEL-02: JSON is canonical and the S-expression view is lossless and optional | Skeleton lead | nothing; decided by adr: ADR-SKEL-02 | closed (ADR-SKEL-02) | carried in considerations |
| OPEN-SKEL-2 | Where card prices come from, and under what licence | Prices are assumed, the cost budget is advisory, and --strict-data refuses a cost verdict | Project lead | blocks M5 build packet; decided by owner: Owner data-source decision (N41-13) | open | N41-13 |
| OPEN-SKEL-3 | How a task with continuous world parameters declares the finite family that preflight stage 8 searches | The task's own randomization grid, recorded in the witness | Arena lead | blocks preflight stage 8; decided by measurement: preflight stage 8 funding review (N14b-17) | open | N14b-17 |
| OPEN-SKEL-4 | Whether the lattice fill needs anisotropy | Isotropic fraction only, with the assumption printed in the check report | Foundry lead | nothing; decided by measurement: Foundry lattice fabrication study | open | carried in considerations |

## SPARK

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-SPARK-1 | Owner ratification of the architecture decision that GPU backends live in annex workspaces with registered foreign-function capsules, outside the Franken-only core | An exploratory label on GPU results | Owner | blocks M2 exit; decided by owner: Owner ratification of ADR-SPARK-01 (N21c-34) | open | N21c-34 |
| OPEN-SPARK-2 | The compute envelope for gate measurements and training campaigns (classes E0 to E3) | E0: FrankenSim's machine rule for CPU work (16 GiB, 8 cores, one hour), and one device for one hour per GPU job | Owner | blocks GATE-SPARK-03, GATE-SPARK-04, GATE-SPARK-20, GATE-SPARK-21; decided by owner: Owner compute envelope decision E0 to E3 (N21c-35) | open | N21c-35 |
| OPEN-SPARK-3 | The bucket set and the capacities of each reference workload | Links {12, 18, 24, 36, 48, 64}, the same set as the mixed-batch chapter, and the capacities of the performance chapter's reference rows; the M1 pilot may revise the set for both chapters at once | Spark lead | blocks GATE-SPARK-10, M2 profile; decided by gate: GATE-SPARK-10; the M2 profile | open | N21b-18 |
| OPEN-SPARK-4 | Whether the pinned cudarc exposes graph capture and the asynchronous pool calls, and if not whether the capsule may declare them | Preallocated transient buffers and per-launch submission, with the throughput cost disclosed | Spark lead | blocks INT-CUDA-01; decided by gate: INT-CUDA-01 | open | N21b-03 |
| OPEN-SPARK-5 | What Spark does if the Metal gateway admission INT-FT-01 fails, or until the upstream work item FD-FT-01 lands; in the owner's words: whether a Metal binding of our own may be built before that item lands | Stay inside the gateway's limits and accept KILL-METAL's fallback; no Metal binding of our own without an owner decision | Owner | blocks KILL-METAL; decided by owner: Owner decision on Metal binding for KILL-METAL (N21b-09) | open | N21b-09 |
| OPEN-SPARK-6 | Whether the two RTX 4090 of trj allow device-to-device access | Host-staged transfers of small statistics only | Spark lead | blocks GATE-SPARK-07; decided by gate: GATE-SPARK-07 | open | N21c-03 |

## TRAC

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-TRAC-1 | Dense bricks or a sparse brick tree for interior scenes at 1 cm | Dense bricks with a coarse outer level | Traction lead | blocks M3 interior scene memory budget; decided by measurement: Measured memory at M3 | open | N18b-37 |
| OPEN-TRAC-2 | The source of the effective patch radius r_eff: sample geometry, a pressure assumption per material, or a card field | 2a/3 from sample geometry (uniform pressure on a disk of radius a), overridden by a card | Traction lead | blocks GATE-TRAC-04; decided by gate: GATE-TRAC-04 | open | N18a-27 |
| OPEN-TRAC-3 | Provenance for film and soil cards: which measured tables are admitted | Generic ranges labelled assumed, which keep every result Estimated | Project lead | blocks Claims of realism for wet floors and soft ground; decided by owner: Owner film and soil card provenance decision (N18b-36) | open | N18b-36 |
| OPEN-TRAC-4 | The admission bound on scaled stiffness κ·u for f32 tiers | 0.05 | Traction lead | blocks GATE-TRAC-10; decided by gate: GATE-TRAC-10 | open | N18bp4-01 |
| OPEN-TRAC-5 | Witness-migration tolerances: δ_w and the largest normal rotation transported | The sample radius and 30°; beyond them, reset with an event | Traction lead | blocks GATE-TRAC-06; decided by measurement: The sill fixture at M1 (GATE-TRAC-06) | open | N18b-38 |

