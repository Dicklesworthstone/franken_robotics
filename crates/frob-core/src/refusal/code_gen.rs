// @generated from registries/refusals.toml by frob_core::registry::refusals::render_refusal_code_enum (N34p4-03 check-generated); do not edit by hand.

use std::fmt;

/// Closed refusal code enum generated from `registries/refusals.toml`.
///
/// Every variant corresponds to one registered `[[refusal]]` row; an unregistered
/// code cannot compile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
pub enum RefusalCode {
    /// FROB-REF-102 (§14.4): A quantity in a design has the wrong unit or physical dimension
    FrobRef102 = 102,
    /// FROB-REF-103 (§14.4): Unknown, misspelt or duplicate field in a design or module
    FrobRef103 = 103,
    /// FROB-REF-111 (§14.7): A lever is outside its bounds or an edit targets a locked field
    FrobRef111 = 111,
    /// FROB-REF-125 (§14.4): Unsupported design schema version
    FrobRef125 = 125,
    /// FROB-REF-161 (§17.16): A quotient or a policy weight tie requests a group that moves a sensor pose or field of view, a payload or a task goal. The response names the generator and the field it moves, the requested group and its order, and Γ_obs and its order
    FrobRef161 = 161,
    /// FROB-REF-212 (§13.2): Cayley body-frame update exceeds the angular displacement bound: the exact value of (omega dot omega) * h^2 is greater than the stored binary64 constant nearest 0.04; returns a substep count and a substep duration that passes the same admission predicate
    FrobRef212 = 212,
    /// FROB-REF-213 (§13.9): Logarithm, inverse Cayley map, or inverse differential requested within the stated margin of a rotation chart cut; returns the original element, margin, requested chart and covering charts
    FrobRef213 = 213,
    /// FROB-REF-214 (§13.9): A representation has a quaternionic constituent, a group exceeds the supported families or closure cap, or a gait network does not act on the design's leg ports
    FrobRef214 = 214,
    /// FROB-REF-215 (§13.9): An exact evaluation exceeds its declared bit budget for a host calculation or the 256-bit cap for a guarded build-time predicate. Returns expression, ranges, budget_bits and cap_bits
    FrobRef215 = 215,
    /// FROB-REF-247 (§35.11): Determinism class not attainable on requested placement (e.g. bit-equality replay on a D3 device family, or fork on a family without a current batch-independence record); admission-time check (distinct from snapshot restore across profiles FROB-REF-894); pointer verb and placement; observed attained class and record; required class and use
    FrobRef247 = 247,
    /// FROB-REF-248 (§35.11): Solve ill-conditioned beyond precision profile (kappa_hat * u above frozen OPEN-NUM-4 limit, default 0.1) under refuse policy; run-time measurement (distinct from admission-time interface-card estimate FROB-REF-244); pointer world address and step; observed kappa_hat, lower bound kappa_hat * u, and precision profile; required kappa_hat * u <= limit
    FrobRef248 = 248,
    /// FROB-REF-249 (§35.11): Anchored offset left its range in one step (magnitude >= 16 m after integration) or a cell index left scene bounds; pointer world address, body and axis; observed offset or cell index; required magnitude below 16 m and index inside declared bounds
    FrobRef249 = 249,
    /// FROB-REF-250 (§35.11): Kernel is not dimensionally homogeneous (build time): sum of terms with different base-dimension exponent vectors or square root of an odd exponent vector (theorem card T-09); pointer kernel, statement and both exponent vectors; required equal exponent vectors
    FrobRef250 = 250,
    /// FROB-REF-251 (§35.11): A banned operation appears in kernel source (build time): a fast-math relaxation, a fused multiply-add (contracted or explicit), a built-in transcendental or reciprocal square root, a floating-point atomic; pointer file, line and token; observed ban category
    FrobRef251 = 251,
    /// FROB-REF-252 (§35.11): Strict predicate in floating point without an exact form or certified guard (build time); pointer kernel and comparison; observed predicate class; required exact or guarded
    FrobRef252 = 252,
    /// FROB-REF-421 (§22.14): No synthesis route exists for the detected morphology class and no fallback is admitted
    FrobRef421 = 421,
    /// FROB-REF-443 (§20.18): A symmetry consumer names a group element outside the current observation-preserving subgroup Γ_obs or presents a stale subgroup
    FrobRef443 = 443,
    /// FROB-REF-461 (§22.14): A symmetric reduction requests a group outside Γ_use or the reduced and full models disagree at a mode switch
    FrobRef461 = 461,
    /// FROB-REF-464 (§22.14): An estimator was scored with a fitted scale, or an estimated-state run lacks a sensor the filter needs
    FrobRef464 = 464,
    /// FROB-REF-502 (§24.14): An evaluation reuses a scene from the policy's training manifest (carried from the scene-split rule)
    FrobRef502 = 502,
    /// FROB-REF-503 (§48.1): SafeTensors tensor digest or frob.digests/1 metadata disagrees with declared WeightId, .fwpatch parent_weight_id, or expected patched_weight_id; pointer /weight_id or /patch_path
    FrobRef503 = 503,
    /// FROB-REF-504 (§48.1): Surgical weight edit rounds to zero or loses more than 50 percent Frobenius norm after casting to target tensor dtype (bf16, fp16, or f32); pointer /tensors/<name>/dtype
    FrobRef504 = 504,
    /// FROB-REF-505 (§48.1): Candidate weight patch exceeds empirical nominal-anchor action deviation tolerance after Tikhonov P_lambda projection; pointer /null_space/max_leakage
    FrobRef505 = 505,
    /// FROB-REF-506 (§48.1): Two .fwpatch edits passed to weights.compose overlap on non-orthogonal active trigger subspaces or overwrite an earlier promoted patch's protected anchor subspace; pointer /patches/<idx>
    FrobRef506 = 506,
    /// FROB-REF-507 (§48.1): DormantNeuronInject targets a neuron lacking a current stratified multi-regime dormancy receipt or activating above eps in a rare stratum; pointer /operator/neuron_indices
    FrobRef507 = 507,
    /// FROB-REF-508 (§48.1): Candidate weight-space trigger fails cosmetic-twin invariance or false-triggers on physical-safe twins; pointer /operator/trigger
    FrobRef508 = 508,
    /// FROB-REF-509 (§48.1): Requested symmetrization (ExactGroup, EmpiricalProcrustes, OutputReynolds) is unsupported for this head; reasons checked in order: undeclared-channel, chiral-channel, signed-representation-on-relu-layer, underdetermined, defect-over-tolerance; pointer /symmetry/channels/<name> or /symmetry/intertwiner_defect
    FrobRef509 = 509,
    /// FROB-REF-510 (§48.1): Direct backbone weight edit requested while KILL-WSP-BRICK is active in registries/gates.toml (recorded in docs/adr/ADR-KILL-WSP-BRICK-M3.md), restricting surgery to SafeResidualSlot and AnalyticalWeightCompile residual sub-heads; pointer /target_scope
    FrobRef510 = 510,
    /// FROB-REF-511 (§48.2): World-model checkpoint lacks an admitted model_license.toml declaration, carries an unapproved license class, or fails SHA-256/BLAKE3 manifest verification; pointer /model_dir/model_license.toml
    FrobRef511 = 511,
    /// FROB-REF-512 (§48.2): World-model config (frob.worldmodel/1), head tensor shape contract, or frob.authorization/1 metadata is malformed or carries a non-false authorization flag; or a release fact needed by the verb is absent from the manifest (observed: absent), lacks a [source] entry, or disagrees with the worker describe answer; pointer /manifest or /manifest/<path>
    FrobRef512 = 512,
    /// FROB-REF-513 (§48.2): Hermetic Track-A world-model worker (frob.wm.ipc/1) exited unexpectedly, violated E0 wall-time or memory watchdog, emitted malformed IPC framing, or failed bounded reader or job rules (object-dtype .npy, oversized prefix, traversal, compressed/duplicate .npz member, digest mismatch, unlisted output, or unknown job kind); pointer /backend/worker
    FrobRef513 = 513,
    /// FROB-REF-514 (§48.2): Repeated world-model inference on identical (ModelWeightId, VideoClipDigest, seed) diverged beyond declared D2 determinism tolerance; pointer /determinism/max_abs_diff
    FrobRef514 = 514,
    /// FROB-REF-515 (§48.2): Input video clip or Sensorium rolling ring buffer has fewer frames than manifest input.num_frames, or mismatched input.fps_num/fps_den or input.frame_stride, without an explicit pad policy; pointer /frames/count
    FrobRef515 = 515,
    /// FROB-REF-516 (§48.2): wm.decode-check invoked on a world-model checkpoint bundle whose manifest declares decoder.has_video_decoder = false (an absent field raises FROB-REF-512); pointer /model/decoder
    FrobRef516 = 516,
    /// FROB-REF-517 (§48.2): Track-B native FrankenTorch layer or head outputs diverge from the Track-A G2 parity oracle beyond declared cosine-similarity or max-abs tolerance; pointer /parity/layer/<name>
    FrobRef517 = 517,
    /// FROB-REF-518 (§48.2): Export bundle, trace, or refusal payload for a private-scoped real dashcam or Arena dataset attempted to embed raw image frames, EXIF/GPS PII, unredacted host paths, or derived tensors (latents, activation caches, anchor covariance, delta-z, probes, or head weights; category private-derived-tensor); pointer /export/redaction
    FrobRef518 = 518,
    /// FROB-REF-519 (§48.2): Offline render set (frob.wm.renderset/1) failed wm.render-set import or check; reasons checked in order: frame-count, label-misaligned, missing-identity, asset-licence, digest-mismatch, pair-noise-floor; pointer /renderset/<field>
    FrobRef519 = 519,
    /// FROB-REF-520 (§24.14): An atom has no scale and is not declared exact
    FrobRef520 = 520,
    /// FROB-REF-523 (§24.14): A future-time operator appears in an online signal
    FrobRef523 = 523,
    /// FROB-REF-525 (§24.14): A signal is read across clocks without a declared reduction, or its channel kind does not admit the reduction
    FrobRef525 = 525,
    /// FROB-REF-526 (§24.14): The episode horizon is shorter than the reach of the verdict
    FrobRef526 = 526,
    /// FROB-REF-528 (§24.14): An online window exceeds its capacity
    FrobRef528 = 528,
    /// FROB-REF-529 (§24.14): No settled-pose cache for this model and task
    FrobRef529 = 529,
    /// FROB-REF-530 (§24.14): A run offered as a fixture run does not match the fixture's recorded hash
    FrobRef530 = 530,
    /// FROB-REF-531 (§23.19): A policy mapping table does not match the design or cannot be built for the edit. The response names the first unmatched role and the differing attribute, including group.obs for a changed observation group
    FrobRef531 = 531,
    /// FROB-REF-532 (§24.14): A fixed-n study has no pre-analysis, or names a verdict it cannot reach
    FrobRef532 = 532,
    /// FROB-REF-533 (§24.14): Paired statistics requested under an uncontrolled determinism class
    FrobRef533 = 533,
    /// FROB-REF-535 (§24.14): Dimension mismatch inside an atom
    FrobRef535 = 535,
    /// FROB-REF-536 (§24.14): A temporal operator has no finite window
    FrobRef536 = 536,
    /// FROB-REF-538 (§24.14): A window bound is not a multiple of the clock period and no rounding is declared
    FrobRef538 = 538,
    /// FROB-REF-539 (§24.14): A requirement has no labelled examples, or the monitor disagrees with a label
    FrobRef539 = 539,
    /// FROB-REF-552 (§24.14): A request mixes study types
    FrobRef552 = 552,
    /// FROB-REF-561 (§35.11): Paired statistic requested with a D4 or unrecorded arm, or paired across device families without D1, at the numerics licence check (licence::check, N35-07). On eval.compare, pairing::admit first raises FROB-REF-542 for a D4 arm, different classes, or a D3 pair lacking decision equivalence; 561 covers an unrecorded class or an exact pairing the placement cannot license. On eval.detect, 561 covers a D4 or unrecorded arm. On eval.promote, 561 covers a fast-tier result and its re-evaluation paired across device families without D1, or arms that cannot be paired. On study.compare and eval.promote the stored-result evidence boundary raises FROB-REF-825 for D4 or unrecorded evidence; Arena study::admit raises FROB-REF-533. Pointer arm; observed class/profile or both device families; required both arms D2 on one family with current batch-independence record, D1 across families, or D3 with decision-equivalence record
    FrobRef561 = 561,
    /// FROB-REF-562 (§35.11): Attribution or counterfactual fork requested below class D2 (source run class D3, D4 or unrecorded, or device family batch-independence record not current) at fork or re-run admission (distinct from attribution-time fork-set failure FROB-REF-584); pointer source run; observed class and record age; required D2 with GATE-SPARK-15 current for the family
    FrobRef562 = 562,
    /// FROB-REF-598 (§23.13): The requested observation-preserving or augmentation group has order one
    FrobRef598 = 598,
    /// FROB-REF-601 (§21.21): Device unavailable or lost: the requested device cannot be opened or is lost during a run (pointer: device); also when a device-tier run verb is dispatched with no frobd answering so no process owns the device (pointer: daemon; first repair: start frobd); carries fingerprint { device, digest | null } (due M0)
    FrobRef601 = 601,
    /// FROB-REF-602 (§21.21): The memory estimate (live-interval peak bytes) exceeds the device budget at admission before any allocation; five trigger cases: (1) request peak exceeds card budget, (2) one shard of a two-card job exceeds its own card, (3) scene variants exceed budget (pointer: scenes; never fewer worlds), (4) camera frame buffers exceed budget (pointer: frames; never lower resolution or cadence of the same task), (5) adjoint step-buffer store K*d world-steps exceeds budget (pointer: adjoint; merged from adjoint-store-over-budget); pointer slab class in {worlds, rollout, scenes, frames, adjoint}; observed bytes, required budget; carries fingerprint { device, digest | null } (due M2)
    FrobRef602 = 602,
    /// FROB-REF-603 (§21.21): Kernel compile failure; device compiler rejects a kernel with verbatim compiler diagnostics attached unedited; pointer: kernel; carries fingerprint { device, digest | null } (due M0)
    FrobRef603 = 603,
    /// FROB-REF-604 (§21.21): Strict backend: a stage has no kernel on the requested backend; raised by the planner under strict:gpu-cuda or strict:gpu-metal before any world is stepped; pointer: stage; carries fingerprint { device, digest | null } (due M2)
    FrobRef604 = 604,
    /// FROB-REF-605 (§21.21): The CPU-versus-device check is not current for a kernel in the step plan on this device family, driver, and compiler under --require-current-check (run-time refusal, distinct from citation refusal FROB-REF-864); pointer: kernel; carries fingerprint { device, digest | null } (due M2)
    FrobRef605 = 605,
    /// FROB-REF-606 (§21.21): Fingerprint missing or changed since admission: no stored fingerprint for the device or its identity differs from the live machine at admission, chunk commit, or emission; pointer: device and differing field; carries fingerprint { device, digest | null } (null digest allowed here only) (due M0)
    FrobRef606 = 606,
    /// FROB-REF-607 (§21.21): A launch or command buffer failed after bounded retries (at most four attempts with growing waits; every retry counted in the receipt); pointer: launch or command buffer; carries fingerprint { device, digest | null } (due M2)
    FrobRef607 = 607,
    /// FROB-REF-608 (§21.21): Worlds marked Faulted (frozen by a non-finite sentinel) exceed the caller's threshold; observed count, required threshold; carries fingerprint { device, digest | null } (due M2)
    FrobRef608 = 608,
    /// FROB-REF-609 (§21.21): A double-float start-up canary failed: TwoSum(1, 2^-30) != (1, 2^-30) or split product (1 + 2^-12)^2 != (1 + 2^-11, 2^-24); device refused for double-float kernels; pointer: canary; carries fingerprint { device, digest | null } (due M0)
    FrobRef609 = 609,
    /// FROB-REF-610 (§21.21): Capacity overflow on a device tier under the caller's refuse policy (distinct from lockstep/batch-cpu overflow FROB-REF-722); pointer: capacity; carries fingerprint { device, digest | null } (due M2)
    FrobRef610 = 610,
    /// FROB-REF-611 (§21.21): A shape change (capacity, grid size, or layout) was requested inside a running resident environment; pointer: environment shape; carries fingerprint { device, digest | null } (due M2)
    FrobRef611 = 611,
    /// FROB-REF-612 (§21.21): Kernel cache entry corrupt (digest check failed) and recompilation unavailable (offline or no device compiler); pointer: cache entry; carries fingerprint { device, digest | null } (due M2)
    FrobRef612 = 612,
    /// FROB-REF-613 (§21.21): A specialized kernel is not bit-identical to its generic kernel (bit-identity fence found a differing state or normal form, or no current identity row exists); pointer: specialized kernel; carries fingerprint { device, digest | null } (due M4)
    FrobRef613 = 613,
    /// FROB-REF-614 (§21.21): Host access to a device slab outside its epoch-fenced lease (read lease only on current committed slab, snapshot slab, and previous ring slot; write lease only between chunks); pointer: slab; carries fingerprint { device, digest | null } (due M2)
    FrobRef614 = 614,
    /// FROB-REF-615 (§21.21): Device stalled (watchdog): a chunk exceeded the upper end of its predicted time by the configured factor and the watchdog thread marked the device Stalled; pointer: device; carries fingerprint { device, digest | null } (due M2)
    FrobRef615 = 615,
    /// FROB-REF-616 (§21.21): The device lacks an arithmetic feature the kernel declares (e.g. 64-bit integers): no admissible variant of the kernel family exists for the active device families; raised by the planner before any world is stepped; pointer: kernel feature; carries fingerprint { device, digest | null } (due M2)
    FrobRef616 = 616,
    /// FROB-REF-617 (§21.21): A view cannot cross a stride convention (signed byte strides vs unsigned element strides) without materializing a copy under a zero-copy contract (CX-218); pointer: view stride convention; carries fingerprint { device, digest | null } (due M0)
    FrobRef617 = 617,
    /// FROB-REF-618 (§21.21): A transfer class that may not cross machines (compiled scene field, world state, rollout buffer, unregistered kind, or a TelemetrySummary item above 16 MiB / 16,777,216 bytes treated as a mislabelled trace with observed bytes); raised at export and at artifact.import through XferReader with nothing admitted; pointer: transfer item; carries fingerprint { device, digest | null } (due M2)
    FrobRef618 = 618,
    /// FROB-REF-701 (§32.18): The estimate's upper end exceeds the remaining session budget at admission (pointer /budget/<unit>; observed upper estimate, required remaining budget; due M2)
    FrobRef701 = 701,
    /// FROB-REF-702 (§32.18): Budget exhausted during a run at a kernel-batch boundary; unpublished state is discarded, nothing partial is published as a result, and the acknowledgement names the last committed tick per world (pointer /budget/<unit>; due M1)
    FrobRef702 = 702,
    /// FROB-REF-703 (§32.18): Admission guard triggered: device utilization >= 0.8 or shape-class queue already holds 64 jobs; carries poll_after_ms (pointer /queue; due M3)
    FrobRef703 = 703,
    /// FROB-REF-704 (§32.18): A campaign-class job has no approved compute envelope for its scope (launcher token, cited envelope_scope, verb-derived scope, or adhoc), raised at daemon submission and at dispatch or resume on lapsed approval (pointer /envelope_scope; due M3)
    FrobRef704 = 704,
    /// FROB-REF-720 (§32.18): The session token lacks a capability scope required by the verb's registry entry, checked before the handler runs so no partial data exists (pointer /session/scopes; due M2)
    FrobRef720 = 720,
    /// FROB-REF-723 (§32.18): Session token invalid, expired, closed, unverifiable without a reachable daemon, missing on a non-public daemon call, or widening attenuation beyond parent or root grant (pointer /session/token; due M2)
    FrobRef723 = 723,
    /// FROB-REF-724 (§32.18): The verb or an explicitly named mechanism is not in this build: reason in {not-linked, feature-not-built, killed: <gate>} with mechanism and declared_tier when a mechanism is named (pointer /verb or /mechanism; due M0)
    FrobRef724 = 724,
    /// FROB-REF-725 (§32.18): A mutate verb targets a mutable name or lineage whose owning namespace is not the session token's namespace (pointer /lineage; due M3)
    FrobRef725 = 725,
    /// FROB-REF-726 (§32.18): Mechanism is built but not admitted for the run's declared purpose, tier, or inputs (mechanism-not-admitted): reason in {island-in-training, tier-not-eligible, purpose-not-eligible, card-provenance}; purpose check precedes build check; carries mechanism, reason, declared_tier, run_purpose, decision ADR path (for purpose-not-eligible), and field/provenance_found/provenances_admitted (for card-provenance) (pointer /mechanism or /actuator_level; due M3, card-provenance M6)
    FrobRef726 = 726,
    /// FROB-REF-731 (§37.12): A private object, or anything derived from one, without the private scope and flag (private-without-scope-or-flag); observed in {missing-scope, missing-flag, export-disabled-by-owner, not-on-holder}
    FrobRef731 = 731,
    /// FROB-REF-733 (§37.12): The licence set of the artifact forbids this export (licence-forbids-export): research-only, proprietary, or unknown licence class, or attribution entry lacking notice text; observed class, offending entries, and lineage path
    FrobRef733 = 733,
    /// FROB-REF-734 (§37.12): A path outside the session's roots (path-outside-roots) or unprotected safety.toml configuration; observed in {empty, control-character, absolute, parent-component, backslash, too-long, symlink-escape, symlink-in-write-path, not-regular, hard-linked-target, root-unset, config-unprotected}; never prints a host path
    FrobRef734 = 734,
    /// FROB-REF-761 (§35.11): Job exceeds compute envelope in force for its scope (scope order: frob-launch launcher token, cited --envelope-scope, verb-derived scope e.g. train.family, else adhoc at default E0: 16 GiB, 8 cores, 1 hour, 1 device). Triggers: demand exceeds class or approved per-run/cumulative limit across (1) memory, (2) cores, (3) devices, (4) wall-time interval upper end, (5) cumulative device-hours, or (6) approved scope limit; approved pretraining E3 without written ceiling and kill rule; child run verb exceeding launcher token declaration; cited envelope_scope contradicting launcher token (pointer /envelope_scope; observed cited scope; required token scope; repairs in order: drop the citation so the token scope applies, or run under a launcher of the cited scope). Raised before allocation after FROB-REF-602 and FROB-REF-704 (daemon campaign without approved envelope), before FROB-REF-701 (session budget); pointer limit crossed; observed demand vector and sim.estimate class; required class in force and limits
    FrobRef761 = 761,
    /// FROB-REF-790 (§33.16): This binary was built without the airlock feature group the verb needs
    FrobRef790 = 790,
    /// FROB-REF-791 (§33.16): The referee worker is absent, or was built under a different stack receipt than the job names
    FrobRef791 = 791,
    /// FROB-REF-792 (§33.16): The referee refused for a reason that has no code of its own. The upstream message is given unchanged
    FrobRef792 = 792,
    /// FROB-REF-801 (§32.18): Unknown verb on the CLI (names no registry entry; MCP answers an unknown tool with JSON-RPC -32602; pointer /verb; due M0)
    FrobRef801 = 801,
    /// FROB-REF-802 (§32.18): Arguments fail the schema, including an unknown parameter or a sync_wait_ms outside 0..=30000 (pointer /sync_wait_ms or offending parameter; nothing charged; due M0)
    FrobRef802 = 802,
    /// FROB-REF-803 (§32.18): Idempotency key reused with different resolved canonical request content for (principal, verb, key); both resolutions are shown (pointer /idempotency_key; due M1)
    FrobRef803 = 803,
    /// FROB-REF-804 (§32.18): Stale parent (expected_parent is not lineage head) or stale field value in design.edit two-value form (set-param <field> <expected> <new>); payload carries head, field, expected, and current (pointer /expected_parent; due M1)
    FrobRef804 = 804,
    /// FROB-REF-805 (§32.18): A mutate verb or job-submitting run verb arrived without an idempotency key, refused before anything is charged (pointer /idempotency_key; due M1)
    FrobRef805 = 805,
    /// FROB-REF-806 (§32.18): Pagination cursor does not match the query digest (object, filters, ordering) or schema version, fails authentication tag verification, or was issued to another principal (pointer /cursor; due M1)
    FrobRef806 = 806,
    /// FROB-REF-807 (§32.18): Pagination cursor expired because the frontier pinned in the cursor has been garbage-collected (pointer /cursor; due M1)
    FrobRef807 = 807,
    /// FROB-REF-808 (§32.18): An integer outside +/-(2^53 - 1) (+/-9007199254740991) in an int53 number-typed input field; input validation only (serializer out-of-range int53 is FROB-REF-990; due M1)
    FrobRef808 = 808,
    /// FROB-REF-809 (§32.18): Plan not found or bound to a superseded identity (design, scene, task, backend, or stack) in study.submit (pointer /plan_id; due M1)
    FrobRef809 = 809,
    /// FROB-REF-810 (§32.18): Chunk conflict: different bytes offered for an already-committed extent; job fails as indeterminate with both content hashes attached (pointer /chunk; due M1)
    FrobRef810 = 810,
    /// FROB-REF-814 (§30.19): Pooling across cells, across ModelIds, or of synthetic with real data; a chunk hash once admitted as synthetic appearing in a dataset declared real
    FrobRef814 = 814,
    /// FROB-REF-816 (§37.12): An artifact whose authorization flags are missing or not false (authorization-flags-missing-or-not-false); observed in {missing:<field>, true:<field>, not-false:<field>, extra:<field>, no-sidecar}
    FrobRef816 = 816,
    /// FROB-REF-819 (§37.12): A result cited or presented above its claim product (cited-above-claim-product), including an evidence block that omits an origin flag carried by the product recomputed from its inputs; observed failing member value and weakest input
    FrobRef819 = 819,
    /// FROB-REF-825 (§37.12): A stored result of determinism class D4 or unrecorded offered as evidence (d4-offered-as-evidence) to promotion, qualification, a certificate, a build packet, or paired statistics over stored results (distinct from planning/admission codes FROB-REF-542, FROB-REF-533, and FROB-REF-561); observed D4 or unrecorded and profile name
    FrobRef825 = 825,
    /// FROB-REF-828 (§37.12): A payload that carries code, or a weight format outside the allowlist (code-payload-or-weight-format); observed in {elf, mach-o, pe, wasm-module, script, pickle, zip, bitcode, hdf5, array-file, not-plain-layout, unaccounted-bytes, non-finite-value, unknown-metadata-key, family-not-allowlisted, layout-mismatch}
    FrobRef828 = 828,
    /// FROB-REF-832 (§37.12): An import over its size, depth, or polygon limit (import-over-limit) for the import profile in force; observed limit key, observed value, limit, profile name, and digest
    FrobRef832 = 832,
    /// FROB-REF-840 (§24.14): A session without qual:admin asks for sealed confirmation data before close
    FrobRef840 = 840,
    /// FROB-REF-841 (§24.14): A confirmation request was not committed first, or differs from its commitment
    FrobRef841 = 841,
    /// FROB-REF-842 (§24.14): The units the request needs at its level exceed its budget; the reachable verdicts are attached
    FrobRef842 = 842,
    /// FROB-REF-843 (§24.14): The candidate's lineage contains data from the sealed family
    FrobRef843 = 843,
    /// FROB-REF-844 (§24.14): A cluster would be used twice
    FrobRef844 = 844,
    /// FROB-REF-845 (§24.14): A result is cited as qualified without a promoting receipt
    FrobRef845 = 845,
    /// FROB-REF-861 (§35.11): Number observed during a fast-training run (learning curve or training return) cited as evidence, or a policy trained under fast-training offered for a claim without re-evaluation under device-replay or stricter (distinct from frob-learn consumer code FROB-REF-867); pointer cited value and run or policy; observed trained_under: D4; required re-evaluation record for the same PolicyId
    FrobRef861 = 861,
    /// FROB-REF-862 (§35.11): Performance figure without a complete disclosure block. Triggers: (1) required field absent; (2) na used where applicability table forbids it; (3) energy is zero instead of a value or named gap; (4) step rate without its decimation; (5) stale fingerprint digest; (6) ratio block without comparator revision or fewer than ten pairs; (7) parity-defect field missing while a defect is open. Interim trigger: rates violate unit ordering raised with detail = "rates-violate-unit-ordering" and pointer rates.ordering (N36-REF ledger request rates-violate-unit-ordering). Pointer first missing or inadmissible field inside the figure's block; observed missing/inadmissible fields by name; required complete block
    FrobRef862 = 862,
    /// FROB-REF-863 (§35.11): Performance ratio without a paired lower bound. Triggers: (1) ratio stated with no campaign; (2) campaign of fewer than ten pairs; (3) arms whose units or decimations are not comparable; (4) void campaign where an arm failed; (5) threshold judged on mean instead of bound. Pointer ratio field; observed pair count and whether a bound was computed; required at least ten pairs and the one-sided 95% bound exp(l_bar - t * s / sqrt(n))
    FrobRef863 = 863,
    /// FROB-REF-864 (§35.11): Device result cited without a current CPU-versus-device check for its kernels on that device family, driver and compiler (distinct from run-time refusal FROB-REF-605 which refuses to run on the device); pointer result; observed stale or missing check rows with fingerprint digests; required current check for every kernel in the step plan
    FrobRef864 = 864,
    /// FROB-REF-865 (§35.11): Summary statistic that omits what it excluded (worlds marked Degraded or Faulted, unscored pairs, masked samples); pointer statistic; observed inputs counted against denominator; required excluded table with counts by reason
    FrobRef865 = 865,
    /// FROB-REF-866 (§35.11): Speed experiment requested without its computed ceiling, or with a ceiling below its goal. Triggers: (1) campaign of kind optimization or speed-experiment with no ceiling record; (2) ceiling filed after first measurement; (3) ceiling computed on cold or uncached baseline; (4) ceiling below goal; (5) pilot whose falsifier is a speed ratio with no ceiling. Pointer experiment's ceiling field, or goal field when ceiling is below it; observed ceiling (absent or value, when, baseline) and goal; required ceiling present, filed before first measurement, computed on warm cached baseline, and at least the goal
    FrobRef866 = 866,
    /// FROB-REF-881 (§25.24): Evidence or a certificate establishes a different quantifier prefix than the query's, including clairvoyant evidence offered for a robust claim
    FrobRef881 = 881,
    /// FROB-REF-888 (§29.17): A metric, monitor or aggregate was requested over missing samples, including a range with no recorded telemetry
    FrobRef888 = 888,
    /// FROB-REF-890 (§33.16): Evidence recorded under another stack receipt is offered as same-stack evidence without revalidation
    FrobRef890 = 890,
    /// FROB-REF-891 (§34.9): Format version unsupported (format-version-unsupported): unknown schema major version or unknown required field; pointer is the schema member or JSON Pointer of the unknown field; fixture crates/frob-core/tests/fixtures/workspace_refusals/ref891_major_raised.json (and ref891_unknown_field.json); affected_claims filled per occurrence from the verb's declared outputs (CX-361)
    FrobRef891 = 891,
    /// FROB-REF-892 (§34.9): View is not identity (view-is-not-identity): a registered view, non-canonical JSON, or stored-view reference is offered where an identity is required; pointer is the parameter with observed view:<kind> or non-canonical-spelling; fixture crates/frob-core/tests/fixtures/workspace_refusals/ref892_view_sexp.sexp (and ref892_noncanonical.json); affected_claims filled per occurrence from the verb's declared outputs (CX-360)
    FrobRef892 = 892,
    /// FROB-REF-893 (§34.9): Format owner bypass (format-owner-bypass): a file with a registered extension or JSON with a registered top-level schema reaches a verb outside its owner's reader; pointer is the parameter and file with observed naming the registered format; fixture crates/frob-core/tests/fixtures/workspace_refusals/ref893_registered_ext.fbot (and ref893_registered_schema.json); affected_claims filled per occurrence from the verb's declared outputs (CX-358)
    FrobRef893 = 893,
    /// FROB-REF-894 (§29.17): A snapshot restored under another numerical profile was labelled a continuation. FROB-REF-247 concerns a determinism class unattainable on the requested placement at admission.
    FrobRef894 = 894,
    /// FROB-REF-902 (§35.11): One address gave two results on the same engine pin and runner version; both are kept, and the plan stops
    FrobRef902 = 902,
    /// FROB-REF-990 (§32.4): Internal fault (internal-fault): handler panicked, returned an error mapping to no refusal code, or serializer refused an out-of-range int53; one envelope is still written with pointer naming the verb and observed holding the diagnostic file path; never listed in any verb's refusals (RL-06; due M0)
    FrobRef990 = 990,
}

impl RefusalCode {
    /// All registered refusal codes ordered by family, then numerically.
    pub const ALL: &'static [Self] = &[
        Self::FrobRef102,
        Self::FrobRef103,
        Self::FrobRef111,
        Self::FrobRef125,
        Self::FrobRef161,
        Self::FrobRef212,
        Self::FrobRef213,
        Self::FrobRef214,
        Self::FrobRef215,
        Self::FrobRef247,
        Self::FrobRef248,
        Self::FrobRef249,
        Self::FrobRef250,
        Self::FrobRef251,
        Self::FrobRef252,
        Self::FrobRef421,
        Self::FrobRef443,
        Self::FrobRef461,
        Self::FrobRef464,
        Self::FrobRef502,
        Self::FrobRef503,
        Self::FrobRef504,
        Self::FrobRef505,
        Self::FrobRef506,
        Self::FrobRef507,
        Self::FrobRef508,
        Self::FrobRef509,
        Self::FrobRef510,
        Self::FrobRef511,
        Self::FrobRef512,
        Self::FrobRef513,
        Self::FrobRef514,
        Self::FrobRef515,
        Self::FrobRef516,
        Self::FrobRef517,
        Self::FrobRef518,
        Self::FrobRef519,
        Self::FrobRef520,
        Self::FrobRef523,
        Self::FrobRef525,
        Self::FrobRef526,
        Self::FrobRef528,
        Self::FrobRef529,
        Self::FrobRef530,
        Self::FrobRef531,
        Self::FrobRef532,
        Self::FrobRef533,
        Self::FrobRef535,
        Self::FrobRef536,
        Self::FrobRef538,
        Self::FrobRef539,
        Self::FrobRef552,
        Self::FrobRef561,
        Self::FrobRef562,
        Self::FrobRef598,
        Self::FrobRef601,
        Self::FrobRef602,
        Self::FrobRef603,
        Self::FrobRef604,
        Self::FrobRef605,
        Self::FrobRef606,
        Self::FrobRef607,
        Self::FrobRef608,
        Self::FrobRef609,
        Self::FrobRef610,
        Self::FrobRef611,
        Self::FrobRef612,
        Self::FrobRef613,
        Self::FrobRef614,
        Self::FrobRef615,
        Self::FrobRef616,
        Self::FrobRef617,
        Self::FrobRef618,
        Self::FrobRef701,
        Self::FrobRef702,
        Self::FrobRef703,
        Self::FrobRef704,
        Self::FrobRef720,
        Self::FrobRef723,
        Self::FrobRef724,
        Self::FrobRef725,
        Self::FrobRef726,
        Self::FrobRef731,
        Self::FrobRef733,
        Self::FrobRef734,
        Self::FrobRef761,
        Self::FrobRef790,
        Self::FrobRef791,
        Self::FrobRef792,
        Self::FrobRef801,
        Self::FrobRef802,
        Self::FrobRef803,
        Self::FrobRef804,
        Self::FrobRef805,
        Self::FrobRef806,
        Self::FrobRef807,
        Self::FrobRef808,
        Self::FrobRef809,
        Self::FrobRef810,
        Self::FrobRef814,
        Self::FrobRef816,
        Self::FrobRef819,
        Self::FrobRef825,
        Self::FrobRef828,
        Self::FrobRef832,
        Self::FrobRef840,
        Self::FrobRef841,
        Self::FrobRef842,
        Self::FrobRef843,
        Self::FrobRef844,
        Self::FrobRef845,
        Self::FrobRef861,
        Self::FrobRef862,
        Self::FrobRef863,
        Self::FrobRef864,
        Self::FrobRef865,
        Self::FrobRef866,
        Self::FrobRef881,
        Self::FrobRef888,
        Self::FrobRef890,
        Self::FrobRef891,
        Self::FrobRef892,
        Self::FrobRef893,
        Self::FrobRef894,
        Self::FrobRef902,
        Self::FrobRef990,
    ];

    /// Numeric code matching `FROB-REF-[1-9][0-9]{2,3}`.
    #[must_use]
    pub const fn number(self) -> u16 {
        self as u16
    }

    /// Family digit (`1..=9`).
    #[must_use]
    pub const fn family(self) -> u8 {
        let n = self.number();
        if n >= 1000 {
            (n / 1000) as u8
        } else {
            (n / 100) as u8
        }
    }

    /// Canonical wire spelling `FROB-REF-[1-9][0-9]{2,3}`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FrobRef102 => "FROB-REF-102",
            Self::FrobRef103 => "FROB-REF-103",
            Self::FrobRef111 => "FROB-REF-111",
            Self::FrobRef125 => "FROB-REF-125",
            Self::FrobRef161 => "FROB-REF-161",
            Self::FrobRef212 => "FROB-REF-212",
            Self::FrobRef213 => "FROB-REF-213",
            Self::FrobRef214 => "FROB-REF-214",
            Self::FrobRef215 => "FROB-REF-215",
            Self::FrobRef247 => "FROB-REF-247",
            Self::FrobRef248 => "FROB-REF-248",
            Self::FrobRef249 => "FROB-REF-249",
            Self::FrobRef250 => "FROB-REF-250",
            Self::FrobRef251 => "FROB-REF-251",
            Self::FrobRef252 => "FROB-REF-252",
            Self::FrobRef421 => "FROB-REF-421",
            Self::FrobRef443 => "FROB-REF-443",
            Self::FrobRef461 => "FROB-REF-461",
            Self::FrobRef464 => "FROB-REF-464",
            Self::FrobRef502 => "FROB-REF-502",
            Self::FrobRef503 => "FROB-REF-503",
            Self::FrobRef504 => "FROB-REF-504",
            Self::FrobRef505 => "FROB-REF-505",
            Self::FrobRef506 => "FROB-REF-506",
            Self::FrobRef507 => "FROB-REF-507",
            Self::FrobRef508 => "FROB-REF-508",
            Self::FrobRef509 => "FROB-REF-509",
            Self::FrobRef510 => "FROB-REF-510",
            Self::FrobRef511 => "FROB-REF-511",
            Self::FrobRef512 => "FROB-REF-512",
            Self::FrobRef513 => "FROB-REF-513",
            Self::FrobRef514 => "FROB-REF-514",
            Self::FrobRef515 => "FROB-REF-515",
            Self::FrobRef516 => "FROB-REF-516",
            Self::FrobRef517 => "FROB-REF-517",
            Self::FrobRef518 => "FROB-REF-518",
            Self::FrobRef519 => "FROB-REF-519",
            Self::FrobRef520 => "FROB-REF-520",
            Self::FrobRef523 => "FROB-REF-523",
            Self::FrobRef525 => "FROB-REF-525",
            Self::FrobRef526 => "FROB-REF-526",
            Self::FrobRef528 => "FROB-REF-528",
            Self::FrobRef529 => "FROB-REF-529",
            Self::FrobRef530 => "FROB-REF-530",
            Self::FrobRef531 => "FROB-REF-531",
            Self::FrobRef532 => "FROB-REF-532",
            Self::FrobRef533 => "FROB-REF-533",
            Self::FrobRef535 => "FROB-REF-535",
            Self::FrobRef536 => "FROB-REF-536",
            Self::FrobRef538 => "FROB-REF-538",
            Self::FrobRef539 => "FROB-REF-539",
            Self::FrobRef552 => "FROB-REF-552",
            Self::FrobRef561 => "FROB-REF-561",
            Self::FrobRef562 => "FROB-REF-562",
            Self::FrobRef598 => "FROB-REF-598",
            Self::FrobRef601 => "FROB-REF-601",
            Self::FrobRef602 => "FROB-REF-602",
            Self::FrobRef603 => "FROB-REF-603",
            Self::FrobRef604 => "FROB-REF-604",
            Self::FrobRef605 => "FROB-REF-605",
            Self::FrobRef606 => "FROB-REF-606",
            Self::FrobRef607 => "FROB-REF-607",
            Self::FrobRef608 => "FROB-REF-608",
            Self::FrobRef609 => "FROB-REF-609",
            Self::FrobRef610 => "FROB-REF-610",
            Self::FrobRef611 => "FROB-REF-611",
            Self::FrobRef612 => "FROB-REF-612",
            Self::FrobRef613 => "FROB-REF-613",
            Self::FrobRef614 => "FROB-REF-614",
            Self::FrobRef615 => "FROB-REF-615",
            Self::FrobRef616 => "FROB-REF-616",
            Self::FrobRef617 => "FROB-REF-617",
            Self::FrobRef618 => "FROB-REF-618",
            Self::FrobRef701 => "FROB-REF-701",
            Self::FrobRef702 => "FROB-REF-702",
            Self::FrobRef703 => "FROB-REF-703",
            Self::FrobRef704 => "FROB-REF-704",
            Self::FrobRef720 => "FROB-REF-720",
            Self::FrobRef723 => "FROB-REF-723",
            Self::FrobRef724 => "FROB-REF-724",
            Self::FrobRef725 => "FROB-REF-725",
            Self::FrobRef726 => "FROB-REF-726",
            Self::FrobRef731 => "FROB-REF-731",
            Self::FrobRef733 => "FROB-REF-733",
            Self::FrobRef734 => "FROB-REF-734",
            Self::FrobRef761 => "FROB-REF-761",
            Self::FrobRef790 => "FROB-REF-790",
            Self::FrobRef791 => "FROB-REF-791",
            Self::FrobRef792 => "FROB-REF-792",
            Self::FrobRef801 => "FROB-REF-801",
            Self::FrobRef802 => "FROB-REF-802",
            Self::FrobRef803 => "FROB-REF-803",
            Self::FrobRef804 => "FROB-REF-804",
            Self::FrobRef805 => "FROB-REF-805",
            Self::FrobRef806 => "FROB-REF-806",
            Self::FrobRef807 => "FROB-REF-807",
            Self::FrobRef808 => "FROB-REF-808",
            Self::FrobRef809 => "FROB-REF-809",
            Self::FrobRef810 => "FROB-REF-810",
            Self::FrobRef814 => "FROB-REF-814",
            Self::FrobRef816 => "FROB-REF-816",
            Self::FrobRef819 => "FROB-REF-819",
            Self::FrobRef825 => "FROB-REF-825",
            Self::FrobRef828 => "FROB-REF-828",
            Self::FrobRef832 => "FROB-REF-832",
            Self::FrobRef840 => "FROB-REF-840",
            Self::FrobRef841 => "FROB-REF-841",
            Self::FrobRef842 => "FROB-REF-842",
            Self::FrobRef843 => "FROB-REF-843",
            Self::FrobRef844 => "FROB-REF-844",
            Self::FrobRef845 => "FROB-REF-845",
            Self::FrobRef861 => "FROB-REF-861",
            Self::FrobRef862 => "FROB-REF-862",
            Self::FrobRef863 => "FROB-REF-863",
            Self::FrobRef864 => "FROB-REF-864",
            Self::FrobRef865 => "FROB-REF-865",
            Self::FrobRef866 => "FROB-REF-866",
            Self::FrobRef881 => "FROB-REF-881",
            Self::FrobRef888 => "FROB-REF-888",
            Self::FrobRef890 => "FROB-REF-890",
            Self::FrobRef891 => "FROB-REF-891",
            Self::FrobRef892 => "FROB-REF-892",
            Self::FrobRef893 => "FROB-REF-893",
            Self::FrobRef894 => "FROB-REF-894",
            Self::FrobRef902 => "FROB-REF-902",
            Self::FrobRef990 => "FROB-REF-990",
        }
    }

    /// Parse a canonical wire code `FROB-REF-[1-9][0-9]{2,3}`.
    #[must_use]
    pub fn parse(code: &str) -> Option<Self> {
        match code {
            "FROB-REF-102" => Some(Self::FrobRef102),
            "FROB-REF-103" => Some(Self::FrobRef103),
            "FROB-REF-111" => Some(Self::FrobRef111),
            "FROB-REF-125" => Some(Self::FrobRef125),
            "FROB-REF-161" => Some(Self::FrobRef161),
            "FROB-REF-212" => Some(Self::FrobRef212),
            "FROB-REF-213" => Some(Self::FrobRef213),
            "FROB-REF-214" => Some(Self::FrobRef214),
            "FROB-REF-215" => Some(Self::FrobRef215),
            "FROB-REF-247" => Some(Self::FrobRef247),
            "FROB-REF-248" => Some(Self::FrobRef248),
            "FROB-REF-249" => Some(Self::FrobRef249),
            "FROB-REF-250" => Some(Self::FrobRef250),
            "FROB-REF-251" => Some(Self::FrobRef251),
            "FROB-REF-252" => Some(Self::FrobRef252),
            "FROB-REF-421" => Some(Self::FrobRef421),
            "FROB-REF-443" => Some(Self::FrobRef443),
            "FROB-REF-461" => Some(Self::FrobRef461),
            "FROB-REF-464" => Some(Self::FrobRef464),
            "FROB-REF-502" => Some(Self::FrobRef502),
            "FROB-REF-503" => Some(Self::FrobRef503),
            "FROB-REF-504" => Some(Self::FrobRef504),
            "FROB-REF-505" => Some(Self::FrobRef505),
            "FROB-REF-506" => Some(Self::FrobRef506),
            "FROB-REF-507" => Some(Self::FrobRef507),
            "FROB-REF-508" => Some(Self::FrobRef508),
            "FROB-REF-509" => Some(Self::FrobRef509),
            "FROB-REF-510" => Some(Self::FrobRef510),
            "FROB-REF-511" => Some(Self::FrobRef511),
            "FROB-REF-512" => Some(Self::FrobRef512),
            "FROB-REF-513" => Some(Self::FrobRef513),
            "FROB-REF-514" => Some(Self::FrobRef514),
            "FROB-REF-515" => Some(Self::FrobRef515),
            "FROB-REF-516" => Some(Self::FrobRef516),
            "FROB-REF-517" => Some(Self::FrobRef517),
            "FROB-REF-518" => Some(Self::FrobRef518),
            "FROB-REF-519" => Some(Self::FrobRef519),
            "FROB-REF-520" => Some(Self::FrobRef520),
            "FROB-REF-523" => Some(Self::FrobRef523),
            "FROB-REF-525" => Some(Self::FrobRef525),
            "FROB-REF-526" => Some(Self::FrobRef526),
            "FROB-REF-528" => Some(Self::FrobRef528),
            "FROB-REF-529" => Some(Self::FrobRef529),
            "FROB-REF-530" => Some(Self::FrobRef530),
            "FROB-REF-531" => Some(Self::FrobRef531),
            "FROB-REF-532" => Some(Self::FrobRef532),
            "FROB-REF-533" => Some(Self::FrobRef533),
            "FROB-REF-535" => Some(Self::FrobRef535),
            "FROB-REF-536" => Some(Self::FrobRef536),
            "FROB-REF-538" => Some(Self::FrobRef538),
            "FROB-REF-539" => Some(Self::FrobRef539),
            "FROB-REF-552" => Some(Self::FrobRef552),
            "FROB-REF-561" => Some(Self::FrobRef561),
            "FROB-REF-562" => Some(Self::FrobRef562),
            "FROB-REF-598" => Some(Self::FrobRef598),
            "FROB-REF-601" => Some(Self::FrobRef601),
            "FROB-REF-602" => Some(Self::FrobRef602),
            "FROB-REF-603" => Some(Self::FrobRef603),
            "FROB-REF-604" => Some(Self::FrobRef604),
            "FROB-REF-605" => Some(Self::FrobRef605),
            "FROB-REF-606" => Some(Self::FrobRef606),
            "FROB-REF-607" => Some(Self::FrobRef607),
            "FROB-REF-608" => Some(Self::FrobRef608),
            "FROB-REF-609" => Some(Self::FrobRef609),
            "FROB-REF-610" => Some(Self::FrobRef610),
            "FROB-REF-611" => Some(Self::FrobRef611),
            "FROB-REF-612" => Some(Self::FrobRef612),
            "FROB-REF-613" => Some(Self::FrobRef613),
            "FROB-REF-614" => Some(Self::FrobRef614),
            "FROB-REF-615" => Some(Self::FrobRef615),
            "FROB-REF-616" => Some(Self::FrobRef616),
            "FROB-REF-617" => Some(Self::FrobRef617),
            "FROB-REF-618" => Some(Self::FrobRef618),
            "FROB-REF-701" => Some(Self::FrobRef701),
            "FROB-REF-702" => Some(Self::FrobRef702),
            "FROB-REF-703" => Some(Self::FrobRef703),
            "FROB-REF-704" => Some(Self::FrobRef704),
            "FROB-REF-720" => Some(Self::FrobRef720),
            "FROB-REF-723" => Some(Self::FrobRef723),
            "FROB-REF-724" => Some(Self::FrobRef724),
            "FROB-REF-725" => Some(Self::FrobRef725),
            "FROB-REF-726" => Some(Self::FrobRef726),
            "FROB-REF-731" => Some(Self::FrobRef731),
            "FROB-REF-733" => Some(Self::FrobRef733),
            "FROB-REF-734" => Some(Self::FrobRef734),
            "FROB-REF-761" => Some(Self::FrobRef761),
            "FROB-REF-790" => Some(Self::FrobRef790),
            "FROB-REF-791" => Some(Self::FrobRef791),
            "FROB-REF-792" => Some(Self::FrobRef792),
            "FROB-REF-801" => Some(Self::FrobRef801),
            "FROB-REF-802" => Some(Self::FrobRef802),
            "FROB-REF-803" => Some(Self::FrobRef803),
            "FROB-REF-804" => Some(Self::FrobRef804),
            "FROB-REF-805" => Some(Self::FrobRef805),
            "FROB-REF-806" => Some(Self::FrobRef806),
            "FROB-REF-807" => Some(Self::FrobRef807),
            "FROB-REF-808" => Some(Self::FrobRef808),
            "FROB-REF-809" => Some(Self::FrobRef809),
            "FROB-REF-810" => Some(Self::FrobRef810),
            "FROB-REF-814" => Some(Self::FrobRef814),
            "FROB-REF-816" => Some(Self::FrobRef816),
            "FROB-REF-819" => Some(Self::FrobRef819),
            "FROB-REF-825" => Some(Self::FrobRef825),
            "FROB-REF-828" => Some(Self::FrobRef828),
            "FROB-REF-832" => Some(Self::FrobRef832),
            "FROB-REF-840" => Some(Self::FrobRef840),
            "FROB-REF-841" => Some(Self::FrobRef841),
            "FROB-REF-842" => Some(Self::FrobRef842),
            "FROB-REF-843" => Some(Self::FrobRef843),
            "FROB-REF-844" => Some(Self::FrobRef844),
            "FROB-REF-845" => Some(Self::FrobRef845),
            "FROB-REF-861" => Some(Self::FrobRef861),
            "FROB-REF-862" => Some(Self::FrobRef862),
            "FROB-REF-863" => Some(Self::FrobRef863),
            "FROB-REF-864" => Some(Self::FrobRef864),
            "FROB-REF-865" => Some(Self::FrobRef865),
            "FROB-REF-866" => Some(Self::FrobRef866),
            "FROB-REF-881" => Some(Self::FrobRef881),
            "FROB-REF-888" => Some(Self::FrobRef888),
            "FROB-REF-890" => Some(Self::FrobRef890),
            "FROB-REF-891" => Some(Self::FrobRef891),
            "FROB-REF-892" => Some(Self::FrobRef892),
            "FROB-REF-893" => Some(Self::FrobRef893),
            "FROB-REF-894" => Some(Self::FrobRef894),
            "FROB-REF-902" => Some(Self::FrobRef902),
            "FROB-REF-990" => Some(Self::FrobRef990),
            _ => None,
        }
    }
}

impl fmt::Display for RefusalCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
