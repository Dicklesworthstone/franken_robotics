# ADR-WSP-01: Algebraic Weight-Space Programming vs Gradient Retraining Boundary

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-weights` (`UWSP-01`, `UWSP-02`, `UWSP-03`, `WP-82`)
- **Cross-references:** `ADR-WS-09`, `NWSP-REF`, `BET-WSP-01`

## Context

Neural control heads and video world models exhibit high-severity localized failure modes (for example: high-speed steering saturation, cut-in delayed braking, wet-road split-$\mu$ instability, or mirror asymmetry). Standard gradient fine-tuning on small failure batches risks catastrophic forgetting across nominal regimes, requires heavy GPU training loops outside the E0 compute envelope, and produces opaque full-checkpoint mutations that are impossible to diff, compose, or bisect cleanly.

## Decision

1. **Direct algebraic weight-space surgery is a first-class, non-gradient repair plane** implemented in `crates/frob-weights` (`Layer::Core(4)`, rank 8).
2. **Typed operator taxonomy (`SurgicalOperator`)** restricts weight edits to five auditable operators:
   - `DormantNeuronInject` (guarded by stratified multi-regime `DormancyReceipt`, `FROB-REF-507`),
   - `SafeResidualSlot` (guaranteed zero interference on nominal inputs via orthogonal zero-initialized residual slots),
   - `RankKCausalEdit` ($\Delta W = U \Sigma V^\top$ projected through Tikhonov soft null-space projector $P_\lambda$, `FROB-REF-505`),
   - `NeuronSteerClamp` (targeted row gain scaling on diagnosed neurons),
   - `AnalyticalWeightCompile` (exact closed-form compilation of physical safety laws—Ackermann clamp, inner-polytope friction-circle barrier, TTC/stopping-distance PWL, deadband/hysteresis—directly into neural MLP weights).
3. **Strict boundary with gradient training:**
   - Algebraic weight surgery is admitted ONLY for localized failure repairs and exact physical guardrails (`modified_fraction <= 0.05` on targeted heads, or zero-interference appended slots) whose counterfactual gain is verified in deterministic D2 simulation or audited benchmarks.
   - Broad distributional shifts or base-representation pretraining belong to gradient training (`frob-learn`), never ad-hoc bulk weight edits.
   - Frontier LLMs act strictly **offline** as hypothesis generators consuming compact `<= 4096 B` X-ray briefs (`WspAgentBrief`) and emitting typed `SurgicalOperator` specs; LLMs are **never** placed in a real-time control loop.
4. **Safety & authorization boundary:** Every produced checkpoint and `.fwpatch` carries constant-`false` `frob.authorization/1` (`execution_authorized = false`, `hardware_safety_signoff = false`, `sim_to_real_certified = false`).

## Kill Condition (`KILL-WSP-BRICK`)

If `RankKCausalEdit` or `DormantNeuronInject` on a frozen video world-model backbone causes >= 1% regression on nominal holdout scenarios (`BET-WSP-01`), direct backbone weight edits are refused (`FROB-REF-510`) and algebraic surgery narrows to gated residual sub-heads (`SafeResidualSlot`) and `AnalyticalWeightCompile` layers only.

## Consequences

- Weight edits become content-addressed, diffable, composable, and $O(\log N)$-bisectable artifacts (`.fwpatch`, `frob.weightpatch/1`) running cleanly on CPU inside E0.
- Physical invariants (Ackermann curvature, friction circle, stopping distance) can be mathematically compiled into neural weights rather than hoped for from SGD.
