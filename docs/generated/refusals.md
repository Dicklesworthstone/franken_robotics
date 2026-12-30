<!-- @generated from registries/refusals.toml, registries/refusal_allocations.toml by xtask::generate::refusal_printout (N35-33); do not edit by hand. -->

# FrankenRobotics Refusal Code Registry

Generated from `registries/refusals.toml` (`frob.refusals/1`) and `registries/refusal_allocations.toml` (`frob.refalloc/1`).
Sorted by family (`1xx`..`9xx`), then numerically; codes are compared as whole tokens (`FROB-REF-[1-9][0-9]{2,3}`).

## Family Capacity Table

| Family | Scope | Default Exit | Printed (Plan) | Live Rows | Open Requests | Status |
|---|---|---:|---:|---:|---:|---|
| `1xx` | Design and model | 3 | 42 | 5 | 0 | ok (55 free 3-digit) |
| `2xx` | Numerics and integrator admission | 3 | 26 | 10 | 0 | ok (72 free 3-digit) |
| `3xx` | Scene | 3 | 22 | 0 | 0 | ok (77 free 3-digit) |
| `4xx` | Control and estimation | 3 | 17 | 4 | 0 | ok (82 free 3-digit) |
| `5xx` | Learning and evaluation protocol | 3 | 56 | 36 | 0 | ok (2 free 3-digit) |
| `6xx` | Backend and device | 6 | 18 | 18 | 0 | ok (80 free 3-digit) |
| `7xx` | Budget and capability | 4 | 19 | 16 | 0 | ok (77 free 3-digit) |
| `8xx` | Evidence and protocol | 3 | 94 | 35 | 8 | over capacity (4 free 3-digit; continues at FROB-REF-8100 per ADR-NUM-refusal-8xx) |
| `9xx` | Internal | 9 | 0 | 2 | 0 | ok (96 free 3-digit) |

## Family `1xx` — Design and model

| Code | Meaning | Defined in | Exit |
|---|---|---|---:|
| `FROB-REF-102` | A quantity in a design has the wrong unit or physical dimension | §14.4 | 3 |
| `FROB-REF-103` | Unknown, misspelt or duplicate field in a design or module | §14.4 | 3 |
| `FROB-REF-111` | A lever is outside its bounds or an edit targets a locked field | §14.7 | 3 |
| `FROB-REF-125` | Unsupported design schema version | §14.4 | 3 |
| `FROB-REF-161` | A quotient or a policy weight tie requests a group that moves a sensor pose or field of view, a payload or a task goal. The response names the generator and the field it moves, the requested group and its order, and Γ_obs and its order | §17.16 | 3 |

## Family `2xx` — Numerics and integrator admission

| Code | Meaning | Defined in | Exit |
|---|---|---|---:|
| `FROB-REF-212` | Cayley body-frame update exceeds the angular displacement bound: the exact value of (omega dot omega) * h^2 is greater than the stored binary64 constant nearest 0.04; returns a substep count and a substep duration that passes the same admission predicate | §13.2 | 3 |
| `FROB-REF-213` | Logarithm, inverse Cayley map, or inverse differential requested within the stated margin of a rotation chart cut; returns the original element, margin, requested chart and covering charts | §13.9 | 3 |
| `FROB-REF-214` | A representation has a quaternionic constituent, a group exceeds the supported families or closure cap, or a gait network does not act on the design's leg ports | §13.9 | 3 |
| `FROB-REF-215` | An exact evaluation exceeds its declared bit budget for a host calculation or the 256-bit cap for a guarded build-time predicate. Returns expression, ranges, budget_bits and cap_bits | §13.9 | 3 |
| `FROB-REF-247` | Determinism class not attainable on requested placement (e.g. bit-equality replay on a D3 device family, or fork on a family without a current batch-independence record); admission-time check (distinct from snapshot restore across profiles FROB-REF-894); pointer verb and placement; observed attained class and record; required class and use | §35.11 | 3 |
| `FROB-REF-248` | Solve ill-conditioned beyond precision profile (kappa_hat * u above frozen OPEN-NUM-4 limit, default 0.1) under refuse policy; run-time measurement (distinct from admission-time interface-card estimate FROB-REF-244); pointer world address and step; observed kappa_hat, lower bound kappa_hat * u, and precision profile; required kappa_hat * u <= limit | §35.11 | 3 |
| `FROB-REF-249` | Anchored offset left its range in one step (magnitude >= 16 m after integration) or a cell index left scene bounds; pointer world address, body and axis; observed offset or cell index; required magnitude below 16 m and index inside declared bounds | §35.11 | 3 |
| `FROB-REF-250` | Kernel is not dimensionally homogeneous (build time): sum of terms with different base-dimension exponent vectors or square root of an odd exponent vector (theorem card T-09); pointer kernel, statement and both exponent vectors; required equal exponent vectors | §35.11 | 3 |
| `FROB-REF-251` | A banned operation appears in kernel source (build time): a fast-math relaxation, a fused multiply-add (contracted or explicit), a built-in transcendental or reciprocal square root, a floating-point atomic; pointer file, line and token; observed ban category | §35.11 | 3 |
| `FROB-REF-252` | Strict predicate in floating point without an exact form or certified guard (build time); pointer kernel and comparison; observed predicate class; required exact or guarded | §35.11 | 3 |

## Family `3xx` — Scene

_No rows registered yet at current milestone._

## Family `4xx` — Control and estimation

| Code | Meaning | Defined in | Exit |
|---|---|---|---:|
| `FROB-REF-421` | No synthesis route exists for the detected morphology class and no fallback is admitted | §22.14 | 3 |
| `FROB-REF-443` | A symmetry consumer names a group element outside the current observation-preserving subgroup Γ_obs or presents a stale subgroup | §20.18 | 3 |
| `FROB-REF-461` | A symmetric reduction requests a group outside Γ_use or the reduced and full models disagree at a mode switch | §22.14 | 3 |
| `FROB-REF-464` | An estimator was scored with a fitted scale, or an estimated-state run lacks a sensor the filter needs | §22.14 | 3 |

## Family `5xx` — Learning and evaluation protocol

| Code | Meaning | Defined in | Exit |
|---|---|---|---:|
| `FROB-REF-502` | An evaluation reuses a scene from the policy's training manifest (carried from the scene-split rule) | §24.14 | 3 |
| `FROB-REF-503` | SafeTensors tensor digest or frob.digests/1 metadata disagrees with declared WeightId, .fwpatch parent_weight_id, or expected patched_weight_id; pointer /weight_id or /patch_path | §48.1 | 3 |
| `FROB-REF-504` | Surgical weight edit rounds to zero or loses more than 50 percent Frobenius norm after casting to target tensor dtype (bf16, fp16, or f32); pointer /tensors/<name>/dtype | §48.1 | 3 |
| `FROB-REF-505` | Candidate weight patch exceeds empirical nominal-anchor action deviation tolerance after Tikhonov P_lambda projection; pointer /null_space/max_leakage | §48.1 | 3 |
| `FROB-REF-506` | Two .fwpatch edits passed to weights.compose overlap on non-orthogonal active trigger subspaces or overwrite an earlier promoted patch's protected anchor subspace; pointer /patches/<idx> | §48.1 | 3 |
| `FROB-REF-507` | DormantNeuronInject targets a neuron lacking a current stratified multi-regime dormancy receipt or activating above eps in a rare stratum; pointer /operator/neuron_indices | §48.1 | 3 |
| `FROB-REF-508` | Candidate weight-space trigger fails cosmetic-twin invariance or false-triggers on physical-safe twins; pointer /operator/trigger | §48.1 | 3 |
| `FROB-REF-509` | Requested symmetrization (ExactGroup, EmpiricalProcrustes, OutputReynolds) is unsupported for this head; reasons checked in order: undeclared-channel, chiral-channel, signed-representation-on-relu-layer, underdetermined, defect-over-tolerance; pointer /symmetry/channels/<name> or /symmetry/intertwiner_defect | §48.1 | 3 |
| `FROB-REF-510` | Direct backbone weight edit requested while KILL-WSP-BRICK is active in registries/gates.toml (recorded in docs/adr/ADR-KILL-WSP-BRICK-M3.md), restricting surgery to SafeResidualSlot and AnalyticalWeightCompile residual sub-heads; pointer /target_scope | §48.1 | 3 |
| `FROB-REF-511` | World-model checkpoint lacks an admitted model_license.toml declaration, carries an unapproved license class, or fails SHA-256/BLAKE3 manifest verification; pointer /model_dir/model_license.toml | §48.2 | 3 |
| `FROB-REF-512` | World-model config (frob.worldmodel/1), head tensor shape contract, or frob.authorization/1 metadata is malformed or carries a non-false authorization flag; or a release fact needed by the verb is absent from the manifest (observed: absent), lacks a [source] entry, or disagrees with the worker describe answer; pointer /manifest or /manifest/<path> | §48.2 | 3 |
| `FROB-REF-513` | Hermetic Track-A world-model worker (frob.wm.ipc/1) exited unexpectedly, violated E0 wall-time or memory watchdog, emitted malformed IPC framing, or failed bounded reader or job rules (object-dtype .npy, oversized prefix, traversal, compressed/duplicate .npz member, digest mismatch, unlisted output, or unknown job kind); pointer /backend/worker | §48.2 | 3 |
| `FROB-REF-514` | Repeated world-model inference on identical (ModelWeightId, VideoClipDigest, seed) diverged beyond declared D2 determinism tolerance; pointer /determinism/max_abs_diff | §48.2 | 3 |
| `FROB-REF-515` | Input video clip or Sensorium rolling ring buffer has fewer frames than manifest input.num_frames, or mismatched input.fps_num/fps_den or input.frame_stride, without an explicit pad policy; pointer /frames/count | §48.2 | 3 |
| `FROB-REF-516` | wm.decode-check invoked on a world-model checkpoint bundle whose manifest declares decoder.has_video_decoder = false (an absent field raises FROB-REF-512); pointer /model/decoder | §48.2 | 3 |
| `FROB-REF-517` | Track-B native FrankenTorch layer or head outputs diverge from the Track-A G2 parity oracle beyond declared cosine-similarity or max-abs tolerance; pointer /parity/layer/<name> | §48.2 | 3 |
| `FROB-REF-518` | Export bundle, trace, or refusal payload for a private-scoped real dashcam or Arena dataset attempted to embed raw image frames, EXIF/GPS PII, unredacted host paths, or derived tensors (latents, activation caches, anchor covariance, delta-z, probes, or head weights; category private-derived-tensor); pointer /export/redaction | §48.2 | 3 |
| `FROB-REF-519` | Offline render set (frob.wm.renderset/1) failed wm.render-set import or check; reasons checked in order: frame-count, label-misaligned, missing-identity, asset-licence, digest-mismatch, pair-noise-floor; pointer /renderset/<field> | §48.2 | 3 |
| `FROB-REF-520` | An atom has no scale and is not declared exact | §24.14 | 3 |
| `FROB-REF-523` | A future-time operator appears in an online signal | §24.14 | 3 |
| `FROB-REF-525` | A signal is read across clocks without a declared reduction, or its channel kind does not admit the reduction | §24.14 | 3 |
| `FROB-REF-526` | The episode horizon is shorter than the reach of the verdict | §24.14 | 3 |
| `FROB-REF-528` | An online window exceeds its capacity | §24.14 | 3 |
| `FROB-REF-529` | No settled-pose cache for this model and task | §24.14 | 3 |
| `FROB-REF-530` | A run offered as a fixture run does not match the fixture's recorded hash | §24.14 | 3 |
| `FROB-REF-531` | A policy mapping table does not match the design or cannot be built for the edit. The response names the first unmatched role and the differing attribute, including group.obs for a changed observation group | §23.19 | 3 |
| `FROB-REF-532` | A fixed-n study has no pre-analysis, or names a verdict it cannot reach | §24.14 | 3 |
| `FROB-REF-533` | Paired statistics requested under an uncontrolled determinism class | §24.14 | 3 |
| `FROB-REF-535` | Dimension mismatch inside an atom | §24.14 | 3 |
| `FROB-REF-536` | A temporal operator has no finite window | §24.14 | 3 |
| `FROB-REF-538` | A window bound is not a multiple of the clock period and no rounding is declared | §24.14 | 3 |
| `FROB-REF-539` | A requirement has no labelled examples, or the monitor disagrees with a label | §24.14 | 3 |
| `FROB-REF-552` | A request mixes study types | §24.14 | 3 |
| `FROB-REF-561` | Paired statistic requested with a D4 or unrecorded arm, or paired across device families without D1, at the numerics licence check (licence::check, N35-07). On eval.compare, pairing::admit first raises FROB-REF-542 for a D4 arm, different classes, or a D3 pair lacking decision equivalence; 561 covers an unrecorded class or an exact pairing the placement cannot license. On eval.detect, 561 covers a D4 or unrecorded arm. On eval.promote, 561 covers a fast-tier result and its re-evaluation paired across device families without D1, or arms that cannot be paired. On study.compare and eval.promote the stored-result evidence boundary raises FROB-REF-825 for D4 or unrecorded evidence; Arena study::admit raises FROB-REF-533. Pointer arm; observed class/profile or both device families; required both arms D2 on one family with current batch-independence record, D1 across families, or D3 with decision-equivalence record | §35.11 | 3 |
| `FROB-REF-562` | Attribution or counterfactual fork requested below class D2 (source run class D3, D4 or unrecorded, or device family batch-independence record not current) at fork or re-run admission (distinct from attribution-time fork-set failure FROB-REF-584); pointer source run; observed class and record age; required D2 with GATE-SPARK-15 current for the family | §35.11 | 3 |
| `FROB-REF-598` | The requested observation-preserving or augmentation group has order one | §23.13 | 3 |

## Family `6xx` — Backend and device

| Code | Meaning | Defined in | Exit |
|---|---|---|---:|
| `FROB-REF-601` | Device unavailable or lost: the requested device cannot be opened or is lost during a run (pointer: device); also when a device-tier run verb is dispatched with no frobd answering so no process owns the device (pointer: daemon; first repair: start frobd); carries fingerprint { device, digest \| null } (due M0) | §21.21 | 6 |
| `FROB-REF-602` | The memory estimate (live-interval peak bytes) exceeds the device budget at admission before any allocation; five trigger cases: (1) request peak exceeds card budget, (2) one shard of a two-card job exceeds its own card, (3) scene variants exceed budget (pointer: scenes; never fewer worlds), (4) camera frame buffers exceed budget (pointer: frames; never lower resolution or cadence of the same task), (5) adjoint step-buffer store K*d world-steps exceeds budget (pointer: adjoint; merged from adjoint-store-over-budget); pointer slab class in {worlds, rollout, scenes, frames, adjoint}; observed bytes, required budget; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-603` | Kernel compile failure; device compiler rejects a kernel with verbatim compiler diagnostics attached unedited; pointer: kernel; carries fingerprint { device, digest \| null } (due M0) | §21.21 | 6 |
| `FROB-REF-604` | Strict backend: a stage has no kernel on the requested backend; raised by the planner under strict:gpu-cuda or strict:gpu-metal before any world is stepped; pointer: stage; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-605` | The CPU-versus-device check is not current for a kernel in the step plan on this device family, driver, and compiler under --require-current-check (run-time refusal, distinct from citation refusal FROB-REF-864); pointer: kernel; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-606` | Fingerprint missing or changed since admission: no stored fingerprint for the device or its identity differs from the live machine at admission, chunk commit, or emission; pointer: device and differing field; carries fingerprint { device, digest \| null } (null digest allowed here only) (due M0) | §21.21 | 6 |
| `FROB-REF-607` | A launch or command buffer failed after bounded retries (at most four attempts with growing waits; every retry counted in the receipt); pointer: launch or command buffer; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-608` | Worlds marked Faulted (frozen by a non-finite sentinel) exceed the caller's threshold; observed count, required threshold; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-609` | A double-float start-up canary failed: TwoSum(1, 2^-30) != (1, 2^-30) or split product (1 + 2^-12)^2 != (1 + 2^-11, 2^-24); device refused for double-float kernels; pointer: canary; carries fingerprint { device, digest \| null } (due M0) | §21.21 | 6 |
| `FROB-REF-610` | Capacity overflow on a device tier under the caller's refuse policy (distinct from lockstep/batch-cpu overflow FROB-REF-722); pointer: capacity; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-611` | A shape change (capacity, grid size, or layout) was requested inside a running resident environment; pointer: environment shape; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-612` | Kernel cache entry corrupt (digest check failed) and recompilation unavailable (offline or no device compiler); pointer: cache entry; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-613` | A specialized kernel is not bit-identical to its generic kernel (bit-identity fence found a differing state or normal form, or no current identity row exists); pointer: specialized kernel; carries fingerprint { device, digest \| null } (due M4) | §21.21 | 6 |
| `FROB-REF-614` | Host access to a device slab outside its epoch-fenced lease (read lease only on current committed slab, snapshot slab, and previous ring slot; write lease only between chunks); pointer: slab; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-615` | Device stalled (watchdog): a chunk exceeded the upper end of its predicted time by the configured factor and the watchdog thread marked the device Stalled; pointer: device; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-616` | The device lacks an arithmetic feature the kernel declares (e.g. 64-bit integers): no admissible variant of the kernel family exists for the active device families; raised by the planner before any world is stepped; pointer: kernel feature; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |
| `FROB-REF-617` | A view cannot cross a stride convention (signed byte strides vs unsigned element strides) without materializing a copy under a zero-copy contract (CX-218); pointer: view stride convention; carries fingerprint { device, digest \| null } (due M0) | §21.21 | 6 |
| `FROB-REF-618` | A transfer class that may not cross machines (compiled scene field, world state, rollout buffer, unregistered kind, or a TelemetrySummary item above 16 MiB / 16,777,216 bytes treated as a mislabelled trace with observed bytes); raised at export and at artifact.import through XferReader with nothing admitted; pointer: transfer item; carries fingerprint { device, digest \| null } (due M2) | §21.21 | 6 |

## Family `7xx` — Budget and capability

| Code | Meaning | Defined in | Exit |
|---|---|---|---:|
| `FROB-REF-701` | The estimate's upper end exceeds the remaining session budget at admission (pointer /budget/<unit>; observed upper estimate, required remaining budget; due M2) | §32.18 | 4 |
| `FROB-REF-702` | Budget exhausted during a run at a kernel-batch boundary; unpublished state is discarded, nothing partial is published as a result, and the acknowledgement names the last committed tick per world (pointer /budget/<unit>; due M1) | §32.18 | 4 |
| `FROB-REF-703` | Admission guard triggered: device utilization >= 0.8 or shape-class queue already holds 64 jobs; carries poll_after_ms (pointer /queue; due M3) | §32.18 | 4 |
| `FROB-REF-704` | A campaign-class job has no approved compute envelope for its scope (launcher token, cited envelope_scope, verb-derived scope, or adhoc), raised at daemon submission and at dispatch or resume on lapsed approval (pointer /envelope_scope; due M3) | §32.18 | 4 |
| `FROB-REF-720` | The session token lacks a capability scope required by the verb's registry entry, checked before the handler runs so no partial data exists (pointer /session/scopes; due M2) | §32.18 | 5 |
| `FROB-REF-723` | Session token invalid, expired, closed, unverifiable without a reachable daemon, missing on a non-public daemon call, or widening attenuation beyond parent or root grant (pointer /session/token; due M2) | §32.18 | 5 |
| `FROB-REF-724` | The verb or an explicitly named mechanism is not in this build: reason in {not-linked, feature-not-built, killed: <gate>} with mechanism and declared_tier when a mechanism is named (pointer /verb or /mechanism; due M0) | §32.18 | 5 |
| `FROB-REF-725` | A mutate verb targets a mutable name or lineage whose owning namespace is not the session token's namespace (pointer /lineage; due M3) | §32.18 | 5 |
| `FROB-REF-726` | Mechanism is built but not admitted for the run's declared purpose, tier, or inputs (mechanism-not-admitted): reason in {island-in-training, tier-not-eligible, purpose-not-eligible, card-provenance}; purpose check precedes build check; carries mechanism, reason, declared_tier, run_purpose, decision ADR path (for purpose-not-eligible), and field/provenance_found/provenances_admitted (for card-provenance) (pointer /mechanism or /actuator_level; due M3, card-provenance M6) | §32.18 | 5 |
| `FROB-REF-731` | A private object, or anything derived from one, without the private scope and flag (private-without-scope-or-flag); observed in {missing-scope, missing-flag, export-disabled-by-owner, not-on-holder} | §37.12 | 5 |
| `FROB-REF-733` | The licence set of the artifact forbids this export (licence-forbids-export): research-only, proprietary, or unknown licence class, or attribution entry lacking notice text; observed class, offending entries, and lineage path | §37.12 | 5 |
| `FROB-REF-734` | A path outside the session's roots (path-outside-roots) or unprotected safety.toml configuration; observed in {empty, control-character, absolute, parent-component, backslash, too-long, symlink-escape, symlink-in-write-path, not-regular, hard-linked-target, root-unset, config-unprotected}; never prints a host path | §37.12 | 5 |
| `FROB-REF-761` | Job exceeds compute envelope in force for its scope (scope order: frob-launch launcher token, cited --envelope-scope, verb-derived scope e.g. train.family, else adhoc at default E0: 16 GiB, 8 cores, 1 hour, 1 device). Triggers: demand exceeds class or approved per-run/cumulative limit across (1) memory, (2) cores, (3) devices, (4) wall-time interval upper end, (5) cumulative device-hours, or (6) approved scope limit; approved pretraining E3 without written ceiling and kill rule; child run verb exceeding launcher token declaration; cited envelope_scope contradicting launcher token (pointer /envelope_scope; observed cited scope; required token scope; repairs in order: drop the citation so the token scope applies, or run under a launcher of the cited scope). Raised before allocation after FROB-REF-602 and FROB-REF-704 (daemon campaign without approved envelope), before FROB-REF-701 (session budget); pointer limit crossed; observed demand vector and sim.estimate class; required class in force and limits | §35.11 | 4 |
| `FROB-REF-790` | This binary was built without the airlock feature group the verb needs | §33.16 | 5 |
| `FROB-REF-791` | The referee worker is absent, or was built under a different stack receipt than the job names | §33.16 | 5 |
| `FROB-REF-792` | The referee refused for a reason that has no code of its own. The upstream message is given unchanged | §33.16 | 5 |

## Family `8xx` — Evidence and protocol

| Code | Meaning | Defined in | Exit |
|---|---|---|---:|
| `FROB-REF-801` | Unknown verb on the CLI (names no registry entry; MCP answers an unknown tool with JSON-RPC -32602; pointer /verb; due M0) | §32.18 | 3 |
| `FROB-REF-802` | Arguments fail the schema, including an unknown parameter or a sync_wait_ms outside 0..=30000 (pointer /sync_wait_ms or offending parameter; nothing charged; due M0) | §32.18 | 3 |
| `FROB-REF-803` | Idempotency key reused with different resolved canonical request content for (principal, verb, key); both resolutions are shown (pointer /idempotency_key; due M1) | §32.18 | 7 |
| `FROB-REF-804` | Stale parent (expected_parent is not lineage head) or stale field value in design.edit two-value form (set-param <field> <expected> <new>); payload carries head, field, expected, and current (pointer /expected_parent; due M1) | §32.18 | 7 |
| `FROB-REF-805` | A mutate verb or job-submitting run verb arrived without an idempotency key, refused before anything is charged (pointer /idempotency_key; due M1) | §32.18 | 3 |
| `FROB-REF-806` | Pagination cursor does not match the query digest (object, filters, ordering) or schema version, fails authentication tag verification, or was issued to another principal (pointer /cursor; due M1) | §32.18 | 3 |
| `FROB-REF-807` | Pagination cursor expired because the frontier pinned in the cursor has been garbage-collected (pointer /cursor; due M1) | §32.18 | 3 |
| `FROB-REF-808` | An integer outside +/-(2^53 - 1) (+/-9007199254740991) in an int53 number-typed input field; input validation only (serializer out-of-range int53 is FROB-REF-990; due M1) | §32.18 | 3 |
| `FROB-REF-809` | Plan not found or bound to a superseded identity (design, scene, task, backend, or stack) in study.submit (pointer /plan_id; due M1) | §32.18 | 7 |
| `FROB-REF-810` | Chunk conflict: different bytes offered for an already-committed extent; job fails as indeterminate with both content hashes attached (pointer /chunk; due M1) | §32.18 | 9 |
| `FROB-REF-814` | Pooling across cells, across ModelIds, or of synthetic with real data; a chunk hash once admitted as synthetic appearing in a dataset declared real | §30.19 | 3 |
| `FROB-REF-816` | An artifact whose authorization flags are missing or not false (authorization-flags-missing-or-not-false); observed in {missing:<field>, true:<field>, not-false:<field>, extra:<field>, no-sidecar} | §37.12 | 3 |
| `FROB-REF-819` | A result cited or presented above its claim product (cited-above-claim-product), including an evidence block that omits an origin flag carried by the product recomputed from its inputs; observed failing member value and weakest input | §37.12 | 3 |
| `FROB-REF-825` | A stored result of determinism class D4 or unrecorded offered as evidence (d4-offered-as-evidence) to promotion, qualification, a certificate, a build packet, or paired statistics over stored results (distinct from planning/admission codes FROB-REF-542, FROB-REF-533, and FROB-REF-561); observed D4 or unrecorded and profile name | §37.12 | 3 |
| `FROB-REF-828` | A payload that carries code, or a weight format outside the allowlist (code-payload-or-weight-format); observed in {elf, mach-o, pe, wasm-module, script, pickle, zip, bitcode, hdf5, array-file, not-plain-layout, unaccounted-bytes, non-finite-value, unknown-metadata-key, family-not-allowlisted, layout-mismatch} | §37.12 | 3 |
| `FROB-REF-832` | An import over its size, depth, or polygon limit (import-over-limit) for the import profile in force; observed limit key, observed value, limit, profile name, and digest | §37.12 | 3 |
| `FROB-REF-840` | A session without qual:admin asks for sealed confirmation data before close | §24.14 | 5 |
| `FROB-REF-841` | A confirmation request was not committed first, or differs from its commitment | §24.14 | 3 |
| `FROB-REF-842` | The units the request needs at its level exceed its budget; the reachable verdicts are attached | §24.14 | 3 |
| `FROB-REF-843` | The candidate's lineage contains data from the sealed family | §24.14 | 3 |
| `FROB-REF-844` | A cluster would be used twice | §24.14 | 3 |
| `FROB-REF-845` | A result is cited as qualified without a promoting receipt | §24.14 | 3 |
| `FROB-REF-861` | Number observed during a fast-training run (learning curve or training return) cited as evidence, or a policy trained under fast-training offered for a claim without re-evaluation under device-replay or stricter (distinct from frob-learn consumer code FROB-REF-867); pointer cited value and run or policy; observed trained_under: D4; required re-evaluation record for the same PolicyId | §35.11 | 3 |
| `FROB-REF-862` | Performance figure without a complete disclosure block. Triggers: (1) required field absent; (2) na used where applicability table forbids it; (3) energy is zero instead of a value or named gap; (4) step rate without its decimation; (5) stale fingerprint digest; (6) ratio block without comparator revision or fewer than ten pairs; (7) parity-defect field missing while a defect is open. Interim trigger: rates violate unit ordering raised with detail = "rates-violate-unit-ordering" and pointer rates.ordering (N36-REF ledger request rates-violate-unit-ordering). Pointer first missing or inadmissible field inside the figure's block; observed missing/inadmissible fields by name; required complete block | §35.11 | 3 |
| `FROB-REF-863` | Performance ratio without a paired lower bound. Triggers: (1) ratio stated with no campaign; (2) campaign of fewer than ten pairs; (3) arms whose units or decimations are not comparable; (4) void campaign where an arm failed; (5) threshold judged on mean instead of bound. Pointer ratio field; observed pair count and whether a bound was computed; required at least ten pairs and the one-sided 95% bound exp(l_bar - t * s / sqrt(n)) | §35.11 | 3 |
| `FROB-REF-864` | Device result cited without a current CPU-versus-device check for its kernels on that device family, driver and compiler (distinct from run-time refusal FROB-REF-605 which refuses to run on the device); pointer result; observed stale or missing check rows with fingerprint digests; required current check for every kernel in the step plan | §35.11 | 3 |
| `FROB-REF-865` | Summary statistic that omits what it excluded (worlds marked Degraded or Faulted, unscored pairs, masked samples); pointer statistic; observed inputs counted against denominator; required excluded table with counts by reason | §35.11 | 3 |
| `FROB-REF-866` | Speed experiment requested without its computed ceiling, or with a ceiling below its goal. Triggers: (1) campaign of kind optimization or speed-experiment with no ceiling record; (2) ceiling filed after first measurement; (3) ceiling computed on cold or uncached baseline; (4) ceiling below goal; (5) pilot whose falsifier is a speed ratio with no ceiling. Pointer experiment's ceiling field, or goal field when ceiling is below it; observed ceiling (absent or value, when, baseline) and goal; required ceiling present, filed before first measurement, computed on warm cached baseline, and at least the goal | §35.11 | 3 |
| `FROB-REF-881` | Evidence or a certificate establishes a different quantifier prefix than the query's, including clairvoyant evidence offered for a robust claim | §25.24 | 3 |
| `FROB-REF-888` | A metric, monitor or aggregate was requested over missing samples, including a range with no recorded telemetry | §29.17 | 3 |
| `FROB-REF-890` | Evidence recorded under another stack receipt is offered as same-stack evidence without revalidation | §33.16 | 3 |
| `FROB-REF-891` | Format version unsupported (format-version-unsupported): unknown schema major version or unknown required field; pointer is the schema member or JSON Pointer of the unknown field; fixture crates/frob-core/tests/fixtures/workspace_refusals/ref891_major_raised.json (and ref891_unknown_field.json); affected_claims filled per occurrence from the verb's declared outputs (CX-361) | §34.9 | 3 |
| `FROB-REF-892` | View is not identity (view-is-not-identity): a registered view, non-canonical JSON, or stored-view reference is offered where an identity is required; pointer is the parameter with observed view:<kind> or non-canonical-spelling; fixture crates/frob-core/tests/fixtures/workspace_refusals/ref892_view_sexp.sexp (and ref892_noncanonical.json); affected_claims filled per occurrence from the verb's declared outputs (CX-360) | §34.9 | 3 |
| `FROB-REF-893` | Format owner bypass (format-owner-bypass): a file with a registered extension or JSON with a registered top-level schema reaches a verb outside its owner's reader; pointer is the parameter and file with observed naming the registered format; fixture crates/frob-core/tests/fixtures/workspace_refusals/ref893_registered_ext.fbot (and ref893_registered_schema.json); affected_claims filled per occurrence from the verb's declared outputs (CX-358) | §34.9 | 3 |
| `FROB-REF-894` | A snapshot restored under another numerical profile was labelled a continuation. FROB-REF-247 concerns a determinism class unattainable on the requested placement at admission. | §29.17 | 3 |

## Family `9xx` — Internal

| Code | Meaning | Defined in | Exit |
|---|---|---|---:|
| `FROB-REF-902` | One address gave two results on the same engine pin and runner version; both are kept, and the plan stops | §35.11 | 9 |
| `FROB-REF-990` | Internal fault (internal-fault): handler panicked, returned an error mapping to no refusal code, or serializer refused an out-of-range int53; one envelope is still written with pointer naming the verb and observed holding the diagnostic file path; never listed in any verb's refusals (RL-06; due M0) | §32.4 | 9 |

## Unsettled Allocation Requests & Interim Map

| Request | Interim Code(s) | Detail | Pointer | Owner | Status |
|---|---|---|---|---|---|
| `ancestor-path-after-kill` | `FROB-REF-802` | `ancestor-path-after-kill` | `-` | `N16-REF` | `requested` |
| `solve-queues-unqualified` | `none` | `solve-queues-unqualified` | `-` | `N16-REF` | `requested` |
| `task-audit-missing` | `none` | `task-audit-missing` | `-` | `N24-REF` | `requested` |
| `task-audit-unresolved` | `none` | `task-audit-unresolved` | `-` | `N24-REF` | `requested` |
| `wins-outside-intent-unresolved` | `none` | `wins-outside-intent-unresolved` | `-` | `N24-REF` | `requested` |
| `packet-over-byte-cap` | `none` | `packet-over-byte-cap` | `-` | `N32-REF` | `requested` |
| `packet-frames-not-retained` | `none` | `packet-frames-not-retained` | `-` | `N32-REF` | `requested` |
| `rates-violate-unit-ordering` | `FROB-REF-862` | `rates-violate-unit-ordering` | `rates.ordering` | `N36-REF` | `requested` |

## Retired Codes (Never Reused)

| Code | Replaced By | Reason |
|---|---|---|
| `FROB-REF-730` | `FROB-REF-840` | Plan-time safety/Arena scope refusal moved to FROB-REF-840 (exit 5 via exit_rule.capability) |
| `FROB-REF-882` | `FROB-REF-582` | Plan-time retirement replaced by FROB-REF-582 |

## Cross-Chapter Neighbour Pairs

| Left | Left Raising Site | Right | Right Raising Site |
|---|---|---|---|
| `FROB-REF-244` | Admission-time interface-card stiffness estimate prior to simulation launch | `FROB-REF-248` | Run-time solve ill-conditioning measurement (kappa_hat * u > limit) |
| `FROB-REF-561` | Numerics licence check (licence::check) at study or comparison admission | `FROB-REF-825` | Stored-result evidence boundary on study.compare and eval.promote |
| `FROB-REF-562` | Attribution or counterfactual fork admission when source determinism is below D2 | `FROB-REF-584` | Attribution-time fork-set execution failure during counterfactual rollout |
| `FROB-REF-605` | Run-time device execution boundary refusing to launch without a current CPU-versus-device check | `FROB-REF-864` | Evidence citation boundary refusing to cite a device result without a current CPU-versus-device check |
| `FROB-REF-861` | Performance figure admissibility check at report publication | `FROB-REF-867` | Telemetry summary and benchmark envelope admission boundary |
| `FROB-REF-704` | Tether surface resource or wall-time budget admission check | `FROB-REF-761` | Numerics and study step/wall budget enforcement at runtime |
| `FROB-REF-724` | Capability absent because optional subsystem or specialized kernel is not linked in this build | `FROB-REF-726` | Mechanism present in plan but not yet admitted at the current build milestone |
| `FROB-REF-808` | Input validation rejecting an integer outside +/-(2^53 - 1) on an int53 input field | `FROB-REF-990` | Internal serializer fault when an emitted value overflows the int53 wire bound |
