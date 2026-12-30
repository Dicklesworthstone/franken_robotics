# FrankenRobotics Open-Question Register

Generated from `registries/open.toml` (`frob.open/1`); do not edit by hand.

## Summary

- Rows: 161 (open=157, decided=2, defaulted=0, closed=2)

## ARENA

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-ARENA-1 | Which public task definitions to mirror for comparability | The reward terms of the public velocity-tracking tasks, with no claim of score parity | Arena lead | blocks M2 exit; decided by adr: Record naming the mirrored public tasks with versions and licences, or that none is mirrored (N24c-16) | open | N24c-16 |
| OPEN-ARENA-2 | A permissively licensed hexapod reference model | None; the template stands alone | Arena lead | blocks M4 exit; decided by adr: ADR-OPEN-ARENA-2 states the default or names an admitted model (N24c-16) | open | N24c-16 |
| OPEN-ARENA-3 | The size and composition of the sealed world families, and who holds `qual:admin` (the qualification administrator scope) | The owner alone opens and closes campaigns; one sealed family per task family, sized for 20 requests at 256 clusters; no result is called qualified until a family exists | Project lead | blocks GATE-QUAL-01; decided by owner: Owner-signed decision record on the holders of `qual:admin` and the family sizing, carried into config/qualification.toml (N24c-13) | open | N24c-13 |
| OPEN-ARENA-4 | Whether fixture 2's quadruped is the reference template or a dedicated minimal body | The reference template at a pinned `DesignId` | Arena lead | blocks GATE-ARENA-06; decided by adr: Record naming option A or B from the four measured inputs, accepted by the Arena lead or the owner (N24c-14) | open | N24c-14 |
| OPEN-ARENA-5 | The guard band for boundary atoms on each backend | 2⁻²¹, with CPU re-evaluation of every flagged atom | Spark lead | blocks The device half of GATE-ARENA-03; decided by measurement: Zero final errors on the 65,536-row screen and the atom corpus on every backend, recorded as the M2 part of GATE-ARENA-03 (N24c-15) | open | N24c-15 |

## ATEL

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-ATEL-1 | The loss constants of the promotion decision core and the exchange rate between GPU-seconds and real experiment cost in the experiment-suggestion core | The fixed 30-pair rule and the fixed experiment order | Atelier lead | blocks GATE-ATEL-13; decided by gate: GATE-ATEL-13 (N28c-26) | open | N28c-26 |
| OPEN-ATEL-2 | The definition of a stratum for rank agreement (the mode thresholds are settled at 0.7 and 0.5) | One stratum per morphology class; an unmeasured stratum is `uninformative` | Atelier lead | blocks GATE-ATEL-07; decided by gate: GATE-ATEL-07 (N28c-27) | open | N28c-27 |
| OPEN-ATEL-3 | Whether the siblings `fs-recompute`, `fs-voi` and `fs-race` pass admission through the airlock on the toolchain T | The node record, the closed-form value and the race are implemented locally against the same known answers | Suite lead | blocks GATE-ATEL-12, GATE-ATEL-15; decided by gate: GATE-ATEL-12 and GATE-ATEL-15 (N28c-28) | open | N28c-28 |
| OPEN-ATEL-4 | Whether `result.revalidate` and `mission.revalidate` stay two verbs over one engine or become one verb | Two verbs, one engine | Tether lead | blocks The verb registry freeze at M3; decided by adr: Verb registry freeze at M3 (N28c-29; confirmed by gate register) | open | N28c-29 |
| OPEN-ATEL-5 | The planted winner for morphology classes that have no earlier specialist result | The control is reported `not-run`, and finalists are described as "k survivors" | Arena lead | blocks GATE-ATEL-09 for those classes; decided by gate: GATE-ATEL-09 for classes without an earlier specialist result (N28c-30) | open | N28c-30 |
| OPEN-ATEL-6 | Whether a fine-tune fraction of 5% is the right second rung, or two such rungs are needed | One rung at 5% | Cortex lead | blocks The calibration experiment of the learning chapter; decided by measurement: Calibration experiment of the learning chapter (N28c-31) | open | N28c-31 |

## AUGUR

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-AUGUR-1 | Whether mission-file predicates are written in the requirement language of task files or reference its terms by identifier | Reference by identifier, so that there is one grammar | Arena lead | blocks GATE-AUGUR-01; decided by adr: Decision record of N25d-42: predicates reference requirement terms by identifier | open | N25d-42 |
| OPEN-AUGUR-2 | Whether the linear programs are solved exactly over ℚ or in floating point with rational reconstruction | Floating point in the cone solver, basis reconstruction over ℚ, exact check; a failed reconstruction leaves the cell unresolved | Augur lead | blocks GATE-AUGUR-02; decided by measurement: GATE-AUGUR-02, from the reconstruction failure rate (N25d-43) | open | N25d-43 |
| OPEN-AUGUR-3 | The measured sparsity of the constraint-to-parameter graph for the robot classes, and the coupled dimension that linkage closure adds | Region certificates are refused above six parameters | Augur lead | blocks GATE-AUGUR-09; decided by measurement: The constraint-to-parameter graph of the robot classes (N25e-27), read at GATE-AUGUR-09 | open | N25b-08 |
| OPEN-AUGUR-4 | Whether a quantifier-elimination or satisfiability-modulo-theories engine is a production dependency or only a comparator outside the product | Comparator only; in-tree elimination for small linear systems | Owner | blocks The partial ten-fold gate at M3, KILL-AUGUR-TIE; decided by owner: Owner decision record ADR-OPEN-AUGUR-4, before the suite hash of the M3 partial gate is fixed (N25d-45) | open | N25d-45 |
| OPEN-AUGUR-5 | Sound reachable tubes for contact-rich full-order cells, which no sibling provides | Constructive inclusion is limited to static, quasi-static, finite-game and low-dimensional smooth cells; contact-rich cells stay unresolved with `Tested` trajectories | Augur lead | blocks Inclusion verdicts on contact-rich cells; decided by measurement: Census of unresolved cells by cause on the M3 and M4 mission fixtures, with the re-survey of sibling owners (N25d-44) | open | N25d-44 |
| OPEN-AUGUR-6 | Where the standard-library-only checking code lives, and who writes bundles | Settled by architecture decision ADR-WS-02: `frob-cert` defines and reads the bundle, `frob-lemma` writes it, `frob-verbs` runs the check before an answer returns | none | nothing; decided by adr: ADR-WS-02 | closed (ADR-WS-02) | BD-027 |
| OPEN-AUGUR-7 | The exit code of a mission query that stops on budget with certified cells | Exit 2 with `resolution-unmet`; the certified cells and the unresolved remainder are returned, each cell complete in itself | Tether lead | blocks The registry entry of `mission.synthesize` at M1; decided by adr: Decision record of N25d-46 on the exit code | open | N25d-46 |
| OPEN-AUGUR-8 | Who reviews the primitive equations in a bundle, and whether that review is recorded in the bundle | Unreviewed bundles say so in their flags and cannot be cited under the Proof claim outside the plan's fixtures | Lemma lead | blocks Citing a bundle under the Proof claim; decided by adr: Decision record of N25b-02, with the fail-closed unreviewed marker | open | N25b-02 |
| OPEN-AUGUR-9 | Whether version 1 of the mission file expresses several decision makers with separate histories | The field accepts one decision maker; more than one is refused until the fifth delivery slice | Augur lead | blocks M8 exit; decided by adr: Decision record of N25d-47 | open | N25d-47 |
| OPEN-AUGUR-10 | The compute and calendar envelope for the Moonshot slices (facility co-design, shared-controller information, geometric-phase locomotion, symmetry at contact) | None is funded before its pilot passes | Owner | blocks The M6 epic, The M8 epic; decided by owner: Owner decision per Moonshot item from the N25d-49 brief, recorded through the program queue | open | N25d-49 |
| OPEN-AUGUR-11 | Whether a measure on unresolved sets is standardized (volume in a named chart) | No measure; the caller supplies one in `resolution`, and probability mass is reported only under a supplied weighting | Augur lead | nothing; decided by adr: N25d-48 takes the decision, from the considerations of N25a-33 | open | N25d-48 |

## AUTOPSY

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-AUTOPSY-1 | Default replicate count and perturbation sizes | 8 replicates at 10⁻¹², and 8 at 10⁻⁷ for interventions that change the outcome | Autopsy lead | blocks The attribution pilot; decided by adr: Decision record of N27b-13, from the attribution pilot | open | N27b-13 |
| OPEN-AUTOPSY-2 | Whether one-at-a-time contrasts suffice, which would make pairs optional | Singles and pairs | Autopsy lead | blocks GATE-AUTOPSY-03; decided by adr: Decision record of N27b-13 | open | N27b-13 |
| OPEN-AUTOPSY-3 | Lyapunov exponents of our own controllers and policies on our tiers, which set the usable fork horizon | Leads of at most 2 s, with the growth of placebo separation reported in every attribution | Cortex lead | nothing; decided by measurement: Growth of placebo separation G(W) on reference closed loops (N27b-22) | open | N27b-22 |
| OPEN-AUTOPSY-4 | The size of the snapshot reservoir on each device | Sized by the budget estimator; every other fork point is reconstructed by replay | Chronicle lead | nothing; decided by adr: Carried in the considerations of N27b-27 | open | N27b-27 |

## CHRON

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-CHRON-1 | Column compression without a third-party codec | Uncompressed quantized columns | Chronicle lead | blocks Nothing before M2; decided by measurement: Column compression experiment (N29b-17) | open | N29b-17 |
| OPEN-CHRON-2 | The chunk length L and the depth of the device ring | 256 control ticks per chunk and 2 s of ring | Chronicle lead | blocks GATE-CHRON-04; decided by gate: GATE-CHRON-04 (N29b-18) | open | N29b-18 |
| OPEN-CHRON-3 | Whether identifier types are imported from the sibling `franken_kernel` under the single-version rule for asupersync, or defined locally with the same layout | Defined locally in `frob-core` | Suite lead | blocks GATE-CHRON-10; decided by gate: GATE-CHRON-10 (N29b-09; N34-11 and N33c-27 carry the default) | open | N29b-09 |
| OPEN-CHRON-4 | Retention windows for failure captures and the default store budget on each machine | 30 days and 64 GB | Owner | blocks GATE-CHRON-12; decided by owner: Owner decision record ADR-PROG-11 (N29b-12; owner packet N41-11) | open | N29b-12 |
| OPEN-CHRON-5 | Lease granularity: one generation per run, or one per shard with a versioned world-to-shard map | One per run | Tether lead | blocks GATE-CHRON-04 on two devices; decided by gate: GATE-CHRON-04 on two devices (N29b-19) | open | N29b-19 |

## CORTEX

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-CORTEX-1 | The compute envelope for family-policy pretraining | No pretraining | Owner | blocks GATE-CORTEX-11, Every use of a family policy; decided by owner: Owner decision on the pretraining envelope from the N23b-24 memo; the record's hash is the admission approval token | open | N23b-24 |
| OPEN-CORTEX-2 | The default action law | `latent-then-limit` | Cortex lead | blocks GATE-CORTEX-07; decided by measurement: Five paired seeds per action law on ordinary and tight bounds, recorded in the defaults file with the decision hash (N23b-25) | open | N23b-25 |
| OPEN-CORTEX-3 | The reset schedule for lineages (depth k and audit rate m) | k = 5 and m = 8 | Cortex lead | blocks GATE-CORTEX-13; decided by adr: Record with the per-depth ratio table from the inheritance pilot's chain, or the provisional ratification of the default (N23a-29) | open | N23a-29 |
| OPEN-CORTEX-4 | The adapter's transport: shared device views, or one copy per step across a process boundary | One charged copy per step | Tether lead | blocks GATE-CORTEX-16; decided by adr: ADR-OPEN-CORTEX-4, with the measured copy share on the reference task and the binding question OPEN-WS-5 (N23b-27) | open | N23b-27 |
| OPEN-CORTEX-5 | Default discount rates β and κ per task family | β = 0.5025 /s and κ = 2.565 /s, which give γ = 0.99 and λ = 0.95 at 20 ms | Arena lead | nothing; decided by adr: Discount rates recorded with OPEN-CORTEX-2's defaults file (N23b-25) | open | N23b-25 |
| OPEN-CORTEX-6 | Whether the incumbent wall-clock of GATE-CORTEX-05 is re-measured on our card before M2 | The gate is recorded against the published figure, labelled `published-context`, until the re-measurement exists | Spark lead | blocks Citing GATE-CORTEX-05 as passed; decided by gate: GATE-SPARK-21 (incumbents measured under the disclosure block) | open | N23b-28 |

## FOUNDRY

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-FOUNDRY-1 | Whether the sibling `fs-mesh` produces a conforming mesh of an arbitrary optimized surface | If it does not, the independent check is a second cut-cell solve at another resolution and offset, labelled `check: same-family` | Foundry lead | blocks GATE-FOUNDRY-04; decided by gate: GATE-FOUNDRY-04 (N31b-24) | open | N31b-24 |
| OPEN-FOUNDRY-2 | Which parts catalogue and price data, under what licence | Card references and no prices | Project lead | nothing; decided by owner: Owner decision record ADR-PROG-14 (owner packet N41-13; engineering N31b-25) | open | N41-13 |
| OPEN-FOUNDRY-3 | Which current-capacity table governs conductor sizing | Current density against a limit declared on the cable card, with no capacity claim | Foundry lead | blocks Any conductor capacity claim; decided by adr: Conductor sizing decision record (N31b-26) | open | N31b-26 |
| OPEN-FOUNDRY-4 | Stress-life data for printed material by process and orientation | `fatigue: no-claim` for printed parts | Foundry lead | blocks The fatigue leg of GATE-FOUNDRY-05, for printed fixtures only; decided by gate: Fatigue leg of GATE-FOUNDRY-05 for printed fixtures (N31b-27) | open | N31b-27 |
| OPEN-FOUNDRY-5 | Wear, insulation and cell-fade coefficients with provenance | Generic cards marked `assumed`, which `--strict-data` refuses | Sinew lead | blocks GATE-FOUNDRY-12; decided by gate: GATE-FOUNDRY-12 (N31b-28) | open | N31b-28 |
| OPEN-FOUNDRY-6 | The time budget per bit-vector obligation | 2 s (TARGET); a timeout is undecided and is therefore refused | Lemma lead | blocks GATE-FOUNDRY-11; decided by gate: GATE-FOUNDRY-11 (N31b-29) | open | N31b-29 |

## GAIT

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-GAIT-1 | When the referee route for gait orbits is built | Compliant tiers only | Kinesis lead, with upstream | nothing; decided by adr: ADR-OPEN-GAIT-2 records OPEN-GAIT-1's default with OPEN-GAIT-2's answer (N22c-54) | open | N22c-54 |
| OPEN-GAIT-2 | The norm and tolerance for impact-order sensitivity | The mass norm and 1% of the pre-impact speed | Reflex lead | blocks GATE-GAIT-02; decided by adr: ADR-OPEN-GAIT-2, written before GATE-GAIT-02 is measured (N22c-54) | open | N22c-54 |

## GAUNT

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-GAUNT-1 | Which real-robot dataset, if any, is admitted to the Reality lane first, with what licence and provenance | `reality: no-claim` everywhere; the second-simulator stand-in is labelled `synthetic` | Owner | blocks M5, GATE-GROUND-10; decided by owner: Owner decision packet N41-10 (with N38b-26) | open | N41-10 |
| OPEN-GAUNT-2 | Tolerances for the 133 known-answer rows printed `to set` | The row is not counted as passing | Each owning chapter | blocks GATE-GAUNT-02; decided by gate: GATE-GAUNT-02 and each chapter's known-answer registry bead (N38b-27) | open | N38b-27 |
| OPEN-GAUNT-3 | Negative controls for the 325 known-answer rows printed `none stated`, and mutations for the rows whose stated control is a boundary behaviour | The row supports no gate | Each owning chapter | blocks GATE-GAUNT-01; decided by gate: GATE-GAUNT-01 and each chapter's known-answer registry bead (N38b-28) | open | N38b-28 |
| OPEN-GAUNT-4 | Which incumbent release is the development oracle, and which releases and container digests form the comparator set | No development oracle: pilots that need dynamics before M1 wait for the CPU referee | The rival audit of the ten-fold test | blocks GATE-GAUNT-05, Every pilot that needs dynamics before M1; decided by adr: Decision record of N38b-35 (with N38a-04 and N38a-06) | open | N38b-35 |
| OPEN-GAUNT-5 | The Gauntlet's runtime budget per change, per night and per release on each machine | The `smoke` and `fixtures` tiers per change; everything else nightly | Performance program | blocks The schedule of verification tiers G1 to G5; decided by measurement: Gauntlet tier runtime budget measurement (N38b-36) | open | N38b-36 |
| OPEN-GAUNT-6 | Reconciliation of the known-answer values flagged as inconsistent between a chapter and the suite | The row keeps the printed value and is flagged; the gate cites the derivation file | The lead; the owning chapters | blocks Any gate that cites one of them; decided by adr: Reconciliation register and derivation files (N38b-61) | open | N38b-61 |
| OPEN-GAUNT-7 | The scenario lists of the standard battery for wheeled, tracked, wheel-legged and manipulating classes | The class has no fidelity claim until its battery is frozen | Arena with Kinesis | blocks GATE-FID-01 for wheeled, tracked, wheel-legged and manipulating classes; decided by gate: GATE-FID-01 battery freeze (N38b-37, with N38a-20 which superseded N16b-01) | open | N38b-37 |
| OPEN-GAUNT-8 | Whether 10⁴ scenarios per relation per tier per release is affordable for the metamorphic relations that need the referee | Referee relations run at 10³ and print the reduced count | Performance program | blocks GATE-GAUNT-03; decided by measurement: Metamorphic referee throughput benchmark for GATE-GAUNT-03 (N38b-38) | open | N38b-38 |

## GROUND

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-GROUND-1 | Which public paired simulation-and-reality dataset, if any, has enough robots per class to test exchangeability across units; none was identified | The second-simulator stand-in, labelled `synthetic` | Ground lead | blocks GATE-GROUND-10; decided by gate: GATE-GROUND-10 (N30b-25; owner half is OPEN-GAUNT-1, N41-10 and N38b-26) | open | N30b-25 |
| OPEN-GROUND-2 | Whether any bench hardware (the six optional bench packages) is acquired | None; Reality stays `no-claim` | Project lead; a question for the owner | nothing; decided by owner: Owner decision record ADR-PROG-07 (N30b-26; owner packet N41-10) | open | N30b-26 |
| OPEN-GROUND-3 | Calibration expiry by age and operating hours | 90 days or 200 operating hours, whichever comes first, and always on part replacement | Ground lead | blocks GATE-GROUND-10; decided by gate: GATE-GROUND-10 (N30b-27) | open | N30b-27 |
| OPEN-GROUND-4 | The exchange rate between operator time and GPU-seconds in the experiment table | Real episodes are recommended, never scheduled, and no rate is assumed | Project lead | nothing; decided by adr: Carried in considerations of N30b-09 and N30b-08 (the experiment table it concerns is BD-351) | open | carried in considerations |
| OPEN-GROUND-5 | Who is the authenticated authority that could promote a sibling's estimated candidate | Nobody; every Ground output stays `Estimated` | Lemma lead | blocks Any Ground output above `Estimated`; decided by adr: Ground authority decision record (N30b-28) | open | N30b-28 |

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

## NEMESIS

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-NEMESIS-1 | Sources for the legality bounds of interiors | Bounds are `assumed`, and counterexamples say so | Project lead | blocks Claims that a counterexample is realistic; decided by owner: Owner decision on cited sources for the legality bounds of interiors (N26b-19; decided with OPEN-HAB-1, N19c-30) | open | N26b-19 |
| OPEN-NEMESIS-2 | The distress score when the requirement margin is flat until shortly before failure | No splitting for that requirement; crude sampling | Nemesis lead | blocks GATE-NEMESIS-05; decided by measurement: Experiment choosing a distress score for flat-margin requirements (N26b-20), read at GATE-NEMESIS-05 | open | N26b-20 |
| OPEN-NEMESIS-3 | The compute envelope for a 10⁻⁶ claim, which exceeds the one-hour job rule | Certify to 10⁻⁵ and report 10⁻⁶ as `Estimated` | Project lead | blocks Any certified rate below 10⁻⁵; decided by owner: Owner ruling on the envelope for a 10⁻⁶ certification, with the arithmetic at measured throughput (N26b-21) | open | N26b-21 |
| OPEN-NEMESIS-4 | The sample caps of 10⁶ in the siblings `fs-eproc` and `fs-uq`, and the absence of splitting upstream | Our own exact binomial bound for larger counts; upstream work items FD-FSIM-18 and FD-FSIM-19 are open and no milestone waits on them | Airlock lead | nothing; decided by adr: Admission tests and interim decision of N26b-22 | open | N26b-22 |
| OPEN-NEMESIS-5 | How a hard-world set is carried across a change of robot class or task version | A set belongs to one class and one task version; worlds are re-promoted before they enter another | Arena lead | nothing; decided by adr: Decision and re-promotion path of N26b-23 | open | N26b-23 |

## NUM

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-NUM-1 | Whether an explicit fused multiply-add is ever admitted in batched kernels | No | Spark lead | nothing; decided by measurement: Probe record of fused rounding on each device family (seed BD-017; N21a-10; decision bead needed if reopened) | open | carried in considerations |
| OPEN-NUM-2 | The decision-equivalence thresholds (1% discordant bound and 0.5% net rate) and the ensemble size | As stated, frozen once at M2 with a written rationale | Spark lead | blocks GATE-SPARK-16; decided by gate: GATE-SPARK-16 (N35-11) | open | N35-11 |
| OPEN-NUM-3 | The cell side of anchored positions | 8 m, with the offset centred in [−4, 4) m | Spark lead | nothing; decided by adr: Anchored position cell side contract (N21b-37; BD-157; confirmed by gate register) | open | N21b-37 |
| OPEN-NUM-4 | The limit for `Degraded: ill-conditioned` and the refinement count of the `stiff` profile | Conditioning figure κ̂·u above 0.1; one refinement step | Spark lead | blocks GATE-SPARK-18; decided by gate: GATE-SPARK-18 (N35-29; also N21b-38) | open | N35-29 |

## PERF

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-PERF-1 | The tolerance ratio of 0.67 against the incumbent and the band below it | As stated; below 0.33 KILL-PARITY fires | Performance lead | blocks GATE-SPARK-03; decided by gate: GATE-SPARK-03 and KILL-PARITY (N36-24; confirmed by gate register) | open | N36-24 |
| OPEN-PERF-2 | Which incumbent revisions and configurations are the comparators | The revisions in the source register, frozen by the ten-fold protocol before any paired run | Gauntlet lead | blocks GATE-SPARK-21; decided by gate: GATE-SPARK-21 (N36-25) | open | N36-25 |
| OPEN-PERF-3 | A credible energy source on each machine | A named gap in every disclosure block | Performance lead | nothing; decided by adr: Carried in considerations of N36-13 (the disclosure block of the harness BD-216) | open | carried in considerations |
| OPEN-PERF-4 | How the reference performance rows are restated if the default physics step moves from 2 ms (OPEN-KIN-1) | Every row is restated with its new decimation before any gate cites it | Performance lead | blocks Every gate that cites the reference rows; decided by adr: Reference performance restatement rule (N36-26, with N16a-16) | open | N36-26 |

## PHYLUM

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-PHYLUM-1 | The registered default bucket set and the padding-waste limit | Buckets {12, 18, 24, 36, 48, 64} degrees of freedom and 25% waste; beyond that the planner refuses (FROB-REF-741) | Phylum lead | blocks M2 bucket set; decided by pilot: The M1 pilot of padding overhead and bucket count | open | N17b-11 |
| OPEN-PHYLUM-2 | Run length per model, 16 or 32 worlds | 32 on CUDA; the device's reported execution width on Metal | Phylum lead | blocks M2 profile; decided by measurement: The M2 profile | open | N17b-11 |
| OPEN-PHYLUM-3 | The compute envelope for the head-to-head and for pretraining populations | The one-device, one-hour rule, which admits the pilot and not the full experiment | Owner | blocks GATE-PHYLUM-03; decided by owner: Owner compute-envelope decision for GATE-PHYLUM-03 (N17b-07) | open | N17b-07 |
| OPEN-PHYLUM-4 | Which incumbents and versions fill arms C and D of the head-to-head | None; the arms report not run | Gauntlet lead | blocks Phylum head-to-head arms C and D; decided by measurement: Frozen with the rival audit of the ten-fold test before any run | open | N17b-08 |
| OPEN-PHYLUM-5 | Whether contact capacity needs its own bucket axis | No; one axis on degrees of freedom, with capacities from the largest member | Phylum lead | blocks M2 overflow and padding review; decided by measurement: Overflow and padding statistics at M2 | open | N17b-11 |

## PROG

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-PROG-1 | Public or private repository, the licence file, and who outside the program can replicate the ten-fold result | Private; the suite's licence file; the replication kit and `frob-verify` are the artifacts prepared for a third party | Owner | blocks First push, The pin freeze of M7; decided by owner: Owner decision record ADR-OPEN-PROG-1 (N41-05); asked at M0 and again before the M7 pin freeze | open | N41-05 |
| OPEN-PROG-2 | The adjudicating simulator and the neutral party for the ten-fold test: which evaluator, independent of both arms, runs the acceptance batteries; who seals the suite, holds the receipts and releases them after both arms close | A pinned incumbent CPU engine that neither arm trains in, run by a fresh-context session with no write access to either arm; ratios labelled `self-adjudicated` | Owner | blocks The M3 partial gate, The M7 tournament, GATE-TENFOLD-05; decided by owner: Owner decision record ADR-OPEN-PROG-2 (N41-06; also settles aliases OPEN-TENFOLD-1 / N39b-26 and OPEN-TENFOLD-2 / N39b-27) | open | N41-06 |
| OPEN-PROG-3 | Whether the Gymnasium-compatible adapter ships as a supported binding | Built and gated for the ten-fold test and for conformance only; not a supported public surface; no interpreter in any `frob` binary | Owner | blocks M3; decided by owner: Owner decision record ADR-OPEN-PROG-3 (N41-07) | open | N41-07 |
| OPEN-PROG-4 | Approval of compute for the rank-agreement experiment (about forty per-design trainings in one morphology class; about 5 device-hours where specialists are reused and about 45 otherwise) | Not run above the default envelope; cheap rungs are `uninformative` | Owner | blocks GATE-CORTEX-12, GATE-ATEL-07; decided by owner: Owner decision record ADR-OPEN-PROG-4 (N41-08) | open | N41-08 |
| OPEN-PROG-5 | The order in which admitted Moonshot items become active under the cap of four | None before its pilot passes; then the order in which the frontier milestones list their epics | Owner | blocks M6, M8; decided by owner: Owner decision record ADR-OPEN-PROG-5 (N41-09) | open | N41-09 |

## REFLEX

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-REFLEX-1 | Whether the predictive controller runs on device | The single-step program on every tier; the predictive controller on CPU tiers only until measured | Reflex lead | blocks M3 exit; decided by measurement: End-state agreement, digest invariance, added step cost and memory per device family, measured against the CPU tiers (N22c-50) | open | N22c-50 |
| OPEN-REFLEX-2 | The rank-agreement thresholds of GATE-REFLEX-04: the pair (0.7, 0.5) or the pair (0.6, 0.3) | The stricter pair (0.7 to select, 0.5 to discard), fixed before data; until the gate has run the baseline rung discards only | Reflex lead | blocks GATE-REFLEX-04; decided by adr: ADR fixing the pair before the first rank-agreement measurement on the project's engine (N22c-51) | open | N22c-51 |
| OPEN-REFLEX-3 | The learned residual's authority ρ per channel | 0.3 of range | Reflex lead | blocks GATE-REFLEX-05; decided by adr: ADR stating ρ, the saturation flag threshold and the evidence, before GATE-REFLEX-05's digests are recorded (N22c-52) | open | N22c-52 |
| OPEN-REFLEX-4 | Whether screening by the sampling controller needs a 4 ms planning step | 20 ms, labelled in the controller identity, with results flagged `model-privileged` | Reflex lead | blocks GATE-REFLEX-06; decided by measurement: Paired comparison of the 20 ms and 4 ms planning steps, 90 episodes each (N22c-53) | open | N22c-53 |

## SAFE

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-SAFE-1 | Which weight layout and which policy architectures are on the allowlist at M2 | The single layout and family of the learning chapter's reference policy | Cortex lead | blocks GATE-SAFE-07; decided by gate: GATE-SAFE-07 (N37-08) | open | N37-08 |
| OPEN-SAFE-2 | Whether policy weights trained in a private or research-only scene inherit its mark and licence set | They inherit both | Owner | blocks GATE-SAFE-04, GATE-SAFE-05; decided by owner: Owner decision record ADR-PROG-08 (N37-20; owner packet N41-11) | open | N37-20 |
| OPEN-SAFE-3 | Whether sandboxed custom reward terms are admitted, and in what sandbox | Not admitted; the closed expression language only | Owner | blocks M4; decided by owner: Owner decision record ADR-PROG-09 (N37-09; owner packet N41-11) | open | N37-09 |
| OPEN-SAFE-4 | Retention periods for job logs, idempotency keys and retired confirmation clusters | Job logs and keys for 30 days; retired clusters sealed indefinitely | Owner | blocks M3; decided by owner: Owner decision record ADR-PROG-10 (N37-30; owner packet N41-11) | open | N37-30 |

## SENS

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-SENS-1 | The default policy for clock events inside a step on throughput tiers | hold, with recorded lateness | Kinesis and Sensorium leads | blocks GATE-SENS-04; decided by gate: GATE-SENS-04 | open | N20a-12 |
| OPEN-SENS-2 | The limit on the clock lattice and the menu of declared rationals for common device rates | Lattice denominator Q at most 2⁴⁰ | Sensorium lead | blocks M2 sensor clock lattice; decided by measurement: M2 clock-lattice review (N20b-24) | open | N20b-24 |
| OPEN-SENS-3 | Whether observation age is a default policy input | Always in telemetry; given to a policy only when its schema declares it | Sensorium lead | blocks M3 latency-randomizing tasks; decided by measurement: M3 latency-randomizing tasks review (N20b-25) | open | N20b-25 |
| OPEN-SENS-4 | Which sensor and optical cards ship with datasheet or measured fields | All assumed; Reality no-claim (FROB-REF-447) | Project lead | blocks Any Reality claim that depends on sensing; decided by owner: Owner sensor and optical card provenance decision (N20a-32) | open | N20a-32 |
| OPEN-SENS-5 | Whether glass reports the stronger return or draws between returns | The stronger return, deterministic | Sensorium lead | blocks M5 optical glass return calibration; decided by measurement: A measured card for one depth camera and one lidar | open | N20b-27 |

## SHIELD

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-SHIELD-1 | Where absorber envelopes come from before any bench data exist | `assumed` cards and `Estimated` claims | Sinew lead, with Ground | blocks Any energy claim above `Estimated`; decided by adr: ADR-OPEN-SHIELD-1 naming the admitted sources and the envelope-forming rule (N22b-17) | open | N22b-17 |
| OPEN-SHIELD-2 | The calibration level α and the per-episode violation budget of runtime shields | α = 10⁻³ and a budget of 10⁻³ per episode | Owner | blocks GATE-SHIELD-03, GATE-SHIELD-04; decided by owner: Owner decision record ADR-OPEN-SHIELD-2, signed before the first gate episode of GATE-SHIELD-03 or GATE-SHIELD-04 (N22b-27) | open | N22b-27 |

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

## SUITE

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-SUITE-1 | Which asupersync version the whole graph resolves to | The one published version that the upstream work item FD-ASUP-01 aligns the siblings on; until it lands, whatever FrankenSim's pinned commit builds with (0.6.2 by path on the day of writing) | Build lead | blocks INT-ASUP-01; decided by gate: INT-ASUP-01 (N33c-35) | open | N33c-35 |
| OPEN-SUITE-2 | Decided by the owner on 2026-11-22 and kept as a recorded decision. The question was whether the core moves to a nightly at or above 1.100 so that `frob-mcp` may join the core graph | Decision: one toolchain T for the whole build graph, chosen at INT-TOOLCHAIN-01 in the stated order of candidates; fastmcp_rust is brought onto T by FD-FMCP-01; `frob-mcp` is a member of the core graph and runs verbs in process. Cost: the upstream work of FD-FMCP-01 and FD-ASUP-01 at M0; KILL-MCP's fallbacks if INT-FMCP-01 cannot pass | Owner | blocks INT-TOOLCHAIN-01, INT-FMCP-01; decided by owner: Owner decision on 2026-11-22 (docs/adr/ADR-OPEN-SUITE-2.md); confirmed by INT-TOOLCHAIN-01 and INT-FMCP-01 (N41-14) | decided (docs/adr/ADR-OPEN-SUITE-2.md) | N41-14 |
| OPEN-SUITE-3 | Whether a dirty asupersync checkout is acceptable for development builds between receipts | Yes for development, with the tree hash in the receipt; no gate records a PASS | Owner | blocks INT-FSIM-01; decided by owner: Owner decision at INT-FSIM-01 (N33c-33) | open | N33c-33 |
| OPEN-SUITE-4 | The alias set of `frob_core::qty`, and whether it stays within 64 | The quantities used by the algebra, design, actuator, dynamics, mixed-batch and contact chapters only | Marrow lead | blocks INT-TOOLCHAIN-01; decided by gate: INT-TOOLCHAIN-01 (N33c-04) | open | N33c-04 |
| OPEN-SUITE-5 | The budget for the cold build of the M1 closure on the build workers | The machine envelope: one hour, 16 GiB, 8 cores | Owner | blocks INT-FSIM-01; decided by owner: Owner decision at INT-FSIM-01 (N33c-34) | open | N33c-34 |
| OPEN-SUITE-6 | Whether computational crates take asupersync's `Cx` or a capability-free token from `frob-core` | `Cx` wherever cancellation is observed; the token only if INT-ASUP-01 fails after FD-ASUP-01 and a fallback splits the graph | Tether lead | blocks INT-ASUP-01; decided by gate: INT-ASUP-01 (N33c-35) | open | N33c-35 |

## TENFOLD

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-TENFOLD-3 | Who the rival advocates are, and their budget | Agent sessions that have contributed nothing to FrankenRobotics, 40 device-hours per stratum, and the label `rival: internally advocated` on every result | Owner | blocks GATE-TENFOLD-04; decided by owner: Owner decision packet N41-15 (with N39b-28) | open | N41-15 |
| OPEN-TENFOLD-4 | The compute envelope for the partial gate and the tournament: a campaign class for each run, and the pretraining class where an arm builds a standing asset | Nothing above the default class runs, the gate is recorded as `not run`, and M3 does not exit | Owner | blocks GATE-TENFOLD-06, GATE-TENFOLD-07; decided by owner: Owner decision packet N41-15 (with N39b-29) | open | N41-15 |
| OPEN-TENFOLD-5 | The deadline H of each stratum | Three times the frozen rival's median development time, rounded up to half an hour, and raised until the horizon cap is at least 10 | The adjudicator | blocks GATE-TENFOLD-04; decided by gate: GATE-TENFOLD-04 from the development suite (N39b-30) | open | N39b-30 |
| OPEN-TENFOLD-6 | The agent model, its revision and its caps | The agent the project itself is developed with at the gate's date, pinned; one agent only, with the result stated as conditional on it | Owner | blocks Every freeze; decided by owner: Owner decision packet N41-15 (with N39b-31) | open | N41-15 |
| OPEN-TENFOLD-7 | Incumbent licences: whether each permits publishing a comparison, and what the kit may carry | Revisions and fetch instructions only; an incumbent whose licence forbids publication is replaced by the next strongest, and the replacement is printed | Project lead | blocks GATE-TENFOLD-01; decided by adr: Licence review decision record for GATE-TENFOLD-01 (N39b-32) | open | N39b-32 |
| OPEN-TENFOLD-8 | Ratification of the thresholds 3 and 10, the guard floor 5, the tie factor 1.5, the margin 0.05 and the limit of four confirmatory cells | As written | Owner | blocks The first suite hash; decided by owner: Owner decision packet N41-15 (with N39b-33) | open | N41-15 |
| OPEN-TENFOLD-9 | Whether arm D, the product's own layer over an incumbent engine, is built | Not built unless arm C ties on a stratum | Tether lead | nothing; decided by adr: Carried in considerations of N39a-21 and N39b-07 (the arms epic is BD-430) | open | carried in considerations |

## TETHER

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-TETHER-1 | Decided with OPEN-SUITE-2 by the owner on 2026-11-22 and kept as a recorded decision. The question was whether `frob-mcp` can link handler crates in process | Decision: `frob-mcp` is a member of the core graph and runs verbs in process, once the upstream work item FD-FMCP-01 has brought fastmcp_rust onto T; KILL-MCP's fallbacks if the admission INT-FMCP-01 cannot pass | Tether lead | blocks INT-FMCP-01; decided by owner: Owner decision on 2026-11-22 with OPEN-SUITE-2 (docs/adr/ADR-OPEN-SUITE-2.md); confirmed by INT-FMCP-01 (N41-14) | decided (docs/adr/ADR-OPEN-SUITE-2.md) | N41-14 |
| OPEN-TETHER-2 | Whether the agent harnesses in use speak one of the two protocol eras the library serves, and act on catalog-changed notifications | Static clusters by launch flag, plus `verb_invoke` | Tether lead | blocks GATE-TETHER-12; decided by gate: GATE-TETHER-12 (N32a-12) | open | N32a-12 |
| OPEN-TETHER-3 | The default and maximum of `sync_wait_ms`, against measured agent turn time and measured verb latency | 5,000 and 30,000 | Tether lead | blocks GATE-TETHER-13; decided by gate: GATE-TETHER-13 (N32a-33) | open | N32a-33 |
| OPEN-TETHER-4 | The slot reserve, per-environment job cap, quantum and ageing period of the daemon's dispatch, from the M2 queue trace | 5%, 64, 5 s, 600 s | Daemon lead | blocks GATE-TETHER-10; decided by gate: GATE-TETHER-10 from the M2 queue trace (N32a-22) | open | N32a-22 |
| OPEN-TETHER-5 | Whether the peer link between the two machines earns its upkeep | Standalone machines | Owner | blocks M4; decided by owner: Owner decision record ADR-PROG-12 (owner packet N41-12; engineering N32a-34) | open | N41-12 |

## TRAC

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-TRAC-1 | Dense bricks or a sparse brick tree for interior scenes at 1 cm | Dense bricks with a coarse outer level | Traction lead | blocks M3 interior scene memory budget; decided by measurement: Measured memory at M3 | open | N18b-37 |
| OPEN-TRAC-2 | The source of the effective patch radius r_eff: sample geometry, a pressure assumption per material, or a card field | 2a/3 from sample geometry (uniform pressure on a disk of radius a), overridden by a card | Traction lead | blocks GATE-TRAC-04; decided by gate: GATE-TRAC-04 | open | N18a-27 |
| OPEN-TRAC-3 | Provenance for film and soil cards: which measured tables are admitted | Generic ranges labelled assumed, which keep every result Estimated | Project lead | blocks Claims of realism for wet floors and soft ground; decided by owner: Owner film and soil card provenance decision (N18b-36) | open | N18b-36 |
| OPEN-TRAC-4 | The admission bound on scaled stiffness κ·u for f32 tiers | 0.05 | Traction lead | blocks GATE-TRAC-10; decided by gate: GATE-TRAC-10 | open | N18bp4-01 |
| OPEN-TRAC-5 | Witness-migration tolerances: δ_w and the largest normal rotation transported | The sample radius and 30°; beyond them, reset with an event | Traction lead | blocks GATE-TRAC-06; decided by measurement: The sill fixture at M1 (GATE-TRAC-06) | open | N18b-38 |

## WS

| Identifier | Question | Default | Owner | Blocks / Decided By | Status | Deciding Bead |
|---|---|---|---|---|---|---|
| OPEN-WS-1 | The rank order inside layers 4 and 5, where the product chapters may need edges the crate map did not foresee | The order of the crate map; a change is an ADR | Build lead | blocks The first contract of each crate; decided by adr: Crate map ADR (N34-02; BD-003) | open | N34-02 |
| OPEN-WS-2 | Whether `frob-tui` stays in the core workspace or becomes an annex | Core. If the admission INT-FTUI-01 shows that frankentui does not build on T, the remedy is an upstream change in frankentui or the toolchain train, with no dashboard until it lands | Tether lead | blocks INT-FTUI-01; decided by pilot: INT-FTUI-01 pilot (N33c-23; KILL-TUI N32b-31; dashboard BD-300) | open | N33c-23 |
| OPEN-WS-3 | The stable release named in `frob-cert`'s toolchain file | The newest stable release on the day of its first commit, then moved only by ADR | Lemma lead | blocks The first commit of `frob-cert`; decided by adr: frob-cert toolchain file ADR (BD-026; N34-25) | open | BD-026 |
| OPEN-WS-4 | Whether the mission file format is owned by `frob-spec` or by `frob-mission` | `frob-spec`, so that there is one parser for requirement terms | Augur lead | blocks The contract of `frob-spec`; decided by adr: Contract of frob-spec (N24a-01; N34-19) | open | N24a-01 |
| OPEN-WS-5 | Whether the Gymnasium adapter binds in process or across a process boundary | Across a process boundary with shared array files, so that no interpreter is ever in a `frob` binary | Cortex lead | blocks The adapter's contract; decided by adr: Gymnasium adapter contract (N23b-27) | open | N23b-27 |

## Owner-input calendar

An answer is wanted at the exit of the milestone in the first column; the exit before it prints the row as "asked now". Defaults are read from the questions above.

| Owner input of | Asked | Default if undecided | What the default costs |
|---|---|---|---|
| M0 | OPEN-SPARK-1: Ratify GPU backends in annex workspaces with registered foreign-function capsules, outside the Franken-only core. | An exploratory label on GPU results | No Performance or Parity claim rests on a device result, and M2 exits in its no-GPU variant. |
| M0 | OPEN-SPARK-2: Approve the compute envelope classes: E1 for a named gate measurement, E2 for a design campaign, E3 for pretraining one family policy. | E0: FrankenSim's machine rule for CPU work (16 GiB, 8 cores, one hour), and one device for one hour per GPU job | The throughput and scaling gates, the head-to-head and every campaign cannot run as specified. |
| M0 | OPEN-PROG-1: Before the first push: is the repository public or private, which licence file does it carry, and who outside the program can replicate the ten-fold result? | Private; the suite's licence file; the replication kit and `frob-verify` are the artifacts prepared for a third party | A private repository cannot be independently confirmed. |
| M0 | OPEN-SUITE-3: Is a dirty sibling checkout acceptable for development builds between receipts?<br>OPEN-SUITE-5: What may the cold build of the M1 closure cost on the build workers? | OPEN-SUITE-3: Yes for development, with the tree hash in the receipt; no gate records a PASS<br>OPEN-SUITE-5: The machine envelope: one hour, 16 GiB, 8 cores | OPEN-SUITE-3: A gate run waits for a clean tree.<br>OPEN-SUITE-5: KILL-FSIM fires if the cold check exceeds the envelope. |
| M0 | OPEN-PERF-2: Which incumbent revisions and configurations are the comparators? | The revisions in the source register, frozen by the ten-fold protocol before any paired run | Nothing beyond the default itself. |
| M1 | OPEN-PROG-4: Approve the rank-agreement experiment: about forty per-design trainings in one morphology class, about 5 device-hours where specialists are reused and about 45 otherwise. | Not run above the default envelope; cheap rungs are `uninformative` | The decisive early experiment of the program is late, and the lever "train few designs" stays a hypothesis. |
| M1 | Read the measured M0 ledger against the expected ranges of each mission class: does the thesis table still stand? | The thesis table is replaced by the measured rows as they are, and no stratum is re-weighted or dropped | Nothing beyond the default itself. |
| M1 | OPEN-TENFOLD-4: Early notice, because this default can hold a milestone: the compute envelope of the partial ten-fold gate and of the tournament, a campaign class for each run and the pretraining class where an arm builds a standing asset. | Nothing above the default class runs, the gate is recorded as `not run`, and M3 does not exit | M3 does not exit while no stratum of the partial gate has a record. |
| M2 | OPEN-SPARK-1: Second listing: the answer was due at M0, and this is the exit at which its default bites. | An exploratory label on GPU results | No Performance or Parity claim rests on a device result, and M2 exits in its no-GPU variant. |
| M2 | OPEN-SPARK-5: May a Metal binding of our own be built before the upstream work on the Metal gateway (FD-FT-01) lands? | Stay inside the gateway's limits and accept KILL-METAL's fallback; no Metal binding of our own without an owner decision | The Mac may be a development and replay tier only. |
| M2 | OPEN-TENFOLD-3: Who are the rival advocates, and what is their budget?<br>OPEN-TENFOLD-4: What compute may the partial gate and the tournament use?<br>OPEN-TENFOLD-6: Which agent model, at which revision and with which caps, runs both arms?<br>OPEN-TENFOLD-8: Ratify the thresholds 3 and 10, the guard floor 5, the tie factor 1.5, the margin 0.05 and the limit of four confirmatory cells. | OPEN-TENFOLD-3: Agent sessions that have contributed nothing to FrankenRobotics, 40 device-hours per stratum, and the label `rival: internally advocated` on every result<br>OPEN-TENFOLD-4: Nothing above the default class runs, the gate is recorded as `not run`, and M3 does not exit<br>OPEN-TENFOLD-6: The agent the project itself is developed with at the gate's date, pinned; one agent only, with the result stated as conditional on it<br>OPEN-TENFOLD-8: As written | OPEN-TENFOLD-3: Every ten-fold result carries the label "rival: internally advocated".<br>OPEN-TENFOLD-4: Strata that need a device are not run at the partial gate, and M3 does not exit while no stratum has a record.<br>OPEN-TENFOLD-6: Results are conditional on one agent.<br>OPEN-TENFOLD-8: The thresholds stand as written. |
| M2 | OPEN-PHYLUM-3: What compute may the mixed-batch head-to-head and the pretraining populations use? | The one-device, one-hour rule, which admits the pilot and not the full experiment | KILL-PHYLUM is decided on the pilot alone. |
| M2 | OPEN-PROG-2: Which simulator adjudicates the ten-fold test, and which neutral party seals the suite and holds the receipts? An answer is needed before any sealed world family exists. | A pinned incumbent CPU engine that neither arm trains in, run by a fresh-context session with no write access to either arm; ratios labelled `self-adjudicated` | The words "independently accepted" are not used, and the partial gate at M3 is a rehearsal. |
| M2 | OPEN-ARENA-3: Who holds qual:admin, and how large are the sealed world families and what is in them? | The owner alone opens and closes campaigns; one sealed family per task family, sized for 20 requests at 256 clusters; no result is called qualified until a family exists | Nothing is called qualified until a family exists. |
| M2 | OPEN-CHRON-4: How long are failure captures kept, and how large may the store grow on each machine?<br>OPEN-SAFE-2: Do policy weights trained in a private or research-only scene inherit its mark and licence set?<br>OPEN-SAFE-3: Are sandboxed custom reward terms admitted, and in which sandbox?<br>OPEN-SAFE-4: How long are job logs, idempotency keys and retired confirmation clusters kept? | OPEN-CHRON-4: 30 days and 64 GB<br>OPEN-SAFE-2: They inherit both<br>OPEN-SAFE-3: Not admitted; the closed expression language only<br>OPEN-SAFE-4: Job logs and keys for 30 days; retired clusters sealed indefinitely | OPEN-CHRON-4: Nothing beyond the default itself.<br>OPEN-SAFE-2: Nothing beyond the default itself.<br>OPEN-SAFE-3: Nothing beyond the default itself.<br>OPEN-SAFE-4: Nothing beyond the default itself. |
| M3 | OPEN-CORTEX-1: What compute may pretraining a family policy use? Proposed: one class, 200 designs, at most 60 GPU-hours of pretraining and 40 for specialists. M4 needs the answer on its first day. | No pretraining | No family policy exists, and M4 exits in its variant with specialists and inheritance. |
| M3 | OPEN-PROG-3: Does the Gymnasium-compatible adapter ship as a supported, published binding? | Built and gated for the ten-fold test and for conformance only; not a supported public surface; no interpreter in any `frob` binary | External learning stacks have no supported route into the environment. |
| M3 | OPEN-AUGUR-4: Is a quantifier-elimination or SMT engine a production dependency, or only a comparator? | Comparator only; in-tree elimination for small linear systems | Some family cells stay unresolved that a general solver would close; KILL-AUGUR-TIE depends on it. |
| M3 | OPEN-HAB-1: Name one cited source for the dimensional norms of buildings and workplaces.<br>OPEN-HAB-4: Name one cited source for retrofit prices and legality constraints.<br>OPEN-SKEL-2: Name one cited source for card prices, and its licence.<br>OPEN-FOUNDRY-2: Name one pinned, licensed parts catalogue with price data. | OPEN-HAB-1: Generic ranges labelled assumed; realism claims refused<br>OPEN-HAB-4: Prices assumed; constraints marked unchecked in every report<br>OPEN-SKEL-2: Prices are assumed, the cost budget is advisory, and --strict-data refuses a cost verdict<br>OPEN-FOUNDRY-2: Card references and no prices | OPEN-HAB-1: No claim about realism in a published report.<br>OPEN-HAB-4: No claim about cost in a published report, and --strict-data refuses a cost verdict.<br>OPEN-SKEL-2: No claim about cost in a published report, and --strict-data refuses a cost verdict.<br>OPEN-FOUNDRY-2: The bill of materials of a build packet carries no prices. |
| M3 | OPEN-SHIELD-2: Set the calibration level α and the violation budget per episode of the runtime shields. | α = 10⁻³ and a budget of 10⁻³ per episode | Nothing beyond the default itself. |
| M3 | OPEN-NEMESIS-3: Approve the compute for a certified failure rate of 10⁻⁶. | Certify to 10⁻⁵ and report 10⁻⁶ as `Estimated` | The lowest certified rate is 10⁻⁵. |
| M4 | OPEN-SINEW-1: Which real actuator parts enter the catalogue, under which data licence?<br>OPEN-SENS-4: Which sensor and optical cards enter the catalogue, under which data licence?<br>OPEN-TRAC-3: Which measured film and soil tables are admitted, under which data licence? | OPEN-SINEW-1: Generic classes only<br>OPEN-SENS-4: All assumed; Reality no-claim (FROB-REF-447)<br>OPEN-TRAC-3: Generic ranges labelled assumed, which keep every result Estimated | OPEN-SINEW-1: Every result that depends on them stays Estimated.<br>OPEN-SENS-4: Every result that depends on them stays Estimated, and Reality claims are refused.<br>OPEN-TRAC-3: Every result that depends on them stays Estimated, and claims of realism are refused. |
| M4 | OPEN-TETHER-5: Does the peer link between the two machines earn its upkeep? | Standalone machines | The fleet scheduler assigns jobs by the role table only. |
| M4 | OPEN-NEMESIS-3: Second listing: approve the compute for a certified failure rate of 10⁻⁶. | Certify to 10⁻⁵ and report 10⁻⁶ as `Estimated` | The lowest certified rate is 10⁻⁵. |
| M4 | OPEN-PROG-5: Before M5 closes: in which order do admitted Moonshot items become active under the cap of four? | None before its pilot passes; then the order in which the frontier milestones list their epics | Nothing on the critical path. |
| M5 | OPEN-HAB-4: Second listing: name one cited source for retrofit prices and legality constraints.<br>OPEN-SKEL-2: Second listing: name one cited source for card prices, and its licence.<br>OPEN-FOUNDRY-2: Second listing: name one pinned, licensed parts catalogue with price data. | OPEN-HAB-4: Prices assumed; constraints marked unchecked in every report<br>OPEN-SKEL-2: Prices are assumed, the cost budget is advisory, and --strict-data refuses a cost verdict<br>OPEN-FOUNDRY-2: Card references and no prices | OPEN-HAB-4: No claim about cost in a published report, and --strict-data refuses a cost verdict.<br>OPEN-SKEL-2: No claim about cost in a published report, and --strict-data refuses a cost verdict.<br>OPEN-FOUNDRY-2: The bill of materials of a build packet carries no prices. |
| M5 | OPEN-GAUNT-1: Which real-robot dataset, if any, enters the Reality lane first, with which licence and provenance? | `reality: no-claim` everywhere; the second-simulator stand-in is labelled `synthetic` | No Reality claim, and the first-real-cell gate stays an import lane. |
| M5 | OPEN-GROUND-2: Is any bench hardware acquired? Sourcing may start at M0. | None; Reality stays `no-claim` | The optional bench packages never run. |
| M5 | OPEN-HAB-5: Which reconstruction package, at which version, is the import contract? | The walkthrough twin package; the drone route when it publishes geometry | Nothing beyond the default itself. |
| M6 | OPEN-AUGUR-10: What compute may the Moonshot mission slices use? | None is funded before its pilot passes | Nothing on the critical path. |
| M6 | OPEN-PROG-5: Confirm or change the order in which admitted Moonshot items become active. | None before its pilot passes; then the order in which the frontier milestones list their epics | Nothing on the critical path. |
| M7 | OPEN-PROG-2: Confirm the adjudicating simulator and the neutral party before the suite is sealed. | A pinned incumbent CPU engine that neither arm trains in, run by a fresh-context session with no write access to either arm; ratios labelled `self-adjudicated` | Every ratio stays labelled "self-adjudicated". |
| M7 | OPEN-PROG-1: Before the pins are frozen: public or private, the licence file, and who can replicate the ten-fold result? | Private; the suite's licence file; the replication kit and `frob-verify` are the artifacts prepared for a third party | A private repository cannot be independently confirmed. |
| M7 | OPEN-TENFOLD-4: What compute may the tournament use? By default 24 mission families per cell, at least 32 for a population result, on both machines. | Nothing above the default class runs, the gate is recorded as `not run`, and M3 does not exit | Fewer strata: the others are declared not run with the reason. |
| M8 | Which epics are funded, and is an envelope of the pretraining class approved for any pretraining? | The epic is not funded | The Moonshot capability does not exist. |
| M8 | OPEN-PROG-5: Confirm the order in which the frontier epics become active under the cap of four. | None before its pilot passes; then the order in which the frontier milestones list their epics | Nothing on the critical path. |

