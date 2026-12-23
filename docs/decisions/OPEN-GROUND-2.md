# Should we acquire bench hardware?

**Open for the project lead.** The default funds no real runs and leaves
`reality: no-claim` in place. The M4 owner packet asks for a decision by M5.
Borrowed robot time counts as acquisition. No package gates a release.

## Where a first measurement helps

For two close finalists in an uncalibrated cell, **20 real pairs are worth
about three times all remaining simulation** in the plan's worked example.
Their expected values of sample information are 0.0251 and 0.0084. After
calibration reduces the uncertainty in the reality gap from 0.10 to 0.02,
the same real batch is worth 0.0035 and simulation is still worth 0.0084.
These are illustrative score gains. The planner recommends experiments
without scheduling them or converting operator time to compute.

Start with A for a drive question, add B for contact and C for the cart
decision. C reuses the first fixture and is the cheapest route to a
calibrated whole-system cell. A single day can settle a ranking while still
leaving too few pairs for a band. Choose D separately for a tolerance
question. E and F need named cells and access to whole robots.

## Options

Costs below are incremental per unit, material pair and condition, part or
cell as applicable. Days in the cost column are operator days. Lead time
is elapsed time to arrange access and prepare the rig. All ranges are
preliminary planning assumptions for the Ground lead to confirm before
the M4 packet. Keep each estimate marked `assumed` until a dated quote
replaces it. The claims require successful admission and scoring.

| Option | Rig | Measures | Completion condition | What becomes sayable | What stays `no-claim` | Fields eligible for `measured` | Cost band | Lead time |
|---|---|---|---|---|---|---|---|---|
| None | No rig | No observations | Synthetic rehearsal only | The workflow ran on a twin | All physical claims | None | 0 episodes, 0 parts, 0 days | 0 days |
| A | Actuator stand with known payload inertia | Current, encoder, bus voltage and optional torque | Score a sealed held-out trajectory, record the energy check and admit or reject the card with reasons | Dynamics of this unit in the stand cell if admitted | Contact, whole robots and class-wide performance | This unit's actuator card, only identified fields with dataset and cell | `assumed` 16–32 episodes, 1 actuator and 1 payload, 4–5 days | `assumed` 1–3 weeks |
| B | Incline and drag sled with interchangeable samples | Slip angle in both directions, drag at two normal loads and driven traction | Estimate a friction interval per pair and separate friction from the torque limit using both regimes | Friction for the tested pair in the tested condition | Other pairs and whole robots | The pair's interface card, with the actuator prior retained | `assumed` 42–84 episodes, 2 samples and 2 weights, 2–4 days | `assumed` 1–3 weeks |
| C | One cart with 60 mm and 75 mm front wheels, a 12 mm sill and a dock | Current, encoders, voltage and crossing time with bracketing marks | Score frozen predictions and the A/B ranking on the same sealed day, reporting confirmation, reversal or an inconclusive result | A whole-system comparison of the two design cells at the registered margin | Legged robots, other tasks and any unsupported band | Identified motor fields on this cart only, no automatic upgrade from ranking | `assumed` 40–120 crossing episodes plus identification, 1 cart, 2 wheel sets and 1 sill, 6–8 days | `assumed` 3–6 weeks |
| D | One printed or machined link with at least three non-collinear fiducials, scanner and scale | Registered scan and mass | Run the as-built variant beside the design and produce a tolerance audit | Deviations and tolerance verdicts for one part | Assemblies and the part class | This variant's geometry and mass only, no catalogue class change | `assumed` 0 motion episodes, 1 part, 1–2 days | `assumed` 1–4 weeks |
| E | Named robot, unit, firmware, surface and task cell | Whole-robot logs under conditions drawn in advance | Score held-out predictions and issue a band with limits for each cell or state the refusal and reason | Coverage, width, scope and expiry for admitted cells | Refused cells, other units and untested conditions | Only identified unit and interface card fields accepted in this cell | `assumed` 19–39 calibration episodes plus identification and holdout, 1 robot and 1 surface, 4–8 days | `assumed` 4–12 weeks |
| F | Independent operator, days and calibrated instruments for E's cells | New whole-robot traces scored against E's frozen predictions | Report every ranking reversal, calibration limit and cell that held, with monitor power | Which claims survived independent revalidation and where they failed | Untested cells and transfer to another unit | None automatically, revalidation can narrow or retire an existing claim | `assumed` 20–60 new episodes, 1 robot and 1 surface, 2–5 days | `assumed` 2–8 weeks |

A reserves two calibration days, one validation day and a separate holdout
day. B budgets 20 incline trials, 20 drags and two traction trials per
pair and condition. C uses two calibration days per design, one validation
day and one shared holdout day. Check the fixed sample size can answer the
registered question before running. E requires at least 19 calibration
episodes per cell and a separate sealed holdout day.

## What the owner records

Choose **none**, **acquire** a named subset with a budget and operator, or
**defer** to a specific review date. None and defer fund zero real runs.
In `docs/adr/ADR-PROG-07-bench-hardware.md`, cite `OPEN-GROUND-2` and
`docs/decisions/OPEN-GROUND-2.md`. Use a field/value table for `Choice`,
`Date` (YYYY-MM-DD) and `Project lead sign-off`. Add `Budget` and `Operator`
for acquisition or `Review date` for deferral. Give A through F one row
each with four columns for package, funded (`yes` or `no`), supported claim
and what stays `no-claim`. Link the signed record from `registries/open.toml`.

Register the rig and protocol, licence and privacy terms before collection.
Use calibrated instruments, register the draw and log every attempt including
aborts. Admit the manifest and logs through `ground.ingest`. Ground reads
files and never drives the equipment. N30b-38, N30b-39 and N30b-40 close
on protocols and `synthetic` dry runs at M5. Their `--bundle` runs can follow
when data arrives. Only the unscheduled import gate `GATE-GROUND-10` can
use a real result. Funding alone changes no card or reality line.

Sources include [ADR-GROUND-10](../adr/ADR-GROUND-10.md), the
[plan](../../COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md) §§30.17, 30.23,
42.2 and WP-69, and the protocols for [A and B](../../planning/fable/beads/defs/U30b/N30b-38.md),
[C and D](../../planning/fable/beads/defs/U30b/N30b-39.md) and
[E and F](../../planning/fable/beads/defs/U30b/N30b-40.md).
