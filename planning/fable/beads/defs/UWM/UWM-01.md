---
key: "UWM-01"
title: "frob-worldmodel foundation: airlock trait, license/PII gate and release-fact manifest (wm.load), Track-A worker (frob.wm.ipc/1) with bounded readers, marked latent cache (in-crate .npy codec, BD-036 strides), Ackermann + friction-circle physics scorer (wm.audit-physics)"
type: "feature"
priority: 0
milestone: "M0"
labels: ["m0", "worldmodel", "frob-worldmodel", "nexar", "franken_numpy", "ackermann", "frontier"]
parent: "WP-83"
deps: ["BD-005", "NWM-REF", "UBR-01", "UWSP-01", "STD-E2E", "STD-TEST"]
needs: []
related: ["BD-010", "BD-036", "BD-307", "N33a-07", "N33a-22", "N36-20", "N37-05", "N37-14", "N37-17", "N37-18", "N37-20", "UWM-02", "UWM-03", "UWM-05", "UWM-08", "UWM-12", "VERBS-wm", "ZOO-ackermann"]
gates: ["GATE-WM-01"]
plan_refs: ["§6.3", "§14.10", "§33.3", "§34.2", "§34.3", "KA-266", "KA-270"]
---
## Background

Nexar (the partner) has said it will release a 1B-parameter open-weights video world model on Hugging Face (the expected early-December release, date not confirmed). What the partner described is HYPOTHESIS until the release is read: a 16-frame monocular video input, edge inference under 50 ms, a V-JEPA-lineage backbone, and modular prediction/action heads (among them speed, metric ego-path, collision risk and six candidate trajectories over about 6.4 s). None of these is built into a type, a default or a constant of this crate. Each is a field of the `wm.load` manifest (Technical approach §2), read from the release on release day; every verb reads the fields it needs and refuses with `FROB-REF-512` when one is absent. The manifest is the record of what the release is: there is no separate census report or switchboard document. Direct inspection of `../frankentorch` on `2026-11-29` showed that while `ft-serialize`, `ft-nn`, `ft-autograd`, and `ft-kernel-metal` exist, real device execution for tensors/autograd is tracked upstream (`FD-FT-02`) and `ft-kernel-cuda` is a Driver API stub (`FD-FT-03`) (FACT).

Rather than waiting months for a native 1B GPU port before touching the partner's model, and rather than violating FrankenRobotics §34.3 by linking Python into core Rust crates, **`crates/frob-worldmodel` (`Layer::Core(4)`, rank 9, admitted by `ADR-WS-09`)** implements a **Two-Track Airlock Architecture**:
- **Track A (Day 1, this bead):** A clean Rust `WorldModelBackend` trait backed by a hermetic out-of-process worker (`SubprocessWorldModel`, protocol `frob.wm.ipc/1`) exchanging arrays through the in-crate `.npy` codec (`crates/frob-worldmodel/src/npy.rs`) and a bounded stored-only `.npz` reader that this bead adds beside it (§4), with SafeTensors head weights read through `frob-weights`' bounded reader (`UWSP-01`). FACT (2026-11-29, `crates/frob-worldmodel/Cargo.toml`): the crate depends on `frob-core` and `frob-weights` only, and `frob-weights` on `frob-core` only; no `fnp-*` or `ft-*` crate is linked. The worker runs under a strict E0 envelope watchdog (`N36-20`), D2 determinism checking (`FROB-REF-514`), model-card license/checksum admission (`FROB-REF-511`/`512`), and zero-PII quarantine (`FROB-REF-518`).
- **Content-Addressed Latent Activation Cache (in-crate `.npy` codec + `BD-036`'s stride rule):** Every forward pass caches extracted latent tensors $z_t$ keyed by `(ModelWeightId, VideoClipDigest, FrameWindowSpec)` under `${BIG_SCRATCH}`, every byte stride passing through `frob_weights::stride::ByteStrides` (the in-tree form of `BD-036`'s typed stride converter), so downstream `frob-weights` surgery (`UWSP-02`/`UWSP-03`) and `wm.probe-latent` (`UWM-02`) run on Rust CPU from cached latents without re-running the backbone. HYPOTHESIS: the saving per reuse is one backbone forward pass (the design estimate was 100×–1000×); the cache-hit test measures it rather than assuming it. Every cache entry carries a privacy and licence mark computed from its lineage (§5).
- **Exact Ackermann + Friction-Circle Physics-Lawfulness Scorer (`wm.audit-physics`):** Pure-Rust `f64` differential-geometric & dynamical reachability auditor scoring ANY predicted 2D/3D ego-trajectory, speed trace, or steering/brake command against exact Ackermann nonholonomic constraints (`KA-266`: $R = L/\tan\delta$, curvature $\kappa = \tan\delta / L$, steering rate $|\dot\delta| \le \dot\delta_{\max}$) and the friction circle $\sqrt{a_x^2 + a_y^2} \le \mu g$, ready to audit whatever trajectory and speed heads the manifest declares from release day.

Three rules of the platform apply to this crate from M0, before the platform beads that own them land (DESIGN; each interim piece below names its switch-over):
- **Hostile inputs.** Model weights, worker responses and cached arrays are hostile data (the safety chapter's rule for policy weights, `N37-07`; import limits and fuzz targets per importer, `N37-05`, GATE-SAFE-07). Every reader in this crate is bounded (§4) and has a fuzz target in `N37-05`'s form.
- **Privacy lineage.** `private:*` is the restriction of `N37-17`'s mark lattice (privacy × licence set, join over lineage) to the classes this crate uses. Anything derived from a private clip is private: latents, activation caches, anchor covariances and Δz, not only raw frames, because frames can be approximately reconstructed from ViT features (published feature-inversion results; HYPOTHESIS for this model, not checked by us).
- **Worker boundary.** The rules that fit a Python ML worker are `N37-14`'s (allowlisted job manifest, hash-checked inputs, output quota, never a shell) and `N36-20`'s envelope. `N33c-10` and `N33c-13` are frob-fsim's referee job protocol and worker supervision; they are cited only as precedent and are not this worker's owners.

## Scope

In:
- Crate skeleton `crates/frob-worldmodel` (`Cargo.toml`, `CONTRACT.md` with all 10 mandatory sections, `contract.toml`, and the five decision records on disk: `docs/adr/ADR-WM-01-two-track-airlock.md`, `docs/adr/ADR-WM-02-license-and-manifest-gate.md`, `docs/adr/ADR-WM-03-latent-cache-and-strides.md`, `docs/adr/ADR-WM-04-parity-oracle-and-kill-rule.md`, `docs/adr/ADR-WM-05-privacy-quarantine.md`), zero `unsafe`, zero Python linked in Rust, admitted by `check-layers` (`Layer::Core(4)`, rank 9, depending cleanly on `frob-weights` at rank 8) and `check-contracts`; normal dependencies `frob-core` and `frob-weights` only.
- `WorldModelBackend` trait + `SubprocessWorldModel` (Track A worker over `frob.wm.ipc/1` framed length-prefixed canonical JSON control + in-crate `.npy`/stored `.npz` scratch arrays, hard E0 wall-time/RAM watchdog raising `FROB-REF-513`, deterministic seed pinning + D2 repeat check raising `FROB-REF-514`, frame-window guard raising `FROB-REF-515`), with the worker job rules of §3 (closed job-kind list, hash-checked inputs, output quota, no host path, command, environment variable, URL or script in any request).
- In-process deterministic `SyntheticMockWorldModel` backend (explicitly labelled `synthetic`, zero Python, zero network) for fast unit tests and CI determinism verification.
- Model-card license, SHA-256/BLAKE3 manifest, out-of-tree storage, and zero-PII quarantine gate (`wm.load`, raising `FROB-REF-511`, `FROB-REF-512`, `FROB-REF-518`).
- The release-fact manifest `frob.worldmodel/1` (§2): input window, frame rate and stride, resolution, heads with output shapes, decoder availability, read and write tap names, training lineage, matched self-supervised checkpoint, whether the released example clips were in training, licence id, each with its source; `ReleaseFacts::require` and its `FROB-REF-512` refusal; the `describe` handshake that checks the manifest against the worker at the first `wm.infer`.
- Bounded readers (§4) for `.npy`, stored `.npz`, `frob.wm.ipc/1` frames and the two TOML manifests, with four fuzz targets in `N37-05`'s form and an in-crate seeded smoke run.
- Content-addressed `LatentCache` storing `z_t` + optional layer activation taps through the in-crate `.npy` codec + `BD-036` stride rule (verifying element-3 / element-12 boundary safety), each entry with a computed mark sidecar (§5); the `Marked<T>` wrapper through which every derived tensor (latent, activation, anchor covariance, Δz) carries the join of its parents' marks.
- `frob_worldmodel::physics_audit` (`wm.audit-physics`): exact `f64` kinematic & friction-circle violation scorer over the speed, ego-path, collision-risk and candidate-trajectory heads the manifest declares, emitting per-clip & per-horizon violation distances, impossible-stop flags, phantom-cornering flags, and `ClaimProduct` (`Tested`, `reality: no-claim`, constant-`false` authorization flags).
- Wired `wm.load`, `wm.infer`, and `wm.audit-physics` handlers in `frob-verbs` + comprehensive unit tests + `scripts/e2e/wm_airlock_and_audit.sh`.

Out: ingesting the released weights on release day and SVD/ridge latent-decodability probes (`UWM-02`); causal use of write taps, the `infer-edit` job kind (`UWM-08`); the controller on fixture frames (`UWM-03`) and closed-loop rollouts on rendered pixels (`UWM-10`); latent-to-video decoder checks (`UWM-04`); Track-B native `FrankenTorch` 1B port (`UWM-05`); the platform mark lattice and its store (`N37-17`), the one export door (`N37-18`), the worker job-manifest rules as a platform service (`N37-14`), the fuzz driver (`N37-05`) and the 10⁷-execution campaign (`N37-06`, `BD-307`); any link to an `fnp-*` or `ft-*` crate (each needs its own admission record, `N33a-07`).

## Technical approach

1. **Five governing decision records (the five `docs/adr/ADR-WM-0n-*.md` files named in Scope):**
   - `ADR-WM-01` (`ADR-WM-01-two-track-airlock.md`): Zero Python runtime linked in core Rust crates; Track A runs as a hermetic out-of-process worker (`frob.wm.ipc/1`) obeying E0 envelopes (`N36-20`).
   - `ADR-WM-02` (`ADR-WM-02-license-and-manifest-gate.md`): 1B checkpoints and real video datasets are never committed to git; they live under `${BIG_SCRATCH}` and enter via verified `model_license.toml` + BLAKE3/SHA-256 manifests (`FROB-REF-511`/`512`). This bead adds the release-fact fields of §2 to the manifest the ADR governs.
   - `ADR-WM-03` (`ADR-WM-03-latent-cache-and-strides.md`): Latent activation caches are read and written by the in-crate `.npy` codec, whose byte strides go through `frob_weights::stride::ByteStrides` (`BD-036`'s typed stride rule, `CX-218`). A later link to `fnp-io` or an `ft-*` crate needs its own admission record (`N33a-07`: an admission is never inherited; `N33a-22` admits FrankenTorch CPU crates at M2 for `frob-learn` only, which does not extend to this crate).
   - `ADR-WM-04` (`ADR-WM-04-parity-oracle-and-kill-rule.md`): Track A serves as the pinned G2 parity oracle for Track B native `FrankenTorch` (`UWM-05`); `KILL-WM-NATIVE` retains Track A permanently for the 1B backbone if Track B cannot meet ≤ 2× Track A latency or fails G2 parity after optimization (the ADR's rule; the partner's reported sub-50 ms edge latency is HYPOTHESIS and is not the threshold).
   - `ADR-WM-05` (`ADR-WM-05-privacy-quarantine.md`): `private:*`-scoped video corpora never leak raw frames, EXIF/GPS tags, absolute host paths, or tensors derived from private clips (latents, activation caches, anchor covariances, Δz) into exports or refusals (`FROB-REF-518`).

2. **Release facts are manifest fields (`model_manifest.toml`, schema `frob.worldmodel/1`; DESIGN).** The in-tree `WorldModelManifest` (`src/license.rs`) already carries `num_frames`, `fps_num`/`fps_den`, `frame_width`/`frame_height`, `latent_dim`, `has_decoder`, `tap_layers` and the three authorization flags; this bead completes it to the form below (`has_decoder` is the `decoder.has_video_decoder` field, `tap_layers` is `taps.read`).
   ```toml
   schema       = "frob.worldmodel/1"
   model_id     = "…"
   backend_hint = "track-a"
   latent_dim   = 0                        # width of the pooled latent a read tap returns

   [input]                                 # what one inference consumes
   num_frames   = 0                        # the partner described 16 (HYPOTHESIS until read)
   fps_num      = 0                        # nominal model frame rate, an exact rational
   fps_den      = 1
   frame_stride = 1                        # source frames advanced per model frame at that rate
   width        = 0                        # input resolution after the worker's resize
   height       = 0
   resize       = "…"                      # how a frame is brought to width × height (crop, letterbox)

   [[head]]                                # one table per released head; none is assumed
   name         = "…"
   kind         = "speed"                  # speed | ego-path | collision-risk | trajectories | action | other
   output_shape = [1]
   unit         = "m/s"
   frame        = "ego"                    # coordinate frame of spatial outputs
   horizon_s    = 0.0                      # path and trajectory heads: horizon and step
   dt_s         = 0.0

   [decoder]
   has_video_decoder = false

   [taps]
   read         = ["…"]                    # names the worker can return activations for
   write        = []                       # names where the worker can apply an edit (UWM-08); may be empty
   token_layout = "t h w"                  # layout of a read tap's tokens; the pooled form is their mean

   [lineage]
   backbone_cotrained_with_heads = "unknown"   # yes | no | unknown: was the backbone trained end to end with heads?
   cotrained_heads           = []              # head names trained with it, when yes
   ssl_checkpoint            = { kind = "none", ref = "", blake3 = "" }  # pre-fine-tune | public-same-size | none
   example_clips_in_training = "unknown"       # yes | no | unknown: were the released example clips in training?

   [licence]
   license_id = "…"                        # equals model_license.toml's license_id

   [worker]
   script_blake3        = "…"              # digest of the worker script the launcher runs
   supports_random_init = false            # can build the same architecture with seeded random weights (UWM-02)

   [authorization]
   execution_authorized    = false
   hardware_safety_signoff = false
   sim_to_real_certified   = false

   [source]                                # where each present fact was read
   "input.num_frames" = "config.json:/num_frames"     # release file and key path, model-card:<section>, or measured:<check>
   ```
   Rules (DESIGN):
   - *Absent is not unknown.* At `wm.load` only `schema`, `model_id`, `[licence]` and `[authorization]` are mandatory (`FROB-REF-512` otherwise), so a manifest can be written before every fact is known. A verb reads each fact it needs through `ReleaseFacts::require("<path>") -> Result<&Value, Refusal>`, which refuses with `FROB-REF-512`, pointer `/manifest/<path>`, `observed: "absent"`, before any worker is started. `unknown` is a real value, and consumers treat it fail-closed: `backbone_cotrained_with_heads ∈ {yes, unknown}` means a decodable variable that a co-trained head predicts is never reported as emergent (`UWM-02`); `example_clips_in_training ∈ {yes, unknown}` means the released example clips never enter a held-out set.
   - *Every fact has a source.* A present fact without a `[source]` entry is refused at `wm.load` with `FROB-REF-512` (`/manifest/source/<path>`): the manifest is the record of where each fact came from, release file and key, model-card section, or a named measurement.
   - *Needed fields per verb:* `wm.infer`: `input.*`, and `taps.read` when taps are requested; `wm.audit-physics`: a `head` of kind `speed`, `ego-path` or `trajectories` with `unit`, `frame`, `horizon_s`, `dt_s`; `wm.probe-latent` (`UWM-02`): `taps.read`, `input.*`, `lineage.backbone_cotrained_with_heads`, `lineage.example_clips_in_training`, and `worker.supports_random_init` for its random-init control; its causal mode (`UWM-08`): `taps.write` non-empty and the heads it tests; `wm.decode-check` (`UWM-04`): `decoder.has_video_decoder` (absent: `512`; `false`: `FROB-REF-516`); `wm.export-audit` (`UWM-02`): `licence.license_id`.
   - *The `describe` handshake.* The first `wm.infer` on a loaded model (and the first after the worker script digest changes) sends the job `describe`; the worker answers with the input shape it accepts, its head names and output shapes, its read and write tap names and whether it can build a random-init backbone. Any disagreement with the manifest is refused with `FROB-REF-512` naming the field (`observed` the worker's value, `required` the manifest's); agreement is reported in the `wm.infer` output as `measured:describe` for each checked field.

3. **Core Rust trait & IPC protocol (`crates/frob-worldmodel/src/`):**
   ```rust
   pub struct FrameWindowSpec {
       pub num_frames: usize,          // from the manifest's input.num_frames
       pub fps_num: u32,               // exact rational FPS from input.fps_num / input.fps_den
       pub fps_den: u32,
       pub frame_stride: u32,          // from input.frame_stride
       pub width: u32,
       pub height: u32,
       pub pad_policy: PadPolicy,      // RefuseShort (default -> FROB-REF-515) | RepeatFirst
   }

   pub struct HeadOutput {
       pub name: String,               // the manifest head name
       pub kind: HeadKind,             // Speed | EgoPath | CollisionRisk | Trajectories | Action | Other
       pub shape: Vec<usize>,          // checked against the manifest's output_shape
       pub values: Vec<f64>,
   }

   pub struct WorldModelOutput {
       pub model_weight_id: WeightId,
       pub clip_digest: [u8; 32],
       pub latent_cache_key: [u8; 32], // BLAKE3(model_weight_id || clip_digest || window_spec)
       pub heads: BTreeMap<String, HeadOutput>,              // every head the manifest declares
       // Typed views, filled only from a declared head of that kind:
       pub speed_mps: Option<f64>,
       pub collision_risk: Option<f64>,
       pub ego_path_xy: Vec<[f64; 2]>,
       pub candidate_trajectories: Vec<CandidateTrajectory>, // as many modes and steps as the head declares
       pub action_cmd: Option<VehicleActionCmd>,             // steer_rad, throttle, brake
       pub wall_ms: u64,
       pub determinism: DeterminismClass,                    // D2 verified
       pub mark: WmMark,                                     // §5
   }

   pub trait WorldModelBackend: Send + Sync {
       fn backend_id(&self) -> &str;
       fn window_spec(&self) -> &FrameWindowSpec;
       fn describe(&self) -> Result<WorkerDescription, Refusal>;
       fn infer_window(&self, clip: &FrameWindowInput, tap_layers: &[String], seed: u64)
           -> Result<(WorldModelOutput, Option<LatentTapBundle>), Refusal>;
   }
   ```
   - `frob.wm.ipc/1` worker framing: stdin/stdout length-prefixed canonical JSON request/response (`[u32 LE len][UTF-8]`) referencing `.npy` frame tensors and output `.npy`/stored `.npz` bundles inside the job's own scratch directory `${BIG_SCRATCH}/wm-ipc-<pid>/<job_id>/`, which is the worker's working directory. Enforces wall-time watchdog (`N36-20`), kills orphaned worker children on drop (`AGENTS.md` Rule 4), and raises `FROB-REF-513` on malformed response or non-zero worker exit.
   - **Job rules (DESIGN, `N37-14`'s four rules applied to this worker).** (a) *Allowlisted job kinds*: a request is one job from the closed, versioned list `describe`, `infer`, `shutdown` (`UWM-08` adds `infer-edit` to the list), with typed parameters (`seed: u64`, `tap_layers: [name]`, `init: pretrained | random`, `init_seed: u64`); the worker refuses any other kind and the Rust side never sends one. (b) *Hash-checked inputs*: each input is named by a scratch-relative file name (`^[A-Za-z0-9_.-]{1,128}$`, no `/`) and its BLAKE3 digest; the worker hashes the file before reading it and answers `status: "input-digest-mismatch"` (Rust raises `FROB-REF-513`) on a difference; weights are named by the manifest's pinned digests, never by a path in the request. (c) *Output quota*: each request carries `output_quota_bytes` (default 512 MiB, at most the E0 envelope's memory); the response lists every output file with its byte count and BLAKE3, the Rust side sums the counts before reading any file and verifies every digest, and an over-quota or unlisted file is `FROB-REF-513`. (d) *Never a shell*: no request field is a command line, an environment variable, a host path, a URL or a script; the launcher starts the worker with `std::process::Command` from the fixed program allowlist and the script whose digest equals `worker.script_blake3`, with the offline variables (`HF_HUB_OFFLINE=1`, `TRANSFORMERS_OFFLINE=1`) set by the launcher, not by the job, and the worker spawns no process on a job's behalf.
     ```json
     {"schema":"frob.wm.ipc/1","job":"infer","job_id":"…","inputs":[{"name":"frames.npy","blake3":"…"}],
      "params":{"seed":42,"tap_layers":["…"],"init":"pretrained","init_seed":0},"output_quota_bytes":536870912}
     ```

4. **Bounded readers (DESIGN; limits in `WmReadLimits`, defaults below, every failure on a worker response is `FROB-REF-513` with the offending pointer, on a manifest `FROB-REF-512`, on `model_license.toml` `FROB-REF-511`).**
   - *IPC frames*: the length prefix is checked against `max_frame_bytes` (1 MiB; the arrays travel in files) before any allocation; the body goes through `frob_core::json`'s admission with its limits (depth, string length, number form); each read has a deadline equal to the remaining watchdog time.
   - *`.npy`* (versions 1.0 and 2.0): magic and version checked; header length ≤ 64 KiB; dtype allowlist `<f4`, `<f8` only, so an object dtype (`|O`, a pickle) or any structured dtype is refused and no pickle path exists; rank ≤ 6, each dimension ≤ 2³¹, element count and byte count by checked multiplication; data length equals the declared byte count exactly (no trailing bytes); per-array cap 256 MiB; strides through `ByteStrides` (`fortran_order` included); a finiteness scan refuses NaN and ±Inf in latents and head outputs.
   - *`.npz`*: stored members only (method 0; the worker writes with `numpy.savez`, never `savez_compressed`, so no inflater is needed in a `frob-core`-only crate), any other method refused; the central directory is read first and the compression ratio (declared uncompressed ÷ compressed size, which must be 1 for a stored member) is checked before any member byte is read; at most 256 members; member names match `^[A-Za-z0-9_.-]{1,128}\.npy$`, so path traversal (`..`, a leading `/`, `\`, a drive prefix, NUL) is refused; duplicate names, exact or ASCII case-folded, are refused; central-directory and local-header names, sizes and CRC-32 must agree; the ZIP64 extended-information extra field is read (FACT: `numpy.savez` opens every member with `force_zip64=True`, numpy gh-10776, so its 32-bit size fields hold `0xFFFFFFFF`), its sizes taking the place of the 32-bit fields under the same caps; the sum of member sizes is within the job's output quota; each member goes through the `.npy` reader.
   - *TOML manifests* (`model_manifest.toml`, `model_license.toml`): through `frob_core`'s TOML parser with a 1 MiB file cap; an unknown key is refused.
   - *Cache entries*: an entry whose bytes do not hash to its recorded digest, or that fails a reader, is never returned; it is logged `cache-corrupt` and treated as a miss.
   - *Fuzz targets in `N37-05`'s form*: one function per reader in `crates/frob-worldmodel/fuzz_targets/`, `npy_reader(&[u8])`, `npz_reader(&[u8])`, `ipc_frame(&[u8])`, `manifest_reader(&[u8])`, each asserting `N37-05`'s oracle: `Ok` or `Err` with a registered refusal, no panic, no call longer than 1 s, peak allocation at most 64 × the input length + 1 MiB (counting allocator in the test binary). At M0 the smoke budget (10⁵ executions per target, seed 1) runs in `tests/fuzz_smoke.rs` through an in-crate seeded mutational loop whose stream is a counter-based function of (seed, target, execution index); the seed corpus is the fixtures of this bead and the planted malformed files below.

5. **Privacy and licence lineage (DESIGN; the restriction of `N37-17`'s lattice to this crate).**
   ```rust
   pub struct WmMark {
       pub private_namespaces: BTreeSet<String>, // empty = public; "private:<ns>" scopes of the lineage
       pub licences: BTreeSet<String>,           // licence ids of the lineage (model licence, clip-set licence)
   }
   impl WmMark { pub fn join(parents: &[&WmMark]) -> WmMark; }   // union of both sets: never decreases along a derivation
   pub struct Marked<T> { value: T, mark: WmMark }                // no public constructor that takes a mark
   impl<T> Marked<T> { pub fn derive<U>(parents: &[&WmMark], f: impl FnOnce() -> U) -> Marked<U>; }
   ```
   - The mark of a clip comes from its `DatasetScope` (`synthetic` and `public` contribute nothing, `private:<ns>` contributes `<ns>`) and its clip-set licence; the mark of a model from `model_license.toml`. Every `LatentCache` entry writes `<key>.mark.json` (`schema = "frob.wm.mark/1"`, the two sets, the parents' digests) computed at write from its parents; no API sets a mark by hand.
   - Derived tensors carry the join: latents and activation taps from `wm.infer`; anchor covariances and Δz that `frob-weights` computes from them (`UWSP-02`). `frob-weights` is rank 8 and cannot name this crate's types, so the `frob-worldmodel` caller wraps each `frob-weights` call in `Marked::derive`.
   - The `FROB-REF-518` screen (`enforce_privacy_quarantine`) refuses, beside raw frame blobs, EXIF/GPS keys and host paths, any tensor-valued field (classes `frame`, `latent`, `activation`, `anchor-covariance`, `delta-z`, `head-weights`) whose mark has a private namespace, with category `private-derived-tensor`; `redact_private_metadata` drops such fields and leaves their digest tokens. The refusal never echoes the value.
   - Switch-over (when `N37-17` lands at M3): `WmMark` becomes a view of `frob_core::mark` (`Privacy::Private` iff a namespace is present; the licence set unchanged), the sidecars are written through `frob_chronicle::marks`, and `wm_mark_maps_onto_platform_lattice` asserts that every interim mark maps to the platform mark the platform join computes for the same lineage. Whether head or probe weights trained on private clips inherit the mark is the OPEN-SAFE-2 question (`N37-20`); its fail-closed default (they inherit) is this crate's rule until it is decided.

6. **Exact Ackermann + Friction-Circle Physics-Lawfulness Scorer (`frob_worldmodel::physics_audit`):**
   - Given a predicted trajectory $\{(x_k, y_k, t_k)\}_{k=0}^H$ (for example the candidate trajectories of a head of kind `trajectories`, with its horizon and step read from the head's `horizon_s` and `dt_s`; the partner described six over about 6.4 s, HYPOTHESIS until the manifest is read), vehicle parameters $(L, w, \delta_{\max}, \dot{\delta}_{\max}, a_{\text{accel,max}}, a_{\text{brake,max}})$ (defaulting to passenger-car profile OR `ZOO-ackermann` $L = 0.50\text{ m}, w = 0.40\text{ m}, \delta_{\max} = 35^\circ$), and road friction $\mu$ + gravity $g = 9.80665\text{ m/s}^2$:
     - Compute discrete velocities $\mathbf{v}_k$, longitudinal acceleration $a_{x,k} = \frac{\mathbf{a}_k \cdot \hat{\mathbf{t}}_k}{1}$, lateral acceleration $a_{y,k} = v_k^2 \kappa_k$ (exact signed Menger curvature $\kappa_k = \frac{2 \det(\mathbf{p}_k - \mathbf{p}_{k-1}, \mathbf{p}_{k+1} - \mathbf{p}_k)}{\|\mathbf{p}_k - \mathbf{p}_{k-1}\|\|\mathbf{p}_{k+1} - \mathbf{p}_k\|\|\mathbf{p}_{k+1} - \mathbf{p}_{k-1}\|}$).
     - **Friction-Circle Violation:** $V_{\text{fric},k} = \max\!\left(0, \sqrt{a_{x,k}^2 + a_{y,k}^2} - \mu g\right)$ in $\text{m/s}^2$. Flags `"impossible-stop"` when $-a_{x,k} > \mu g$ and `"phantom-cornering"` when $|a_{y,k}| > \mu g$.
     - **Ackermann Curvature & Turning-Radius Violation:** $\kappa_{\max} = \frac{\tan \delta_{\max}}{L}$ ($= 1 / R_{\min}$; for `KA-266` $L=0.50, \delta_{\max}=35^\circ \Rightarrow R_{\min} = 0.714074\text{ m}, \kappa_{\max} = 1.400415\text{ m}^{-1}$). Computes $V_{\text{curv},k} = \max(0, |\kappa_k| - \kappa_{\max})$ and the lateral nonholonomic slip violation.
     - **Stopping-Distance Consistency Check:** Checks if predicted braking trajectory stops in $d < v_0^2 / (2 \mu g)$ (physically impossible under Coulomb friction $\mu$).
     - Emits exact per-trajectory `PhysicsLawfulnessScore` (all metrics with SI units `m/s^2`, `1/m`, `m`) + `ClaimProduct` (`Tested`, `D0` for analytic scorer given trajectories, `reality: no-claim`, authorization flags `false`).

## Acceptance criteria

- [ ] `crates/frob-worldmodel` builds cleanly via `rch` with zero warnings, zero `unsafe`, zero Python linked in Cargo, passes `check-layers` (`Layer::Core(4)`, rank 9) and `check-contracts`, and ships `CONTRACT.md` (10 sections) + the five `ADR-WM-0n-*.md` files named in Scope; `cargo tree -p frob-worldmodel -e normal --depth 1` lists only `frob-core` and `frob-weights` (no `fnp-*` or `ft-*` crate without its own admission record).
- [ ] `wm.load` admits a verified checkpoint bundle with `model_license.toml` and `frob.authorization/1` (`false`), and refuses missing/unapproved license (`FROB-REF-511`), corrupt manifest or `execution_authorized: true` (`FROB-REF-512`).
- [ ] The manifest carries every release-fact field of §2 with its source; `wm.load` admits a manifest whose optional facts are absent and refuses a present fact without a source (`FROB-REF-512`, `/manifest/source/<path>`); each verb of this bead refuses with `FROB-REF-512` naming `/manifest/<path>` when a fact it needs is absent, before any worker starts; `unknown` lineage values are handled fail-closed as §2 states; the `describe` handshake refuses a manifest/worker disagreement with `FROB-REF-512` and reports agreement as `measured:describe`.
- [ ] Track-A `SubprocessWorldModel` communicates cleanly over `frob.wm.ipc/1` with a deterministic echo/stub worker script, caches latents via the in-crate `.npy` codec + `BD-036` stride rule (cache hit skips worker re-invocation), catches worker crash/timeout (`FROB-REF-513`), catches D2 repeat drift (`FROB-REF-514`), and catches an input shorter than the manifest's `input.num_frames` (`FROB-REF-515`).
- [ ] No request the Rust side sends contains a host path, command, environment variable, URL or script; a job kind outside the closed list, an input digest mismatch, an unlisted or over-quota output file, and an output digest mismatch each end in `FROB-REF-513`.
- [ ] The bounded readers refuse every planted malformed input of the test plan (object dtype, oversized header, shape overflow, length mismatch, non-finite latent, traversal / duplicate / compressed / size-mismatched `.npz` member, oversized length prefix, missed deadline) with the code of §4 and no panic; each of the four fuzz targets survives the M0 smoke budget (10⁵ executions, seed 1) with `N37-05`'s oracle intact.
- [ ] Every `LatentCache` entry and every `Marked` derived tensor carries the join of its parents' marks; a latent of a `private:*` clip is private; the join is monotone over random derivation graphs; a private-lineage tensor in an export payload is refused with `FROB-REF-518` (`private-derived-tensor`) and dropped by `--redact-private`, without echoing its value.
- [ ] `wm.audit-physics` reproduces exact hand-calculated known answers: a constant-speed circular arc at $R = 1.373739\text{ m}$ (`KA-266`, $L=0.50, \delta=20^\circ$) gives curvature violation `0.0`; an impossible stop from $20\text{ m/s}$ in $10\text{ m}$ on wet asphalt ($\mu = 0.25, g = 9.80665 \Rightarrow d_{\min} = 81.577\text{ m}, a_{\text{req}} = 20.0\text{ m/s}^2 \text{ vs } \mu g = 2.4517\text{ m/s}^2$) reports exact friction violation `17.5483 m/s^2` (`rel < 1e-6`) and flags `impossible-stop`.
- [ ] `scripts/e2e/wm_airlock_and_audit.sh` exercises `wm.load`, `wm.infer` (cold + cache-hit), `wm.audit-physics`, and refusal negative controls end-to-end, logging each step with its inputs by digest and its outcome.

## Test plan

### Unit tests
`cargo test -p frob-worldmodel`:
- `load_verifies_license_manifest_and_refuses_511_512`: valid bundle loads; missing license → `511`; tampered SHA-256 → `511`; `execution_authorized: true` → `512`.
- `manifest_release_facts_roundtrip_and_sources`: a manifest with every §2 field round-trips canonically; a present fact with no `[source]` entry → `512` naming `/manifest/source/input.num_frames`.
- `manifest_absent_fact_refused_per_verb_512`: for each needed-field row of §2 (`wm.infer`, `wm.audit-physics`), removing one field gives `512` with pointer `/manifest/<path>` and `observed: "absent"`, and the stub worker's invocation counter stays 0.
- `manifest_unknown_lineage_is_fail_closed`: `backbone_cotrained_with_heads = "unknown"` is reported as co-trained and `example_clips_in_training = "unknown"` marks the example clips not-held-out.
- `describe_handshake_mismatch_refuses_512`: a stub worker reporting 8 input frames against a manifest of 16, a head shape `[6, 32, 2]` against `[6, 64, 2]`, and a write tap the manifest lacks each give `512` naming the field; agreement reports `measured:describe`.
- `ipc_worker_roundtrip_and_latent_cache_hit`: launches deterministic scratch worker, asserts `LatentCache` hit returns byte-identical `z_t` without re-invoking worker; verifies `BD-036` stride safety.
- `ipc_worker_crash_timeout_513_and_drift_514`: crashing worker → `513`; non-deterministic worker returning jittered float → `514`; 8-frame input when the manifest requires 16 → `515`.
- `ipc_request_has_no_host_path_command_or_env`: every request the Rust side builds for the three job kinds parses and contains only scratch-relative names matching the name grammar, no `/`, no `=` inside names, no URL scheme.
- `ipc_job_rules_513`: unknown job kind answered by the stub → `513`; input digest mismatch → `513`; an output file missing from the response list, a listed file larger than the quota, and a wrong output digest → `513`.
- `ipc_frame_length_cap_and_deadline_513`: a length prefix of 2 MiB is refused before allocation; a worker that writes half a frame and stalls is refused at the deadline.
- `npy_reader_rejects_object_dtype_and_oversized_header`: `|O` and a structured dtype are refused; a 70 KiB header is refused.
- `npy_reader_rejects_shape_overflow_and_length_mismatch`: shape `(2^31, 2^31, 8)` overflows the checked product; one trailing byte and one missing byte are refused.
- `npy_reader_finiteness_scan`: a latent containing NaN and one containing +Inf are refused; finite data passes byte-identically.
- `npz_reader_rejects_traversal_duplicates_compressed_and_size_mismatch`: members `../x.npy`, `/x.npy`, `a\\b.npy`, two members `z.npy` and `Z.npy`, a deflate member, a stored member whose declared uncompressed size differs from its compressed size, and a central-directory/local-header CRC disagreement are each refused; 257 members are refused.
- `npz_reader_accepts_numpy_savez_zip64_members`: a bundle written by `numpy.savez` (ZIP64 extra field on every member) is read byte-identically; the same bundle with a ZIP64 size above the per-array cap is refused.
- `fuzz_smoke_npy_reader`, `fuzz_smoke_npz_reader`, `fuzz_smoke_ipc_frame`, `fuzz_smoke_manifest_reader` (`tests/fuzz_smoke.rs`): 10⁵ executions each, seed 1, oracle of §4; `fuzz_replay_is_deterministic`: executions 0 to 999 of seed 7 give identical inputs twice.
- `mark_join_monotone_over_lineage`: property test over 1,000 random derivation graphs (seed 1): no derived mark lacks a namespace or licence of any ancestor.
- `latent_cache_entry_of_private_clip_is_private`: a `private:fixture` clip's cache entry, its taps and a covariance derived through `Marked::derive` all carry `private:fixture`; a `public` clip's entry carries none.
- `physics_audit_ka266_circular_arc_zero_violation`: $L=0.50\text{ m}, \delta=20^\circ, R=1.373739\text{ m}, v=1.0\text{ m/s}, \mu=0.85 \Rightarrow V_{\text{curv}} < 10^{-6}, V_{\text{fric}} = 0.0$.
- `physics_audit_tight_turn_violates_ackermann_rmin`: $R = 0.40\text{ m} < R_{\min} = 0.714074\text{ m}$ reports exact curvature excess $\frac{1}{0.40} - \frac{1}{0.714074} = 1.099585\text{ m}^{-1}$ (`rel < 1e-6`).
- `physics_audit_wet_impossible_stop_exact`: $v_0 = 20\text{ m/s}, d = 10\text{ m}, \mu = 0.25 \Rightarrow V_{\text{fric}} = 20.0 - 0.25 \cdot 9.80665 = 17.5483375\text{ m/s}^2$, flags `impossible-stop`.
- `physics_audit_phantom_cornering_exact`: $v = 15\text{ m/s}, R = 20\text{ m} \Rightarrow a_y = 11.25\text{ m/s}^2$ on $\mu = 0.85$ ($\mu g = 8.33565\text{ m/s}^2$) reports exact excess `2.91435 m/s^2`, flags `phantom-cornering`.
- `privacy_guard_blocks_raw_frame_export_518`: `private:*` clip with raw frame path triggers `FROB-REF-518` with zero PII echoed in message.
- `privacy_guard_blocks_derived_tensor_export_518`: a payload holding a latent, an anchor covariance and a Δz of private lineage (no raw frame) is refused with `518`, category `private-derived-tensor`; `redact_private_metadata` drops the three and keeps their digest tokens.

### End-to-end script and logging
`scripts/e2e/wm_airlock_and_audit.sh` (header `# e2e: bead=UWM-01 milestone=M0 labels=worldmodel,nexar gates=GATE-WM-01 seed=42 needs=cpu plants=absent-fact,object-dtype,npz-traversal,oversize-frame,host-path-request`; sources `scripts/e2e/lib.sh` of `STD-E2E`): creates a synthetic verified model bundle + deterministic stub `frob.wm.ipc/1` worker, runs:
```bash
frob wm load "$MODEL_DIR" --key wm01-load-1 --json
frob wm infer "$MODEL_ID" --clip "$CLIP_16F" --seed 42 --key wm01-inf-1 --json
frob wm infer "$MODEL_ID" --clip "$CLIP_16F" --seed 42 --key wm01-inf-2 --json
frob wm audit-physics "$MODEL_ID" --clips "$SYNTH_CLIPS" --mu 0.25 --key wm01-aud-1 --json
```
Steps (`e2e_step`), each logging its inputs by BLAKE3 digest (bundle, manifest, worker script, clip) and its outcome: `load`; `describe` (the first `wm.infer`, asserting `measured:describe` on every checked field); `infer-cold` and `infer-hit` (asserts the cache hit, the worker invocation count unchanged and byte-identical latents); `audit` (asserts exact `impossible-stop` & `phantom-cornering` metrics on synthetic trajectories with `e2e_assert_close`); `refusals`, which triggers the `FROB-REF-511`, `512`, `513`, `514` and `515` negative controls through the verbs with `e2e_expect_refusal`, among them a manifest stripped of `input.num_frames` (`512` from `wm.infer`, plant `absent-fact`), a stub worker answering with an object-dtype `.npy` (plant `object-dtype`) and one with a traversal `.npz` member (plant `npz-traversal`) (`513`), and a stub writing a 2 MiB length prefix (`513`, plant `oversize-frame`); `readers`, which runs `cargo test -p frob-worldmodel --test fuzz_smoke` and logs executions, panics and oracle violations per target with `e2e_metric`; `privacy`, which runs `cargo test -p frob-worldmodel -- privacy_guard` (the `518` screen is a library function here; the verb that raises it at the surface is `wm.export-audit`, whose script is `UWM-02`'s); and `request-form` (plant `host-path-request` makes the launcher put an absolute path in a request; `e2e_expect_caught` asserts the request check refuses it). Logs NDJSON per `STD-E2E` to `target/e2e-logs/wm_airlock_and_audit/<utc>.ndjson`.

### Known answers and negative controls
Known answers: `KA-266` $R = 1.373739\text{ m}, R_{\min} = 0.714074\text{ m}$; wet impossible-stop excess `17.5483375 m/s^2`; phantom-cornering excess `2.91435 m/s^2`. Negative controls: missing license (`511`); `execution_authorized: true` (`512`); present fact without a source (`512`); absent needed fact (`512`); `describe` mismatch (`512`); crashing worker (`513`); jittered nondeterministic worker (`514`); 8-frame clip against a 16-frame manifest (`515`); object-dtype `.npy`, traversal / duplicate / compressed `.npz`, oversized length prefix, over-quota output, input digest mismatch (`513`); private raw frame leak (`518`); private-lineage latent / covariance / Δz in an export payload (`518`); host path in a request (caught by the request check). These are planted inputs and planted workers; a planted defect in the readers themselves, if one is registered, goes in `crates/frob-conformance/registry/controls.toml` with the number the registry's seeding tool allocates (`N38b-05`) and is built under its own `nc-<nnnn>` feature, one control per build (convention 17). Determinism: D0 for physics scorer, manifest checks, readers and marks, D2 for worker inference.

## Considerations

- Keep Track A's worker protocol (`frob.wm.ipc/1`) completely model-agnostic so ANY video world model (the partner's 1B model, later sizes, V-JEPA2, Cosmos) plugs into `frob-worldmodel` without touching Rust core code: release facts live in the manifest, never in code.
- Ensure Drop impl on `SubprocessWorldModel` sends SIGTERM/SIGKILL to its child process group so zero orphan Python/GPU workers survive agent exit (`AGENTS.md` Rule 4).
- **Interim pieces and their owners (later milestones, so `related`, not `deps`).** The mark of §5 is interim for `N37-17` (M3; switch-over test `wm_mark_maps_onto_platform_lattice`). The job rules of §3 are this worker's form of `N37-14`'s rules (M3); when `N37-14`'s manifest schema lands, `frob.wm.ipc/1` requests are validated by its allowlist check as well, and `ipc_request_has_no_host_path_command_or_env` re-runs against it unchanged. The fuzz targets are in `N37-05`'s form (M1); when its driver lands, `cargo run -p frob-conformance --example fuzz -- --target <t> --executions 100000 --seed 1` drives the same four functions and `fuzz_smoke_matches_conformance_driver` asserts the same verdict counts as the in-crate loop; the 10⁷-execution campaign of GATE-SAFE-07 is `N37-06` (M2) and `BD-307` (M3). The export door is `N37-18` (M3); this crate's `518` screen is a content check that runs before it (`UWM-02`).
- An admission is never inherited (`N33a-07`): linking `fnp-io`, `fnp-linalg`, `ft-serialize`, `ft-nn` or any other foundation crate into this crate needs its own admission record citing a commit whose `Cargo.lock` contains it; `N33a-22` admits FrankenTorch CPU crates at M2 for `frob-learn` only.
- `N33c-10` and `N33c-13` (frob-fsim's referee job protocol and worker supervision, M0) are precedent for framing and supervision, not owners of this worker.

## References

`docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md`, `docs/adr/ADR-WM-01-two-track-airlock.md`, `docs/adr/ADR-WM-02-license-and-manifest-gate.md`, `docs/adr/ADR-WM-03-latent-cache-and-strides.md`, `docs/adr/ADR-WM-04-parity-oracle-and-kill-rule.md`, `docs/adr/ADR-WM-05-privacy-quarantine.md`, `crates/frob-worldmodel/src/npy.rs`, `crates/frob-worldmodel/src/license.rs`, `NWM-REF`, `VERBS-wm`, `BD-005`, `BD-010`, `BD-036`, `N36-20`, `N37-05`, `N37-06`, `N37-07`, `N37-14`, `N37-17`, `N37-18`, `N37-20`, `BD-307`, `N33a-07`, `N33a-22`, `N33c-10`, `N33c-13` (precedent), `UBR-01`, `UWSP-01`, `ZOO-ackermann` (`KA-266`, `KA-270`), `STD-E2E`.
