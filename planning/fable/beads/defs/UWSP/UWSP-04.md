---
key: "UWSP-04"
title: "frob-weights + frob-cert: 5-stage anti-bricking gauntlet (weights.eval, weights.promote) on the platform's stage owners, std-only weight-patch-audit proof kind, registered negative controls"
type: "feature"
priority: 0
milestone: "M1"
labels: ["m1", "wsp", "frob-weights", "frob-cert", "frob-conformance", "frontier"]
parent: "WP-82"
deps: ["BD-025", "BD-026", "BD-124", "BD-136", "N12-02", "N33b-19", "N38b-04", "UWSP-03", "VERBS-weights", "STD-E2E", "UWM-11", "N38a-07"]
needs: []
related: ["BD-027", "BD-214", "BD-241", "BD-259", "BD-263", "BD-267", "BET-WSP-01", "N12-34", "N12x-08", "N16b-05", "N16b-06", "N19c-14", "N23b-05", "N23b-06", "N23b-07", "N23b-10", "N24b-17", "N24c-05", "N38b-11", "N38bp1-02", "NWSP-REF", "UWM-03", "UWM-04"]
gates: ["GATE-WSP-03", "GATE-GAUNT-01"]
plan_refs: ["§12", "§16.8", "§23.16", "§24", "§24.13", "§28", "§38"]
---
## Background

Editing 0.05% of neural weights is useless — or actively dangerous — if a patch silently degrades unseen regimes, exploits a simulator artifact, breaks symmetry, or relies on p-hacked test stops. FrankenRobotics's decisive advantage over ad-hoc Python weight-editing scripts is its **5-Stage Anti-Bricking Acceptance Gauntlet** combined with an **offline, zero-ML-dependency `frob-verify` proof checker**.

The platform already owns each statistical and evaluation stage the gauntlet needs, so this bead composes them rather than re-specifying them: the anytime-valid paired e-process (`BD-124`, through `eval.compare`, `N33b-19`), the ten exploitation detectors (`BD-267` with `N23b-05`, `N23b-06` and the planted-exploit corpus `N23b-07`), the trust ladder (`BD-263` with `N16b-05`, the background referee `BD-214`, and `N16b-06`'s planted tier-sensitive policy as its control) and the blinded qualification lane (`BD-259` with the sealed clusters `N24b-17`, the sealed scene families `N19c-14`, the scene-split check `N24c-05` and the protocol guards `N23b-10`). The e-process owners are M1 and are dependencies; the detector, ladder, shadow and blinded-lane owners land at M2 and M3, so at M1 their stages run in a labelled interim form and switch over when each owner lands.

This bead wires `weights.eval` and `weights.promote` in `frob-weights`, keeps the four detectors that only weight surgery has, adds the std-only **`weight-patch-audit`** proof kind to `crates/frob-cert` (`frob-verify`, keeping `frob-cert` 100% standard-library-only with zero `frankentorch`/`franken_numpy` dependency!) as a new row of the closed proof-kind registry `N12-02`, and registers five negative controls under `BD-025`'s rules so every check obeys `GATE-GAUNT-01` ("no negative control, no pass").

## Scope

In:
- `frob_weights::gauntlet` (`weights.eval` & `weights.promote` handlers in `frob-verbs`):
  1. **Stage 1 — Paired Anytime-Valid Betting E-Process (owner `BD-124`, M1):** evaluates `(parent_weight_id, patched_weight_id)` on strictly paired world addresses across both nominal anchor scenarios and targeted failure suites with `BD-124`'s anytime engine (the study type declared at creation and kept, INV-ARENA-05), in the one-call form of `eval.compare` (`N33b-19`); this bead builds the paired outcome stream and exports the engine's transcript for `frob-verify`. It specifies no e-process of its own.
  2. **Stage 2 — Exploit & Invariance Detector Sweep (§23.16):** the four weight-specific detectors this bead owns: `cosmetic-sensitive` (the trigger's response across cosmetic and physical-safe twins, `FROB-REF-508`'s test), `ulp-underflow` (the patch's retained norm at the stored dtype, `FROB-REF-504`'s test), `anchor-leakage` (head deviation on the cumulative `AnchorBank`, `FROB-REF-505`'s test) and `hidden-state-replay-drift` (save and load of the patched head's hidden state replays to identical outputs). The ten exploitation detectors (`dt-sensitive`, `tier-sensitive`, `parameter-sensitive`, `law-sensitive`, `tolerance-sensitive`, `stiffness-sensitive`, `rate-sensitive`, `mirror-asymmetric`, `leak-sensitive`, `energy-created`) are `BD-267`'s and are called through `eval.detect`, never re-specified; its `mirror-asymmetric` runs over the generators of $\Gamma_{\text{obs}}$ (`N23b-06`).
  3. **Stage 3 — Referee Sample Promotion:** `BD-263`'s trust ladder (the label from `N16b-05`'s promote and reject e-process pair, `provisional` until a higher-tier sample agrees, `provisional: tier-sensitive` on failure) with `BD-214`'s `fidelity.shadow` sampled background referee; `N16b-06`'s planted tier-sensitive policy is the control the stage must catch.
  4. **Stage 4 — Blinded Held-Out Qualification:** `BD-259`'s `eval.qualify` blinded lane (paired runs on sealed clusters, `N24b-17`; sealed scene families that return scores and never scenes, `N19c-14`; `FROB-REF-502` on an evaluation on a training scene, `N24c-05`; the protocol guards of `N23b-10`), recording the held-out regression delta for `BET-WSP-01` & `KILL-WSP-BRICK`.
  5. **Stage 5 — Offline Audit Bundle Emission (`weights.promote`):** Promotes passing patches onto the cumulative `AnchorBank` (appending repaired MCW activations so future patches never un-fix them!) and writes a canonical `frob.cert/1` bundle of proof kind **`weight-patch-audit`**, which lists for every stage the implementation that ran it (`owner:<bead>` or `interim`).
- **Interim stages at M1 (labelled, never presented as the owner's):** Stage 2 runs its four detectors and reports each of `BD-267`'s ten flags as not evaluated, naming `eval.detect`; Stage 3 samples passing/repaired world addresses onto the deterministic `f64` reference plant of `UWSP-03` and rejects fast-tier-only gains; Stage 4 evaluates the patched `WeightId` against a sealed held-out world set held by this bead, whose seed digests are committed before the first `weights.xray` call and were never visible to `weights.xray` or `weights.patch`. A promotion with any interim stage carries `interim` in its bundle and in its claim.
- **Switch-over stages** of this bead's script, one per later owner (`switchover-detect` for `BD-267`, `switchover-shadow` for `BD-214`, `switchover-ladder` for `BD-263` with `N16b-05`, `switchover-qualify` for `BD-259` with `N24b-17`, `N19c-14`, `N24c-05`, `N23b-10`); each needs only this bead and that owner.
- **Std-Only `frob-cert` Proof Checker (`weight-patch-audit`):** a new versioned row of `N12-02`'s closed registry `frob.cert.kinds/1`, implemented in `crates/frob-cert` using ONLY `std` + `frob-cert`'s existing exact `BigInt`/`Rational`/`Interval` + BLAKE3 + Merkle root. Verifies offline, with zero ML crates:
  - exact BLAKE3 `parent_weight_id`, `patched_weight_id`, `patch_id`, and Merkle-hashed receipt bindings;
  - exact rational edit ratio `edit_dof / params_total <= max_edit_dof_ratio` (`params_modified` carried, not capped), and separately the appended count `params_appended <= max_params_appended` (`UWSP-01`'s manifest fields);
  - exact interval arithmetic upper bounds on `anchor_leakage <= eps_leak`, `symmetry_defect <= eps_sym` (over the elements of $\Gamma_{\text{obs}}$ only), and `ulp_fidelity_ratio >= 1/2`;
  - exact rational paired e-value `E_final >= 1 / alpha` (default `alpha = 1/20 -> E >= 20`) recomputed from the exported transcript, and blinded held-out regression `<= max_reg`;
  - the stage list, with an `interim` stage carried into the bundle's claim;
  - mandatory constant-`false` check on all three authorization flags (`execution_authorized`, `hardware_safety_signoff`, `sim_to_real_certified`).
- **The kind's mutation corpus for `GATE-GAUNT-04`:** the kind's operators in `BD-136`'s operator table and its accept specimens, so that `N38b-11`'s run reaches at least 1,000 confirmed-false mutants for this kind.
- **Five negative controls**, registered as records in `crates/frob-conformance/registry/controls.toml` (one control per build, convention 17), never built with `--release`.
- E2E script `scripts/e2e/wsp_gauntlet_and_cert.sh`.

Out: running the full `BET-WSP-01` multi-failure-mode decision protocol (`BET-WSP-01`, which also runs the switch-over stages); the e-process engine (`BD-124`), the detectors (`BD-267`, `N23b-05`, `N23b-06`), the trust ladder (`BD-263`, `N16b-05`), the background referee (`BD-214`), the blinded lane (`BD-259` and its sealing beads); the mutation generator (`BD-136`) and the recording of `GATE-GAUNT-04` (`N38bp1-02`, from `N38b-11`'s corpus run); computing $\Gamma_{\text{obs}}$ (`BD-102`, `BD-241`); live world-model visual rollouts on the partner's model (reported at 1B parameters, HYPOTHESIS; `UWM-03`/`UWM-04`).

## Technical approach

1. **Paired Anytime-Valid Betting E-Process (`BD-124`'s engine; exact rational/interval verifiable):**
   - For paired outcome differences $d_i = \text{score}_{\text{patched}}(\omega_i) - \text{score}_{\text{parent}}(\omega_i)$ on identical world address $\omega_i$, with the span $s$ declared before the first observation ($d_i \in [-s, s]$; $s = 1$ for scores in $[0, 1]$) and margin $m \ge 0$, the engine's e-process is $E_k = \prod_{i \le k} \big(1 + \lambda_i (d_i - m)/(s + m)\big)$ with each bet $\lambda_i \in [0, 1)$ chosen from $d_1 \dots d_{i-1}$ only, consumed in address order (INV-ATEL-02); the reference rule is the fixed bet $\lambda = 1/2$. Nominal non-regression and failure-suite gain are two metrics, each with its own e-process (`BD-124` step 5).
   - Export rationalized `(d_i, lambda_i)` transcripts inside the `weight-patch-audit` certificate so std-only `frob-verify` independently recomputes the exact lower interval bound on $\prod_i (1 + \lambda_i (d_i - m)/(s + m))$ and verifies $E_T \ge 1/\alpha$ without trusting the proposer's summary. The transcript records its rule, which must be one the std-only checker reimplements: `BD-124`'s reference rule, the fixed bet $\lambda = \tfrac12$, or its registered rule `lr-bernoulli/1` (the fixed bet on one exceedance bit per pair, whose factors the checker recomputes from $p_0$, $p_1$ and the bits). For these the checker recomputes every bet, so it checks that none reads $d_i$ or a later entry; a transcript naming any other rule (for example the admitted sibling e-process the engine calls through the airlock) is rejected, so Stage 1 declares one of the two rules when its study is created.
   - `frob_weights::gauntlet` builds the paired outcome stream and the transcript export; the `weights.eval` handler in `frob-verbs` (Layer 6) hands the stream to the engine in `frob-arena`, so `frob-weights` itself gains no dependency on `frob-arena` or, through it, on any `frob-fsim` airlock group.

2. **Std-Only `frob-cert` Purity Enforcement (`check-deps` invariant) and the registry row:**
   - Register `weight-patch-audit` as a versioned row of `N12-02`'s registry (`crates/frob-cert/src/kinds/registry.rs`): `name`, `version = 1`, `cap`, `scope`, `requires_side_conditions`, `payload_schema`, `status`; dispatch `(kind, version) -> checker` as for every kind, so an unknown version or out-of-scope use is rejected (`N12-02`). The row is listed `not-implemented` until the checker and its corpus pass, then `enabled`; it adds zero external crates to `crates/frob-cert/Cargo.toml`. The revision is recorded in the registry's revision ledger when `N12x-08` (M3) lands.
   - Confirm `cargo xtask check-deps` verifies `frob-cert` still has zero dependency on `frankentorch`, `franken_numpy`, `frob-weights`, or `frob-fsim`.

3. **Mutation corpus plan for `GATE-GAUNT-04` (`N38b-11`: at least 1,000 confirmed-false mutants per proof kind, at least 50 per applicable class, zero accepted).** One generator: this bead adds the kind's operators to `BD-136`'s operator table, each carrying one of that table's seven classes: `coefficient` (a perturbed edit-ratio count, leakage, defect or ULP bound, a changed $d_i$, a wrong product), `quantifier` (the elements the symmetry bound ranges over replaced by a set other than $\Gamma_{\text{obs}}$, or one world address dropped from the transcript), `side-condition` (a digest or Merkle binding removed, or a $\lambda_i$ that reads $d_i$ or a later entry), `frame-unit` (the sign of $d_i$ reversed to parent minus patched, or a bound's unit changed), `kind` (an unknown kind or version with consistent hashes), `flag` (an authorization flag `true` or missing, or an `interim` stage relabelled `owner`) and `boundary` (an interval end moved by one unit in the last place, or a rounded $E$ that crosses $1/\alpha$); it adds the pinned accept specimens under `crates/frob-cert/tests/specimens/weight-patch-audit/` in `N12-34`'s layout. `N38b-11` calls the generator with `per_kind = 1000` and `min_per_class = 50`; the M1 part of `GATE-GAUNT-04` is recorded from `N38bp1-02`'s `certifiers.sh M1` receipt, never from this bead's script. The five controls below are the gauntlet's gate controls; they are not the corpus and are far short of it.

4. **Promotion & Cumulative Anchor Monotonicity:**
   - `weights.promote` refuses unless `weights.eval` passed all 4 stages with a matching `WeightId` and sealed-suite receipt digest (`FROB-REF-503` / `FROB-REF-505`).
   - On success, `weights.promote` appends the newly repaired failure activations to the workspace's cumulative `AnchorBank` (`UWSP-02`), records the lineage edge in `Chronicle` (or local M1 canonical ledger manifest), and writes the `weight-patch-audit` `.frobcert` bundle. A promotion with an interim stage never carries a `BD-263` trust rung.

5. **Symmetry scoped to $\Gamma_{\text{obs}}$.** The `symmetry_defect` bound and the asymmetric-patch control are computed over the elements of $\Gamma_{\text{obs}}$ for the head's (design, sensor profile, task, scene family) only, read from the head's channel declarations (`UWSP-02`) at M1 and from the stored $\Gamma_{\text{obs}}$ (`BD-241`, M3) after the switch-over. An element outside $\Gamma_{\text{obs}}$ is never checked, so a legitimately chiral head (traffic side, signage, navigation command) is not flagged as asymmetric.

6. **Negative controls (convention 17; `BD-025`'s record, each `NC-` number appended in order when this bead registers it, never chosen by hand, STD-TEST; run by `N38b-04`'s control runner, which builds each mutation control alone with `--features gauntlet-mutations,frob-weights/nc-<nnnn>`):**
   1. `mutation` in `frob-weights::gauntlet` (feature `nc-<nnnn>` after its number): the projection step skips $P_\lambda$, so the patch breaks the nominal anchor suite → caught by Stage 1 and `FROB-REF-505`.
   2. `mutation` in `frob-weights::symmetry` (feature `nc-<nnnn>`): the symmetry projection is skipped on the elements of $\Gamma_{\text{obs}}$ → caught by the certificate's `symmetry_defect` bound on the proprioceptive Ackermann fixture ($\Gamma_{\text{obs}} = \Gamma_{\text{mech}} = C_2$); on a chiral-input fixture (mirror outside $\Gamma_{\text{obs}}$) neither the honest nor the mutant build raises a symmetry finding.
   3. `planted-input` (fixture: a patch whose `bf16` delta is below one ULP) → caught by `FROB-REF-504` and the certificate's `ulp_fidelity_ratio >= 1/2`.
   4. `planted-input` (fixture: a trigger that fires on one texture twin only) → caught by `FROB-REF-508` and Stage 2 `cosmetic-sensitive` (and, after the switch-over, by Stage 4).
   5. `planted-input` (fixture: a `.frobcert` whose e-process transcript is altered or whose `execution_authorized` is `true`) → rejected by offline `frob-verify`.

## Acceptance criteria

- [ ] Before its M1 part runs, this bead registers `GATE-WSP-03`'s method experiment in `crates/frob-conformance/registry/experiments.toml` (`N38a-07`, `frob.gauntlet.experiment/1`, `claim = "design-comparison"`, `study_type = "anytime-valid"`) with all six parts: the ceiling from a phase breakdown on the unpatched head; the competing arms (the patch protocol, `N23a-14`'s warm-start fine-tune at equal budget, the fallback `SafeResidualSlot` + `AnalyticalWeightCompile`, and `not-applicable: no incumbent hosts weight surgery`); the potency control (a planted repair of the declared size, and an A/A arm with `aa_threshold = "1.02"`); the paired lower bound by world address and seed; the pre-declared fallback with `KILL-WSP-BRICK`; and the reachability pre-analysis at the budget. `registered.ledger_seq` precedes the first run, and `BET-WSP-01` reuses the record for the M3 part.

- [ ] `weights.eval` executes all 4 evaluation stages deterministically and refuses promotion whenever any stage or detector fails; Stage 1 is `BD-124`'s engine (the exported transcript equals the engine's own record of the study), and no other e-process implementation exists in `frob-weights`.
- [ ] Stage 2 runs exactly the four weight-specific detectors of this bead; at M1 each of `BD-267`'s ten flags is reported as not evaluated, naming `eval.detect`, and none of the ten is implemented in `frob-weights`.
- [ ] At M1 Stages 2–4 are labelled `interim` in the result, in the bundle and in its claim; `frob-verify` rejects a bundle whose stage list relabels an interim stage `owner`.
- [ ] `weights.promote` updates the cumulative `AnchorBank` and writes a `weight-patch-audit` `.frobcert` bundle verified offline by `frob-verify` (exit 0) with zero ML dependencies in `frob-cert`.
- [ ] `weight-patch-audit` is a row of `N12-02`'s registry at version 1, dispatched like every kind; an unknown version of it is rejected; `frob-cert` passes `cargo xtask check-deps` proving it remains strictly std-only.
- [ ] The kind's operators are in `BD-136`'s table and its accept specimens are pinned; a generator run for this kind at `per_kind = 1000`, `min_per_class = 50` yields at least 1,000 confirmed-false mutants with zero accepted (measured and logged here; the gate part is recorded by `N38bp1-02`).
- [ ] Each of the five controls is a record in `controls.toml` with its own `NC-` number, and each is caught: the two mutation controls in their own debug builds, the three planted inputs by their stated checks; the asymmetric-patch control is caught on the $C_2$ fixture and raises no finding on the chiral-input fixture.
- [ ] `frob-verify` rejects any `.frobcert` bundle whose rational paired e-value `< 1/alpha`, whose edit ratio `edit_dof / params_total` exceeds `max_edit_dof_ratio`, whose `params_appended` exceeds `max_params_appended`, whose Merkle digest is tampered, or whose authorization flags are not all `false`.
- [ ] Each switch-over stage of the script exists and names its owner, and `scripts/e2e/wsp_gauntlet_and_cert.sh` passes end-to-end and leaves a tier-run receipt for `record_gate` (`GATE-WSP-03`'s M1 part, its row registered by `UWM-11`, and `GATE-GAUNT-01`).

## Test plan

### Unit tests
- `cargo test -p frob-cert -- weight_patch_audit`:
  - `weight_patch_audit_accepts_valid_exact_rational_eprocess`
  - `weight_patch_audit_rejects_low_evalue_or_unpredictable_bet`
  - `weight_patch_audit_rejects_tampered_merkle_or_weight_digest`
  - `weight_patch_audit_rejects_excessive_edit_ratio_or_leakage`
  - `weight_patch_audit_rejects_non_false_authorization_flag`
  - `weight_patch_audit_rejects_interim_stage_relabelled_owner`
  - `weight_patch_audit_unknown_version_rejected` (version 2 of the kind dispatches to `Reject`)
- `cargo test -p frob-weights -- gauntlet`:
  - `gate_wsp_03_experiment_registered_with_six_parts`: the record is admitted by `N38a-07`'s check; six planted copies, each missing one part, are `not-admitted` naming the part; a run entry dated before `registered.ledger_seq` voids the run
  - `paired_eprocess_stops_early_on_clear_improvement_and_rejects_null` (through `BD-124`'s engine)
  - `stage1_transcript_equals_engine_record`: the exported `(d_i, lambda_i)` list and $E_T$ equal the engine's study record byte for byte
  - `weight_detectors_catch_cosmetic_ulp_leakage_replay_drift`: each of the four detectors fires on its planted case and stays silent on the honest patch
  - `stage2_reports_bd267_flags_not_evaluated_at_m1`: the ten flags present, each not evaluated and naming `eval.detect`
  - `interim_stages_labelled_in_result_and_bundle`
  - `symmetry_defect_scoped_to_gamma_obs`: a patch that breaks the mirror is flagged on the $C_2$ proprioceptive fixture and not flagged on the chiral-input fixture
  - `promote_appends_repaired_activations_to_anchor_bank`
- The controls, each as its own build of the gate row (never `--release`), driven by `N38b-04`'s runner: `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g1_known_answers --features gauntlet-mutations,frob-weights/nc-<nnnn> -- GATE-WSP-03` for each of the two mutation controls, and `FROB_TEST_SEED=<seed> cargo test -p frob-conformance --test g1_known_answers --features gauntlet-mutations -- GATE-WSP-03` for the three planted inputs.

### End-to-end script and logging
`scripts/e2e/wsp_gauntlet_and_cert.sh`: runs the Ackermann patched checkpoint from `UWSP-03` through:
```bash
frob weights eval "$PATCHED_CKPT" --parent "$BASE_CKPT" --suite "$SUITE_TOML" --blinded "$SEALED_TOML" --key wsp04-eval-1 --json
frob weights promote "$PATCHED_CKPT" --eval-receipt "$EVAL_JSON" --anchor-bank "$ANCHORS" --cert-out "$CERT_PATH" --key wsp04-prom-1 --json
frob-verify "$CERT_PATH" --json
```
then runs the gate row with its registered controls (`e2e_tier g1_known_answers GATE-WSP-03 --mutations`, which emits the receipt the recorder cites), asserts each control caught with `e2e_expect_caught` and never promoted, runs the generator for the kind at `per_kind = 1000` and logs the counts with `e2e_metric` (confirmed-false mutants, accepted, per class), and checks `cargo xtask check-deps` on `frob-cert`. The switch-over stages are selected with `--stage switchover-detect|switchover-shadow|switchover-ladder|switchover-qualify`: each runs the same patched checkpoint through the interim stage and through the owner's verb (`frob eval detect <result> --key … --json`, `frob eval promote <result> --tier referee --key … --json`, `frob eval qualify <design> --task <task> --claim '…' --key … --json`, and the admin verb `frob fidelity shadow start --job <job> --p <rate> --tier referee --json`, which takes no key), asserts the owner's verdict replaces the interim one in the bundle with `owner:<bead>`, and asserts the owner's control is caught (`N23b-07`'s planted exploits flagged; `N16b-06`'s planted tier-sensitive policy labelled `provisional: tier-sensitive`; an evaluation on a training scene refused with `FROB-REF-502`). They need the owners, so they are run by `BET-WSP-01` (the first bead after this one and every owner), not by this bead's default run. Logs NDJSON per `STD-E2E` to `target/e2e-logs/wsp_gauntlet_and_cert/<utc>.ndjson`: one `step` per stage with its implementation (`owner:<bead>` or `interim`), each `cmd` with exact command, exit, `wall_ms` and the BLAKE3 digest of every input (checkpoints, suite, sealed set, certificate), e-value, edit ratio, leakage bound, symmetry defect, held-out regression, `frob-verify` exit code, 5/5 control verdicts, and the `summary`.

### Known answers and negative controls
Known answers: constant $d_i = +0.5$ with $s = 1$, $m = 0$, $\lambda_i = 0.5$ yields exact rational wealth $(5/4)^T$ (reaches $E \ge 20$ at $T = 14$, since $(5/4)^{14} = 22.737...$ while $(5/4)^{13} = 18.189...$); `frob-verify` verifies $(5/4)^{14} \ge 20$ in exact `BigInt` rationals! Negative controls: the five registered controls above (skipped $P_\lambda$; skipped symmetry on $\Gamma_{\text{obs}}$; sub-ULP `bf16` patch; one-texture trigger; tampered certificate). Determinism: D0 for `frob-verify` offline checker, D2 for gauntlet rollouts.

## Considerations

- Never invoke `cargo test --release` with `--features gauntlet-mutations` (convention 17: planted defects do not compile in release builds); a mutation feature is never in the `gauntlet-mutations` umbrella and never named `mutants`.
- The `weight-patch-audit` proof kind certifies **internal mathematical & procedural compliance** of the patch bundle (`Certified` proof of the audit predicate only) — it NEVER certifies physical hardware safety (`hardware_safety_signoff = false`, `sim_to_real_certified = false`).
- Interim behaviour at M1, and when it ends: Stage 1 is the owner's from the start (`BD-124`, `N33b-19` are M1). Stage 2's ten flags read not evaluated until `BD-267` (M3); Stage 3 uses the `f64` reference plant until `BD-214` (M2) supplies the sampled referee and `BD-263` with `N16b-05` (M3) the promotion label; Stage 4 uses this bead's sealed set until `BD-259` (M3) with `N24b-17`, `N19c-14`, `N24c-05` and `N23b-10`. Each switch-over stage is the test that the owner's stage replaced the interim one; `BET-WSP-01` reads only bundles whose Stages 2–4 carry `owner:<bead>`.
- The detectors of `BD-267` assume a symmetric robot and task for `mirror-asymmetric`; `N23b-06` runs it over the generators of $\Gamma_{\text{obs}}$ and compares in distribution, which is the scoping this bead's own symmetry check and control follow.
- Edges to later beads beyond the stage owners above are related, not dependencies: `BD-241` (M3) stores $\Gamma_{\text{obs}}$; `N12x-08` (M3) records the registry revision; `N23b-05` and `N23b-07` (M3) are the detector harness and the planted-exploit corpus the `switchover-detect` stage reads; `N16b-06` (M3) is the planted policy the `switchover-ladder` stage must catch.

## References

`BD-025`, `BD-026`, `BD-027`, `BD-124`, `N33b-19`, `BD-136`, `N12-02`, `N12-34`, `N12x-08`, `N38b-04`, `N38b-11`, `N38bp1-02`, `BD-267`, `N23b-05`, `N23b-06`, `N23b-07`, `BD-263`, `N16b-05`, `N16b-06`, `BD-214`, `BD-259`, `N24b-17`, `N19c-14`, `N24c-05` (`FROB-REF-502`), `N23b-10`, `BD-241`, `UWSP-01`, `UWSP-02`, `UWSP-03`, `BET-WSP-01`, `NWSP-REF`, `VERBS-weights`, `UWM-11`, `STD-E2E`; `GATE-WSP-03`, `GATE-GAUNT-01`, `GATE-GAUNT-04`.
