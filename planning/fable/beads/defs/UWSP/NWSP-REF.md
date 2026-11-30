---
key: "NWSP-REF"
title: "frob-weights refusal-code registry: FROB-REF-503 to -510 (digest, ULP underflow, anchor leakage, patch conflict, dormancy, cosmetic overfit, symmetrization unsupported, kill ban)"
type: "task"
priority: 0
milestone: "M0"
labels: ["m0", "wsp", "frob-weights", "frob-core", "frob-verbs", "solid", "registry"]
parent: "WP-82"
deps: ["BD-005"]
needs: []
related: ["N20-REF", "N23-REF", "N34-REF", "N35-33", "N37-REF", "N40-03", "UWSP-01", "UWSP-02", "UWSP-03", "UWSP-04", "VERBS-weights"]
gates: ["GATE-WSP-01"]
plan_refs: ["§32.4", "§35.11", "Appendix O"]
---
## Background

Every refusal in FrankenRobotics has a stable code (`FROB-REF-nnn`), a machine-readable schema row in `registries/refusals.toml`, a deterministic allocation entry in `registries/refusal_allocations.toml` (`N35-33`), an exit code governed strictly by its family (`BD-005`: all `5xx` codes exit `3`), a retry policy, a pointer, and ranked actionable repairs so frontier agents calling `frob` or `frob-mcp` can recover programmatically without guessing.

Algebraic Weight-Space Programming (`frob-weights`, `WP-82`) introduces eight domain-specific safety and mathematical-integrity boundaries that must fail closed rather than silently bricking a neural policy: corrupted SafeTensors digests, `bf16`/`fp16` quantization ULP underflow, excessive nominal-anchor leakage after Tikhonov projection, colliding sequential patches, unverified rare-regime neuron dormancy, cosmetic-overfitting triggers, a symmetrization the head does not support (an undeclared or chiral channel, or an excessive visual-latent mirror intertwiner defect), and attempting direct backbone edits after `KILL-WSP-BRICK` has fired.

Global audit of all 3,805 staging definitions and both `registries/refusals.toml` and `registries/refusal_allocations.toml` on `2026-11-29` confirmed that codes **`FROB-REF-503` through `FROB-REF-510`** are completely free in family `5xx` (zero overlap with existing `N23-REF`, `N24-REF`, `N28-REF`, or `N35-33` allocations). This registry bead allocates those eight codes before the mechanisms (`UWSP-01`..`UWSP-04`) and verb cluster (`VERBS-weights`) that name them, matching the exact order rule of `N34-REF`.

## Scope

In:
- Eight deterministic allocation rows (`status = "assigned"`) in `registries/refusal_allocations.toml` (`family = 5`, `proposed = 503..510`, `assigned = "FROB-REF-503".."FROB-REF-510"`) and eight matching `[[refusal]]` rows in `registries/refusals.toml`.
- Thirteen triggering fixture files with sidecars under `fixtures/refusals/wsp/` that pass raw admission and reach each refusal site: `ref_503.json` .. `ref_510.json` except `509`, which has one file per `reason` (`ref_509_<reason>.json`, five files) and `ref_509_precedence.json` (a head with both a chiral channel and an over-tolerance defect, whose sidecar expects `chiral-channel`).
- Unit tests in `frob-core` verifying code presence, family exit rule (`exit = 3`), non-empty ranked repairs, non-empty `raised_by`, and fixture validity.

Out: implementing the raising mechanisms (`UWSP-01`..`UWSP-04`); registering the `weights.*` verbs (`VERBS-weights`); world-model refusal codes `FROB-REF-511`..`FROB-REF-518` (`NWM-REF`).

## Technical approach

**The eight rows in `registries/refusals.toml` (all family `5xx`, `exit = 3`, `retry = "after-change"`):**

| Code | Name | Meaning & Trigger | Raised by | Pointer | Ranked repairs |
|---|---|---|---|---|---|
| `FROB-REF-503` | `weight-digest-mismatch` | SafeTensors tensor payload digest or `frob.digests/1` metadata disagrees with declared `WeightId`, `.fwpatch` `parent_weight_id`, or expected `patched_weight_id` | `frob-weights::store` (`UWSP-01`) | `/weight_id` or `/patch_path` | 1. Re-fetch or re-compute the canonical SafeTensors checkpoint matching `required` BLAKE3 digest. 2. Run `frob weights inspect <path> --json` to read the true `WeightId`. 3. Rebase the `.fwpatch` against the actual parent checkpoint. |
| `FROB-REF-504` | `patch-ulp-underflow` | After casting $\theta + \Delta\theta$ to the target tensor dtype (`bf16`/`fp16`/`f32`), either $\|\operatorname{quant}(\theta+\Delta\theta) - \operatorname{quant}(\theta)\|_F = 0$ or relative Frobenius norm loss exceeds 50% | `frob-weights::patch` (`UWSP-01`, `UWSP-03`) | `/tensors/<name>/dtype` | 1. Switch operator to `SafeResidualSlot` stored in `f32` so small corrective gains are never lost to `bf16`/`fp16` ULP rounding. 2. Increase surgical gain above 2× target dtype ULP at the observed parameter scale. 3. Promote the target head layer to `f32` before patching. |
| `FROB-REF-505` | `anchor-leakage-exceeded` | Empirical nominal-anchor action deviation $\max_{j,t} \|a_{\text{patched}}(t) - a_{\text{base}}(t)\|$ exceeds declared tolerance $\epsilon_{\text{leak}}$ even after Tikhonov $P_\lambda$ projection | `frob-weights::project` (`UWSP-02`, `UWSP-03`) | `/null_space/max_leakage` | 1. Decrease Tikhonov damping $\lambda$ or tighten retained singular-energy threshold (e.g., 99.9%) on the protected-anchor bank. 2. Replace direct weight update with a gated `SafeResidualSlot` or `DormantNeuronInject` whose trigger stays below $\tau$ on all anchor states. 3. Expand the anchor covariance bank with the leaking nominal episode and recompute $P_\lambda$. |
| `FROB-REF-506` | `patch-conflict-detected` | Two `.fwpatch` edits passed to `weights.compose` overlap on non-orthogonal active trigger subspaces (cosine similarity above threshold) or violate an earlier promoted patch's protected MCW anchor subspace | `frob-weights::compose` (`UWSP-01`, `UWSP-02`) | `/patches/<idx>` | 1. Re-project the second patch against the cumulative protected-anchor bank that includes the first patch's repaired MCW activations. 2. Isolate the second edit in a separate `SafeResidualSlot` channel. 3. Run `frob weights diff` on both patches to inspect overlapping tensor indices and singular vectors. |
| `FROB-REF-507` | `dormancy-regime-unverified` | `DormantNeuronInject` targets a neuron index that lacks a current stratified multi-regime dormancy receipt (or activates above $\epsilon$ in a rare regime such as night/rain/pedestrian) | `frob-weights::dormant` (`UWSP-02`, `UWSP-03`) | `/operator/neuron_indices` | 1. Run `frob weights dormant <weight_id> --strata <stratified-suite> --key <k> --json` and pass the resulting dormancy receipt digest. 2. Select a neuron verified dormant across all declared strata. 3. Use `SafeResidualSlot` (zero-destruction expansion) instead of overwriting an existing neuron. |
| `FROB-REF-508` | `trigger-cosmetic-overfit` | Candidate WSP trigger vector $v^T z_t > \tau$ fails cosmetic-twin invariance (drops below threshold under lighting/weather/texture twins of the same physical failure) or false-triggers on physical-safe twins | `frob-weights::patch` (`UWSP-03`) | `/operator/trigger` | 1. Re-run `frob weights xray` with `--cosmetic-twins` so $\Delta z_t$ averages out appearance nuisance directions. 2. Fuse proprioceptive residual channels (slip/IMU) into the trigger rather than raw visual latents alone. 3. Lower trigger rank or raise margin $\tau$ using paired physical-safe negatives. |
| `FROB-REF-509` | `symmetrization-unsupported` | A requested symmetrization (any mode of `UWSP-02`: `ExactGroup`, `EmpiricalProcrustes`, `OutputReynolds`) is not supported for this head. Field `reason`, checked in this order, the first failing one reported: `undeclared-channel` (an input or output channel of the head has no chirality declaration); `chiral-channel` (a channel is chiral: its mirror image is outside $\Gamma_{\text{obs}}$, `INV-SENS-08`, and no declared $\rho$ relabels it; every camera-sourced channel at M0); `signed-representation-on-relu-layer` (a signed representation requested on a ReLU hidden layer, where no average is exact); `underdetermined` (the Procrustes fit split is too small to bound the held-out defect); `defect-over-tolerance` (latent Reynolds projection requested while the held-out mirror intertwiner defect of a pretrained non-equivariant backbone is $\delta_{\text{eq}} > \delta_{\max}$). An inadmissible channel is checked first, so a head with a chiral channel is refused `chiral-channel` under every mode, never for its defect | `frob-weights::symmetry` (`UWSP-02`; reached through `weights.patch`, `UWSP-03`) | `/symmetry/channels/<name>` for the two channel reasons, `/symmetry/intertwiner_defect` otherwise | 1. Pass `--symmetry-mode output-reynolds` to enforce exact mirror equivariance at the head output by the Reynolds projection of the outputs (output symmetrization) on paired mirrored evaluation $f_{\text{sym}}(I) = \frac{1}{2}(f(I) + \rho_{\text{act}}^{-1} f(I^{\text{flip}}))$ (repairs `defect-over-tolerance` where the head's channels are admissible; no mode repairs a channel reason). 2. Declare every channel and relabel a chiral one through $\rho_{\text{in}}$ / $\rho_{\text{out}}$, or restrict the symmetry to proprioceptive/action coordinates with a known exact `Marrow` representation (use $\Gamma_{\text{obs}}$; change the sensor suite). 3. Refit the empirical Procrustes intertwiner $R_{\text{flip}}$ on a larger paired clip sample. |
| `FROB-REF-510` | `wsp-backbone-banned-after-kill` | Direct backbone tensor edit requested while `KILL-WSP-BRICK` is active: the decision in force on its kill row in `registries/gates.toml` (`N40-03`) is `fired`, recorded in `docs/adr/ADR-KILL-WSP-BRICK-M3.md`, restricting surgery to gated residual action sub-heads | `frob-weights::patch` (`UWSP-03`, `BET-WSP-01`) | `/target_scope` | 1. Target a `SafeResidualSlot` or `AnalyticalWeightCompile` residual action head instead of backbone tensors. 2. Keep the backbone (the partner's model, reported at 1B parameters, HYPOTHESIS) frozen and apply surgical fixes strictly to head or proprioceptive-fusion weights. |

**Neighbour / boundary clarity:** Three refusals that `frob-weights` raises are not in this registry and keep their owners' codes (all `N37-REF`, raised by `UWSP-01`'s reader): a container that carries code or fails the bounded reader's layout, offset, finiteness, dtype or metadata checks is `FROB-REF-828`; one over a size, header or tensor-count limit is `FROB-REF-832`; authorization flags missing on a file this system wrote, or not the literal `false`, are `FROB-REF-816` (`frob_core::auth::check_carried`). `FROB-REF-503` stays the code for digest and lineage mismatches. A symmetry request on a head with a chiral or undeclared channel is `FROB-REF-509` (`reason` `chiral-channel` or `undeclared-channel`): one question, whether symmetrization is supported for this head, has one code. `N20-REF`'s `FROB-REF-443` stays the sensor layer's refusal (raised by its consumer guard `N20b-02`, M3); weight space does not raise it, and from M3, when `UWSP-02`'s check calls that guard, a guard finding is reported as `509` `chiral-channel`. The mode named in the first repair of `509` is the Reynolds projection of the outputs: with the plus sign it is the projection onto equivariant heads, while the minus-sign form computes the violation part and is not a symmetrization. Every refusal carries `affected_claims` populated from the invoking verb's declared outputs (`Design comparison`, `Parity`, `Known answer`, `Proof`), never embeds raw weight arrays or private frame pixels in `message`, and records exact numeric `observed` vs `required` values with units (`ulp`, `rad`, `m/s^2`, `ratio`).

## Acceptance criteria

- [ ] `registries/refusal_allocations.toml` contains eight `[[request]]` rows (`requested_by = "NWSP-REF"`, `assigned = "FROB-REF-503".."FROB-REF-510"`, `status = "assigned"`) accepted deterministically by `frob_core::registry::refusal_allocations::allocate_round`.
- [ ] `registries/refusals.toml` contains `FROB-REF-503` through `FROB-REF-510` sorted numerically with `exit = 3`, `retry = "after-change"`, non-empty `raised_by`, non-empty ranked `repairs`, and valid `fixture` paths.
- [ ] All thirteen fixture files under `fixtures/refusals/wsp/` exist, pass raw JSON admission (`frob_core::json::admit`), and carry sidecars naming their expected code, `observed` field and, for `509`, `reason`.
- [ ] `frob-core` refusal-registry tests pass and reject a planted copy of `FROB-REF-504` with `exit = 4` (family exit rule) or an empty `repairs` array.
- [ ] The `FROB-REF-509` row lists its five `reason` values in their check order, the two channel reasons first; its first repair names `--symmetry-mode output-reynolds` with the plus-sign formula; and the `FROB-REF-510` row names the `KILL-WSP-BRICK` kill row and `docs/adr/ADR-KILL-WSP-BRICK-M3.md` as the state it reads.

## Test plan

### Unit tests
`cargo test -p frob-core --test refusal_registry_wsp`:
- `rows_503_to_510_present_and_sorted`: asserts all 8 rows load with exact names, `exit == 3`, `retry == "after-change"`, and zero collision with existing codes.
- `wsp_allocations_roundtrip_deterministic`: runs `allocate_round` on `registries/refusal_allocations.toml` and asserts byte-identical output.
- `wsp_repairs_ranked_and_raised_by_nonempty`: asserts every row has `>= 2` ranked repairs and valid `raised_by` module entries.
- `wsp_family_exit_rule_rejects_wrong_exit`: negative control — planted `FROB-REF-504` with `exit = 4` fails to load.
- `wsp_fixtures_exist_and_admit`: verifies all 13 fixtures under `fixtures/refusals/wsp/` parse cleanly and match their sidecars, and that the precedence fixture's sidecar expects `chiral-channel`.
- `row_509_first_repair_names_output_reynolds`: the first repair of `FROB-REF-509` names `--symmetry-mode output-reynolds`, and no row of the registry names `output-antisym`.
- `row_509_reasons_in_check_order`: the row's `reason` values are exactly `undeclared-channel`, `chiral-channel`, `signed-representation-on-relu-layer`, `underdetermined`, `defect-over-tolerance`, in that order, and no `weights` verb row lists `FROB-REF-443`.

### End-to-end script and logging
Exercised end-to-end by `scripts/e2e/verbs_weights.sh` (`VERBS-weights`) and `scripts/e2e/wsp_store_and_patch.sh` / `wsp_xray_and_projectors.sh` / `wsp_ackermann_surgery.sh`, which trigger each code on both CLI and MCP and log `refusal` events per `STD-E2E` (`code`, `exit == 3`, `pointer`, `observed`, `required`, first repair, zero jobs created).

### Known answers and negative controls
Known answers: all eight codes `503..510` are family `5xx` → `exit = 3`, `retry = "after-change"`. Negative controls: planted `exit = 4` on `504` (must fail load); planted duplicate code `503` (must fail load); planted empty `repairs` list (must fail load); fixture sidecar naming an unknown code `FROB-REF-599` (must fail test). Determinism: D0 across runs and platforms.

## Considerations

- Never reuse any code from `503..510` if a mechanism is retired; mark it `[[retired]]` in `registries/refusal_allocations.toml` per `N35-33`.
- Keep `FROB-REF-510` active even before `BET-WSP-01` closes so `UWSP-03` can unit-test the `KILL-WSP-BRICK` enforcement guard with a synthetic kill-active fixture.
- `N20-REF` (M1) is related, not a dependency: it owns `FROB-REF-443`, the sensor-layer refusal that this registry names only to say that weight space does not raise it.

## References

`registries/refusals.toml`, `registries/refusal_allocations.toml`, `N34-REF`, `N35-33`, `BD-005`, `WP-82`, `VERBS-weights`, `UWSP-01`..`UWSP-04`; `N20-REF` (`FROB-REF-443`, not raised by `frob-weights`), `N37-REF` (`FROB-REF-816`, `FROB-REF-828`, `FROB-REF-832`), `N40-03` (the kill row `FROB-REF-510` reads).
