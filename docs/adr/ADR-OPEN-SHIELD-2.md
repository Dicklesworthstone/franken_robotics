# ADR-OPEN-SHIELD-2: Calibration Level and Violation Budget of Runtime Shields

- **ID:** `ADR-OPEN-SHIELD-2`
- **Status:** `proposed (2026-12-22)`. The project owner has not signed it. The default is in force.
- **Governing bead:** `N22b-27`
- **Open question:** `OPEN-SHIELD-2` (blocks `GATE-SHIELD-03`, `GATE-SHIELD-04`)
- **Proposed by:** the session `AmberForest`
- **Numbers:** `registries/shield_levels.toml`

## The Question

A shield tightens its barriers by a margin measured on n calibration episodes: the ⌈(n + 1)(1 − α)⌉-th
smallest tracking error. It is called a shield only while its stated violation bound stays within a budget
per episode. α and the budget say how much risk the project accepts, so the owner chooses them, and they
have to be fixed before the first gate episode is drawn.

## Proposal

Confirm the default that already holds:

| Number | Value |
|---|---|
| Calibration level α | 1/1000 |
| Violation budget per episode, every task family | 1/1000 |
| Confidence of a stated bound | 19/20 |

It is the strictest of the plan's options that the two gates can test as they are written, and it matches the
pilot's falsifier, so neither has to be restated.

## What Each Option Costs

| Option | α and budget | Calibration episodes, at least | Episodes to state a bound within the budget | At the gate's 5,000 episodes |
|---|---|---|---|---|
| Looser | 1/100 | 99 | about 1,200 | can be confirmed; admits a shield that fails once in 100 episodes, and the pilot's falsifier must be restated |
| Default | 1/1000 | 999 | about 12,300 | can be confirmed with 0 or 1 violations |
| Tighter | 1/10000 | 9,999 | about 123,000 | cannot be confirmed; the gates need more episodes first |
| Per family | 1/1000, budget per family | 999 | by family | by family |

- With α = 1/1000, `GATE-SHIELD-04` accepts at most 110 of 10,000 held-out episodes outside the margin. About
  10 are expected, so the gate finds gross miscalibration, not a small error in α.
- No violation in 5,000 episodes gives an upper bound of 5.99 × 10⁻⁴. Five give 2.10 × 10⁻³, twice the budget.
- A smaller α takes a higher quantile of the tracking error: a wider margin, less usable space, lower return.

## Until It Is Signed

The loader accepts only the default. A shield whose stated bound exceeds the budget runs as a monitor with
alarms and is not called a shield. If this is still unsigned at the M3 exit, that review records that the
default stands, and both gates are measured at it.

Signing takes three edits in one commit: the signature here, `source` and `decided_on` in
`registries/shield_levels.toml`, and the status and record of the row in `registries/open.toml`. The register
refuses a decided row whose record is not signed. If the numbers change, the pilot's falsifier and both gates'
thresholds are restated here too, and the pilot is judged again.

## Who Enforces It

| Rule | Test | Bead |
|---|---|---|
| The numbers have one source, and an undecided entry holds the default | `crates/frob-conformance/tests/shield_levels.rs`, `scripts/e2e/shield_levels.sh` | `N22b-27` |
| Fewer than ⌈(1 − α)/α⌉ calibration episodes are refused, with the count needed | `margin_refused_below_minimum_n` | `N22b-29` |
| A margin stored at another α is refused with `FROB-REF-457` | `alpha_in_scope` | `N22b-29` |
| The bound estimator reads the confidence and the budget from the entry | its unit tests | `N22b-26` |
| `shield.fit` reports α, the budget, their source and the confidence | verb tests | `BD-338` |
| A gate receipt made at another budget is rejected | `GATE-SHIELD-03` receipt check | `BD-339` |
| A gate receipt made at another α is rejected, and `shield.report` prints the counts and bounds | `GATE-SHIELD-04` receipt check | `BD-340` |
| A change of the entry changes all four readers | `scripts/e2e/shield_runtime.sh` | `N22b-32` |

Only the first row exists today. The others are owed by the M4 beads named beside them.

## Limits

The numbers describe the model. They authorize nothing about a physical robot. A shield result is evidence
from tests at any α, never a proof. The bound holds for one deployed policy and one distribution of worlds,
and is estimated again when either changes.
