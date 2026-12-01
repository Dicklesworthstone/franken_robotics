# FrankenRobotics Open-Question Register

Generated from `registries/open.toml` (`frob.open/1`); do not edit by hand.

## Summary

- Rows: 33 (open=32, decided=0, defaulted=0, closed=1)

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

## TRAC

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-TRAC-1 | Dense bricks or a sparse brick tree for interior scenes at 1 cm | Dense bricks with a coarse outer level | Traction lead | blocks M3 interior scene memory budget; decided by measurement: Measured memory at M3 | open | N18b-37 |
| OPEN-TRAC-2 | The source of the effective patch radius r_eff: sample geometry, a pressure assumption per material, or a card field | 2a/3 from sample geometry (uniform pressure on a disk of radius a), overridden by a card | Traction lead | blocks GATE-TRAC-04; decided by gate: GATE-TRAC-04 | open | N18a-27 |
| OPEN-TRAC-3 | Provenance for film and soil cards: which measured tables are admitted | Generic ranges labelled assumed, which keep every result Estimated | Project lead | blocks Claims of realism for wet floors and soft ground; decided by owner: Owner film and soil card provenance decision (N18b-36) | open | N18b-36 |
| OPEN-TRAC-4 | The admission bound on scaled stiffness κ·u for f32 tiers | 0.05 | Traction lead | blocks GATE-TRAC-10; decided by gate: GATE-TRAC-10 | open | N18bp4-01 |
| OPEN-TRAC-5 | Witness-migration tolerances: δ_w and the largest normal rotation transported | The sample radius and 30°; beyond them, reset with an event | Traction lead | blocks GATE-TRAC-06; decided by measurement: The sill fixture at M1 (GATE-TRAC-06) | open | N18b-38 |

