---
key: "BET-WM-01"
title: "Decide BET-WM-01 & KILL-WM-NATIVE: a frozen Nexar backbone + lightweight head reaches visually rich control targets in ≤0.33× the environment steps and FLOPs of a from-scratch augmented visual encoder, against generic-pretrained, privileged-state and random-weight arms"
type: "task"
priority: 0
milestone: "M6"
labels: ["m6", "worldmodel", "frob-worldmodel", "nexar", "frontier", "bet", "gate", "owner-decision"]
parent: "WP-83"
deps: ["BD-197", "BD-198", "BD-218", "BD-259", "N00-28", "N20a-28", "N23a-12", "N37-08", "N38a-08", "N38a-09", "N40-03", "UWM-03", "UWM-05", "UWM-09", "UWM-10", "STD-E2E", "STD-TEST", "UWM-11"]
needs: []
related: ["BET-WSP-01", "N19bp2-01", "N23b-33", "N40-31", "N41-17", "NWM-REF", "UWM-02", "UWM-04", "UWM-06"]
gates: ["GATE-WM-01", "GATE-WM-02", "GATE-WM-03", "KILL-WM-NATIVE"]
plan_refs: ["§4", "§0.8", "§6.3", "§38.2"]
---
## Background

**The bet (`HYPOTHESIS`).** On visually rich embodied driving and indoor navigation tasks, fitting a lightweight head over the partner's frozen, driving-pretrained video backbone (`frob-worldmodel`, `WP-83`) reaches the target task success on blinded held-out scenes in **`<= 0.33×` the environment steps and `<= 0.33×` the FLOPs** (a `>= 3×` reduction) of a from-scratch visual encoder trained with augmentation under the same learning paradigm and the same data; the advantage is due to the driving pretraining, not to pretraining in general; and physical lawfulness and closed-loop stability are not sacrificed.

**What the evidence supports today.** The partner reports under-50 ms edge inference and head generation in about 19 minutes on real driving tasks (HYPOTHESIS: reported by the partner, not verified by us), and V-JEPA-family pretrained visual features have shown strong sample efficiency in published work (as reported, not checked by us). Whether the released backbone gives a `>= 3×` step and FLOP reduction inside FrankenRobotics's closed loop on rendered frames, without a domain-gap penalty or hidden physics blindness, is untested (`HYPOTHESIS`). Tier: Frontier.

**Why the design has four arms and a potency control.** Against a from-scratch encoder alone, a pretrained backbone can win for reasons unrelated to the partner's model: the scratch arm may be a strawman (no augmentation), or any pretrained encoder may do as well. So the arms run under `BD-218`'s attainment rule with one learning paradigm and the same data:
- **(A)** the partner's frozen backbone + head;
- **(B)** a from-scratch convolutional encoder with random-shift augmentation (DrQ-v2 / RAD style); without augmentation Arm B is a strawman;
- **(C)** a generic pretrained frozen encoder matched in architecture and size: if the `wm.load` manifest gives the backbone a V-JEPA2 lineage, the public V-JEPA2 of the same size, which differs only in pretraining data; this is the arm that isolates driving pretraining;
- **(D)** a privileged-state ceiling: the same paradigm on referee state, as `BD-198` trains on state; it is not an upper bound where a task needs information outside the state (signage, lane paint), and the record says which tasks those are;
- **potency control:** a frozen random-weight backbone of the same architecture (formerly called the "domain-gap sanity" arm). It is the control that shows the comparison can fail: if it matches Arm A, the pretrained weights added nothing.

Beside `BET-WM-01`, this bead decides the companion kill gate **`KILL-WM-NATIVE`**: whether native `FrankenTorch` Metal/CUDA backbone inference (`UWM-05`) stays within `<= 2×` of the partner-reported edge latency (`<= 100 ms` p95 per input window).

**Milestone (DESIGN): M6.** The bet needs rendered pixels and owners that do not exist earlier: the RGB policy camera `N20a-28` (M6, behind the owner's RGB decision `N19bp2-01`); the closed loop `UWM-10` (M6) and the latent domain-gap gate `UWM-09` (M6); the PPO trainer `BD-197` (M2) and `frob-learn`'s `NetworkSpec` `N23a-12` (M2); the blinded lane `eval.qualify` `BD-259` (M3). It moves earlier only if `N19bp2-01` records `fund` earlier.

## Scope

In:
- **Registration** of the `[[bet]]` row `BET-WM-01` in `crates/frob-conformance/registry/bets.toml`, the gate rows `GATE-WM-01`..`GATE-WM-03` in `registries/gates.toml` (`N40-01`'s record) and `KILL-WM-NATIVE` (an `introduce` amendment, `N40-03` step 4) is done at M0 by `UWM-11` (dep), so that M0–M2 carriers can record receipts and the amendment precedes every receipt it governs. No rows existed before `UWM-11`, and `N00-28`'s thirty-seven bets did not include this one. This bead reads those rows and checks they are present and unamended; any change it needs (for example the potency controls' `NC-` numbers, or the arms named below) is a new dated amendment made before its first arm runs.
- **Pre-registration** in `crates/frob-conformance/registry/pilots.toml` (`frob.gauntlet.pilot/1`, `N38a-09`), frozen before the first arm runs: the tasks (the static scenarios of `wm-driving-12` and the RGB-observed tasks of `N24a-23`'s interior-navigation family, shipped by `BD-253`, named in the pre-registration), the success threshold, the held-out blinded worlds, the arms and their network specs, the seeds (`>= 10` per arm), each arm's tuning budget, the declared comparison form (below), the `<= 0.33×` thresholds, the parity and potency margins, the required `UWM-09` gate receipt and the `KILL-WM-NATIVE` `100.0 ms` p95 ceiling.
- **Paired execution** of Arms A–D and the potency control at matched hardware and observation namespaces (RGB policy-camera frames only for A, B, C and the control; referee state for D; no `truth` leakage into any visual arm), every visual arm's closed loop through `UWM-10`'s `wm.rollout`.
- **Evaluation** via `N00-28`'s verdict function and the decision records `docs/adr/bet-wm-01-m6.md` (`docs/adr/bet-<n>-<milestone>.md`) and `docs/adr/ADR-KILL-WM-NATIVE-M6.md` (`docs/adr/ADR-<gate-name>-<milestone>.md`, with the fields `N40-03` lists).

Out: building `frob-worldmodel` (`UWM-01`..`UWM-05`, `UWM-10`); the domain-gap gate (`UWM-09`); a convolutional or frozen-encoder network family (see Considerations); deciding Algebraic Weight-Space Programming (`BET-WSP-01`).

## Technical approach

1. **Accounting.**
   - Environment steps and FLOPs are counted separately from wall time. Each arm's FLOPs include backbone or encoder forward passes on every step it consumes, head or encoder updates, and the `LatentCache` build; each arm's **tuning budget** (every configuration of its hyperparameter search, in steps and FLOPs) is billed to that arm. Pretraining compute of A and C is excluded as sunk, and the record says so.
   - Wall time is reported with the full accounting the bet had from the start: Arm A's `T_wm` includes window rendering, the backbone forward pass (Track A or Track B) and `LatentCache` population, head fitting and `frob-shield` / `ActionFilter` overhead; Arm B's `T_scratch` includes identical rendering, encoder + policy updates and the identical `ActionFilter`. Wall time is logged and recorded, and is not a falsifier quantity, because it depends on hardware and cache state that steps and FLOPs do not.
   - All arms are scored on the same **blinded held-out worlds** through `eval.qualify` (`BD-259`) with identical success criteria and identical physics-lawfulness checks (`wm.audit-physics`).
   - **Declared comparison form.** `UWM-10` runs a world-model head only as a bounded residual on a baseline controller, so the pre-registration declares one of `residual-vs-ppo` (every arm's encoder + head is the residual $\Delta$ of `N22a-16`'s wrapper on the same baseline, so the arms differ only in their encoder) or `wm-alone-vs-ppo`; the default is `residual-vs-ppo` (DESIGN), and the record states which was measured.

2. **Statistics (`BD-218`, `N38a-08`, `N23b-33`).**
   - At least 10 seeds per arm; arms paired by world address and seed.
   - Success: interquartile mean (IQM) over runs with stratified bootstrap confidence intervals.
   - Steps-to-threshold: the first look at which the registered procedure rejects "at or below target" (attainment, not a crossing: `N23b-33`, error spent across looks as in `BD-218`). A run that does not attain within its budget is right-censored at the budget; the arms are compared by survival analysis (Kaplan–Meier curves and the restricted mean steps-to-attainment up to the budget), and ratios are admitted only as `N38a-08`'s one-sided 95% paired bound, never a ratio of means.

3. **Falsifier clauses (any true clause falsifies `BET-WM-01`):**
   - **Clause A (step and FLOP reduction):** the upper 95% paired bound of A's restricted-mean steps-to-attainment over B's exceeds `0.33`, or that of A's FLOPs over B's exceeds `0.33`.
   - **Clause B (peak quality parity):** A's blinded held-out success IQM is more than `5 pp` below B's at the lower confidence bound, or A shows `> 2×` B's physics-lawfulness violation rate (`wm.audit-physics`).
   - **Clause C (potency control):** the random-weight backbone comes within `5 pp` of A's blinded held-out success (the pretrained weights then added no visual semantics the task uses).
   - **Clause D (driving pretraining):** the paired lower bound of C's steps-to-attainment over A's is at or below `1.0`: A's advantage over a generic pretrained encoder of the same size is not established. When no matched public checkpoint exists (the manifest's lineage fields say so), clause D cannot be measured and is read as true, the conservative reading.

4. **Reading conditions.**
   - Every visual arm's rollouts must carry a passing `UWM-09` gate receipt for their model, layer, camera and scene family; otherwise the bet's verdict is `Untested` (reason `domain-gap gate`), with the receipt cited. Closed-loop states off any real clip are outside that gate, and `UWM-10`'s off-support share is reported per arm.
   - `KILL-WM-NATIVE` reads a run of `UWM-05`'s latency and parity script made after the `introduce` amendment, so that the amendment precedes every receipt it governs (`N40-03`'s `amendment_precedes_measurement`).

5. **Binding fallbacks:**
   - **If clause A, B or C falsifies `BET-WM-01`:** record `Falsified` in `docs/adr/bet-wm-01-m6.md`; keep `Cortex` RL / `Reflex` baseline controllers primary for closed-loop control, and restrict the partner's backbone to offline perception and risk-feature extraction and to the `frob.nexar.audit/1` physics-lawfulness partner audit (`UWM-02`).
   - **If only clause D is true:** record `Falsified` for the driving-pretraining statement; the wording that changes (through `N00-15`) is "a pretrained frozen video encoder", with no claim specific to the partner's pretraining, and the matched generic encoder is named as an equal alternative.
   - **If `KILL-WM-NATIVE` fires:** keep the Track-A airlocked worker permanently for the backbone while keeping action heads, X-rays, SVD/null-space projectors and WSP native in `FrankenTorch` / `FrankenNumPy`. Until this decision, Track A is the backbone path of record and Track B is promoted only when `UWM-05`'s own parity and latency checks pass (ADR-WM-04), so deciding the kill gate at M6 leaves nothing in force that its fallback would change.

## Acceptance criteria

- [ ] The rows `UWM-11`'s dated amendment registered (`BET-WM-01` in `crates/frob-conformance/registry/bets.toml`, `GATE-WM-01`..`GATE-WM-03` in `registries/gates.toml`, `KILL-WM-NATIVE` through an `introduce` amendment) are present and unamended, or changed only by a later dated amendment; `N00-28`'s `gates_and_kill_gates_exist` and `N40-03`'s `amendment_precedes_measurement` pass on them.
- [ ] The pre-registration digest in `crates/frob-conformance/registry/pilots.toml` (`frob.gauntlet.pilot/1`) predates the first arm run and fixes tasks, arms, seeds, tuning budgets, the declared comparison form and every threshold.
- [ ] Arms A, B, C, D and the random-weight potency control are evaluated on identical blinded held-out worlds through `eval.qualify` with at least 10 seeds each, steps and FLOPs counted separately from wall time, tuning budgets billed, and zero `truth` namespace leakage into a visual arm.
- [ ] Success is reported as IQM with stratified bootstrap intervals and steps-to-attainment by survival analysis with censoring at the budget; every ratio is `N38a-08`'s paired bound.
- [ ] `docs/adr/bet-wm-01-m6.md` is written by a session that did not implement the arms, with the verdict (`Held`, `Falsified`, `GateFailedShort` or `Untested` with its reason), each clause's measured value against its threshold, the arms' results, the potency control's result, the declared comparison form and the fallback in force; `docs/adr/ADR-KILL-WM-NATIVE-M6.md` records the kill gate's outcome.
- [ ] `scripts/e2e/bet_wm_01_decide.sh` exits `0` once measurement and records are written (logging all falsifier values via `e2e_metric ... --observe` per convention 15).

## Test plan

### Unit tests
`cargo test -p frob-conformance bet_wm_01`:
- `bet_wm_01_ratios_and_quality_met_returns_held`: step-ratio bound `0.24`, FLOP-ratio bound `0.28`, blinded success `+3 pp`, random-backbone control `-35 pp`, C-over-A step bound `1.8` → `Held`.
- `bet_wm_01_ratio_0_45_falsifies_clause_a`: step-ratio bound `0.45 > 0.33` → `Falsified`.
- `bet_wm_01_flop_ratio_0_40_falsifies_clause_a_with_steps_0_24`: steps pass, FLOPs `0.40` → `Falsified` (clause A).
- `bet_wm_01_random_backbone_control_ties_falsifies_clause_c`: random-weight backbone within `3 pp` of A → `Falsified`.
- `bet_wm_01_generic_pretrained_ties_falsifies_clause_d`: C-over-A step bound `0.97` → `Falsified` on clause D only, with the clause-D fallback selected.
- `bet_wm_01_missing_matched_checkpoint_reads_clause_d_true`: no matched public checkpoint → clause D true, conservative wording.
- `bet_wm_01_restricted_mean_with_censoring_known_answer`: four runs, one attaining at 100 steps, one at 200 and two censored at a budget of 400, give a Kaplan–Meier restricted mean of $100 \cdot 1 + 100 \cdot 0.75 + 200 \cdot 0.5 = 275$ steps.
- `bet_wm_01_iqm_known_answer`: values `[1, 2, 3, 4, 5, 6, 7, 8]` give an IQM of `4.5` (the mean of `3, 4, 5, 6`).
- `bet_wm_01_tuning_budget_billed`: five tuning configurations of `2e5` steps add `1e6` steps to the arm's count; a run record without its tuning budget is refused.
- `bet_wm_01_no_passing_domain_gap_receipt_reads_untested`: a visual arm without a passing `UWM-09` receipt → `Untested` (reason `domain-gap gate`).
- `bet_wm_01_kill_wm_native_triggers_above_100ms`: `p95 = 112 ms > 100 ms` → `KILL-WM-NATIVE = fired`.
- `bet_wm_01_amendment_after_receipt_refused`: an `introduce` amendment dated after the latency receipt it governs is refused `amended-after-measurement`.
- `bet_wm_01_post_hoc_threshold_edit_rejected`: pre-registration digest mismatch refused.

### End-to-end script and logging
`scripts/e2e/bet_wm_01_decide.sh` (header: `bead=BET-WM-01 milestone=M6 labels=worldmodel,bet,gate gates=GATE-WM-02,KILL-WM-NATIVE seed=1 needs=cpu`): steps `amendment` (checks the bet, gate and kill rows exist and that the amendment's date precedes every receipt it governs); `prereg` (reads the pre-registered pilot row and logs its digest); `gate` (reads the `UWM-09` receipt for each visual arm); `arms` (each arm trained by `BD-197`'s trainer through `frob train start` with the arm's spec, a distinct `--key` and its billed tuning budget, then evaluated through `eval.qualify` and run in closed loop through `UWM-10`'s `wm.rollout`; the receipts of A, B, C, D and the potency control are verified by digest); `native` (a fresh run of `UWM-05`'s `scripts/e2e/wm_native_parity.sh` as a stage, convention 11); `verdict` (`cargo run -p frob-conformance --example bets -- status --json`, checked against `docs/adr/bet-wm-01-m6.md` and `docs/adr/ADR-KILL-WM-NATIVE-M6.md`). `GATE-WM-02` is recorded from the tier-run receipt with `cargo run -p frob-conformance --example record_gate -- --gate GATE-WM-02 --receipt <hash>` (conventions 9 and 18), by a session that did not implement the arms. Every ratio, IQM, interval, censoring count, wall time and the `KILL-WM-NATIVE` p95 are logged via `e2e_metric ... --observe`, every input by digest; the script exits 0 once measurement and records are written. NDJSON per `STD-E2E` to `target/e2e-logs/bet_wm_01_decide/<utc>.ndjson`.

### Known answers and negative controls
Known answers: reduction thresholds `<= 0.33` on steps and FLOPs, quality parity margin `5 pp`, potency separation `> 5 pp`, clause-D bound `> 1.0`, restricted mean `275` steps, IQM `4.5`, `KILL-WM-NATIVE` latency ceiling `100.0 ms`. Negative controls: post-hoc threshold edit (rejected); amendment dated after its receipt (refused); random-weight backbone matching Arm A (clause C falsifies); a privileged `truth` observation read by a visual arm (refused by `N20a-03`'s frozen actor schema with `FROB-REF-442`, raised before any run). Determinism: D0 for the verdict calculation, D2 for rollouts.

## Considerations

- Arms A, B and C need a frozen-encoder and a convolutional-encoder network family. `N23a-12`'s `NetworkSpec` carries MLP and GRU policies and the asymmetric actor-critic only, and `N37-08`'s allowlist (OPEN-SAFE-1) admits only those families at M2. The family enters through `N37-08`'s admission and is built by a work package written after `N19bp2-01` records `fund` (that bead forbids work-package beads before then); this bead writes no encoder bead. If the family does not exist when this bead's dependencies are met, the bet is recorded `Untested` with the missing arm named, and `KILL-WM-NATIVE` is decided on its own reads.
- If `N19bp2-01` records `drop`, `N20a-28` and `UWM-10` close `withdrawn` citing that ADR, and so does this bead (`N41-17`); the falsified-branch fallback (offline perception and the partner audit) is then the plan. On `defer`, this bead stays blocked.
- `GATE-WM-01` and `GATE-WM-03` are carried by beads at M0–M6 (`GATE-WM-01`: `VERBS-wm`, `NWM-REF`, `UWM-01`, `UWM-02`, all M0; `GATE-WM-03`: `UWM-05` at M2, `UWM-06` at M5, `UWM-07` at M6); this bet's verdict reads `GATE-WM-02` and `KILL-WM-NATIVE` only. A receipt is recorded against a gate row only once the row exists, and the rows' amendment date must precede every receipt they govern.
- Because the bet tests visual sample efficiency, never compare a cached Arm A against an uncached Arm B unless the cache build is billed into Arm A's FLOPs and wall time.
- Even if the bet fails on rendered frames, `UWM-02` (the audit of the model on real dashcam clips) and `UWM-06` (the arena twin) remain independently valuable.

## References

`BET-17`, `BET-WSP-01`, `BD-197`, `BD-198`, `BD-218`, `BD-259`, `N00-15`, `N00-28`, `N20a-03`, `N20a-28`, `N22a-16`, `N23a-12`, `N23b-33`, `N37-08`, `N38a-08`, `N38a-09`, `N40-01`, `N40-03`, `N41-17`, `N19bp2-01`, `UWM-02`, `UWM-03`, `UWM-05`, `UWM-09`, `UWM-10`, `ADR-WM-04`, `STD-E2E`, `STD-TEST`.
