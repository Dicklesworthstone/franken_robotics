---
key: "UWM-05"
title: "frob-worldmodel Track B: native FrankenTorch V-JEPA-class Metal/CUDA inference engine (FD-FT-01, FD-FT-02, FD-FT-03 switch-over) and layer-by-layer G2 parity harness (KILL-WM-NATIVE)"
type: "feature"
priority: 1
milestone: "M2"
labels: ["m2", "worldmodel", "frob-worldmodel", "nexar", "frankentorch", "spark", "frontier"]
parent: "WP-83"
deps: ["BD-015", "BD-016", "BD-028", "N23a-15", "UWM-02", "UWM-11", "STD-E2E"]
needs: []
related: ["BET-WM-01", "FD-FT-01", "FD-FT-02", "FD-FT-03", "NWM-REF", "UWM-01", "UWM-03"]
gates: ["GATE-WM-03", "KILL-WM-NATIVE"]
plan_refs: ["§21", "§23.8", "§33.3", "Appendix F (FD-FT-01, FD-FT-02, FD-FT-03)"]
---
## Background

Track A (`SubprocessWorldModel`, `UWM-01`/`UWM-02`) gets the partner's video world model (about 1B parameters as described: HYPOTHESIS until the `wm.load` manifest states it) running inside FrankenRobotics on **release day** with zero wait on sibling GPU maturity, while keeping all action heads, tensor X-Rays, SVD/Tikhonov projectors, and WSP surgery 100% native Rust in `FrankenTorch` + `FrankenNumPy`.

Long-term, running the ViT / V-JEPA forward pass (reported at about 1B parameters, HYPOTHESIS) and intermediate activation taps **natively in Rust via `FrankenTorch`** eliminates IPC/serialization overhead, enables zero-copy resident buffers on the M5 Ultra's 256 GB unified memory (`ft-kernel-metal`, `BD-016`/`BD-028`) and on `trj`'s dual RTX 4090s (`ft-kernel-cuda`), and gives FrankenRobotics end-to-end single-binary deterministic execution!

**Honest sibling reality & switch-over discipline (`BD-037`, `N23a-15`):** On `2026-11-29`, `ft-kernel-metal` already contains mature Metal compute/SGEMM kernels (247 KB), while `ft-kernel-cuda` (9.5 KB) is an early Driver API gateway and `ft-nn` tensor execution runs on CPU until upstream `FD-FT-01` (Metal gateway extensions), `FD-FT-02` (real device execution for tensors & autograd), and `FD-FT-03` (CUDA kernel gateway) land in `../frankentorch`. Under FrankenRobotics's sibling rule (`BD-037`), **no milestone waits on upstream items**:
- **Interim posture:** `UWM-05` implements the pure-Rust V-JEPA / ViT 3D-patchify + transformer block graph + layer-by-layer **G2 Parity Diff Harness** in `frob_worldmodel::native` over `ft-serialize` + `ft-nn` (CPU reference) + `ft-kernel-metal` (direct SGEMM / fused attention kernels on M5 Ultra via `BD-016`/`BD-028`), using Track A (`UWM-02`) as the pinned **G2 Parity Oracle**!
- **Switch-over rule (`FD-FT-01`, `FD-FT-02`, `FD-FT-03`):** As each upstream FrankenTorch item lands, re-run the G2 Parity Diff Harness (`cargo test -p frob-conformance --test g2_parity`) and the latency benchmark of Track B against Track A on the same host and window.
- **Kill gate `KILL-WM-NATIVE`.** Trigger (the text `UWM-11` registers, verbatim): "Track B p95 latency per input window > 2× Track A p95 on the same host and window, or a G2 layer-parity failure, after one optimization pass". Here a G2 layer-parity failure is this harness's `FROB-REF-517`, and the optimization pass is one profiled pass over Track B. Fallback: keep the Track A worker for the backbone; heads, X-ray and weight-space math stay native in `FrankenTorch`/`FrankenNumPy`. The partner-reported edge latency (under 50 ms, HYPOTHESIS) is not part of the trigger: Track B's p95 against 100 ms (twice that figure) is reported beside the ratio as an observation and decides nothing.

## Scope

In:
- `frob_worldmodel::native::NativeVjepaBackend`: implements `WorldModelBackend` natively in Rust loading SafeTensors weights via `ft-serialize` (`UWSP-01`) with `BD-036` stride conversion:
  - 3D video tubelet patch embedding (`[T=16, C=3, H, W]`), positional/RoPE embeddings, pre-norm transformer blocks (LayerNorm/RMSNorm, QKV projection, scaled dot-product attention, SwiGLU/GELU MLP), and modular attentive-probe / linear action heads.
  - Configurable execution targets: `NativeCpu` (`f64`/`f32` exact reference), `NativeMetal` (`ft-kernel-metal` SGEMM + attention on M5 Ultra via `BD-016`/`BD-028`), and `NativeCuda` (wired upon `FD-FT-03` switch-over on `trj`).
  - Native zero-copy intermediate `tap_layers` extraction feeding `LatentCache` and `frob-weights::xray`.
- **Layer-by-Layer G2 Parity Diff Harness (`frob_worldmodel::parity`):** Runs identical `(ModelWeightId, clip at the manifest window, seed)` through Track A (oracle) and Track B (candidate), comparing EVERY layer's output tensor via `max_abs_diff`, `rel_l2_diff`, and `cosine_similarity`, immediately pinpointing the first diverging layer and raising **`FROB-REF-517`** (`wm-parity-exceeded`) if any layer exceeds tolerance (`cosine < 0.9999` or `max_abs > 1e-3` in `f32`, `> 1e-2` in `bf16`).
- Latency benchmark & `KILL-WM-NATIVE` evaluator measuring p50/p95/p99 wall time per input window (the manifest's `input.num_frames`; 16 frames is the partner-reported HYPOTHESIS) for Track A and Track B on the same host and window, on M5 Ultra (Metal) and `trj` (CUDA, when available), strictly under E0 compute envelope (`N36-20`). The evaluator fires when Track B p95 exceeds 2× Track A p95 or the harness raises `FROB-REF-517`.
- As the recorder of `GATE-WM-03`'s one part (M2, row registered by `UWM-11`): the script's parity-and-latency `tier` stage (Technical approach step 4), whose tier-run receipt the part is recorded from. `KILL-WM-NATIVE` reads that part.
- E2E script `scripts/e2e/wm_native_parity.sh`.

Out: modifying `../frankentorch` directly inside this bead (all sibling improvements execute under `FD-FT-01`, `FD-FT-02`, `FD-FT-03` in `../frankentorch`); pretraining/fine-tuning the backbone backbone.

## Technical approach

1. **Data-Driven Architecture Config (`frob.vjepa_arch/1`):**
   - Parameterize `num_layers`, `hidden_dim`, `num_heads`, `mlp_ratio`, `norm_kind` (`LayerNorm` | `RmsNorm`), `act_kind` (`Gelu` | `Silu` | `SwiGlu`), `pos_embed_kind` (`Learned3D` | `RoPE3D`), `patch_size`, and tensor name map strictly from config TOML parsed against the actual SafeTensors header of the release (release day): no weight name is hardcoded.

2. **Exact Small-Model Reference Verification + Full 1B Scaling:**
   - Validate every building block (3D patchify, LayerNorm/RMSNorm, RoPE, multi-head attention, MLP, attentive probe head) first on a **tiny 2-layer synthetic ViT fixture** (`d=64, 4 heads, 16 frames`) where `NativeCpu`, `NativeMetal`, and Track A agree to `< 1e-5` max-abs in `f32`!
   - Then run the identical layer-by-layer G2 parity sweep on the full released SafeTensors checkpoint stored under `${BIG_SCRATCH}/nexar-1b`.

3. **Hardware-Aware Execution & Honest Reporting:**
   - On hosts without Metal or CUDA, `NativeCpu` executes the tiny ViT G2 parity & negative controls while Metal/CUDA benchmark steps log `skip` with explicit host reason (`never` counting a skip as a pass, matching `BD-037`!).
   - On M5 Ultra (`Metal`) and `trj` (`CUDA`), execute the full latency sweep for both tracks on the same host and window with `e2e_metric ... --observe`, and record the ratio of Track B p95 to Track A p95 against the `KILL-WM-NATIVE` ceiling of 2. Track B's p95 against 100 ms (twice the partner-reported edge figure) is logged as a HYPOTHESIS observation and decides nothing.

4. **Gate stage (`GATE-WM-03`, M2 part; row registered by `UWM-11`):**
   - The script's last stage, `tier`, runs `e2e_tier g2_parity GATE-WM-03 --mutations` over the part's entries (every tapped layer and head of Track B within the parity harness's tolerances of the Track A oracle, Scope, and the latency ratio at most 2) with the part's registered controls.
   - The controls are the planted block-1 LayerNorm epsilon mismatch and the transposed QKV weight. This bead registers each as a control record in `crates/frob-conformance/registry/controls.toml` before the part runs (`gate = ["GATE-WM-03"]`, `due = "M2"`, `feature = "nc-<nnnn>"` after its own number), and each is built alone with `--features gauntlet-mutations,frob-worldmodel/nc-<nnnn>`, never in a release build (convention 17).
   - The stage asserts each control caught with `e2e_expect_caught` and emits the tier-run receipt that the part is recorded from with `record_gate`, by a session that did not implement Track B (conventions 9 and 18).

## Acceptance criteria

- [ ] `NativeVjepaBackend` executes 3D patchify, transformer blocks, activation taps, and modular heads natively in pure safe Rust via `FrankenTorch` (`ft-serialize` + `ft-nn` / `ft-kernel-metal`), passing `cargo xtask check-layers` and `check-deps`.
- [ ] Layer-by-layer G2 parity harness passes on the 2-layer synthetic ViT fixture (`max_abs < 1e-5`, `cosine > 0.999999`) between `NativeCpu` / `NativeMetal` and Track A oracle.
- [ ] A planted LayerNorm epsilon mismatch or transposed QKV weight in block 1 is immediately caught by the G2 parity harness with **`FROB-REF-517`** naming `pointer = "/parity/layer/block_1"`.
- [ ] `wm.infer --backend track-b` produces bit/tolerance-consistent `LatentCache` entries usable directly by `frob-weights` (`weights.xray`, `weights.patch`).
- [ ] `scripts/e2e/wm_native_parity.sh` runs cleanly, emits `STD-E2E` NDJSON including per-layer parity stats and p50/p95 latency for both tracks with the p95 ratio (logging `KILL-WM-NATIVE` metrics via `--observe`), and records `FD-FT-01`/`02`/`03` switch-over status honestly.
- [ ] Its `tier` stage runs `e2e_tier g2_parity GATE-WM-03 --mutations`, catches both registered controls, and leaves the tier-run receipt that `record_gate` cites for `GATE-WM-03`'s M2 part (parity and latency).

## Test plan

### Unit tests
`cargo test -p frob-worldmodel native`:
- `native_3d_patchify_matches_hand_known_answer`: exact `2x4x4` tubelet index & stride mapping via `BD-036`.
- `native_attention_and_rmsnorm_match_f64_reference`: `< 1e-6` on `f32` vs `f64` hand reference.
- `native_tiny_vit_g2_parity_against_track_a`: `max_abs < 1e-5`, `cosine > 0.999999` across every layer tap.
- `native_planted_block1_eps_mismatch_refuses_517`: negative control — raises `FROB-REF-517` with exact layer pointer `/parity/layer/block_1`.
- `native_kill_wm_native_threshold_evaluator`: with Track A p95 = 60 ms, Track B p95 = 115 ms (ratio 1.9167) does not fire although it is above the 100 ms observation; 120 ms (ratio exactly 2) does not fire, because the rule is "exceeds"; 125 ms fires the `KILL-WM-NATIVE` fallback recommendation; a `FROB-REF-517` parity failure fires at any latency.

### End-to-end script and logging
`scripts/e2e/wm_native_parity.sh`: runs the tiny ViT G2 parity harness on CPU (and Metal on macOS aarch64 / CUDA on `trj`), tests the planted block-1 `FROB-REF-517` negative control, and when `FROB_NEXAR_MODEL_DIR` is present runs the live 1B Track-A vs. Track-B parity and latency benchmark via:
```bash
frob wm infer "$MODEL_ID" --backend track-a --clip "$CLIP_16F" --tap-layers all --seed 1 --key wm05-ta-1 --json
frob wm infer "$MODEL_ID" --backend track-b --clip "$CLIP_16F" --tap-layers all --seed 1 --key wm05-tb-1 --json
```
Logs NDJSON per `STD-E2E` to `target/e2e-logs/wm_native_parity/<utc>.ndjson` (per-layer `max_abs`, `cosine`, p50/p95 `wall_ms` per track, the p95 ratio, the 100 ms observation, the `tier` stage of step 4 with its receipt, and `summary`).

### Known answers and negative controls
Known answers: exact 3D patchify layout; exact tiny-ViT `f64` attention/norm output; `KILL-WM-NATIVE` ratio ceiling `2` (Track B p95 over Track A p95 on the same host and window: 120 ms over 60 ms does not fire, 125 ms does). Negative controls: planted block-1 LayerNorm epsilon mismatch (`FROB-REF-517` naming `block_1`); planted transposed weight (`517`); a simulated Track B p95 of 125 ms against Track A's 60 ms triggering `KILL-WM-NATIVE`. Determinism: D2 on `NativeCpu`, D3 tolerance-verified on Metal/CUDA.

## Considerations

- Respects `BD-037`'s `upstream_priority_never_blocks` rule: `FD-FT-01`, `FD-FT-02`, and `FD-FT-03` sit in `related` (not blocking `deps`), with explicit interim posture (`NativeCpu` + `ft-kernel-metal` via `BD-016`/`BD-028`) and switch-over parity re-runs.
- Never silently clamp or skip a parity failure; `FROB-REF-517` is mandatory before any Track-B backend enters evidence runs.
- `UWM-11` registers `KILL-WM-NATIVE` as decided at M6, by `BET-WM-01`, and its only read is this bead's M2 part, so the owner may move the decision to M2 by a dated amendment.

## References

`BD-015`, `BD-016`, `BD-028`, `BD-037`, `FD-FT-01`, `FD-FT-02`, `FD-FT-03`, `N23a-15`, `UWM-01`, `UWM-02`, `UWM-11` (`GATE-WM-03`, `KILL-WM-NATIVE`), `BET-WM-01`, `NWM-REF` (`FROB-REF-517`), `STD-E2E`.
