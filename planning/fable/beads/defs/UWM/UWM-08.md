---
key: "UWM-08"
title: "frob-worldmodel causal probing, is decoded physics used? LEACE erasure against a same-rank random-subspace control, interchange interventions on the speed subspace, lawful dose-response targets (wm.probe-latent mode causal)"
type: "feature"
priority: 1
milestone: "M1"
labels: ["m1", "worldmodel", "frob-worldmodel", "nexar", "frontier", "test"]
parent: "WP-83"
deps: ["UWM-01", "UWM-02", "VERBS-wm", "NWM-REF", "N38a-08", "N38a-09", "STD-E2E", "STD-TEST"]
needs: []
related: ["N37-20", "SPEC-C-29", "UWM-04", "UWSP-02"]
gates: []
plan_refs: ["§6.3", "§14.10", "§38.5"]
---
## Background

`UWM-02` measures whether a physical variable (ego speed $v$, yaw rate $\dot\psi$, longitudinal acceleration $a_x$) is linearly decodable from a layer of the partner's video world model, above trivial baselines and under temporal metamorphic tests. Decodable is not the same as used. A layer can carry a linear code for $v$ while the model's heads compute their outputs from other features (scene context, the road type that correlates with speed), and a variable can be used through a code that a linear probe reads only partly. Whether the released heads depend on the model's internal speed representation is a causal question, and the only way to answer it is to change the representation and watch the outputs. That is what this bead does, open-loop on real clips, with no renderer.

Two families of intervention, each with a control that has the same shape (DESIGN):
- **Erasure.** Remove all linear information about the variable from the layer's activations with the least-squares concept eraser LEACE (Belrose et al. 2023), let the forward pass continue, and measure how much the heads' outputs change. The control erases a random subspace of the same rank: a variable is used only if erasing its subspace changes the outputs clearly more than erasing an arbitrary subspace does.
- **Interchange interventions** (Geiger et al. 2021; the distributed form, DAS, Geiger et al. 2024). Patch the speed subspace of a *source* clip into a *base* clip at the same layer and test whether the heads' outputs move as if the base clip had the source's speed. The patched values come from a real input, so the edited state is nearer the activation manifold than an arbitrary push along a direction. The control patches a random subspace of the same rank.

"As if" needs a lawful target, stated before the run: while cruising, displacement over the horizon scales with $v$ (exponent 1); in braking phases, stopping distance is about $v^2/(2\,a_{\text{human}})$ (exponent 2), with $a_{\text{human}}$ fitted from the labelled braking events, because the heads learned how human drivers brake, not friction-limited stopping. A dose-response is measured only within the observed range of the variable; nothing is extrapolated.

The direction of an intervention is the **encoding pattern**, not the ridge weights (Haufe et al. 2014: for a linear readout $\hat y = w^\top z$, the pattern is $a = \Sigma_z w$ up to scale). Ridge weights are a filter: they also cancel correlated noise, so a filter can point largely at noise, and an edit along it moves the representation in directions unrelated to the variable.

Known pitfalls, each with its measurement here: linear-only erasure (LEACE removes linear decodability; a nonlinear code survives); correlated information (erasing the speed subspace can remove correlated scene information, so a correlated-nuisance eraser is run beside it); off-manifold states (every edited state's distance from the natural distribution is measured and reported); redundant encoding and self-repair (later layers may recompute the variable from other features, so the variable is re-probed downstream of the edit; McGrath et al. 2023 describe self-repair).

The method needs the worker to change activations at a named layer during the forward pass (a write, or injection, tap). Whether the release allows it is unknown until release (HYPOTHESIS: forward hooks work in an eager PyTorch model, but the released code may trace or compile its graph); the taps the worker supports are the manifest's `taps.write` (`UWM-01`), and the causal mode refuses with `FROB-REF-512` when that field is absent or empty. If the backbone was trained end to end with speed or ego-path heads (the manifest's `lineage`), causal use of speed by those heads is expected by construction; the result is then reported with the note `head-supervised` and is not evidence that physics emerged. The methods are published (FACT as citations); whether they behave on this model as on the models they were published with is HYPOTHESIS, which is why each comes with its control.

This bead is the causal mode of the existing verb `wm.probe-latent`; it adds no verb row.

## Scope

In:
- `frob_worldmodel::causal`: the encoding pattern, the LEACE eraser, the random-subspace and correlated-nuisance erasers, the interchange edit, the dose-response sweep, the fitted human deceleration, the lawful-target slopes, the downstream re-probe (self-repair), the off-manifold measurement, and the verdict per variable.
- The handler of `wm.probe-latent` mode `causal`, reading a decode-mode report of `UWM-02`, the activation cache of `UWM-01`, the clip set's targets file and a frozen protocol.
- The job kind `infer-edit`, added to `frob.wm.ipc/1`'s closed list of `UWM-01`, its support in `scripts/workers/nexar_wm_worker.py` (`UWM-02`'s adapter) and in the stub and synthetic backends; the edit digest in the latent cache key; the zero-edit self-check.
- The pilot row `PILOT-WMCAUSAL-01` and its protocol `docs/pilots/PILOT-WMCAUSAL-01.md` (`N38a-09`), frozen before the first live run.
- Synthetic backends with write taps for the tests (`fixtures/wm/causal/used.toml`, `unused.toml`, `redundant.toml`, `correlated.toml`), unit tests, and `scripts/e2e/wm_causal_probe.sh`.

Out: a new verb row (the mode is an option of `wm.probe-latent`); nonlinear erasure (kernel or adversarial erasers: an optional later extra); interventions through the latent-to-video decoder (`UWM-04`); interventions in the world (fork pairs and Δz: `UWSP-02`, `UWM-04`, `SPEC-C-29`); closed-loop consequences of an edit (`UWM-10`); training-time interventions; deciding whether probe or head weights trained on partner clips may leave (`N37-20`).

## Technical approach

1. **Inputs (DESIGN).** A decode-mode report of `wm.probe-latent` (`UWM-02`) for the same `model_weight_id`: per variable $j$ its layer $l^*_j$, its ridge filter $w_j$ on standardized pooled latents, the standardization, the group split and $\alpha^*$. The edit layer $l_e$ must be in both `taps.read` and `taps.write`; when $l^*_j$ is not writable, the probe is refitted at the nearest writable layer on the same train groups and both layers are reported. Variables with ground truth on real clips only: $v$, $\dot\psi$, $a_x$ (and $\kappa$ when labelled). All fitting (filters, covariances, erasers, $a_{\text{human}}$) uses train groups; every effect is measured on held-out groups.

2. **Directions: the encoding pattern.** With $\Sigma_z$ the train covariance of standardized pooled latents, regularized as $\Sigma_z + \alpha^* I$, and $W = [w_1 \dots w_k]$ the filters of the $k$ variables tested jointly, the patterns are $A = \Sigma_z W (W^\top \Sigma_z W)^{-1}$ ($d \times k$), so that $W^\top A = I$. For one variable, $a = \Sigma_z w / (w^\top \Sigma_z w)$. Worked known answer (population covariances, ordinary least squares): $\Sigma_z = \begin{pmatrix} 2 & 0.5 \\ 0.5 & 1 \end{pmatrix}$, $\Sigma_{zy} = (1, 0)^\top$ give the filter $w = \Sigma_z^{-1}\Sigma_{zy} = (4/7, -2/7)$, while the pattern is $a = (7/4, 0)$: the signal lives only in the first coordinate, the filter's second component only cancels correlated noise, and $\cos(w, a) = 2/\sqrt5$. A read tap returns tokens; the pooled feature is their mean, and because every edit below is affine and applied to each token alike, it commutes with mean pooling, so the pooled feature is edited exactly.

3. **LEACE erasure and its controls.** With $W_h = (\Sigma_z + \alpha^* I)^{-1/2}$ (whitening), $\Sigma_{zy}$ the train cross-covariance with the $k$ targets, and $P$ the orthogonal projector onto the column space of $B = W_h \Sigma_{zy}$, formed as $P = B (B^\top B)^{-1} B^\top$, the eraser is
   $$r(z) = z - W_h^{+} P\, W_h (z - \mu),$$
   which makes $\operatorname{cov}(r(z), y) = 0$ on the train distribution, so no linear readout of $y$ from $r(z)$ beats a constant, with the least change LEACE guarantees among linear erasers. It is a rank-$k$ update $r(z) = z - U V^\top (z - \mu)$ with $U V^\top = W_h^{+} P W_h$. Known answer: $\Sigma_z = \operatorname{diag}(4, 1)$, $\Sigma_{zy} = (2, 1)^\top$ give $W_h = \operatorname{diag}(1/2, 1)$, $B = (1, 1)^\top$, $P = \tfrac12\begin{pmatrix}1&1\\1&1\end{pmatrix}$, and the eraser matrix $M = I - W_h^{+} P W_h = \begin{pmatrix} 1/2 & -1 \\ -1/4 & 1/2 \end{pmatrix}$, with $M \Sigma_{zy} = 0$ and $M^2 = M$, all dyadic and exact in `f64`.
   - *Random-subspace control:* $R$ erasers (protocol default 32) of the same rank, $r_\rho(z) = z - W_h^{+} Q_\rho Q_\rho^\top W_h (z - \mu)$ with $Q_\rho$ Haar-random orthonormal $d \times k$ (QR of a seeded Gaussian matrix, seed from the protocol).
   - *Correlated-nuisance control:* the eraser of the subspace that predicts the same variable from the `static-wm` baseline of `UWM-02` (the scene-context part of $v$, predictable from a static window), same rank. If the heads change as much under it as under the variable's eraser, the effect is scene information, not the variable.
   - *Erasure check (a sanity assertion, not a result):* a ridge probe refitted on erased train latents and scored on erased held-out latents has $R^2$ at most the shuffled-target null of `UWM-02` plus 0.02; if not, the eraser is wrong and the run stops.
   - *Effect on outputs:* for held-out clip $i$, head $h$ (any head the manifest declares) and eraser $E$, $\Delta_i(h, E) = \lVert h_E(x_i) - h(x_i)\rVert^2 / s_h^2$, with $s_h^2$ the train variance of the head's output. The pairs $(a_i, b_i) = (\Delta_i(h, \text{LEACE}), \operatorname{mean}_\rho \Delta_i(h, r_\rho))$ over $n \ge 10$ held-out clips give `N38a-08`'s paired lower bound in ratio form, $L = \exp(\bar\ell - t\, s/\sqrt n)$ with $\ell_i = \ln(a_i/b_i)$; the rank of the LEACE effect among the random erasers is reported per clip as well. The same bound is computed for the nuisance eraser against the random ones.
   - *Self-repair:* every read tap after $l_e$ is re-probed after the edit; the ratio $s(l') = R^2_{\text{after}}(l') / R^2_{\text{before}}(l')$ near 1 means the variable is recomputed downstream, so a small erasure effect then understates use and the verdict says so.

4. **Interchange interventions.** For a base clip $b$ and a source clip $s$ (both held out, drawn within the same scene class where the clip set labels one), the oblique projector onto the variable subspace along $\ker W^\top$ is $\Pi = A (W^\top A)^{-1} W^\top$, and the edit at layer $l_e$, per token, is
   $$h'_{b} = h_b - \alpha\, \Pi\, (h_b - h_s), \qquad \alpha \in [0, 1],$$
   so that at $\alpha = 1$ the readout takes the source's value exactly ($W^\top z'_b = W^\top z_s$) and the component in $\ker W^\top$ is unchanged. In the edit form of step 6 it is $U = A (W^\top A)^{-1}$, $V = W$, anchor $= h_s$. Known answer: $z_b = (1, 0)$, $z_s = (3, 2)$, $w = (1, 0)$, $a = (1, 0.5)$ give $z'_b = (3, 1)$ and $w^\top z'_b = 3 = w^\top z_s$.
   - *Dose-response within range:* $\alpha \in \{0, 0.25, 0.5, 0.75, 1\}$; the readout moves linearly from $\hat v_b$ to $\hat v_s$, and a pair is drawn only when both endpoints lie inside the train labels' observed range $[v_{\min}, v_{\max}]$ and $|\hat v_s - \hat v_b|$ lies inside the observed distribution of pairwise differences. No $\alpha$ outside $[0, 1]$ is used.
   - *Random-subspace control:* the same edit with a random orthonormal $Q_\rho$ in place of $A$ and $W$ (whitened coordinates), same rank, same pairs.

5. **Lawful targets.** Regimes come from the labels, never from the model: *cruising* when $|a_x| < 0.5\ \text{m/s}^2$ over the window and the horizon; *braking* when $a_x < -1.5\ \text{m/s}^2$ is sustained for at least 1 s inside the horizon (thresholds frozen in the protocol).
   - *Fitted human deceleration.* From the labelled braking events of the train groups (initial speed $v_0$, observed stopping distance $D$), the least-squares fit of $D = c\, v_0^2$ gives $c = \sum v_0^2 D / \sum v_0^4$ and $a_{\text{human}} = 1/(2c)$. Known answer: events $(10\ \text{m/s}, 12.5\ \text{m})$ and $(20\ \text{m/s}, 50\ \text{m})$ give $c = 21250/170000 = 0.125$ and $a_{\text{human}} = 4.0\ \text{m/s}^2$. It is a human braking deceleration, not $\mu g$.
   - *Cruising, path heads* (heads of kind `ego-path` or `trajectories`, horizon grid from the head's `dt_s`): arc length $\hat D(h)$ at each horizon $h$; under an interchange from $\hat v_b$ to $\hat v_s$ the lawful prediction is $\hat D'(h)/\hat D(h) = \hat v_s/\hat v_b$, so the slope $\beta$ of $\ln(\hat D'/\hat D)$ against $\ln(\hat v_s/\hat v_b)$ over pairs and doses is 1.
   - *Braking, path heads:* predicted stopping distance $\hat D_{\text{stop}}$ (where the path's speed profile reaches 0.5 m/s, or the arc length at the horizon if it does not); the lawful slope is 2, and the magnitude check compares $\hat D'_{\text{stop}}$ with $\hat v_s^2 / (2 a_{\text{human}})$.
   - *Speed head* (when declared): after an interchange its output should follow $\hat v_s$ (slope 1).
   - *Collision risk* (when declared): only the direction is stated (a higher speed toward a lead obstacle raises the risk); it is reported, with no lawful number.
   - Each slope carries a group-bootstrap 95% interval (B = 2,000, seeded) and reads `lawful` (the interval contains the lawful exponent and excludes 0), `monotone` (excludes 0 and the lawful exponent), or `unused` (contains 0); bands frozen in the protocol.

6. **The job kind `infer-edit` (DESIGN; extends `UWM-01`'s closed list).** Parameters: `tap` (a name in `taps.write`), `edit = {u, v, anchor}` (scratch-relative `.npy` inputs with their digests: $U$ and $V$ are $d \times k$, the anchor is $\mu$ broadcast or the source activation at the tap, tokens × $d$), `alpha` (`f64` in $[0, 1]$), and the `infer` parameters. The worker applies $h \leftarrow h - \alpha\,(h - \text{anchor})\, V U^\top$ (row-vector form) to the tap's output inside its forward hook and continues the forward pass, returning the heads and the read taps after the edit. The edit's digest (BLAKE3 of $U$, $V$, anchor, $\alpha$ and the tap) is part of the latent cache key, so edited and unedited outputs never collide. Before any measurement the handler runs the *zero-edit self-check* ($U = 0$), which must reproduce the cached unedited outputs bit-identically, and the *self-anchor check* (anchor = the base's own activation), which must reproduce them within the D2 tolerance; a failure is `FROB-REF-513` (pointer `/backend/worker/edit_self_check`: the hook altered the forward pass). Edits, anchors and every output derived from a private clip carry the join of their marks (`UWM-01` §5).

7. **Off-manifold measurement.** For every edited state, the Mahalanobis distance of its pooled latent under the regularized train covariance is compared with the 99th percentile of the natural held-out distances; the fraction beyond is reported per method, and every result is given with and without those states.

8. **Verdict per variable (frozen in `PILOT-WMCAUSAL-01`).** `used`: the LEACE-against-random lower bound $L$ exceeds the frozen ratio (DESIGN proposal 2.0), the nuisance eraser's bound is clearly below it, and the interchange slope on at least one declared path head reads `lawful` or `monotone` while its random control reads `unused`. `decodable-unused`: the `UWM-02` lower bound of $\Delta R^2$ is above 0 but $L \le 1.2$ and the interchange slope reads `unused`, with self-repair below 0.5 (otherwise the reading is `inconclusive` with the note `self-repair`). `not-decodable`: `UWM-02`'s bound is at or below 0, and no causal test is run for that variable. `inconclusive` otherwise. The lineage note of `UWM-02` (`head-supervised`) is carried into every verdict.
   - **The pilot row** (`crates/frob-conformance/registry/pilots.toml`, schema `frob.gauntlet.pilot/1`; DESIGN identifier in `N38a-09`'s grammar): `mechanism` "causal use of decoded physical variables by the released heads", `tier = "F"`, `bead = "UWM-08"`, `work_package = "WP-83"`, `falsifier` "for v, L ≤ 1.2 and the interchange slope interval contains 0 on every declared path head", `ceiling` "none on speed; bounded by `UWM-02`'s decodability: a variable that is not decodable cannot be shown used", `fallback.ships` the decodability table of `UWM-02` with no use claim (`wm.export-audit`, tier S), `fallback.kill_gate = "to-register"`. The protocol freezes the variables, $l_e$, $R$, the seeds, the regime thresholds, the ratio and slope bands and B before the first live run; the result is appended with its receipt committed under `receipts/pilots/`.
   - **A/A and potency arms (`N38a-08`).** A/A: one random eraser against the other random erasers must not clear 1.2 at its lower bound. Potency: on the `used` synthetic backend the bound clears the frozen ratio and the slopes read `lawful`.

9. **Verb surface.** `frob wm probe-latent <model> --mode causal --probe <decode-report.json> --cache <cache> --targets <targets.toml> --tap <name> --methods leace,interchange --random-controls 32 --protocol <file> --key <key> --json`. Options of `wm.probe-latent` mode `causal` that this handler takes (the form its row in `VERBS-wm` carries): `--mode causal`, `--probe`, `--tap`, `--methods`, `--random-controls`, `--protocol`. Refusals, all on the row's list: `FROB-REF-512` (`taps.write` absent or empty; `--tap` not in `taps.write`; a head the lawful target needs not declared; `lineage` absent; a decode report of another `model_weight_id`), `FROB-REF-513` (worker fault, a response failing the bounded readers, a failed self-check), `FROB-REF-515` (window). Output schema `frob.wm.probe-latent.out/1` gains a `causal` object: per variable and method the effects, bounds, slopes with intervals, self-repair ratios, off-manifold fractions, $a_{\text{human}}$, the verdict, the lineage note, the protocol digest and the mark.

## Acceptance criteria

- [ ] `wm.probe-latent --mode causal` refuses with `FROB-REF-512` naming `/manifest/taps.write` for a manifest whose `taps.write` is absent or empty, and naming the field for a tap not listed or a head not declared, before any worker starts.
- [ ] The encoding pattern, the LEACE eraser and the interchange edit reproduce their known answers exactly ($w = (4/7, -2/7)$, $a = (7/4, 0)$; $M = \begin{pmatrix} 1/2 & -1 \\ -1/4 & 1/2 \end{pmatrix}$, $M\Sigma_{zy} = 0$, $M^2 = M$; $z'_b = (3, 1)$), and $a_{\text{human}} = 4.0\ \text{m/s}^2$ on the two-event fixture.
- [ ] After LEACE erasure a refitted probe's held-out $R^2$ is at most the shuffled null + 0.02 on every synthetic backend; the random erasers have exactly rank $k$ and are deterministic per seed.
- [ ] On the synthetic backends the verdicts are: `used` backend `used` (cruising slope 1.0 and braking slope 2.0 within their intervals), `unused` backend `decodable-unused`, `redundant` backend `inconclusive` with `self-repair` ≥ 0.9, `correlated` backend: the pattern-based interchange reads `lawful` while a filter-direction edit is biased.
- [ ] The erasure effect bound is `N38a-08`'s paired lower bound on the same pairs; the A/A arm does not clear 1.2; the potency arm clears the frozen ratio.
- [ ] The zero-edit self-check is bit-identical and the self-anchor check within D2 tolerance on the stub and synthetic backends; a planted hook that perturbs the forward pass is refused with `FROB-REF-513`; edited outputs never share a cache key with unedited ones.
- [ ] Every causal result reports its off-manifold fraction and is given with and without off-manifold states; dose-response pairs never leave the observed range.
- [ ] `PILOT-WMCAUSAL-01` is registered with its protocol digest before the first live run; the script's live lane refuses to start without it; the script exits zero whatever verdict the record carries.
- [ ] Every edit tensor and causal output derived from a private clip carries the private mark, and `wm.export-audit` lets only scalar summaries of it leave.
- [ ] `scripts/e2e/wm_causal_probe.sh` runs every step below and logs NDJSON with each step's inputs by digest and its outcome.

## Test plan

### Unit tests
`cargo test -p frob-worldmodel`:
- `haufe_pattern_differs_from_filter_known_answer`: the 2 × 2 case of step 2, exact.
- `haufe_direction_matters_on_correlated_backend`: on `correlated.toml` (signal in one coordinate, correlated noise in another) the pattern-based interchange slope is 1.0 within `1e-9` and a filter-direction edit's slope differs by more than 0.1.
- `leace_eraser_known_answer_diag`: the matrix $M$ of step 3 exactly, $M\Sigma_{zy} = 0$, $M^2 = M$.
- `leace_erases_linear_information_on_heldout`: 2,000 Gaussian samples, $d = 32$, $k = 2$, seed 1: refitted held-out $R^2 \le 0.02$ for both targets.
- `random_eraser_same_rank_haar`: rank $k$, $Q^\top Q = I$ within `1e-12`, identical for the same seed, different for another.
- `interchange_known_answer`: $z'_b = (3, 1)$ exactly.
- `interchange_readout_takes_source_value`: property over 1,000 random cases (seed 1): $W^\top z'_b = W^\top z_s$ within `1e-10` and the $\ker W^\top$ component unchanged.
- `dose_response_stays_within_observed_range`: no pair with an endpoint outside $[v_{\min}, v_{\max}]$ is drawn; doses are exactly the five values.
- `a_human_least_squares_known_answer`: $a_{\text{human}} = 4.0$ exactly from the two events.
- `lawful_slopes_on_used_backend`: path head $D(h) = v h$ while cruising and $D_{\text{stop}} = v^2/8$ while braking; interchange 10 → 20 m/s gives ratio 2 and slope 1.0, ratio 4 and slope 2.0, exactly.
- `unused_backend_reads_decodable_unused`: decodable $v$, heads reading only a scene label: $L \le 1.2$, slope interval contains 0.
- `redundant_backend_self_repair_detected`: $v$ recomputed after the edit layer: $s(l') \ge 0.9$, verdict `inconclusive` with `self-repair`.
- `nuisance_eraser_separates_scene_from_variable`: on a backend whose heads read scene context only, the nuisance eraser's effect bound exceeds the variable eraser's.
- `paired_ratio_bound_is_n38a08_estimator`: the report's $L$ equals `N38a-08`'s paired lower bound on the same pairs bit for bit; fewer than 10 pairs is refused as that estimator refuses it.
- `aa_arm_does_not_clear`: a random eraser against the others: lower bound below 1.2 on all four backends.
- `edit_digest_in_cache_key`: the same clip with and without an edit, and with two different $\alpha$, gives three distinct keys.
- `zero_edit_self_check_bit_identical_else_513`: $U = 0$ reproduces the outputs bit for bit; a planted hook adding `1e-6` to the tap is refused with `513`.
- `causal_mode_refuses_without_write_taps_512`: absent `taps.write`, empty list, and an unlisted `--tap` each give `512` naming the field; the worker invocation count stays 0.
- `off_manifold_fraction_reported`: an interchange between clips of disjoint scene classes reports a larger off-manifold fraction than one within a class.
- `causal_outputs_carry_private_mark`: $U$, $V$, anchors and the causal report built from a `private:fixture` clip set carry `private:fixture`.

### End-to-end script and logging
`scripts/e2e/wm_causal_probe.sh` (header `# e2e: bead=UWM-08 milestone=M1 labels=worldmodel,nexar seed=1 needs=cpu plants=no-write-taps,unused-backend,perturbing-hook`; sources `scripts/e2e/lib.sh` of `STD-E2E`; synthetic backends and a synthetic protocol fixture by default, the released weights when `FROB_NEXAR_MODEL_DIR` is set):
```bash
frob wm load "$MODEL_DIR" --key wm08-load-1 --json
i=0; for clip in "${CLIPS[@]}"; do i=$((i+1)); frob wm infer "$MODEL_ID" --clip "$clip" --seed 1 --key "wm08-inf-$i" --json; done
frob wm probe-latent "$MODEL_ID" --cache "$LATENT_CACHE" --targets "$PHYS_TARGETS" --protocol "$DECODE_PROTOCOL" --split-by drive --key wm08-dec-1 --json
frob wm probe-latent "$MODEL_ID" --mode causal --probe "$DECODE_REPORT" --cache "$LATENT_CACHE" --targets "$PHYS_TARGETS" --tap "$WRITE_TAP" --methods leace,interchange --random-controls 32 --protocol "$CAUSAL_PROTOCOL" --key wm08-cau-1 --json
frob wm export-audit "$MODEL_ID" --audit "$AUDIT_JSON" --probe "$CAUSAL_REPORT" --out "$BUNDLE_DIR" --redact-private --key wm08-exp-1 --json
```
Steps (`e2e_step`), each logging its inputs by BLAKE3 digest (bundle, manifest, protocol, decode report, edit tensors $U$, $V$ and anchors, cache index) and its outcome: `pilot` (live lane only: `PILOT-WMCAUSAL-01` registered and its protocol hashing to the registered digest, else the step could not run and the script exits non-zero before any live inference); `load`; `infer`; `decode`; `self-check` (from the causal report: zero-edit bit-identity and self-anchor agreement, `e2e_assert_eq`); `erase` and `interchange` (the causal call; logs $L$, the nuisance bound, the slopes, self-repair and off-manifold fractions with `e2e_metric … --observe` against the frozen bands: a verdict is data, convention 15); `erasure-check` (refitted $R^2$ against the null + 0.02 with `e2e_assert_num`: a sanity assertion); `controls`: the `unused` backend reads `decodable-unused` (plant `unused-backend`), a manifest without `taps.write` is refused (`e2e_expect_refusal FROB-REF-512`, plant `no-write-taps`), a stub worker whose hook perturbs the tap is refused (`e2e_expect_refusal FROB-REF-513`, plant `perturbing-hook`); `export` (only scalar summaries in the bundle; without `--redact-private` on the private fixture, `e2e_expect_refusal FROB-REF-518`). The script exits zero whatever verdict the pilot record carries. Logs NDJSON per `STD-E2E` to `target/e2e-logs/wm_causal_probe/<utc>.ndjson`.

### Known answers and negative controls
Known answers: filter $(4/7, -2/7)$ and pattern $(7/4, 0)$; eraser $M$ with $M\Sigma_{zy} = 0$, $M^2 = M$; interchange $(3, 1)$; $a_{\text{human}} = 4.0\ \text{m/s}^2$; slopes 1.0 and 2.0 on the `used` backend. Negative controls (planted backends and planted inputs): the `unused`, `redundant` and `correlated` backends; the A/A arm; a manifest without write taps (`512`); a perturbing hook (`513`); an unredacted private export (`518`). One planted defect in the code, the intervention taken along the filter $w$ instead of the pattern $a$, is caught by `haufe_direction_matters_on_correlated_backend`; it is registered in `crates/frob-conformance/registry/controls.toml` (kind `mutation`) with the number the registry's seeding tool allocates (`N38b-05`) and built under its own `nc-<nnnn>` feature, one control per build (convention 17). Determinism: D0 for the linear algebra, the bootstrap (seeded) and the verdicts; D2 for edited worker inference.

## Considerations

- Linear-only erasure: a `decodable-unused` verdict says the heads do not use the *linear* code; a nonlinear code may still be used. The verdict text says so.
- Correlated information: speed correlates with road type, traffic and time of day; the nuisance eraser and the within-scene-class pairing are the two guards, and both are reported.
- Off-manifold states: interchange from real sources keeps states nearer the manifold than steering does, but not on it; results are always given with and without the off-manifold states.
- Redundant encoding and self-repair: the downstream re-probe measures it; a large self-repair ratio makes erasure an underestimate of use, which is why `redundant` reads `inconclusive`, never `decodable-unused`.
- Lineage: with a co-trained backbone, `used` is expected by construction and is labelled `head-supervised`; the matched self-supervised checkpoint, when the manifest names one, can be probed the same way to see what the fine-tune added.
- This bead intervenes in the latent and watches the outputs. Fork pairs (`SPEC-C-29`, `UWM-04`) and the X-ray's Δz (`UWSP-02`) intervene in the world and watch the latent; the two are complementary, and neither replaces the other (`related`).
- Write taps may not exist in the release; then the causal mode refuses with `FROB-REF-512` and the bead's result is that the question cannot be measured on this release, recorded as such in the pilot row (`inconclusive` with the reason); nothing is approximated without the taps.
- Probe weights, erasers and anchors derived from partner clips are the OPEN-SAFE-2 question (`N37-20`, M3, `related`); its fail-closed default (they inherit the private mark) holds, so none leaves in a bundle.
- No verb row is added: the mode and its options belong to the `wm.probe-latent` row of `VERBS-wm`, whose refusal list (512, 513, 515) already covers every refusal here.

## References

Haufe S. et al. (2014), "On the interpretation of weight vectors of linear models in multivariate neuroimaging", NeuroImage 87: 96–110; Belrose N. et al. (2023), "LEACE: Perfect linear concept erasure in closed form", NeurIPS 2023; Geiger A. et al. (2021), "Causal abstractions of neural networks", NeurIPS 2021; Geiger A. et al. (2024), "Finding alignments between interpretable causal variables and distributed neural representations" (DAS), CLeaR 2024; McGrath T. et al. (2023), "The Hydra effect: emergent self-repair in language model computations", arXiv:2307.15771. `UWM-01`, `UWM-02`, `UWM-04`, `UWSP-02`, `SPEC-C-29`, `NWM-REF`, `VERBS-wm`, `N38a-08`, `N38a-09`, `N38b-05`, `N37-20`, `STD-E2E`, `STD-TEST`.
