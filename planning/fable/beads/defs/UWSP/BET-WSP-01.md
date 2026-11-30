---
key: "BET-WSP-01"
title: "Decide BET-WSP-01 & KILL-WSP-BRICK: Algebraic Weight-Space Programming lifts ≥10 Nemesis-sourced failure modes by ≥+40 pp with ≤0.5% blinded regression in <5% fine-tuning compute"
type: "task"
priority: 0
milestone: "M3"
labels: ["m3", "wsp", "frob-weights", "frontier", "bet", "gate", "owner-decision"]
parent: "WP-82"
deps: ["BD-214", "BD-259", "BD-263", "BD-267", "BD-273", "BD-274", "BET-21", "N00-28", "N26a-27", "N38a-09", "N40-03", "UWSP-04", "STD-E2E", "UWM-11"]
needs: []
related: ["BET-30", "BET-WM-01", "N16b-06", "N26a-19", "N40-01", "N40-10", "NWSP-REF", "UWSP-03", "UWM-02", "UWM-04"]
gates: ["GATE-WSP-01", "GATE-WSP-02", "GATE-WSP-03", "KILL-WSP-BRICK"]
plan_refs: ["§4", "§0.8", "§6.3", "§24.13", "§26.9", "§38.2"]
---
## Background

**The bet (`HYPOTHESIS`).** Algebraic Weight-Space Programming (`frob-weights`, `WP-82`) proposes that offline frontier coding agents — equipped with counterfactual latent X-Rays ($\Delta z_t$), Tikhonov Soft Null-Space Projectors $P_\lambda$, Dual Symmetry Projectors, stratified dormancy receipts, cosmetic-twin filters, and typed surgical operators — can repair **>= 10 distinct physical edge-case failure modes** in a trained driving or robotics head by editing **<= 0.1% of parameters**, lifting failure-mode pass rate by **>= +40 percentage points** while keeping regression on both nominal anchors and **blinded held-out worlds <= 0.5%** (at the 95% paired anytime-valid bound), using **< 5% of the wall-clock/GPU compute** required to fine-tune the head on new data (for example the partner's head-generation pipeline, reported at about 19 minutes per head, HYPOTHESIS: said by the partner, not measured by us; or `Cortex` PPO retraining).

**What the evidence supports today.** Reported results of November 2026 (MIT CSAIL: edits of 0.016% of Qwen3.5-0.8B parameters that removed reasoning loops; dormant-neuron edits of about 0.0002% of $\pi_{0.5}$ action-expert weights that removed stuck states) suggest that sparse surgical edits can fix specific qualitative failure loops without full retraining (`HYPOTHESIS`: reported, not verified by us). No threshold of this bet is derived from them: every threshold below is this plan's TARGET. Whether surgical edits **stack cleanly across >= 10 sequential physical failure modes without silent degradation on blinded held-out robotics/driving worlds** is **untested (`HYPOTHESIS`)**. Tier: Frontier.

**Why the failure modes are not chosen by hand.** The loss this bet guards against is a WSP edit that passes its own gauntlet but harms the policy. A list of modes chosen by the people who write the patches selects modes the operators already handle, which is that loss in its plainest form. The modes therefore come from Nemesis: `nemesis.search` (`BD-273`, with its baseline arm at equal budget) finds failures of the parent policy under a declared scenario law, `nemesis.shrink` (`BD-274`) shrinks each promoted failure to a minimal counterexample world (`.fmcw`, `frob.mcw/1`, `N26a-19`), and the failure-mode catalogue (`N26a-27`) files each under a mode key fixed in advance. The Good–Turing unseen-mode mass of that catalogue is a stopping signal over an adaptive stream, not a bound (`N26a-27`: "It is a stopping signal, not a bound"; the mass "is over the stream of failures as exploration produces them, not over nominal worlds"), so it is never the denominator of "≥ 10 failure modes" nor a coverage figure; coverage comes from a separate i.i.d. audit stream.

**Why the decision is at M3.** Every clause needs an M3 owner: the modes need `nemesis.search`, `nemesis.shrink` and the catalogue (M3); blinded regression goes through `eval.qualify` (`BD-259`, M3), whose error control across adaptive retries is `BET-21` (M3); and `UWSP-04`'s Stages 2–4 switch to their owners (`BD-267`, `BD-263` at M3, `BD-214` at M2) only then. A two-reading form like `BET-30`'s was considered and rejected: an M1 reading could only use hand-picked synthetic Ackermann modes and `UWSP-04`'s interim sealed set, which is the loss itself, so no reading is honestly decidable at M1.

## Scope

In:
- **Registration (step 0)** is done at M0 by `UWM-11` (dep), before any `GATE-WSP` part is recorded: `GATE-WSP-01` and `GATE-WSP-02` are recorded from M0 receipts of `UWSP-01` and `UWSP-03`, so the rows must exist and the `introduce` amendment must be dated before them (`amendment_precedes_measurement`). What it registers: the `[[bet]]` row `BET-WSP-01` in `crates/frob-conformance/registry/bets.toml`; the `[[gate]]` rows `GATE-WSP-01`, `GATE-WSP-02` and `GATE-WSP-03` in `registries/gates.toml` (`N40-01`'s record); the kill row `KILL-WSP-BRICK` through `N40-03`'s `[[amendment]]` with `field = "introduce"`. This bead keeps the pre-registration row in `crates/frob-conformance/registry/pilots.toml` (schema `frob.gauntlet.pilot/1`, `N38a-09`), frozen before its first search, and checks the registered rows are present and unamended.
- Pre-registration (frozen before data): the mode key and the mode-selection rule, the scenario law, legality profile, search budget and seeds, the audit stream's law, size and seed digest, the split of each mode's natural instances into diagnosis and held-out sets, the nominal anchor suite, the sealed cluster family for `eval.qualify`, the competing fine-tuning arm and its budget, exact thresholds `+40 pp`, `<= 0.1%` params, `<= 0.5%` blinded regression, `< 5%` compute, and the `KILL-WSP-BRICK` trigger `> 2%` blinded regression across `>= 3` consecutive repair cycles.
- Failure-mode sourcing through `nemesis.search` and `nemesis.shrink` into `N26a-27`'s catalogue; the i.i.d. audit stream for coverage and the Chao1 lower bound on the number of modes.
- The switch-over stages of `UWSP-04`'s script (`switchover-detect`, `switchover-shadow`, `switchover-ladder`, `switchover-qualify`), run first: this protocol reads only bundles whose Stages 2–4 ran on their owners.
- Execution of the paired sequential-repair protocol over the sourced modes on the designs whose policy is the parent or the patched checkpoint (Ackermann and legged designs; driving-head modes when the world-model unit supplies a design for them), repairs scored on held-out natural (unshrunk) instances of each mode, blinded regression through `eval.qualify`.
- Evaluation of `KILL-WSP-BRICK` and the two decision records: the bet verdict `docs/adr/bet-wsp-01-m3.md` via the bet register's verdict function (`N00-28`), and the kill decision `docs/adr/ADR-KILL-WSP-BRICK-M3.md` with its decision entry on the kill row (`N40-03`).
- Enforcement test confirming that if `KILL-WSP-BRICK` fires, `FROB-REF-510` bans direct backbone edits and restricts `frob-weights` strictly to `SafeResidualSlot` + `AnalyticalWeightCompile`.

Out: building the `frob-weights` operators (`UWSP-01`..`UWSP-03`) or the 5-stage gauntlet & `frob-verify` auditor (`UWSP-04`); the Nemesis verbs and the catalogue (`BD-273`, `BD-274`, `N26a-19`, `N26a-27`); the blinded lane (`BD-259`) and the decision on its error control (`BET-21`); deciding world-model sample efficiency (`BET-WM-01`); deciding whether $\Gamma_{\text{obs}}$ is the right symmetry group (`BET-30`).

## Technical approach

0. **Registration amendment (the rows the verdict function reads).** Performed at M0 by `UWM-11`; the field values below are the content `UWM-11` copies, kept here so this bead is self-contained. This bead verifies them; it never edits them.
   - Bet row (`N00-28`'s fields): `id = "BET-WSP-01"`, `name`, `statement` (the bet above), `tier = "Frontier"`, `falsifier` = clauses A–D below (each with `quantity`, `comparator`, `threshold`, `unit`, `source` = the gate or record that supplies it), `arms` (the competing gradient fine-tuning arm; `nemesis.search`'s baseline arm), `potency_controls` (the `NC-` numbers of the controls of step 7), `fallback` (text and `KILL-WSP-BRICK`), `deciding_gates = ["GATE-WSP-01", "GATE-WSP-02", "GATE-WSP-03"]`, `kill_gates = ["KILL-WSP-BRICK"]`, `milestones = ["M3"]`, `decision_record = "docs/adr/bet-wsp-01-m3.md"`. `N00-28`'s pre-registration check writes the record's digest and date to the ledger.
   - Gate rows (`N40-01`'s record, one claim each, every part `not-run`): `GATE-WSP-01` (`known-answer`, M0: the store, reader, stride, ULP and projector hand cases of `UWSP-01` and `UWSP-02`; recorded from `UWSP-01`'s receipt); `GATE-WSP-02` (`known-answer`, M0: the symmetry identities of `UWSP-02` and the analytical compilers and surgery benchmark of `UWSP-03`; recorded from `UWSP-03`'s receipt); `GATE-WSP-03` (`design-comparison`, an M1 part recorded from `UWSP-04`'s interim gauntlet receipt and an M3 part recorded from this bead's receipt). Each row names its controls.
   - Kill row through the `introduce` amendment: `new` = `{ trigger, fallback, decided = "M3", mode = "exit", reads = ["GATE-WSP-03"] }` in that key order, `reason` naming `WP-82`, dated before every receipt cited by `GATE-WSP-03`, its M1 and M3 parts (`amendment_precedes_measurement`); because `UWM-11` commits the amendment at M0, the pilot row this bead writes at M3 names `kill_gate = "KILL-WSP-BRICK"` from the start.
   - Record paths follow the convention: the bet's verdict `docs/adr/bet-wsp-01-m3.md`, the kill decision `docs/adr/ADR-KILL-WSP-BRICK-M3.md`.

1. **Pre-registration (`crates/frob-conformance/registry/pilots.toml`, schema `frob.gauntlet.pilot/1` per `N38a-09`):**
   - Freeze thresholds, the mode key, the mode-selection rule, scenario law, legality profile and search budget, the audit stream (law, size, seed digest), the diagnosis/held-out split rule, blinded held-out cluster digests, and competing-arm budget BEFORE the first search runs. Any post-hoc threshold edit is rejected by unit tests; a change before measurement is a dated amendment (`N00-28`, `N40-03`).

2. **Failure-mode sourcing (never hand-picked).**
   - `frob nemesis search <D_parent> --task <task> --legality <profile> --method auto --budget <b> --seed <s> --key bwsp-search-<s> --json` on the design whose policy is the parent checkpoint; half the budget goes to the baseline arm (`BD-273`), whose failure count at equal budget is reported beside the search arm's.
   - Each promoted failure is shrunk: `frob nemesis shrink <w:…> --key bwsp-shr-<n> --json` writes its `.fmcw` (`N26a-19`); the failure is filed in `N26a-27`'s catalogue under the mode key `(class, atom)` frozen in the pilot row (a finer split is a new catalogue identity, `N26a-27`; granularity is fixed in advance because a finer key inflates both the mode count and the unseen mass).
   - Exploration stops at `N26a-27`'s predicate (`M̂ <= 0.05` with `N >= 20` filed failures) or at the budget. `M̂` is printed with `N26a-27`'s sentence on the population it refers to and enters no clause.
   - The targeted set is every catalogued mode, in catalogue order, that has at least the frozen minimum of natural failing instances after the split (DESIGN: 3 diagnosis instances and 10 held-out natural instances); a mode below it is reported `under-sampled` and is not counted. No mode is dropped after the first patch. Fewer than 10 targeted modes is a measurement, recorded `inconclusive` (convention 15): the bet cannot be tested on a law that has fewer modes.

3. **Coverage and the mode count (a separate i.i.d. audit stream).**
   - A separate campaign draws `n_audit` worlds i.i.d. from the declared nominal scenario law with its own frozen seed (`nemesis.search --method card-uniform`, the one-arm form in which the baseline receives the whole budget), or uses the nominal share of a defensive mixture with importance weights from the known proposal densities. Its failures are filed in a separate catalogue whose records carry the nominal law as proposal; nothing from it is shown to `weights.xray` or `weights.patch`.
   - Reported in the decision record: the observed modes `S_obs`, the counts `f1`, `f2` of modes seen once and twice, the Chao1 lower bound on the number of modes `S_obs + f1²/(2·f2)` (`S_obs + f1·(f1 − 1)/2` when `f2 = 0`), and the share of audit failures that fall in targeted modes (importance-weighted where the stream was), each with its interval (an exact binomial interval for an unweighted stream). These say how much of the nominal failure mass the repaired modes cover; they are not falsifier clauses.

4. **Repair and scoring protocol.**
   - For each targeted mode, in catalogue order: `weights.xray` on the diagnosis instances and their `.fmcw` minimal worlds, `weights.dormant`, `weights.patch`, then `weights.eval` and `weights.promote` (`UWSP-04`, all stages on their owners).
   - Pass-rate lift is scored on the held-out natural (unshrunk) instances of the mode, never on the shrunk minimal worlds, which were seen in diagnosis.
   - Blinded regression: `frob eval qualify <D_patched> --task <task> --claim '<blinded regression at most 0.5%>' --key bwsp-qual-<n> --json` (`BD-259`) after each repair cycle, on sealed clusters never visible to the protocol; the decision record cites `BET-21`'s verdict, and a `Held` reading of Clause B requires that `BET-21` is not `Falsified`.

5. **Falsifier clauses (any clause falsifies `BET-WSP-01`):**
   - **Clause A (Repair potency):** Mean pass-rate lift across the >= 10 targeted failure modes (on held-out natural instances, including mirrored/cosmetic-twin variants) is `< +40 pp` at the lower 95% paired anytime-valid bound, OR requires modifying `> 0.1%` of parameters.
   - **Clause B (Non-regression):** Blinded held-out qualification pass rate regresses by `> 0.5%` (upper 95% paired bound) OR nominal anchor deviation violates `FROB-REF-505`.
   - **Clause C (Compute advantage):** Total wall-time + compute of the WSP repair loop (X-Ray + patch + gauntlet) exceeds `5%` of the competing gradient fine-tuning arm's wall-time/compute to achieve equivalent failure-mode recovery.
   - **Clause D (Sequential composition stability):** Stacking patches 1..10 causes earlier repaired failure modes (#1..#5) to regress by `> 5 pp` despite incremental `AnchorBank` protection.

6. **Kill Gate `KILL-WSP-BRICK` & Binding Fallback:**
   - **Trigger:** Null-space-projected WSP patches cause **`> 2.0%` regression on blinded held-out qualification across `>= 3` consecutive repair cycles** (a repair cycle here is one targeted mode's pass through step 4, ending with its `eval.qualify` reading; it is not `N40-03`'s "one repair cycle", which is one re-measurement of a failed gate measurement).
   - **Binding fallback:** the decision entry `{ outcome = "fired", adr = "docs/adr/ADR-KILL-WSP-BRICK-M3.md", date, session, receipts }` on the kill row; `frob-weights::patch` reads the decision in force and enforces **`FROB-REF-510`**, banning all direct backbone/hidden-layer weight mutations and restricting `weights.patch` strictly to zero-destruction **`SafeResidualSlot`** and **`AnalyticalWeightCompile`** residual action sub-heads; broad distribution shifts go to gradient retraining of the head (`ADR-WSP-01` decision 3: broad shifts belong to gradient training). The outcome is recorded whichever way it falls (`not-fired` with its receipts).

7. **Potency & negative controls (registered under `BD-025`'s rules, `NC-` numbers appended in order, never chosen by hand):**
   - Planted unprojected edit (no $P_\lambda$): must trigger blinded regression and fail Clause B.
   - Planted cosmetic-overfit edit: passes diagnosed clip, fails blinded/cosmetic twins → caught by `FROB-REF-508` / Clause A.
   - Planted shrunk-only repair: a patch that fixes the `.fmcw` minimal worlds of a mode and none of its natural instances must score zero lift under Clause A.
   - Planted synthetic 3-cycle `> 2%` regression log: verdict automaton MUST fire `KILL-WSP-BRICK` and activate `FROB-REF-510`.
   - The search's potency is `BD-273`'s own (its baseline arm at equal budget); this bead records the baseline arm's count beside the search arm's.

## Acceptance criteria

- [ ] The registration amendment is on file before the first receipt of any `GATE-WSP` part: the bet row loads in `bets.toml` and passes `N00-28`'s `preregistered` check and `gates_and_kill_gates_exist`; the three gate rows load under `N40-01`'s validator; `KILL-WSP-BRICK` loads from its `introduce` amendment and passes `amendment_precedes_measurement`.
- [ ] Pre-registration digest in `crates/frob-conformance/registry/pilots.toml` (`frob.gauntlet.pilot/1`) predates the first `nemesis.search` run in the ledger.
- [ ] Every targeted mode comes from the catalogue under the frozen key and selection rule; a pilot row that lists modes by hand is refused; the Good–Turing value appears only as the stopping signal.
- [ ] The audit stream's `S_obs`, `f1`, `f2`, Chao1 bound and covered failure share are in the decision record, from a stream whose seeds were frozen and never shown to the repair loop.
- [ ] All 4 clauses (lift on held-out natural instances, edit ratio, blinded regression, compute ratio, sequential stacking stability) are measured and logged with paired anytime-valid intervals and `frob-verify` (`weight-patch-audit`) bundle hashes, every bundle with Stages 2–4 on their owners.
- [ ] The four switch-over stages of `UWSP-04` pass before the first repair cycle.
- [ ] `docs/adr/bet-wsp-01-m3.md` is written with the verdict (`Held`, `HeldInPart`, or `Falsified`, or the pilot status `inconclusive` with its reason) and cites `BET-21`'s verdict; `docs/adr/ADR-KILL-WSP-BRICK-M3.md` and the kill row's decision entry record the outcome; if `KILL-WSP-BRICK` fired, `FROB-REF-510` is verified active.
- [ ] `scripts/e2e/bet_wsp_01_decide.sh` exits `0` once measurement and record are written (verdict is data, logged with `e2e_metric ... --observe` per convention 15).

## Test plan

### Unit tests
`cargo test -p frob-conformance -- bet_wsp_01`:
- `bet_wsp_01_all_clauses_met_returns_held`: lift `+52 pp`, edit ratio `0.04%`, blinded regression `0.1%`, compute `2.1%`, stacking retention `100%` → `Held`.
- `bet_wsp_01_blinded_reg_0_8pct_falsifies_without_kill`: blinded regression `0.8%` (`> 0.5%`, `<= 2.0%`) → `Falsified`, `KILL-WSP-BRICK = false`.
- `bet_wsp_01_three_consecutive_over_2pct_fires_kill_wsp_brick`: 3 consecutive cycles at `2.3%`, `2.5%`, `2.1%` blinded regression → `Falsified` + `KILL-WSP-BRICK = true` + `FROB-REF-510` enforced.
- `bet_wsp_01_nonconsecutive_spikes_do_not_false_fire_kill`: `2.3%`, `0.2%`, `2.4%` → `Falsified` (Clause B) but `KILL-WSP-BRICK = false`.
- `bet_wsp_01_post_hoc_threshold_edit_rejected`: pre-registration digest mismatch refused.
- `bet_wsp_01_hand_listed_modes_refused`: a pilot row whose targeted modes are a literal list rather than the selection rule over the catalogue is refused.
- `bet_wsp_01_good_turing_never_a_denominator`: the mode count is the catalogue's targeted-mode count; a verdict computed with `M̂` in place of it, or a coverage figure taken from `M̂`, fails the test.
- `bet_wsp_01_chao1_known_answer`: `S_obs = 10`, `f1 = 4`, `f2 = 2` → `14`; `f2 = 0`, `f1 = 4` → `16`.
- `bet_wsp_01_scored_on_held_out_natural_not_shrunk`: the planted shrunk-only repair has lift `0` on held-out natural instances while passing every `.fmcw`.
- `bet_wsp_01_fewer_than_10_modes_is_inconclusive`: 7 targeted modes → pilot status `inconclusive`, no clause evaluated.
- `bet_wsp_01_bet21_falsified_blocks_held`: all clauses met but `BET-21` `Falsified` → not `Held`, the record naming `BET-21`.
- `bet_wsp_01_registration_rows_load`: the bet row, the three gate rows and the `introduce` amendment load; an `introduce` dated after a `GATE-WSP-03` M3 receipt → `amended-after-measurement`.

### End-to-end script and logging
`scripts/e2e/bet_wsp_01_decide.sh` (sources the `STD-E2E` helper): (1) checks the registration rows and the pilot row (`cargo run -p frob-conformance --example bets -- status --json` lists `BET-WSP-01` with its gates and kill gate); (2) runs `UWSP-04`'s script with `--stage switchover-detect`, `--stage switchover-shadow`, `--stage switchover-ladder` and `--stage switchover-qualify`, each as a stage; (3) runs the sourcing search and the shrinks (step 2), logging per round `N`, `N₁`, `N₂`, `M̂` and whether the stopping predicate fired, the search arm's and the baseline arm's failure counts, and every mode's diagnosis and held-out instance digests; (4) runs the audit campaign (step 3) and logs `S_obs`, `f1`, `f2`, Chao1 and the covered share; (5) runs the repair loop per mode (step 4), each `frob weights` call with its own `--key`, and `eval.qualify` after each cycle; (6) verifies all `.frobcert` (`weight-patch-audit`) receipts through `frob-verify` and asserts their Stages 2–4 carry `owner:<bead>`; (7) runs `e2e_tier g1_known_answers GATE-WSP-03 --mutations` so the gate's controls are caught in the receipt the recorder cites; (8) computes the `BET-WSP-01` and `KILL-WSP-BRICK` verdicts via `cargo run -p frob-conformance --example bets -- status --json`, logs every falsifier metric with `e2e_metric ... --observe` (exiting 0 once the measurement is recorded, regardless of whether the bet held or was falsified), and checks that `docs/adr/bet-wsp-01-m3.md`, `docs/adr/ADR-KILL-WSP-BRICK-M3.md` and the kill row's decision entry match. Logs NDJSON per `STD-E2E` to `target/e2e-logs/bet_wsp_01_decide/<utc>.ndjson`: one `step` per stage, each `cmd` with exact command, exit, `wall_ms` and the BLAKE3 digest of every input (checkpoints, pilot row, `.fmcw` files, sealed cluster digests), and the `summary` with the verdict.

### Known answers and negative controls
Known answers: threshold boundaries `+40.0 pp`, `0.10%` params, `0.50%` blinded regression, `5.0%` compute, and 3 consecutive cycles `> 2.0%` for `KILL-WSP-BRICK`; Chao1 `10 + 4²/(2·2) = 14`. Negative controls: post-hoc edited threshold; hand-listed modes; planted shrunk-only repair; planted 3-cycle `> 2%` regression verifying `FROB-REF-510` activates; tampered `weight-patch-audit` cert failing `frob-verify`. Determinism: D0 for verdict logic, D2 for underlying gauntlet runs.

## Considerations

- A falsified `BET-WSP-01` is a **valuable scientific outcome**, not a failure: even if general backbone editing proves brittle (`KILL-WSP-BRICK`), `SafeResidualSlot` + `AnalyticalWeightCompile` remain exact, zero-regression, zero-data physics barriers!
- Never inflate compute ratios by excluding X-Ray or gauntlet time from the WSP arm; total wall-time includes X-Ray, dormancy scan, patching, evaluation, and the Nemesis sourcing of the modes.
- Step 0 uses only M0 owners (`N00-28`, `N40-01`, `N40-03`) and must precede the first `GATE-WSP` receipt, which `UWSP-01` writes at M0; it is therefore performed at M0 by `UWM-11`, and this bead, at M3, checks the registered rows against the content of step 0. The pilot row (`N38a-09`) is this bead's own: written and frozen at M3 before the first search (step 1).
- `docs/adr/ADR-WSP-01-algebraic-vs-gradient-boundary.md` states a different kill condition (at least 1% regression on nominal holdout scenarios). The register governs a kill gate's trigger (`N40-01` rule 4), so the trigger is the one entered by the `introduce` amendment above.
- A mode's held-out natural instances are failing worlds of the parent by construction, so the lift is measured against a parent pass rate of zero on them; the blinded lane and the nominal anchors carry the regression side.
- `BET-30` (M4) and `BET-WM-01` (M6) are related, not dependencies: `BET-30` decides whether $\Gamma_{\text{obs}}$ is the right group for equivariance, which the symmetry checks assume, and `BET-WM-01` decides world-model sample efficiency; this verdict reads neither.

## References

`BET-17` (structural exemplar), `BET-22` and `N23b-23` (record-path exemplars), `BET-21`, `BET-30`, `N00-28`, `N38a-09`, `N40-01`, `N40-03`, `N40-10`, `BD-273`, `BD-274`, `N26a-19`, `N26a-27`, `BD-259`, `BD-263`, `BD-267`, `BD-214`, `N16b-06`, `UWSP-03`, `UWSP-04`, `NWSP-REF` (`FROB-REF-510`), `docs/adr/ADR-WSP-01-algebraic-vs-gradient-boundary.md`, `STD-E2E`.
