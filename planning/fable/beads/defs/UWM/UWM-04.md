---
key: "UWM-04"
title: "frob-worldmodel fusion & loops: latent-to-video cosmetic/causal check (wm.decode-check), proprioceptive fusion head on a witness-certified alias with GB-24 probes, gradient head + WSP repair loop on fork pairs (wm.head-refine)"
type: "feature"
priority: 1
milestone: "M2"
labels: ["m2", "worldmodel", "frob-worldmodel", "nexar", "wsp", "sensorium", "frontier"]
parent: "WP-83"
deps: ["BD-205", "GB-24", "N20a-37", "N27a-01", "N38a-09", "SPEC-C-29", "UWM-03", "UWSP-04", "STD-E2E", "STD-TEST"]
needs: []
related: ["BD-240", "BD-273", "BD-274", "BD-279", "BD-280", "BET-WM-01", "BET-WSP-01", "N20a-28", "N20b-01", "N22c-27", "N26a-01", "N27a-15", "N27b-01", "N33a-07", "N33a-22", "NWM-REF", "UWM-08", "UWM-10", "VERBS-wm"]
gates: ["GATE-WM-02", "GATE-WSP-03"]
plan_refs: ["§20", "§22", "§26", "§27", "C-20", "A-24"]
---
## Background

Three opportunities follow from what the partner reports about its model and from our own reasoning audit. Each is stated as what it tests, because each is a place where a world model can look right for the wrong reason.

1. **Cosmetic vs. causal disentanglement (`wm.decode-check`).** The partner reports a working latent-to-video decoder with direct neuron manipulation (for example day → night). That is HYPOTHESIS until the `wm.load` manifest declares `has_video_decoder`. Where a decoder exists, FrankenRobotics turns it into a dual test:
   - **G3 metamorphic cosmetic invariance:** apply purely cosmetic latent edits (day → night, sunny → overcast, hue shift on identical dry asphalt), decode to video, re-encode through the backbone and head, and require action and collision-risk outputs to stay invariant (`|Δa| <= eps_cosmetic`). The decoded cosmetic twins also feed `UWSP-03`'s cosmetic-twin trigger filter (`FROB-REF-508`).
   - **Causal physical sensitivity:** on paired physical perturbations (dry $\mu=0.85$ → wet $\mu=0.25$ / black ice $\mu=0.15$; empty vs. heavy payload), braking distance and collision risk must scale monotonically with physical risk.
   - A bundle without decoder weights is refused cleanly with **`FROB-REF-516`** (`wm-decoder-absent`), Repair #1 pointing to synthetic cosmetic twins.
2. **Unseen forces: a proprioceptive fusion head (`ProprioFusionHead`).** Pure video has an observability alias (`Sensorium` C-20 / A-24): dry asphalt ($\mu=0.85$) and black ice ($\mu=0.15$), or an empty and a 200 kg cart, can give indistinguishable frames $I_t$. The head takes `[z_t^vis ; r_t^IEKF]` (the visual latent concatenated with `Reflex`'s $SE_{2+k}(3)$ invariant-filter residual: wheel slip, IMU acceleration residual, motor current, steering torque) and may issue a small bounded brake or steer probe when visual uncertainty is high. The alias is certified, not asserted: an `N20a-37` alias witness states that the delivered transcripts of the two worlds are identical up to the commitment time under the nominal behaviour, and its independent checker replays both worlds on the referee. A probe is admitted only under the `GB-24` bound (sensing tolerance against remaining actuator authority).
3. **Gradient head + algebraic WSP repair loop (`wm.head-refine`).** The partner reports gradient-trained task heads in minutes (HYPOTHESIS, not verified by us). The loop combines a gradient-trained head with exact counterfactual fork pairs (`BD-205` `run.fork`, the simulator as a structural causal model `SPEC-C-29`, the fork vocabulary `N27a-01`), `frob-weights` algebraic WSP surgery (`UWSP-03`) and the anti-bricking gauntlet with the offline `frob-verify` bundle (`UWSP-04`).

What this bead can claim at M2. Frames at M2 come from `UWM-03`'s fixture frame source, prescribed in time: a simulator fork cannot change them, so a fork pair differs only on delivered proprioceptive channels, and the pixel-identical black-ice pair is an idealisation built into the fixture. No real-world claim follows from it. Rendered pixels (the RGB policy camera `N20a-28`, M6) and adversarially discovered failures (`Nemesis`, M3) are not used here; see Considerations.

## Scope

In:
- `frob_worldmodel::decode_check` (`wm.decode-check`): extends `frob.wm.ipc/1` with an optional `decode_perturb(latent, neuron_edits) -> decoded_frames` RPC; refuses with `FROB-REF-516` when the manifest's `decoder.has_video_decoder` is `false`; runs round-trip `z -> edit -> video -> re-encode -> head` G3 metamorphic cosmetic invariance checks and exports cosmetic twins for `UWSP-03` (`FROB-REF-508`). The physical-sensitivity arm runs on the deterministic synthetic decoder fixture and on labelled real-clip strata (wet against dry where the clip metadata carries the label, matched by speed band), reporting the monotonicity rate as a measured quantity; paired renders of one scene at two $\mu$ need `N20a-28` and are not in this bead.
- `frob_worldmodel::proprio_fusion`: `ProprioFusionHead` fusing `[z_t^vis ; r_t^IEKF]` (validated through `BD-036` stride checks) with a probe policy, evaluated on an alias pair certified by an `N20a-37` witness, with probes admitted under `GB-24`, and with the four alias tests of the technical approach (common action, calibration, reaction delay, information-gathering probes).
- `frob_worldmodel::refine` (`wm.head-refine`): orchestrator connecting baseline head evaluation → failing/passing fork pairs (`BD-205`, `SPEC-C-29`) with an action-replay arm → `weights.xray --format agent-brief --cosmetic-twins` → `weights.patch` (Tikhonov $P_\lambda$, dual symmetry, `SafeResidualSlot` / `AnalyticalWeightCompile`) → `weights.eval` and `weights.promote` (`frob-verify` receipt). Failures at M2 come from the failing runs of `UWM-03`'s task family `wm-driving-12` and from open-loop failures on real clips (head outputs against the observed future).
- Thresholds of every measured quantity frozen in a pilot record (`N38a-09`) before the first live run.
- The wired `wm.decode-check` and `wm.head-refine` handlers in `frob-verbs`, unit tests and `scripts/e2e/wm_decode_and_fusion.sh`.

Out: Track-B native `FrankenTorch` backbone (`UWM-05`); the arena twin (`UWM-06`); the cloth head (`UWM-07`); visual closed loop on rendered pixels (`UWM-10`); Nemesis search and shrink (`BD-273`, `BD-274`); autopsy interventions and attribution with flip rates (`BD-279`, `BD-280`); the alias-witness search (`BD-240`); the pre-slip aliasing fixture of the shield chapter (`N22c-27`).

## Technical approach

1. **Decoder round-trip and G3 metamorphic check (`wm.decode-check`):**
   - Read the manifest field `decoder.has_video_decoder: bool` through `ReleaseFacts::require` (absent: `FROB-REF-512`); if `false`, return `FROB-REF-516` (`wm-decoder-absent`) with Repair #1 naming the synthetic cosmetic-twin fallback.
   - For each cosmetic neuron perturbation spec (e.g., `neuron[k] += delta_day_to_night`), decode the perturbed window $I^{\text{pert}}$, re-encode $z^{\text{pert}} = \text{Enc}(I^{\text{pert}})$, run the head $a^{\text{pert}} = h(z^{\text{pert}})$, and compute:
     - the cosmetic invariance defect $D_{\text{cos}} = \|a^{\text{pert}} - a^{\text{orig}}\|_\infty$ (must be `<= eps_cosmetic`);
     - the latent shift $u_{\text{cos}} = z^{\text{pert}} - z^{\text{orig}}$, recorded as a **nuisance direction** that `UWSP-03`'s cosmetic-twin filter projects out of candidate triggers.
   - Physical sensitivity: on the synthetic decoder fixture, `brake(low_mu) >= brake(high_mu)` and `risk(low_mu) >= risk(high_mu)` exactly; on labelled real-clip strata, the monotonicity rate with its clip-bootstrap interval, against the pilot record's threshold.

2. **Proprioceptive fusion on a certified alias (`ProprioFusionHead`):**
   - Input: `[z_t^vis (dim d_v) || slip_ratio[4] || imu_accel_resid[3] || yaw_rate_resid || steer_torque_resid]` (`d_v + 9`).
   - The alias pair: worlds dry ($\mu = 0.85$) and black ice ($\mu = 0.15$) with one fixture frame stream. An `N20a-37` witness (`frob.alias-witness/1`) names the commitment time $t^*$, the probe scope and transcript evidence; `frob_sense::analysis::alias::check` replays both worlds on the referee and must return identical delivered transcripts under the nominal behaviour (label `aliased-passive`) and differing transcripts once a probe is applied. Because identical delivered histories give identical outputs by construction, a vision-only head giving identical actions on the pair is a sanity check of the plumbing and tests nothing about a "pixel-confident $\mu$".
   - The four alias tests, each over many pairs drawn from the task's declared alias-set mixture:
     1. *Common action:* the vision-only head's common action evaluated in both worlds against an alias-robust reference (the policy optimal at $\mu_{\min}$, safe in both) and a dry-optimal reference; regret in each world.
     2. *Calibration:* the risk head's predicted collision probability (or the ensemble spread) against the outcome frequency of the alias-set mixture: Brier score and expected calibration error.
     3. *Reaction delay:* ticks from the first distinguishing delivered packet (slip or yaw residual, located by the witness's per-packet digests) to the first corrective command beyond the pilot record's threshold.
     4. *Information-gathering probes (`GB-24`):* a bounded probe (for example a 3-tick micro-brake at a fraction of $a_{\max}$, through the action filter) is admitted only when it satisfies `GB-24`'s strict inequality for the declared sensing tolerance $\varepsilon$ and remaining authority $U$, evaluated in exact arithmetic; once the probe's slip and deceleration residuals separate the worlds, braking is modulated to the friction circle of the identified $\mu$; the measured quantities are the separation of the two worlds' readings after the probe (classification accuracy with its interval) and the stopping outcome in each world.
   - Thresholds for all four are frozen in the pilot record before the first run; the results are measured values, never pre-asserted.

3. **Repair loop on fork pairs (`wm.head-refine`):**
   - A deterministic, resumable state machine (keyed by `--key`): `baseline_eval` → `fork_failure_pairs` (`BD-205`) → `xray_brief` → `surgical_patch` → `five_stage_gauntlet` → `promote_and_certify`, refusing promotion if any `UWSP-04` stage or `frob-verify` fails and never modifying the parent checkpoint in place.
   - Fork pairs vary environment factors (surface $\mu$, payload placement). A fork tick $t_0$ and one intervention give a failing/passing pair; because the actions diverge after the first tick at which the head reacts, the loop adds an **action-replay arm**: the passing run's actions replayed open loop in the intervened world, which separates the intervention's effect on observations from the effect of the policy's own divergent actions.
   - $\Delta z = z_{\text{fail}} - z_{\text{pass}}$ is taken only on $[t_0, t_0 + \text{reaction window}]$ (window frozen in the pilot record), and $\Delta z = 0$ is asserted on every tick before the first delivered-observation difference.
   - An unobservable intervention ($\mu$, mass) gives $\Delta z_{\text{vis}} = 0$ throughout at M2 (the frames are prescribed) and $\Delta z_{\text{proprio}} = 0$ until the first slip; the loop routes such a repair to the proprioceptive fusion head, never to the visual head.

## Acceptance criteria

- [ ] `wm.decode-check` executes the round-trip latent-to-video neuron perturbation over `frob.wm.ipc/1` when a decoder is present, logs G3 cosmetic invariance and physical-sensitivity metrics (the real-clip monotonicity rate as a measured value with its interval), exports nuisance twins to `frob-weights`, and refuses encoder-only bundles with `FROB-REF-516`.
- [ ] The dry/black-ice alias pair is certified by an `N20a-37` witness whose independent checker returns `aliased-passive`; the four alias tests (common-action regret against the $\mu_{\min}$-robust and dry-optimal references, calibration against the alias-set mixture, reaction delay, `GB-24`-admitted probes) report measured values against thresholds frozen in the pilot record before the first run; a probe violating `GB-24`'s inequality is not admitted.
- [ ] `wm.head-refine` runs the full loop (baseline head → fork pairs with the action-replay arm → `weights.xray` → `weights.patch` → `weights.eval` → `weights.promote` → `frob-verify`); on the synthetic head with a planted defect it promotes a patch that fixes the planted failure with no nominal regression on the held-out nominal set (a constructed known answer) and emits a passing offline `weight-patch-audit` certificate; on a live head the edge-case and nominal pass rates are measured against the pilot record's thresholds.
- [ ] Fork-pair $\Delta z$ is restricted to the reaction window, is zero before the first delivered-observation difference, and an unobservable intervention is routed to the fusion head.
- [ ] `scripts/e2e/wm_decode_and_fusion.sh` passes end-to-end and logs `STD-E2E` NDJSON.

## Test plan

### Unit tests
`cargo test -p frob-worldmodel` (integration targets `tests/decode.rs`, `tests/fusion.rs`, `tests/refine.rs`):
- `decode_check_encoder_only_refuses_516`: a manifest with `decoder.has_video_decoder = false` returns `FROB-REF-516`.
- `decode_check_cosmetic_invariance_and_causal_monotonicity`: the deterministic synthetic decoder gives invariant day→night actions (pass) against a planted cosmetic-sensitive head (fail) and monotonic braking on $\mu=0.25 < \mu=0.85$.
- `proprio_fusion_alias_pair_certified_by_witness`: the witness checker returns identical delivered transcripts for the pair under the nominal behaviour (`aliased-passive`) and differing transcripts after the probe; the vision-only head's actions on the pair are identical (a plumbing check).
- `alias_common_action_regret_known_answer`: from $v = 20$ m/s with $g = 9.81$, the dry-optimal policy starts braking 24 m before the obstacle; in the ice world it reaches the obstacle at $\sqrt{400 - 2 \cdot 0.15 \cdot 9.81 \cdot 24} = \sqrt{329.368}$ m/s (about 18.1485 m/s, to `1e-9` relative), while the $\mu_{\min}$-robust policy, braking at $0.15\,g$ from 136 m, stops in both worlds.
- `alias_risk_calibration_against_mixture_known_answer`: with equal mixture weights and a collision in the ice world only, a head that predicts 0.02 in both worlds has Brier score $0.5 \cdot 0.98^2 + 0.5 \cdot 0.02^2 = 0.4804$; a head that predicts 0.5 has 0.25.
- `alias_reaction_delay_from_first_distinguishing_packet`: a planted first differing slip packet at tick 37 and a corrective command at tick 41 give a delay of 4 ticks (40 ms at 100 Hz).
- `probe_admitted_only_under_gb24_bound`: with `GB-24`'s goldens ($U = 3/4$, bound $\varepsilon < 5/16$), $\varepsilon = 1/4$ is admitted and $\varepsilon = 5/16$ is refused (equality excluded), in exact arithmetic.
- `fork_pair_dz_zero_before_first_observation_difference`: on a $\mu$ fork at $t_0$, every tick before the first differing delivered packet has $\Delta z = 0$ exactly; a planted $\Delta z$ taken outside the reaction window is rejected.
- `fork_pair_action_replay_arm_isolates_observation_effect`: replaying the passing run's actions in the intervened world gives the observation-only difference; the closed-loop pair's difference minus it is the policy's contribution.
- `fork_pair_unobservable_intervention_routes_to_proprio`: a $\mu$ intervention gives $\Delta z_{\text{vis}} = 0$ throughout and $\Delta z_{\text{proprio}} = 0$ until the first slip; the loop's patch target is the fusion head.
- `head_refine_end_to_end_produces_frob_verify_receipt`: runs `wm.head-refine` on a synthetic failing head and checks offline `frob-verify` exits `0`.

### End-to-end script and logging
`scripts/e2e/wm_decode_and_fusion.sh` (header: `bead=UWM-04 milestone=M2 labels=worldmodel,wsp,sensorium seed=1 needs=cpu plants=cosmetic-sensitive-head,regression-patch,dz-outside-window,probe-beyond-gb24`): runs:
```bash
frob wm decode-check "$DECODER_MODEL_ID" --clip "$CLIP" --perturbations "$PERTURB_TOML" --key wm04-dec-1 --json
frob wm decode-check "$ENCODER_ONLY_MODEL_ID" --clip "$CLIP" --perturbations "$PERTURB_TOML" --key wm04-dec-2 --json
frob wm head-refine "$MODEL_ID" --head "$BASE_HEAD" --suite "$SUITE" --blinded "$SEALED" --key wm04-ref-1 --json
frob-verify "$REFINED_CERT" --json
```
The second call runs through `e2e_expect_refusal FROB-REF-516`. A `fusion` step runs `cargo test -p frob-worldmodel --test fusion` (witness check, the four alias tests, the `GB-24` admission) and logs each alias quantity with `e2e_metric … --observe` against the pilot record's thresholds (measured values are data, convention 15); a `forks` step runs `cargo test -p frob-worldmodel --test refine`. A `controls` step runs `e2e_expect_caught` for the four plants, each built alone under the `nc-<nnnn>` feature its control record registers directly in `crates/frob-conformance/registry/controls.toml` (convention 17). Every step logs its inputs by digest (model weight id, manifest digest, clip digest, perturbation-spec digest, witness digest, pilot-record digest) and its outcome; NDJSON per `STD-E2E` to `target/e2e-logs/wm_decode_and_fusion/<utc>.ndjson`.

### Known answers and negative controls
Known answers: ice-world impact speed $\sqrt{329.368}$ m/s for the dry-optimal onset; Brier scores 0.4804 and 0.25; reaction delay 4 ticks; `GB-24` admission at $\varepsilon = 1/4$ and refusal at $5/16$ for $U = 3/4$; $\Delta z = 0$ before the first observation difference. Negative controls: encoder-only model raises `FROB-REF-516`; planted cosmetic-sensitive head fails `wm.decode-check`; planted regression patch fails `wm.head-refine` promotion; planted $\Delta z$ outside the reaction window is rejected; planted probe beyond the `GB-24` bound is not admitted. Determinism: D2 across repeated runs.

## Considerations

- Whether the public release includes the latent-to-video decoder weights, or whether they arrive only through direct partner access, is unknown until release; it is read from the `wm.load` manifest (`has_video_decoder`). `FROB-REF-516` gives an explicit fail-closed refusal without blocking `UWM-01`..`UWM-03`.
- Pixel-identical black ice is an idealisation: at M2 it is built into the fixture frame stream, and no real-world claim about the model follows from it.
- Rendered pixels and Nemesis are related, not used. Paired renders of one scene and fork pairs whose observable interventions change the pixels need the RGB policy camera `N20a-28` (M6), whose closed loop is `UWM-10`; adversarially discovered failures and their minimal worlds are `Nemesis` (`BD-273` search, `BD-274` shrink to `.fmcw`, M3). This bead stays at M2 because its three mechanisms run on fixture frames, the task family's failing runs, real clips and `run.fork` without either; the loop's failure source is an input, so Nemesis-sourced failures enter it unchanged once they exist.
- From M3, which controller may drive an edited body is `N27a-15`'s rule (`FROB-REF-587`): a head trained for the original body is refused for design-factor forks. This bead's forks vary environment factors only.
- The shield chapter's pre-slip aliasing fixture (`N22c-27`, M4) and the alias-witness search (`BD-240`, M3) are the platform owners of the same question at later milestones; this bead's witness is a declared pair checked by `N20a-37`'s independent checker.
- Heads here are `frob-core` `f64` code: a link to `ft-nn` needs its own admission record (`N33a-07`; `N33a-22` admits the FrankenTorch CPU crates at M2 for `frob-learn` only).
- Keep probe excitation strictly bounded inside the action filter and actuator limits so probing never destabilizes the vehicle.

## References

`N27a-01`, `BD-205`, `SPEC-C-29`, `N20a-37`, `GB-24`, `N38a-09`, `UWM-03`, `UWM-10`, `UWSP-03`, `UWSP-04`, `BD-273`, `BD-274`, `BD-279`, `BD-280`, `BD-240`, `N22c-27`, `N27a-15`, `N33a-07`, `N33a-22`, `NWM-REF` (`FROB-REF-516`), `VERBS-wm`, `STD-E2E`, `STD-TEST`.
