---
key: "NWM-REF"
title: "frob-worldmodel refusal-code registry: FROB-REF-511 to -519 (license, manifest, worker fault, determinism drift, short window, decoder absent, parity, privacy leak, invalid render set)"
type: "task"
priority: 0
milestone: "M0"
labels: ["m0", "worldmodel", "frob-worldmodel", "frob-core", "frob-verbs", "solid", "registry"]
parent: "WP-83"
deps: ["BD-005"]
needs: []
related: ["N23-REF", "N34-REF", "N35-33", "N37-17", "N37-18", "NWSP-REF", "UWM-01", "UWM-02", "UWM-03", "UWM-04", "UWM-05", "UWM-06", "UWM-08", "UWM-09", "UWM-10", "UWM-12", "VERBS-wm"]
gates: ["GATE-WM-01"]
plan_refs: ["§32.4", "§35.11", "Appendix O", "WP-58"]
---
## Background

Ingesting external 1B-parameter open-weights video world models (such as the partner's expected early-December Hugging Face release, date not confirmed), running airlocked inference workers, probing latent representations, decoding video perturbations, promoting native `FrankenTorch` GPU ports, handling real crowdsourced dashcam / physical Arena videos, and importing offline render sets introduce nine concrete failure and compliance boundaries that must refuse deterministically by name rather than failing silently or leaking private video frames.

Global audit of all 3,776 staging definitions and both `registries/refusals.toml` and `registries/refusal_allocations.toml` on `2026-11-29` confirmed that codes **`FROB-REF-511` through `FROB-REF-518`** are completely unused in family `5xx` (adjacent to `NWSP-REF`'s `503..510`, zero overlap anywhere in the repository); a re-check of both registries and every bead on the same date found **`FROB-REF-519`** unused too, named only by `UWM-12` for the row below. Under `BD-005`'s family exit rule, every `5xx` code exits `3`. This registry bead allocates `FROB-REF-511`..`FROB-REF-519` before the mechanisms (`UWM-01`..`UWM-06`, `UWM-08`..`UWM-10`, `UWM-12`) and verb cluster (`VERBS-wm`) that raise them.

Two rows widen what they cover without a new code (DESIGN: one question, one code). Release facts (input window, frame rate and stride, heads, decoder, taps, lineage, licence) are fields of the `wm.load` manifest, not assumptions in code (`UWM-01`), so a fact a verb needs and the manifest lacks is `FROB-REF-512`, the code for a manifest that does not say what the verb must know. And a tensor derived from a private clip (a latent, an activation cache, an anchor covariance, a Δz, probe or head weights) carries the clip's private mark, because frames can be approximately reconstructed from ViT features (published feature-inversion results; HYPOTHESIS for this model), so `FROB-REF-518` covers derived tensors as well as raw frames, PII fields and host paths.

## Scope

In:
- Nine deterministic allocation rows (`status = "assigned"`) in `registries/refusal_allocations.toml` (`family = 5`, `proposed = 511..519`, `assigned = "FROB-REF-511".."FROB-REF-519"`) and nine matching `[[refusal]]` rows in `registries/refusals.toml`. The row for 519 is a `[[request]]` with `request = "wm-renderset-invalid"`, `requested_by = "NWM-REF"`, `order_hint = 9`, `family = 5`, `proposed = 519`, `interim = "none"`, `assigned = "FROB-REF-519"` and `status = "assigned"`, in the form of rows 511 to 518.
- Nine triggering fixtures with sidecars under `fixtures/refusals/wm/` (`ref_511.json` .. `ref_519.json`; `ref_519.json` is a render set whose frame count differs from its plan, `reason = "frame-count"`).
- Unit tests in `frob-core` verifying code presence, family exit rule (`exit = 3`), ranked repairs, `raised_by`, and fixture admission.

Out: implementing the raising mechanisms (`UWM-01`..`UWM-06`, `UWM-08`..`UWM-10`, `UWM-12`); registering `wm.*` verbs (`VERBS-wm`); `frob-weights` refusal codes `503..510` (`NWSP-REF`).

## Technical approach

**The nine rows in `registries/refusals.toml` (all family `5xx`, `exit = 3`):**

| Code | Name | Meaning & Trigger | Raised by | Pointer | Ranked repairs | Retry |
|---|---|---|---|---|---|---|
| `FROB-REF-511` | `wm-license-unverified` | World-model checkpoint lacks an admitted `model_license.toml` / model-card license declaration, carries an unapproved license class, or fails SHA-256/BLAKE3 manifest verification at `wm.load` | `frob-worldmodel::load` (`UWM-01`, `UWM-02`) | `/model_dir/model_license.toml` | 1. Supply a verified `model_license.toml` matching the pinned SHA-256/BLAKE3 checkpoint manifest. 2. Re-download the checkpoint to `${BIG_SCRATCH}` and verify checksums. 3. Record owner license admission before loading restricted partner weights. | `after-change` |
| `FROB-REF-512` | `wm-manifest-corrupt` | World-model config (`frob.worldmodel/1`), head tensor shape contract, or `frob.authorization/1` metadata is malformed, missing required keys, or carries a non-false authorization flag; a release fact the invoked verb needs is absent from the manifest (`observed: "absent"`), a present fact has no `[source]` entry, or the worker's `describe` answer disagrees with the manifest | `frob-worldmodel::load` and `frob-worldmodel::manifest::ReleaseFacts::require` (`UWM-01`; called by every handler that reads a release fact: `UWM-02`, `UWM-03`, `UWM-04`, `UWM-08`, `UWM-09`, `UWM-10`) | `/manifest` or `/manifest/<path>` | 1. Regenerate canonical `frob.worldmodel/1` manifest with all three authorization flags set to `false`. 2. Read the absent fact from the release (file and key path, model-card section, or a named measurement) and add it with its `[source]` entry. 3. Validate head input/output dimensions against the backbone latent width and the worker's `describe` answer. 4. Inspect exact schema pointer in `observed` vs `required`. | `after-change` |
| `FROB-REF-513` | `wm-worker-fault` | Hermetic Track-A world-model worker (`frob.wm.ipc/1`) exited unexpectedly, violated its E0 wall-time/memory watchdog, or emitted malformed IPC framing; or a response failed the bounded readers or the job rules (object-dtype `.npy`, oversized length prefix, traversal, duplicate or compressed `.npz` member, unlisted or over-quota output, input or output digest mismatch, job kind outside the closed list) | `frob-worldmodel::worker` (`UWM-01`) | `/backend/worker` | 1. Inspect worker stderr digest in the structured log and retry after fixing the worker environment. 2. Reduce batch size or frame resolution inside the E0 envelope. 3. Switch to Track-B native `FrankenTorch` backend if admitted for this model. | `backoff` |
| `FROB-REF-514` | `wm-determinism-drift` | Repeated inference on identical `(ModelWeightId, VideoClipDigest, seed)` diverged beyond the declared D2 determinism tolerance (max-abs or digest mismatch) | `frob-worldmodel::infer` (`UWM-01`, `UWM-03`, `UWM-10`) | `/determinism/max_abs_diff` | 1. Enable deterministic algorithms/kernels in the Track-A worker or switch to CPU/deterministic Metal mode. 2. Verify no nondeterministic data augmentation or unseeded dropout is enabled in eval mode. 3. Lower requested determinism class explicitly only for non-evidence exploration. | `after-change` |
| `FROB-REF-515` | `wm-frame-window-short` | Input video clip or `Sensorium` rolling ring buffer has fewer frames than the manifest's `input.num_frames`, or a frame rate or stride other than its `input.fps_num`/`fps_den` and `input.frame_stride`, without an explicit declared pad policy | `frob-worldmodel::ring` (`UWM-01`, `UWM-03`, `UWM-10`) | `/frames/count` | 1. Supply at least `required` contiguous frames at the manifest's frame rate and stride. 2. Pass `--pad-policy repeat-first` explicitly (recorded in the run's `ClaimProduct` conditions). 3. Adjust sensor clock decimation ratio to match model cadence. | `after-change` |
| `FROB-REF-516` | `wm-decoder-absent` | `wm.decode-check` invoked on a world-model bundle that lacks latent-to-video decoder weights (the manifest's `decoder.has_video_decoder = false`, for example a release without decoder weights; an absent field is `FROB-REF-512`) | `frob-worldmodel::decode` (`UWM-04`) | `/model/decoder` | 1. Load a checkpoint bundle containing admitted latent-to-video decoder weights. 2. Run cosmetic-invariance checks using `Habitat`/`Sensorium` synthetic lighting/weather twins instead (`wm.audit-physics --cosmetic-twins`). | `after-change` |
| `FROB-REF-517` | `wm-parity-exceeded` | Track-B native `FrankenTorch` (`ft-kernel-metal` / `ft-kernel-cuda`) layer or head outputs diverge from the Track-A G2 parity oracle beyond declared cosine-similarity or max-abs tolerance | `frob-worldmodel::native` (`UWM-05`) | `/parity/layer/<name>` | 1. Inspect the first diverging layer reported in `pointer` and check stride conversion (`BD-036`), LayerNorm epsilon, or RoPE frequency table. 2. Fall back to Track-A airlocked worker (`--backend track-a`) while debugging Track B. 3. If persistent after optimization, record `KILL-WM-NATIVE`. | `after-change` |
| `FROB-REF-518` | `wm-privacy-frame-leak` | An export bundle (`wm.export-audit`), trace, or refusal payload whose lineage includes a `private:*`-scoped real dashcam or Arena dataset attempted to include raw image frames, GPS/PII EXIF tags, unredacted absolute media paths, or a tensor derived from a private clip (latent, activation cache, anchor covariance, Δz, probe or head weights; category `private-derived-tensor`) | `frob-worldmodel::export` (`UWM-01`, `UWM-02`, `UWM-06`) | `/export/redaction` | 1. Pass `--redact-private` to export only content-addressed clip digests, kinematic metrics, and scalar summary statistics (no tensor derived from a private clip). 2. Strip GPS/EXIF metadata before ingestion. 3. Restrict raw frame export to explicitly `synthetic` or `public` datasets. | `after-change` |
| `FROB-REF-519` | `wm-renderset-invalid` | A render set (`frob.wm.renderset/1`) fails a check at `wm.render-set` import or `check`; `reason`, in check order: `frame-count` (frame count differs from the plan), `label-misaligned` (a label row or timestamp is misaligned), `missing-identity` (a renderer identity field is missing), `asset-licence` (an asset has no admitted licence record), `digest-mismatch` (a digest differs), `pair-noise-floor` (a pair's base frame, rendered twice in one session, is not byte-identical) | `frob-worldmodel::renderset` (`UWM-12`) | `/renderset/<field>` | 1. Re-import from the same plan and frames, or re-plan, so frames, labels and digests agree (`frame-count`, `label-misaligned`, `digest-mismatch`). 2. Re-capture in a fresh session on the pinned browser with every identity field recorded; pairs need a set whose same-host flag is `true` (`missing-identity`, `pair-noise-floor`). 3. Add the asset's licence record to `assets.toml` or drop the asset (`asset-licence`). | `after-change` |

**Privacy invariant on refusal messages:** Even `FROB-REF-518` itself NEVER echoes leaked PII, GPS coordinates, raw frame bytes, or any value of a derived tensor in its `message` or `observed` fields — it reports only the offending field pointer and redaction category (e.g., `observed: "private-frame-blob"`, `"private-pii-field"`, `"private-host-path"`, `"private-derived-tensor"`).

**What the widened rows change (DESIGN).** The codes, names, exits and retry classes are unchanged; the `meaning`, `raised_by` and `repairs` fields of rows 512, 513, 514, 515, 516 and 518 in `registries/refusals.toml` take the text of this table. `FROB-REF-518` is a content screen of this crate; the mark-based privacy decision at export (`FROB-REF-731`, `BD-305`) and the licence decision (`FROB-REF-733`, `N37-18`) belong to the platform's one export door, which `wm.export-audit` calls once it lands (`UWM-02`), so no code here duplicates a door code.

## Acceptance criteria

- [ ] `registries/refusal_allocations.toml` holds nine `[[request]]` rows (`requested_by = "NWM-REF"`, `assigned = "FROB-REF-511".."FROB-REF-519"`, `status = "assigned"`) accepted deterministically by `allocate_round`.
- [ ] `registries/refusals.toml` holds `FROB-REF-511`..`FROB-REF-519` sorted numerically with `exit = 3`, valid `retry` (`after-change` or `backoff`), non-empty `raised_by`, ranked `repairs`, and valid `fixture` paths.
- [ ] All nine fixtures under `fixtures/refusals/wm/` exist, pass raw JSON admission, and carry matching sidecars; two case fixtures beside them, `ref_512_absent_fact.json` (a manifest without `input.num_frames`, pointer `/manifest/input.num_frames`, `observed = "absent"`) and `ref_518_derived_tensor.json` (a `private:*` export payload holding a latent and no raw frame, `observed = "private-derived-tensor"`), do the same.
- [ ] Rows 512, 513, 514, 515, 516 and 518 in `registries/refusals.toml` carry this table's widened `meaning`, `raised_by` and `repairs` text, and no row names a release fact as a constant (no frame count, frame rate or head list).
- [ ] The `FROB-REF-519` row lists its six `reason` values in `UWM-12`'s check order.
- [ ] `frob-core` unit tests verify all 9 rows and reject planted wrong-exit (`exit = 6` on `513`) or empty-repair mutations.

## Test plan

### Unit tests
`cargo test -p frob-core refusal_registry_wm`:
- `rows_511_to_519_present_and_sorted`: verifies all 9 codes, exact names, `exit == 3`, zero overlap with `503..510` or any prior code.
- `wm_allocations_roundtrip_deterministic`: runs `allocate_round` cleanly.
- `wm_repairs_ranked_and_privacy_safe`: verifies `>= 2` ranked repairs per code and checks `518` metadata explicitly forbids echoing raw frame/PII strings.
- `wm_family_exit_rule_rejects_wrong_exit`: negative control — planted `exit = 6` on `513` fails load.
- `row_519_reasons_in_check_order`: the row's `reason` values are exactly `frame-count`, `label-misaligned`, `missing-identity`, `asset-licence`, `digest-mismatch`, `pair-noise-floor`, in that order, and `raised_by` is `UWM-12`.
- `wm_fixtures_exist_and_admit`: validates all 9 fixtures and sidecars under `fixtures/refusals/wm/`.
- `wm_case_fixtures_admit`: validates the two case fixtures and their sidecars (code, pointer, `observed`).
- `wm_widened_rows_cover_release_facts_and_derived_tensors`: the `meaning` of 512 names an absent release fact, a fact without a source and a `describe` disagreement; the `meaning` of 518 names derived tensors; the `meaning` of 515 contains no literal frame count; `raised_by` of 514 and 515 include `UWM-10`; `raised_by` of 512 includes `UWM-03` and `UWM-10` and not `UWM-06`.

### End-to-end script and logging
Exercised end-to-end by `scripts/e2e/verbs_wm.sh` (`VERBS-wm`), `wm_airlock_and_audit.sh` (`UWM-01`: 511 to 515, among them an absent fact and the reader controls), `wm_nexar_launch_audit.sh` (`UWM-02`: 512, 518 with a private-lineage tensor), `wm_causal_probe.sh` (`UWM-08`: 512 for a manifest without write taps), `wm_domain_gap.sh` (`UWM-09`), `wm_decode_and_fusion.sh` (`UWM-04`), and `wm_native_parity.sh` (`UWM-05`), and `wm_render_set.sh` (`UWM-12`: 519 for each planted check), logging `refusal` events per `STD-E2E`. This bead's own test is a `frob-core` unit test; it delivers nothing a `frob` command reaches beyond the rows the scripts above meet.

### Known answers and negative controls
Known answers: all nine codes `511..519` are `5xx` → `exit = 3`. Negative controls: planted `exit = 6` on `513` (fails load); planted duplicate code `511` (fails load); fixture sidecar naming unknown code (fails test); a 515 `meaning` planted with the literal `16 frames` (fails `wm_widened_rows_cover_release_facts_and_derived_tensors`). Determinism: D0 across runs and platforms.

## Considerations

- `513` (`wm-worker-fault`) uses `exit = 3` (strictly adhering to `BD-005`'s `5xx` family exit rule so `family_exit_rule_holds` never breaks) with `retry = "backoff"` to distinguish transient worker crashes from caller input fixes (`after-change`).
- Never reuse any code from `511..519`.
- No new code is added for an absent release fact or for a private-lineage tensor: both are the existing rows' questions (512, 518), widened above.

## References

`registries/refusals.toml`, `registries/refusal_allocations.toml`, `N34-REF`, `N35-33`, `NWSP-REF`, `BD-005`, `BD-305`, `N37-17`, `N37-18`, `UWM-01`, `UWM-02`, `UWM-08`, `UWM-09`, `UWM-10`, `WP-58`, `WP-83`, `VERBS-wm`.
