# Track-A world-model worker

`nexar_wm_worker.py` implements the Python side of the `frob.wm.ipc/1`
airlock. Its persistent job interface is a partial implementation of the
`UWM-01` and `UWM-02` staging beads. The current Rust `SubprocessWorldModel`
still uses the compatible one-shot interface described below.

## Rust checkpoint inference

`wm.infer` with `backend: "track-a"` loads an admitted local checkpoint
directory through `--mode nexar-hf`. The directory's manifest supplies the
frame window and default read taps. Its license file must pin every runtime
file, including `config.json`, `model_manifest.toml`, checkpoint weights and
local Python code. External-repository `auto_map` references are refused.

For a prepared video tensor, the clip descriptor can name a numeric NPY file:

```json
{
  "clip_id": "window-001",
  "dataset_scope": "public",
  "fps_num": 8,
  "fps_den": 1,
  "frames_npy": "window.npy",
  "frame_axis": 1
}
```

Relative NPY paths are resolved beside the clip descriptor. `frame_axis`
explicitly identifies the temporal dimension: axis 1 is appropriate for an
already prepared `[batch, time, channels, height, width]` tensor. The array
must contain exactly the manifest's frame count at that axis and match its
frame rate. The Rust launcher preserves all axes and the float32 or float64
dtype; it does not infer a layout, normalize pixels, crop, resize, pad or
truncate a prepared tensor. The worker then checks the checkpoint's declared
input contract. Files must be regular, finite numeric NPY arrays with rank
one through six and fit the 256 MiB serialized input limit.

Use either `frames_npy` with `frame_axis` or the existing two-dimensional
`frames` field. Generated `frame_count`/`frame_dim` fixtures require an
explicitly synthetic model and synthetic dataset scope. Track-A synthetic
fixtures use model names such as `synthetic:worker-protocol`; other symbolic
names cannot silently fall back to synthetic checkpoint results.

Inference results include the actual `model_weight_id`, `synthetic_label`,
`cache_hit`, `latent_cache_key` and `padded_window`. Cache identity includes
the input contents and tensor interpretation, seed, ordered taps, worker
identity and dataset scope. The one-shot Rust interface still requires the
scalar speed and collision-risk heads; generic declared heads use the
persistent Python interface below.

## Persistent jobs

The launcher creates a private scratch directory, stages the input arrays,
and starts one worker:

```sh
python3 scripts/workers/nexar_wm_worker.py \
  --mode synthetic --serve --scratch-dir /path/to/job-scratch
```

Each request and response is a four-byte unsigned little-endian length
followed by UTF-8 JSON. Persistent frames are limited to 1 MiB; arrays travel
in files. The worker flushes one response per request and remains alive until
a successful `shutdown` or clean EOF. It recovers from rejected requests;
truncated or oversized framing terminates it with exit code 2.

The four jobs are:

| Job | Inputs and parameters | Result |
| --- | --- | --- |
| `describe` | Empty `inputs` and `params` | Backend input, head, tap and initialization capabilities |
| `infer` | One hash-checked NPY input; `seed`, `tap_layers`, `init`, `init_seed` | Declared prediction heads and a list of generated latent and head files |
| `infer-edit` | The `infer` input and parameters plus `tap`, `alpha`, and authenticated `edit` arrays | Predictions and read taps after a causal activation edit; live backend only |
| `shutdown` | Empty `inputs` and `params` | Acknowledgement, model release and process exit |

For example, an inference request is:

```json
{
  "schema": "frob.wm.ipc/1",
  "job": "infer",
  "job_id": "window-001",
  "inputs": [{"name": "frames.npy", "blake3": "<64 lowercase hexadecimal digits>"}],
  "params": {
    "seed": 42,
    "tap_layers": ["block_mid", "block_final"],
    "init": "pretrained",
    "init_seed": 0
  },
  "output_quota_bytes": 536870912
}
```

The example tap names belong to the explicitly synthetic backend. Live tap
names must come from the selected checkpoint. Seeds are unsigned 64-bit
integers; decimal strings are accepted for interoperability with Rust's
canonical encoding of integers larger than the exact JSON integer range.

Successful responses have `status: "ok"`, the original `job` and `job_id`,
`model_mode`, constant-false authorization flags, and `outputs`. Each output
has a scratch-relative `name`, `bytes` and `blake3`; this inventory includes
every generated tap and declared-head file. Latent files are named
`<job_id>.<tap-with-slashes-replaced-by-underscores>.npy`. Use a new job ID
for each inference that writes files; existing files are never overwritten.
The caller must check the response status before using predictions or files.

The closed-loop gym requests `params.head_sidecars: false` for raw `infer`
jobs on generic checkpoints with declared heads. This requires an empty
tap list and exactly one scalar speed in `m/s` and one scalar collision
risk in `1`. The worker resolves their declared output paths and returns
`speed_mps` and `collision_risk` inline with an empty file inventory.
Omit this option for generic capture, interventions and the Python session
client, which verify prediction files against the full declaration.

Requests cannot supply a host path, command, environment, URL or script.
Input files must be regular files directly inside scratch, not symlinks.
The input digest is checked before inference. Duplicate JSON keys, unknown
fields, colliding output names and invalid parameters are refused. Output
quotas are checked before publishing arrays. A rejected request has no
listed outputs and carries `error.code: "FROB-REF-513"`; an input checksum
failure has `status: "input-digest-mismatch"`. Refusal messages do not echo
input values or host paths.

Synthetic mode needs only Python's standard library and the checked-in
`tools/oracle/design_canon/blake3_ref.py` transport-hashing implementation.
It produces deterministic synthetic predictions and `[1, latent_dim]`
arrays. These are test data, not physical or learned-model evidence.

Live workers, the Python session client and the offline capture, fitting and
analysis commands use the single-threaded, in-process `blake3` binding when
their interpreter has it installed. Both hashing implementations read the
same bounded chunks from the same open file descriptor. The checked-in
reference remains the fallback and handles synthetic IPC. For large video
windows, install the binding in both the client and worker environments so
that staging and verification fit within the request timeout. On the kitchen
runtime's macOS arm64 CPython 3.12 environment, install the pinned wheel with

```sh
printf '%s\n' 'blake3==1.0.12 --hash=sha256:6e260c7c2757b443df42696c7bf1ad70fa3ae0ea9b50bfbac068d6bb608942ff' |
  uv pip install --python ~/projects/badas3/.venv/bin/python \
    --only-binary=:all: --require-hashes --no-deps -r -
```

## Python session client

`nexar_wm_client.WorkerClient` launches and supervises a persistent worker,
stages numeric inputs, and authenticates its output files. This lets a local
experiment reuse one loaded checkpoint across many inference jobs. Run it from
the repository with the numerical dependencies installed:

```python
from pathlib import Path
from scripts.workers.nexar_wm_client import WorkerClient

scratch = Path("/tmp/my-wm-session")
scratch.mkdir(mode=0o700)  # Choose a new directory for each experiment.
with WorkerClient(model_dir="/path/to/admitted-checkpoint", scratch_dir=scratch) as client:
    frames = client.stage_file("frames.npy", "/path/to/prepared-window.npy")
    described = client.request("describe", "description")
    taps = described["description"]["taps"]["read"][:1]
    result = client.request("infer", "baseline", inputs=[frames], params={
        "seed": "42", "tap_layers": taps, "init": "pretrained", "init_seed": "0",
    })
    predictions = {
        name: client.read_array(head["output"])
        for name, head in result["heads"].items()
    }
    client.request("shutdown", "shutdown")
```

For BADAS3, call `describe` before inference. The worker advertises
`head_sidecars: true`, and the client requests a verified NPY file for each
of the four declared heads on both `infer` and `infer-edit`. Speed and risk
have shape `[1]`. Ego path and candidate trajectories use the sizes from the
checkpoint configuration. Read them through `result["heads"][name]["output"]`
as above. Raw IPC callers can request the same files with
`params.head_sidecars: true`. Omitting that flag retains inline head values
and tap-only files for existing callers.

`stage_file` snapshots a float32 or float64 NPY file; `stage_array` accepts a
NumPy array of either dtype. Neither overwrites existing files. `read_array`
loads the exact immutable byte snapshot whose digest was verified, preserving
shape, layout and dtype. Its independent NPY parser checks header, dimensions,
finite numeric values and exact payload length before NumPy creates a view.

The client checks response schema and job identity, constant-false
authorization flags, unique output names, aggregate byte quota, every file's
length and BLAKE3 digest, and head-to-file shape consistency. Both inference
jobs must return one file per requested tap and no extra activation files.
The client matches tap files by job and escaped layer name in any order. A well-formed
worker refusal raises `WorkerRefusal` and leaves the session usable; malformed
responses, authentication failures and timeouts stop the process group. The
client bounds framed I/O and retained stderr, drains stderr during requests,
and reaps its child and descendants when the context exits. An explicit
successful shutdown also requires a successful worker exit.

The default request timeout is 60 seconds and the default output quota is
512 MiB per job. Individual arrays retain the worker's 256 MiB limit. These
limits apply to this session protocol; callers must still use the repository's
machine envelope for checkpoint memory, CPU and device resources. The local
checkpoint must already have passed admission before invoking this client.

## Declared input tensors

Live checkpoints can declare the tensor their forward method accepts in the
configuration's `input` object:

```json
{"input":{"dtype":"<f4","rank":5,"shape":[1,8,3,224,224]}}
```

These dimensions are illustrative. They come from the selected checkpoint;
the worker has no assumed video window, channel order or image resolution.
The supported declared dtypes are little-endian float32 (`<f4`) and float64
(`<f8`), with integer rank from zero through six. An optional `shape` is an
exact list of dimensions with that rank. `describe` validates and returns
the same declaration that inference enforces.

The authenticated NPY tensor must already have the declared rank and, when
specified, shape. The worker converts its values to the explicitly declared
dtype before passing them to the model. This permits float64 transport into
ordinary float32 checkpoints. Both the incoming and converted arrays must
fit the array byte limit; values that overflow or become non-finite during
conversion are refused before hooks or the forward pass run. The worker
preserves tensor axes and performs no reshape, squeeze, image resize,
normalization or channel permutation. Callers supply already prepared frames.

For older checkpoints with no `input` key, the incoming numeric dtype and
shape are preserved and `describe` reports an empty input description. A
present declaration must contain `dtype` and `rank`; a malformed or empty
declaration is refused. Input metadata beyond the tensor contract is retained
in `describe` and does not implicitly request a preprocessing operation.

## Seeded random-backbone controls

Live `nexar-hf` jobs accept `init: "random"` to construct the local checkpoint's
architecture from its configuration with new random weights. `init_seed`
determines those weights; `seed` independently determines inference randomness.
The initialization seed is applied immediately before construction, and the
inference seed is reapplied immediately before the forward pass. Strict PyTorch
deterministic algorithms are enabled; an unsupported nondeterministic operation
fails the job.

The session retains one model at a time. Repeating the same initialization
reuses it; changing mode or random initialization seed releases it and loads
the requested model. Returning to `pretrained` reloads the local weights,
so a random-control request never overwrites the pretrained checkpoint.
`describe` preserves the resident model. Its `supports_random_init` field
reports adapter support; the selected checkpoint must still support construction
from its configuration. Synthetic mode reports this capability as unavailable
because its hash-derived outputs are not a pretrained architecture.

Successful inference responses include `initialization: {"mode":"pretrained"}`
or `initialization: {"mode":"random","seed":"42"}`. Record this identity with
the input digest, inference seed and model identity when comparing controls.
The random seed is returned as a decimal string to preserve all 64 bits.

Missing or non-finite required heads and non-finite tap activations are refused
before files are published; absent heads are never interpreted as zero.

## Declared prediction heads

Persistent live jobs use the checkpoint configuration's `heads` declarations.
Each head has a unique safe `name`, a `kind` (`speed`, `ego-path`,
`collision-risk`, `trajectories`, `action` or `other`), and an exact
`output_shape`. Optional `unit` and `frame` metadata must be strings.
For example:

```json
{
  "heads": [
    {"name": "velocity", "kind": "speed", "output_shape": [], "unit": "m/s"},
    {"name": "ego_path", "kind": "ego-path", "output_shape": [3, 2], "unit": "m"},
    {"name": "candidates", "kind": "trajectories", "output_shape": [2, 4, 2], "unit": "m"}
  ]
}
```

By default, each name is a literal key or attribute of the model's forward
result. An optional `output_path` selects a head from a nested result while
keeping its logical name stable. For example, a model returning
`{"predictions": {"motion": (speed, path), "risk": risk}}` can declare:

```json
{
  "heads": [
    {"name": "ego_speed", "kind": "speed", "output_shape": [], "unit": "m/s",
     "output_path": ["predictions", "motion", 0]},
    {"name": "ego_path", "kind": "ego-path", "output_shape": [3, 2], "unit": "m",
     "output_path": ["predictions", "motion", 1]},
    {"name": "risk", "kind": "collision-risk", "output_shape": [], "unit": "1",
     "output_path": ["predictions", "risk"]}
  ]
}
```

Paths use literal mapping keys and zero-based tuple/list indices, including
named mapping fields of Hugging Face `ModelOutput`. An explicit empty path
`[]` selects the entire result, supporting a single-head model that returns
a tensor directly. Paths have at most 16 components; string keys have at most
128 characters and integer indices range from zero through 2³¹. Booleans,
attribute traversal, and indexing into a tensor are not supported. `describe`
returns the validated path for each head. Missing or incompatible paths refuse
the job before output files are published.

Selectors work in persistent `infer` and `infer-edit` jobs and in compatible
one-shot scalar extraction. The worker preserves the exact declared dimensions.
Values must be finite floating-point arrays or scalars with exactly the declared
shape. Each head is serialized as a float64 NPY file
named `<job_id>.head.<name>.npy`; a scalar declaration `[]` produces a scalar
array, not a one-element vector.

The response's `heads` map associates each logical name with
`{"kind":"ego-path","shape":[3,2],"output":{"name":"...","bytes":176,"blake3":"..."}}`.
The same file descriptors appear in `outputs`, after the tap outputs. Prediction
arrays stay outside the JSON frame; the caller must verify their lengths and
digests before loading them.

At most 256 heads may be declared. Head and tap names share collision,
case-folding and existing-file checks before inference. They also share the
output quota, which counts complete serialized NPY files including headers.
All requested outputs are validated and serialized before any are published.

An explicit `"heads": []` declares a latent-only model and returns an empty
`heads` map. An absent `heads` key preserves the legacy requirement for scalar
`speed_mps` and `collision_risk`; a malformed present declaration is refused.
The one-shot interface retains its existing scalar extraction and filenames.

The optional JSON convenience fields `speed_mps` and `collision_risk` are
emitted only for a unique eligible scalar declaration: kind `speed` with
`unit: "m/s"`, or kind `collision-risk` with `unit: "1"`, respectively.
Wrong or absent units, array-valued heads, and ambiguous scalar declarations
omit the convenience field while retaining the generic head files. The worker
does not invent values or perform implicit unit conversion.

## Structured activation outputs

A read or write tap can select a tensor inside a module's structured output.
Declare the selection in the checkpoint configuration, alongside its read
and write capabilities:

```json
{
  "taps": {
    "read": ["encoder.block"],
    "write": ["encoder.block"],
    "outputs": {"encoder.block": ["hidden_states", 1, "latent"]}
  }
}
```

The example selects `output["hidden_states"][1]["latent"]`. String segments
select literal mapping keys; nonnegative integer segments select sequence
items. An empty path selects the module's entire output, which must be a
tensor. A path has at most 16 segments; string keys have at most 128
characters, and integer indices are at most 2³¹. Boolean indices are
invalid. At most 256 selectors may be declared, each for a readable tap.
Selectors come from the loaded checkpoint configuration, and
`describe` returns them in `taps.outputs`. An inference request continues to
name only the admitted tap.

Read captures and causal edits use the same selected tensor. A write edit
rebuilds the containers along that path, preserving their types and all
unselected values. Writable containers are ordinary dictionaries, lists,
tuples and Hugging Face `ModelOutput` objects with matching attribute and
mapping access. A zero edit returns the original output object, preserving
its identity as well as tensor bytes. Missing keys, out-of-range indices,
invalid selectors and non-tensor leaves fail without publishing outputs;
hooks are removed so the session can accept a subsequent request.

An edited response includes the explicit `output_path` and binds it into
the edit digest. Selecting a different output therefore identifies a
different intervention, even with the same edit factors and anchor.

Checkpoints without a selector retain the existing direct-tensor or first
tuple/list-element convention. The worker never guesses a mapping key or
flattens a structured output into a different tensor.

## Selecting a call of a reused layer

When a model calls the same module more than once, `taps.invocations`
selects the exact call to capture or edit. Indices start at zero and count
that module's forward-hook invocations within one inference:

```json
{
  "taps": {
    "read": ["shared_block"],
    "write": ["shared_block"],
    "outputs": {"shared_block": ["hidden_states"]},
    "invocations": {"shared_block": 1}
  }
}
```

This declaration selects the `hidden_states` tensor from the second call
of `shared_block`. Both the read capture and the causal edit use that call.
Other calls retain their original outputs and need not have the same
structure or dimensions. The selected capture records the activation after
any edit, while downstream prediction heads reflect its propagated effect.

Counters reset on every inference, including after a failed request. If a
requested call does not occur, the job refuses before publishing output
files. Invocation declarations accept at most 256 readable tap names and
exact integer indices from zero through 2³¹; booleans are invalid.
`describe` returns the declarations, and edited responses include the
selected `invocation` alongside any `output_path`, binding both into the
edit digest.

Without an invocation selector, the existing behavior is preserved: reads
capture the final call, and edits apply to every call of the selected module.
An explicit selector is required to isolate one call of a shared layer.

## Causal activation edits

The live backend accepts `infer-edit` to intervene on a module's output and
continue the forward pass. The checkpoint configuration must explicitly list
the selected module in both `taps.read` and `taps.write`; `describe` exposes
only their valid intersection as writable. Synthetic mode has no writable
taps and refuses this job with `status: "unsupported-job"`.

Use the same frame descriptor and inference parameters as `infer`, adding:

```json
{
  "tap": "encoder.block",
  "alpha": 1.0,
  "edit": {
    "u": {"name": "u.npy", "blake3": "<64 lowercase hexadecimal digits>"},
    "v": {"name": "v.npy", "blake3": "<64 lowercase hexadecimal digits>"},
    "anchor": {"name": "anchor.npy", "blake3": "<64 lowercase hexadecimal digits>"}
  }
}
```

These fields belong inside `params`. `U` and `V` have shape `(d, k)`, where
`d` is the activation's final dimension. The anchor is a `(d,)` vector or
has exactly the activation's shape. The worker applies the row-vector update
`h' = h - alpha * ((h - anchor) @ V) @ U.T`, then passes the edited tensor
to downstream modules. Requested read taps capture the post-edit value.
Factors and anchor must already be expressed in raw activation coordinates.

The update uses bounded float64 low-rank products on CPU and returns to the
original tensor's dtype and device, checking finiteness after the conversion.
The dose must be finite and lie in `[0, 1]`. Validated zero-dose and zero-factor
controls retain the original tensor. Legacy selection supports tensor outputs
and plain tuple/list outputs whose first element is a tensor. Declared output
paths select the supported nested containers described above. The selected
write hook must actually execute. Every hook is
removed after success or failure, so a later ordinary inference is unedited.

Live frame and edit arrays are loaded from the exact bytes whose BLAKE3 digest
was checked. Accepted NPY files use version 1.0 or 2.0, little-endian float32
or float64, headers no larger than 64 KiB, rank at most six, dimensions at
most `2^31`, and at most 256 MiB per file. Payload lengths must match exactly;
object arrays, trailing data and non-finite values are refused. Edit shapes,
intermediate allocations and captured outputs are checked before publication.

Successful edited responses also include
`edit: {"tap":"encoder.block","alpha":1.0,"blake3":"<digest>"}`.
The digest binds the verified content hashes of `U`, `V` and anchor, the tap,
and the dose's little-endian float64 bytes. It is independent of scratch
filenames and job IDs. Callers must include it in edited-cache identities.

## Fit intervention factors from training activations

`nexar_wm_factors.py` fits the raw-coordinate factors consumed by `infer-edit`.
Its NumPy API takes **training rows only**: raw mean-pooled activations `(N, D)`
and scalar `(N,)` or joint `(N, K)` targets. Centering, population standard
deviations, covariances and ridge readouts all use those rows:

```python
from scripts.workers.nexar_wm_factors import fit_intervention_factors

factors = fit_intervention_factors(
    train_latents, train_targets,
    method="leace", ridge_alpha=1e-6, random_controls=32, seed=42,
)
edited = base_latents - (base_latents - factors["anchor"]) @ factors["v"] @ factors["u"].T
```

`method="leace"` constructs the concept eraser. `method="interchange"` uses
the Haufe encoding pattern, rather than the ridge filter, as the edit
direction; replace its training-mean anchor with the source's **raw**
activation. The affine per-token edit commutes with mean pooling. Erasure of
the pooled linear code does not establish erasure of token-level or nonlinear
information.

Primary and random factors are already in raw coordinates. Each random arm
has the same fitted rank and is sampled by seeded Gaussian/QR in the retained
whitened covariance space. `filters` remain in standardized coordinates:
`((h - mean) / scale) @ filters + target_mean` is the fitted readout.
Diagnostics record actual ranks, constant features and projection residuals.

The default is **regularized LEACE**: `ridge_alpha` is added to the population
covariance, not the unnormalized sum of squares. The minimum-distortion
interpretation uses that regularized metric. Zero selects the unregularized
construction; singular feature covariances use their retained support.
Absent or dependent concept information refuses with its actual rank.

Inputs are bounded to 65,536 samples, 1,024 features, 64 targets and 64 random
controls. Use the enclosing machine envelope for CPU, memory and time limits.
Seeded factors reproduce in the same numerical environment; no cross-BLAS
bit-identity is claimed. `factorize_covariances` exposes the construction from
population moments for independent known-answer checks.

This implements the fitting portion of UWM-08. Callers must select disjoint
training and held-out groups before using this API. Held-out re-probing,
token-level checks, nuisance specificity, lawful-target calibration,
uncertainty, self-repair and causal-use verdicts remain separate work.

### Capture a fitting dataset from checkpoint windows

`nexar_wm_capture.py` captures a selected read tap and every declared prediction
head from prepared windows through one persistent pretrained checkpoint worker.
It writes pooled `latents.npy`, `targets.npy` and `fit-inputs.json`, which the
factor preparation command below can consume directly. No hand-built activation
matrix is needed.

Supply a `frob.wm.capture-inputs/1` manifest with named windows, digest-bound
frame tensors, labelled targets, group identifiers and a frozen split. At least
four windows must belong to training groups; held-out groups must be nonempty,
disjoint from training groups, and together cover every observed group:

```json
{
  "schema": "frob.wm.capture-inputs/1",
  "tap": "encoder.block",
  "cases": [
    {"name": "a0", "group_id": "drive_a", "frames": {"path": "a0.npy", "blake3": "<64-character digest>"}, "target": 10.0},
    {"name": "a1", "group_id": "drive_a", "frames": {"path": "a1.npy", "blake3": "<64-character digest>"}, "target": 12.0},
    {"name": "b0", "group_id": "drive_b", "frames": {"path": "b0.npy", "blake3": "<64-character digest>"}, "target": 14.0},
    {"name": "b1", "group_id": "drive_b", "frames": {"path": "b1.npy", "blake3": "<64-character digest>"}, "target": 16.0},
    {"name": "c0", "group_id": "drive_c", "frames": {"path": "c0.npy", "blake3": "<64-character digest>"}, "target": 18.0},
    {"name": "c1", "group_id": "drive_c", "frames": {"path": "c1.npy", "blake3": "<64-character digest>"}, "target": 20.0}
  ],
  "split": {"train": ["drive_a", "drive_b"], "heldout": ["drive_c"]}
}
```

Replace the digest placeholders using `nexar_wm_client.hash_file` on each exact
NPY file. Paths resolve beside the manifest. Targets may be scalars or numeric
vectors of the same width across all cases. Capture supports up to 256 windows
and 64 targets, with target width no larger than the selected feature width.
Staging preserves the original NPY bytes. For BADAS3, capture and intervention
campaigns accept a raw `[time, height, width, 3]` RGB window. The time axis must
match the checkpoint's frame count. Use floating pixels in `[0, 1]`, or exact
integer-valued float pixels up to 255. A floating window whose maximum is at
most 1 is interpreted as normalized RGB. The worker uses the checkpoint's
video processor to resize and normalize raw RGB.

You can also supply a prepared `[1, 3, time, height, width]`,
`[3, time, height, width]`, or `[1, time, 3, height, width]` BADAS3 tensor with
the configured spatial dimensions. These layouts bypass the video processor.
For other checkpoints the declared input rank, dtype and optional shape apply.

```sh
sh scripts/lib/envelope.sh disk-preflight /tmp 1 &&
sh scripts/lib/envelope.sh run --mem-gib 4 --cores 2 --wall-s 330 -- \
  env OPENBLAS_NUM_THREADS=2 OMP_NUM_THREADS=2 MKL_NUM_THREADS=2 \
  python3 scripts/workers/nexar_wm_capture.py \
    --model-dir /path/to/admitted-checkpoint \
    --manifest /path/to/capture-inputs.json \
    --mark private:partner --seed 42 --out-dir /tmp/captured-windows
```

All frame files are authenticated and staged before the worker starts. After
`describe`, every staged window is checked against the checkpoint input contract
before the first forward pass. Capture requires a readable tap; intervention
campaigns additionally require that tap to be writable.

One pooled vector is produced per window by averaging every axis before the
final feature axis. Original tap shapes and all original head/tap arrays are
retained, alongside the pooling rule and observed tap selector. This defines
the pooled representation used for fitting; it does not verify token-level
erasure. A supplied `tap_selection` must match the observed selector exactly.
An optional `model_weight_id` remains a declaration, and group labels do not
attest independent recordings.

Successful completion publishes `capture.json` last, after worker shutdown,
input and lineage checks, and authentication of retained outputs. The CLI's
success result identifies `fit-inputs.json`; pass that file to the fitter using
`--manifest /tmp/captured-windows/fit-inputs.json`. The capture report records
per-window raw heads and activations, hashes, split, pooling and configuration
identities. It does not attest the checkpoint's actual weight identity.

Marks join the manifest, every frame, and checkpoint metadata. Copied inputs,
raw worker outputs, pooled arrays, targets, manifests and sidecars all count
toward the aggregate output quota and inherit the joined restrictions.
Defaults are 512 MiB for input bytes, 2 GiB for retained output bytes, 512 MiB
per forward's generated arrays, 8 MiB for generated metadata and 300 seconds
for the complete capture. Individual NPY files remain limited to 256 MiB.
Use the explicit quota flags and enclosing machine envelope for the intended
checkpoint and dataset.

### Prepare authenticated factor files

`nexar_wm_fit.py` connects that numerical API to the existing experiment and
campaign commands. Supply an input manifest with the raw pooled activation
matrix, targets, one group identifier per row, and a frozen group split:

```json
{
  "schema": "frob.wm.intervention-fit-inputs/1",
  "tap": "encoder.block",
  "latents": {"path": "pooled-latents.npy", "blake3": "<64-character digest>"},
  "targets": {"path": "speed-targets.npy", "blake3": "<64-character digest>"},
  "groups": ["drive_a", "drive_a", "drive_b", "drive_b", "drive_c", "drive_c"],
  "split": {"train": ["drive_a", "drive_b"], "heldout": ["drive_c"]}
}
```

Relative paths resolve beside the manifest. Compute each digest from the
exact NPY file using `hash_file` in `scripts.workers.nexar_wm_client`; replace
the example placeholders with those digests. Activations must have shape
`(N, D)` and targets `(N,)` or `(N, K)`. Little-endian float32 and float64,
including Fortran-order NPY arrays, are supported; object arrays, non-finite
values, trailing data and unsupported layouts refuse.

Train and held-out groups must be nonempty, disjoint, and cover every observed
group exactly once, with no absent group in either list. A group may have
many rows, and rows need not be contiguous. At least four rows must belong
to training groups. The command validates the split before opening arrays,
authenticates their contents, then passes **only training rows** to the fitter.
Changing held-out activations or labels cannot change the fitted arrays.
Select the regularization and rank tolerance before inspecting held-out
effects; this command does not choose them using validation data.

For example:

```sh
sh scripts/lib/envelope.sh disk-preflight /tmp 1 &&
sh scripts/lib/envelope.sh run --mem-gib 4 --cores 2 --wall-s 330 -- \
  env OPENBLAS_NUM_THREADS=2 OMP_NUM_THREADS=2 MKL_NUM_THREADS=2 \
  python3 scripts/workers/nexar_wm_fit.py \
    --manifest /path/to/fit-inputs.json --method leace \
    --ridge-alpha 1e-6 --random-controls 16 --seed 42 \
    --mark private:partner --out-dir /tmp/speed-factors
```

The new output directory contains `u.npy`, `v.npy`, `anchor.npy` (the raw
training mean), normalization/readout arrays, and one U/V pair per random
control. With controls enabled, `control-arms.json` is directly consumable
by `nexar_wm_interventions.py --control-arms`. Zero controls omit that file.
`fit.json`, schema `frob.wm.intervention-fit/1`, records the input and output
digests, selected training and held-out rows/groups, fit settings, tap,
normalization, numerical diagnostics, and the artifact inventory.

Use those files in an existing experiment:

```sh
python3 scripts/workers/nexar_wm_interventions.py \
  --model-dir /path/to/admitted-checkpoint \
  --frames-npy /path/to/heldout-window.npy \
  --u /tmp/speed-factors/u.npy --v /tmp/speed-factors/v.npy \
  --anchor /tmp/speed-factors/anchor.npy \
  --control-arms /tmp/speed-factors/control-arms.json \
  --tap encoder.block --mark private:partner \
  --out-dir /tmp/speed-erasure-observations
```

Apply the experiment's enclosing machine envelope described below. For
interchange, prepare with `--method interchange` and replace `--anchor` with
`--source-frames-npy` pointing to another held-out window. Campaigns use the
same U/V and control manifest, with each case selecting its held-out frames
and source or training-mean anchor.

Optional manifest fields `tap_selection` (`output_path` and/or `invocation`)
and `model_weight_id` record caller declarations. They do not attest how the
activations were obtained or establish the checkpoint's identity. Match the
declared tap and selectors to the checkpoint used for measurement. Group
labels likewise do not independently establish that two drives are unrelated;
the report explicitly distinguishes checked split membership from provenance.

Every generated array, control manifest and report receives a mark sidecar.
Restrictions join both adjacent input-sidecar conventions and the manifest's
sidecars; a public declaration cannot remove inherited private namespaces or
licences. Input identities and lineage are checked again before publication.
Changed inputs, invalid fits, exhausted budgets and existing output directories
refuse without publishing a successful `fit.json`.

The input manifest and arrays share a 512 MiB default byte budget, configurable
with `--input-quota-bytes`; each individual NPY retains the client's
256 MiB cap. Input mark sidecars have their existing separate metadata bounds.
All generated files, including JSON and mark sidecars, share a 512 MiB default
budget (`--output-quota-bytes`). Both quota settings accept up to 16 GiB without
loosening the per-array bounds. Numerical dimensions have the tighter limits
listed above. `--wall-time-s` defaults to 300 seconds, with checks between
operations; the enclosing envelope bounds time spent inside a numerical
operation. This preparation command emits no held-out score or causal verdict.

### Run a campaign from a fitted bundle

`run_fitted_campaign` and `--fit-bundle` consume the fitter's `fit.json` directly.
The bundle supplies the primary factors, matched random controls, intervention
tap and declared training/held-out split. They cannot be overridden with manual
factor, tap, control or anchor arguments. Ordinary manual experiments and
campaigns retain their existing interfaces.

For a LEACE bundle, a case manifest contains the prepared window and its
declared group. The default `--split-role heldout` requires held-out groups.
The runner automatically uses the raw training mean as the primary and random
arms' anchor:

```json
{
  "schema": "frob.wm.intervention-cases/1",
  "cases": [
    {"name": "drive-c-window-1", "group_id": "drive_c", "frames_npy": "heldout-window.npy"}
  ]
}
```

For an interchange bundle, each case additionally requires
`"source_frames_npy": "heldout-source.npy"` and
`"source_group_id": "drive_c"`. Both the base and source groups must occur in
the fitted split's held-out group list. Unknown or training groups refuse
before any case tensor is opened or a worker starts. Relative tensor paths
resolve beside the case manifest.

```sh
python3 scripts/workers/nexar_wm_interventions.py \
  --model-dir /path/to/admitted-checkpoint \
  --fit-bundle /tmp/speed-factors/fit.json \
  --cases /path/to/heldout-cases.json \
  --mark private:partner --seed 42 \
  --out-dir /tmp/fitted-campaign
```

Use the same enclosing machine envelope as other checkpoint experiments.
The campaign seed governs forward passes; it is independent of the seed used
earlier to draw random-control factors. Zero-control bundles are supported.

For separate edited-training observations, LEACE campaigns also accept
`--split-role train`. Every case must then belong to the fitted training groups;
mixed, held-out or unknown groups refuse before inference. The fit itself is
unchanged. The report records the explicit training role and does not claim
held-out membership. This option requires `--fit-bundle` and is unavailable for
interchange. Each campaign remains bounded to 64 cases. The readout analysis
below can combine several training campaigns when a capture has more rows.

Before inference, the runner checks every inventoried factor, normalization
array and control manifest against its recorded byte length and digest. Files
must be regular bundle-local files; traversal, symlinks, inconsistent tensor
dimensions and substituted descriptors refuse. Factors are consumed from the
authenticated immutable snapshots. A supplied tap selector must match the
checkpoint description exactly, including an empty output path or invocation
zero. An absent selector declaration remains explicitly unbound.

The campaign report includes `fit_bundle`, containing the fit-report digest,
artifact identities, method, declared rank, split and membership checks. The
bundle's internal private/licence mark is joined with all adjacent sidecars,
case inputs and checkpoint marks. The fitted bundle and its lineage are
rechecked before publication, including after report serialization.

These checks establish byte identity and consistency of declared group labels.
They do not authenticate a declared weight identity, prove independent drives
or recompute the fitter's rank/duality diagnostics. `model_identity_attested`
and `group_provenance_attested` remain false. The measurements are observations;
held-out re-probing, lawful-target calibration and causal-use verdicts remain
separate work.

### Analyze captured, fitted intervention campaigns

`nexar_wm_analysis.py` completes the capture → fit → campaign → effect-analysis
path without running the checkpoint again. It authenticates the three reports,
checks their shared split, selectors and factor identities, and computes each
effect from retained prediction arrays. The scalar summaries in the campaign
report are not used as measurements.

```sh
python3 scripts/workers/nexar_wm_analysis.py \
  --capture /tmp/checkpoint-capture/capture.json \
  --fit-bundle /tmp/speed-factors/fit.json \
  --campaign /tmp/fitted-campaign/report.json \
  --alpha 1 --effect-floor 1e-8 \
  --pairing-unit group --aa-arm 0 \
  --mark private:partner --out-dir /tmp/erasure-analysis
```

Use the enclosing machine envelope described below. `--alpha` selects one
already measured dose. `--effect-floor` is required: supply the positive floor
chosen for the experiment in normalized effect units; the example value is not
a universal tolerance. The command records these analysis choices but cannot
attest that they were chosen before seeing results. It accepts LEACE and
interchange bundles with at least one fitted random arm. Interchange requires
explicit activation tolerances and accounts for shared source recordings as
described below. Calibrated physical doses and lawful-target slopes remain
separate work.

For each head, the normalization denominator is the population trace covariance
of its **training** predictions: the mean squared Euclidean distance from the
training mean. A scalar head uses its ordinary population variance. For a
vector or trajectory head, coordinates retain their separate means and their
variances are summed. Flattening all coordinates into one sample would mix
coordinate offsets with variation between examples and is not used. Zero,
nonfinite or unrepresentable variance refuses; no epsilon silently replaces it.

Each held-out effect is `squared_l2(edited - baseline) / training_variance`.
Every primary and individual random effect is floored before random effects
are averaged. The report retains raw and floored effects, floor counts by arm,
and tie-aware ascending ranks of the primary effect among the random draws.

The default `--pairing-unit group` averages those floored effects within each
declared group and then gives each group equal weight in the paired log-ratio
calculation. At least ten groups are needed for a bound. Its estimand is the
geometric mean of **group effect ratios**; one window per group recovers the
per-clip calculation. `--pairing-unit clip` requests clip pairs, but repeated
group labels suppress inferential bounds rather than treating those windows
as independent. Small samples still yield descriptive effects with an explicit
reason for unavailable bounds. Random draws do not increase the sample count.

`nexar_wm_effects.py` supplies the reusable NumPy functions
`train_head_variance`, `normalized_head_effects`, `compare_effects` and
`paired_ratio_bounds`. Its Student quantile uses inverse incomplete beta at
the exact degrees of freedom, with an upward numerical allowance. Constant
input ratios return that ratio exactly. Both reported endpoints are one-sided
95% bounds; together they form a central **90%** interval. These worker
statistics implement the N38a-08 formula, but do not claim bitwise parity with
the planned native canonical estimator, which remains unimplemented.

With at least two random arms, the analysis also compares the selected
`--aa-arm` (default index zero) with the mean of the remaining random arms and
reports whether its lower bound exceeds 1.02. This diagnostic is conditional
on the particular random draws, as are the primary bounds; it does not measure
uncertainty across refitting or new control draws. Multiple heads/doses and
choices made after viewing results have no simultaneous or post-selection
coverage guarantee.

Campaign frame bytes and group labels must match captured held-out rows.
Selected frames that also occur in captured training rows, or have conflicting
group labels, refuse. Retained baseline predictions must exactly reproduce
the captured predictions for those windows, and capture/campaign forward seeds,
devices, worker/configuration digests and head contracts must agree. The
analyzer rechecks fitted factor values, selected edit receipts, zero-edit head
outputs and self-anchor head tolerances. These checks catch inconsistent local
artifacts; they do not attest the checkpoint weights or prove that declared
groups represent independent recordings.

The final `analysis.json` includes input digests, consumed artifact identities,
per-head normalization and comparisons, sample-unit information, inherited
private/licence marks and explicit limitations. Its mark sidecar and report
are published in a new directory only after input and lineage rechecks. A
failure leaves no successful `analysis.json`. Report/input files and consumed
arrays share a 2 GiB default input budget; source mark sidecars keep their
existing separate metadata bounds. Each NPY and assembled training-head matrix
has a 256 MiB cap. Generated JSON plus its mark share an 8 MiB cap, also bounded
by `--output-quota-bytes`. `--wall-time-s` defaults to 300 seconds; atomic
numerical operations still require the enclosing envelope.

`causal_use_verdict` remains null. Pooled and sampled-token re-probes, retained
activation checks, off-manifold diagnostics and readout retention with optional
edited-training refits are available as steps below. Nuisance controls, lawful
interchange, a complete self-repair assessment and a frozen complete protocol
are still needed for the full UWM-08 conclusion.

#### Analyze source-anchored interchange effects

An interchange replaces the selected concept's representation with the source
window's representation. The same analysis command now accepts a bundle fitted
with `--method interchange` and the resulting fitted campaign. Both endpoints
must be windows in the original capture's held-out partition. A case manifest
uses the existing source fields:

```json
{
  "schema": "frob.wm.intervention-cases/1",
  "cases": [{
    "name": "pair-01",
    "group_id": "heldout_base_01",
    "frames_npy": "base.npy",
    "source_group_id": "heldout_source_01",
    "source_frames_npy": "source.npy"
  }]
}
```

For an already captured dataset and prepared case manifest, the complete
factor-to-analysis path is:

```sh
python3 scripts/workers/nexar_wm_fit.py \
  --manifest /tmp/checkpoint-capture/fit-inputs.json --method interchange \
  --ridge-alpha 0.000001 --random-controls 16 --seed 42 \
  --mark private:partner --out-dir /tmp/interchange-factors

python3 scripts/workers/nexar_wm_interventions.py \
  --model-dir /path/to/admitted-checkpoint \
  --fit-bundle /tmp/interchange-factors/fit.json \
  --cases /path/to/interchange-cases.json --alphas 0,0.25,0.5,0.75,1 \
  --seed 42 --mark private:partner --out-dir /tmp/interchange-campaign

python3 scripts/workers/nexar_wm_analysis.py \
  --capture /tmp/checkpoint-capture/capture.json \
  --fit-bundle /tmp/interchange-factors/fit.json \
  --campaign /tmp/interchange-campaign/report.json \
  --alpha 0.5 --effect-floor 1e-8 --pairing-unit group \
  --activation-atol 0.000001 --activation-rtol 0.000001 \
  --mark private:partner --out-dir /tmp/interchange-analysis-half
```

Run each command inside the machine envelope. The forward seed and device
must match the natural capture. Choose tolerances for the actual checkpoint;
the example values are not universal tolerances. Each analysis selects one
already measured dose, so other doses use distinct output directories.

For every case, the analyzer binds base and source frame bytes and group labels
to unique captured held-out rows. It checks that the retained source activation
exactly reproduces the captured source and that the edit anchor is that source
tensor. It then checks actual primary and random edited activations against
the source-anchored affine operation, including zero-edit and self-anchor
controls. Retained base and source prediction heads must also reproduce their
captured predictions. A repeated base with a different source remains a
distinct observation; it is not collapsed into one edited row.

**Shared donors change the inference unit.** Each declared recording group is
a graph vertex; each base/source pair connects its two groups. Shared bases,
shared donors, role swaps and transitive connections all join the same
component. In group mode, the estimator averages floored effects within each
component and gives every component equal weight. Ten disjoint components are
needed for paired bounds. Twelve cases using one donor are one component and
produce descriptive effects with unavailable bounds. Clip mode also withholds
bounds when components repeat. The A/A comparison uses the same grouping.
`interchange_pairing` records the components and their membership; individual
cases include both capture-row identities and their inference component.
Distinct declared components do not prove independent recordings.

`interchange_doses` reports **uncalibrated fitted readouts** of the base, source
and observed edited representations for every arm. The primary interpolation
target is `base + alpha * (source - base)`; its residual is reported beside the
observed value. Scalar and joint concepts are supported. Training-label ranges
are descriptive context. No physical-unit calibration, speed-floor admission,
within-scene pairing, lawful slope or causal-use verdict is inferred from these
readouts.

Optional manifold diagnostics work with interchange. The common subset still
requires every matched arm to be in domain, and its comparisons preserve the
**full campaign's** components: dropping an intermediate connecting case must
not create new independent units. Source tensors, source frames, prediction
arrays and inherited private/licence marks all participate in the existing
input budgets and final byte/report/lineage rechecks.

The reusable `interchange_group_components` and `compare_interchange_effects`
APIs live in `nexar_wm_effects.py`. The latter accepts `case_indices` for a
filtered subset while keeping the original endpoint lists and dependency graph.
Erasure re-probes, token-erasure checks and edited-training readout refits remain
LEACE-specific and are rejected for interchange campaigns.

#### Refit and score probes after erasure

Add `--reprobe-ridge-alpha 0.000001` to an analysis at `--alpha 1` to refit
linear probes on the original training latents, the LEACE-erased training
latents, and each random-erased training representation. All are then scored
on the corresponding held-out latents and untouched held-out labels. The
`pooled_reprobe` section reports per-target R² and RMSE for every arm. Repeated
campaign references to the same captured row are scored once, and the report
lists the selected capture-row indices. Multiple capture rows for the same
held-out frame bytes and group refuse in re-probe mode: selecting the first
row could silently choose among conflicting ground-truth labels.

This ridge parameter is an explicit fixed analysis choice. Its penalty uses
the population-covariance convention, equivalent to minimizing mean squared
training error plus `alpha * squared_l2(weights)`. The command performs no
internal validation selection or held-out tuning. Standardization uses the
fitter's original training anchor and scale for every arm. Erased residuals
are never rescaled to unit variance, and the SVD cutoff is anchored to the
original training representation, preventing numerical erasure noise from
becoming an apparently useful predictor. Intercepts and coefficients use only
training rows. Constant held-out targets have an unavailable R² with a reason;
their RMSE is still reported.

A shuffled-target diagnostic is optional and explicit. Supply a JSON mapping
from every destination training group to a different source training group:

```sh
--reprobe-shuffle-groups '{"train_a":"train_b","train_b":"train_a"}'
```

The mapping must be a complete bijection with no fixed groups, and each source
and destination must have the same number of captured rows. It moves whole
joint-target blocks, preserving order within each block and the complete
training-label multiset. Unequal group sizes are supported only when the
supplied mapping pairs equal-sized groups. The analyzer neither truncates
groups nor shuffles individual rows within a drive. This mechanism does not
attest that the groups are exchangeable.

Without a mapping, the probe scores remain available and the shuffled null
and pooled-erasure diagnostic are explicitly unavailable. An unchanged target
column after shuffling likewise supplies no valid null for that target. A null
R² above 0.05 cannot authorize a more permissive erasure threshold. Where the
null is usable, the reported diagnostic compares erased R² with the observed
shuffled R² plus 0.02. It preserves a negative shuffled R² rather than silently
clamping it: finite-sample null noise can therefore make this conditional check
fail even for a constant erased predictor. The result is a diagnostic, not a
proof that an eraser is mathematically wrong or a causal-use conclusion.

The reusable `assess_pooled_erasure` function lives in
`nexar_wm_reprobe.py`. By default it applies the fitted linear edits to captured
**pooled** latents. Enabling activation verification below replaces the primary
held-out erased features with the actual retained edited taps after pooling;
training fits and random-control re-probes remain analytic. These scores are
point measurements without group-bootstrap intervals, and the fixed probe
settings do not fulfill UWM-02's validation-based probe-selection procedure.

#### Verify edited activations and check token-level residuals

Mean pooling can conceal an unerased code. For example, tokens `(v, v)` and
`(v, -v)` average to `(v, 0)`. Erasing the first coordinate removes the pooled
signal while each token still carries the variable in its second coordinate.
The analyzer can refit probes at a seeded sample of token positions and score
them on the **retained edited held-out activations**:

```sh
python3 scripts/workers/nexar_wm_analysis.py \
  --capture /tmp/checkpoint-capture/capture.json \
  --fit-bundle /tmp/speed-factors/fit.json \
  --campaign /tmp/fitted-campaign/report.json \
  --alpha 1 --effect-floor 1e-8 --pairing-unit group \
  --reprobe-ridge-alpha 0.000001 \
  --reprobe-shuffle-groups '{"train_a":"train_b","train_b":"train_a"}' \
  --activation-atol 0.000001 --activation-rtol 0.000001 \
  --token-sample-size 16 --token-seed 31 \
  --manifold-covariance-ridge 0.001 \
  --mark private:partner --out-dir /tmp/erasure-diagnostics
```

Choose the tolerances, ridge penalties, token count and seed for the experiment;
the example values are not universal defaults. Both activation tolerances must
be explicit finite numbers between zero and one. The captured tap must declare
an explicit `invocation` selector: when a module runs repeatedly, edits to an
earlier invocation can alter the input of a later invocation and invalidate a
single affine parity calculation against the unedited final tap.

`nexar_wm_activation.py` authenticates arrays through the same bounded bundle
readers as the head analysis. It checks canonical tap identity, shape and dtype,
recomputes every captured pooled latent from its raw tap, and requires exact
agreement with the fitting representation. Campaign baseline taps must match
their captured counterparts. Every primary and random arm's zero-edit tap must
be bit-identical to baseline, and its self-anchor tap must match within the
campaign's declared self-anchor tolerances. The selected edited tap must agree
with `baseline - alpha * (((baseline - anchor) @ V) @ U.T)` within the supplied
activation tolerances. Receipts, fitted factors, input bytes and lineage are
rechecked before publication. A report with a truthful file digest but a wrong
activation still refuses before head-effect measurements.

Worker tap files use float64 even when a checkpoint computes in float32 or
bfloat16. The saved dtype does not establish the original model arithmetic;
parity therefore uses explicit tolerances without inferring a native dtype.
These checks establish consistency of retained artifacts, not an attestation
of checkpoint weights or of an external inference execution.

`token_reprobe` reports the chosen positions, per-position and per-target scores,
the shuffled null, and one of `sampled-pass`, `token-level-residual`, or
`inconclusive`. Positions are selected uniformly without replacement using
PCG64 and the supplied seed, independently of target values. A request larger
than the available positions checks all of them. At most 64 positions may be
requested. A residual at any checked position prevents a sampled pass, including
when another position has an unavailable null. Missing or invalid null evidence
cannot produce a pass. Training probes use analytically erased training tokens
with the original training normalization; held-out targets never fit a probe.

The report's `edited_checkpoint_taps_verified` flag records successful artifact
and parity checks. `token_level_erasure_verified` remains false: sampling does
not establish erasure at untested positions or erase nonlinear information.
No sampled result produces a causal-use verdict. The reusable numerical API is
`assess_token_erasure` in `nexar_wm_tokens.py`; callers outside this analyzer must
authenticate supplied arrays themselves. Retained token matrices share a
256 MiB bound, with additional token-count and estimated SVD-work bounds.

#### Measure off-manifold states and preserve paired comparisons

`--manifold-covariance-ridge` enables a regularized Mahalanobis diagnostic and
requires the same explicit activation tolerances. Its mean and population
covariance use only captured training latents. The cutoff is the empirical
99th percentile of distances for **all captured held-out rows**, including
windows absent from the campaign. No edited values influence this calibration.
The positive scalar ridge is in raw feature units and must be chosen explicitly.

Every selected primary and random edited tap is pooled and scored against that
same metric and threshold. `manifold.arms` contains per-case distances, masks
and each arm's outlier fraction. A distance strictly above the threshold is an
outlier; equality is retained. The original head `comparison` keeps all cases.
Each head's `in_domain_comparison` reruns the existing paired estimator on one
common subset: a case is retained only when its primary **and every random arm**
are within the threshold. Group aggregation and effect floors are recomputed
on this subset, retaining equal group weights. Filtering arms independently
would destroy the pairing and is not supported.

An empty subset produces a null comparison with an explicit reason. Fewer than
ten retained inference units still produce descriptive effects with unavailable
bounds. The report lists retained case indices, names and group counts. This is
post-intervention conditioning: filtered bounds describe the retained subset
and are not causal robustness guarantees. The empirical threshold is not a
coverage guarantee or proof of manifold membership. `assess_manifold` in
`nexar_wm_manifold.py` supplies the bounded reusable numerical calculation.

#### Check whether other read taps retain the erased variable

An edit can remove a variable at one tap while another representation still
encodes it. `--readout-capture` connects retained campaign reads to a probe
trained only on natural training activations at that other tap. Collect the
campaign with the existing `--read-tap` option, and capture the same windows,
targets and split at each requested readout tap with `nexar_wm_capture.py`.
Each additional capture uses its own input manifest naming that tap and its
declared selector. No write capability is required at a readout tap.

Add the following options to the analysis command:

```sh
--activation-atol 0.000001 --activation-rtol 0.000001 \
--readout-capture /tmp/later-tap-capture/capture.json \
--readout-ridge-alpha 0.000001
```

Repeat `--readout-capture` for up to eight different taps. The readout ridge
penalty and both activation tolerances are required explicit choices. The
additional capture must match the original capture's training/heldout split,
row order, group labels, frame bytes, targets, seed, device, worker/configuration
identities and declared model identity. Its tap selector must match the
campaign's declaration, including an explicit invocation. Every raw captured
tap must reproduce its pooled latent. Retained campaign baseline readouts must
match that capture exactly, and zero-edit/self-anchor controls are rechecked
for the primary and all random arms. Actual edited readouts are measured
directly; the analyzer does not approximate nonlinear propagation by applying
the edit-site affine matrix at another layer.

`readout_retention` contains one result per tap. A single ridge readout is fitted
on natural training rows, with train-only centering, population standardization,
and intercept. Constant features use scale one. The same frozen coefficients
then score natural and every edited heldout arm. Each target reports R², RMSE,
and `retention_ratio = edited_r2 / natural_r2` when natural R² is finite and
positive. Constant targets or a nonpositive baseline score have an explicit
unavailable ratio; negative finite ratios remain negative. Repeated campaign
cases remain repeated descriptive rows, with no independence claim or bootstrap
interval. `nexar_wm_retention.py` provides the bounded numerical API.

A ratio near one shows that this readout can still access the variable after
the intervention. It is a useful warning when head effects are small. A low
frozen-probe ratio cannot establish absence of self-repair: the variable could
survive in a rotated or nonlinear representation that the original readout
cannot recover. Supply separate training campaigns as below to fit new linear
readouts on the actual edited representations. Tap names and declarations do
not prove execution order or data dependence; `downstream_order_attested` stays
false. The report therefore makes no self-repair or causal-use verdict.

All additional capture reports and consumed arrays participate in the existing
input byte budget, private/licence mark join and final publication-time rechecks.
A readout's changed bytes or weakened lineage prevents successful publication.
Per-readout activation storage and numerical input copies have separate 256 MiB
bounds, and the aggregate JSON/output budget still applies across all taps.

#### Refit readouts on actual edited training activations

A probe trained on natural activations can miss information that the model
re-encodes after an intervention. To test this, collect a separate campaign
using the same fit bundle, checkpoint configuration, seed, device, doses and
read taps as the held-out campaign, but select the original captured training
windows and declare their training role:

```sh
python3 scripts/workers/nexar_wm_interventions.py \
  --model-dir /path/to/admitted-checkpoint \
  --fit-bundle /tmp/speed-factors/fit.json \
  --cases /path/to/training-cases.json --split-role train \
  --read-tap encoder.later_block --alphas 0,1 \
  --mark private:partner --seed 42 \
  --out-dir /tmp/training-campaign
```

Run this within the same machine envelope as other checkpoint campaigns. Use
the checkpoint's declared read-tap name in place of `encoder.later_block`.
Every requested readout tap must be retained in both training and held-out
campaigns. Natural captures at those taps must still match the original
capture's windows, row order, targets and split.

Add `--readout-training-campaign /tmp/training-campaign/report.json` to an
analysis that already supplies `--readout-capture`, `--readout-ridge-alpha`,
and both activation tolerances. Repeat the training-campaign option for up to
eight batches, each with at most 64 cases. Together they must cover **every
captured training row exactly once**. Batch order and case order may differ
from capture order; the analyzer assembles observations by the authenticated
capture row before fitting. Missing rows, duplicates, held-out rows, ambiguous
frame identities, substituted factors and unmatched doses refuse.

`readout_retention[*].probe.refitted` then contains a separately fitted ridge
probe for the primary arm and each random arm. Each probe learns from that
arm's observed edited training activations and original training labels. Its
intercept uses the edited training mean. Standardization and the numerical
rank cutoff remain fixed from natural training activations, so refitting does
not magnify a tiny erasure residue into apparent recovered information.
Held-out activations and targets are used only for scoring; the held-out head
effects, pairing units and manifold calibration keep their original scope.
The frozen scores remain available alongside refitted R², RMSE and retention
ratios. Without training campaigns, `probe.refitted` is null.

The checkpoint regression exercises a representation changing from
`[speed, 0]` to `[0, speed]` after erasure. Its frozen probe has held-out R² zero,
while a probe refitted on the actual edited training forwards has held-out R²
one. This is a synthetic known-answer test, not evidence about a released
checkpoint. Refitting can reveal surviving linear information; low scores
still cannot exclude nonlinear information or reconstruction at unmeasured
taps.

Training campaigns undergo the same fitted-factor binding, raw edit parity,
baseline and zero/self-anchor activation checks as held-out observations.
`training_campaigns` and each readout's `training_checks` expose the selected
rows and checks. All training reports, consumed arrays and private/licence
marks enter the input budget and publication-time rechecks. Changed training
bytes or lineage block publication of a successful `analysis.json`.

## Checkpoint intervention experiments

`nexar_wm_interventions.py` runs a paired intervention experiment through the
checkpoint's actual forward pass and declared prediction heads. It accepts
prepared base and source windows plus supplied raw-coordinate factors. The
source window's selected activation becomes the anchor for an interchange
experiment. An explicit anchor can instead represent an erasure or another
precomputed edit. The checkpoint remains loaded in one persistent worker.

For example, from the repository root:

```sh
sh scripts/lib/envelope.sh disk-preflight /tmp 2 &&
sh scripts/lib/envelope.sh run --mem-gib 8 --cores 4 --wall-s 660 -- \
  python3 scripts/workers/nexar_wm_interventions.py \
    --model-dir /path/to/admitted-checkpoint \
    --frames-npy /path/to/base-window.npy \
    --source-frames-npy /path/to/source-window.npy \
    --u /path/to/raw-u.npy --v /path/to/raw-v.npy \
    --tap encoder.block --read-tap encoder.downstream \
    --alphas 0,0.25,0.5,0.75,1 \
    --seed 42 --device cpu --mark private:partner \
    --out-dir /tmp/paired-intervention-001
```

Choose tap names from the checkpoint's description and an output directory
that does not already exist. Replace `--source-frames-npy` with
`--anchor /path/to/raw-anchor.npy` to supply an anchor directly; the two options
are mutually exclusive. `U` and `V` must have the same nonempty `(d, k)` shape
and be expressed in raw activation coordinates. The anchor must have shape
`(d,)` or exactly the captured activation's shape. This runner does not fit a
probe, convert standardized probe coordinates, or construct an eraser.

The run performs these steps in order:

1. Authenticate and stage inputs and factors; inspect the checkpoint's input,
   head, and read/write tap declarations.
2. Capture baseline predictions and requested read taps. In source-window
   mode, capture the source activation with the same initialization and seed.
3. Run an explicit zero-U edit at dose one. Every head and requested read tap
   must match the baseline byte for byte, including signed zeros and serialized
   NPY digests.
4. Run the supplied factors at dose one using the baseline activation as the
   anchor. For each head and requested read tap, each value must satisfy
   `abs(observed - baseline) <= atol + rtol * abs(baseline)`. The default
   tolerances are `1e-8` and `1e-6` respectively. Campaign generation and
   analysis both require each tolerance to be finite and in `[0, 1]`.
5. Execute the requested dose sweep on the base input and record each actual
   prediction array, its maximum absolute change and its squared L2 change.
6. Obtain a shutdown acknowledgement and successful worker exit, recheck
   configuration and lineage identities, then publish `report.json`.

All forward passes use pretrained weights and the same unsigned 64-bit seed.
Read taps include the intervention tap and any repeated `--read-tap` arguments.
The report binds the exact declared output path and invocation selector to
each edit receipt and to the authenticated U, V and anchor contents. An absent
selector retains its legacy meaning; an explicit `[]` or invocation `0` is
preserved. For a reused module, choose an invocation when a single-call edit is
intended. A self-anchor failure is reported rather than hidden by changing the
selected call or silently relaxing the tolerance.

The report schema is `frob.wm.intervention-observations/1`. It contains the
description, settings, input and output identities, complete baseline/source
and control responses, dose observations, retained-artifact inventory and
shutdown acknowledgement. Arrays remain in separate authenticated NPY files
inside the output directory. Controls, malformed responses, changed identities,
numeric overflow, or exhausted limits cause a nonzero exit and leave no
successful `report.json`; partial arrays remain available for diagnosis.

The default limits are 60 seconds per client operation, 600 seconds for the
whole experiment, 512 MiB of outputs per job, and 2 GiB of retained arrays for
the experiment, including staged inputs and factors. Configure them with
`--timeout-s`, `--wall-time-s`, `--output-quota-bytes`, and
`--total-output-quota-bytes`. The total array cap is at most 16 GiB and the
session wall-time cap is at most one hour. There may be one to seventeen
unique finite dose values in `[0, 1]`. Machine memory and CPU limits remain the
enclosing supervisor's responsibility.

`--mark` supplies the caller's declared dataset scope: `public`, `synthetic`,
or `private:<namespace>`. It is recorded as `declared_dataset_scope` and is
not an admission result. The effective `mark` conservatively joins private
namespaces and licences from both adjacent sidecar conventions
(`array.mark.json` and `array.npy.mark.json`), optional checkpoint
`model.mark.json`, and the checkpoint's licence identifier when supplied.
Both sidecars are checked when present; malformed or changing metadata refuses
the experiment. Retained arrays and the report receive derived mark sidecars,
so a caller's `public` declaration cannot remove an inherited private scope
or licence restriction.

This is the actual-model measurement portion needed by UWM-08. It produces
observations, without a used/unused scientific verdict. Train/held-out splitting,
LEACE fitting, matched random and nuisance controls, lawful-target fitting,
bootstrap uncertainty, off-manifold checks and downstream re-probing remain
the causal audit's responsibility. It does not replace `wm.load` admission,
pilot registration, native promotion/export gates, or the Rust causal handler.
The caller-selected checkpoint reference is explicitly unverified; configuration
and worker digests are not presented as a verified `model_weight_id`.

### Matched random and nuisance control arms

Add `--control-arms /path/to/control-arms.json` to compare the primary
intervention with supplied control factors in the same loaded checkpoint:

```json
{
  "schema": "frob.wm.intervention-controls/1",
  "arms": [
    {"name": "random_00", "kind": "random", "u": "random_00_u.npy", "v": "random_00_v.npy"},
    {"name": "random_01", "kind": "random", "u": "random_01_u.npy", "v": "random_01_v.npy"},
    {"name": "scene_context", "kind": "nuisance", "u": "scene_u.npy", "v": "scene_v.npy"}
  ]
}
```

Relative factor paths are resolved beside the manifest. The Python API accepts
the same arm dictionaries as `run_experiment(..., control_arms=[...])`, or
accepts the manifest path. Each arm has a unique name and a `random` or
`nuisance` role. There may be at most 64 controls. All factor matrices must
match the primary factors' `(d, k)` shape; the caller supplies them in raw
activation coordinates. Their role labels and common shape record the
experimental design, without certifying numerical rank, randomness, or
nuisance specificity. Fitting, whitening, sampling, and provenance checks
remain the responsibility of the scientific pipeline that produces them.

Every arm shares the primary tap and selectors, base input, source activation
or explicit anchor, initialization, forward seed, read taps, declared heads,
and dose schedule. Baseline and source inference run once. The runner verifies
zero-U and self-anchor controls for **all arms before any dose sweep begins**.
A failed control therefore prevents even the primary intervention's sweep
from starting. The existing deadline and total retained-array quota cover
the whole comparison, including every control arm.

The primary `controls` and `observations` fields keep their existing meaning.
With matched arms, the report additionally contains:

- `control_arms`: each arm's name, role, authenticated factors, integrity
  controls, and complete dose observations.
- `measurements`: one row per arm, dose, and head, containing `arm`, `kind`,
  `alpha`, `head`, `max_abs`, `squared_l2`, baseline and edited descriptors,
  and the edit digest. The primary arm uses the name and kind `primary`.
- `requests`: the actual worker requests, including their shared inputs,
  seeds, factors, and effective output quotas.

Individual random-arm measurements are retained for later paired analysis.
The runner neither averages them into a verdict nor infers a train-set head
variance. The manifest digest and all factor digests are recorded, and their
adjacent privacy/licence sidecars contribute to the effective mark of the
entire comparison. Changing the manifest during the run prevents publication.

### Multiple cases in one checkpoint session

Use `--cases /path/to/cases.json` to run a campaign of base/source pairs or
explicit-anchor cases with shared primary and control factors:

```json
{
  "schema": "frob.wm.intervention-cases/1",
  "cases": [
    {
      "name": "cruise_pair_001",
      "group_id": "drive_017",
      "frames_npy": "base_001.npy",
      "source_frames_npy": "source_001.npy"
    },
    {
      "name": "erasure_002",
      "group_id": "drive_023",
      "frames_npy": "base_002.npy",
      "anchor": "train_mean.npy"
    }
  ]
}
```

Each case requires a unique name, a group identifier, a prepared base tensor,
and exactly one source tensor or explicit raw anchor. Relative paths resolve
beside the case manifest. The group identifier is supplied metadata for later
paired or grouped analysis; the runner does not assert train/test separation.
The Python entry point is `run_campaign(cases=..., ...)`, accepting a manifest
path or a sequence of the same case dictionaries.

For example:

```sh
python3 scripts/workers/nexar_wm_interventions.py \
  --model-dir /path/to/admitted-checkpoint \
  --cases /path/to/cases.json --control-arms /path/to/control-arms.json \
  --u /path/to/raw-u.npy --v /path/to/raw-v.npy \
  --tap encoder.block --alphas 0,0.25,0.5,0.75,1 \
  --mark private:partner --out-dir /tmp/intervention-campaign-001
```

Apply the same enclosing machine envelope as for a single experiment.
`--cases` replaces `--frames-npy` and the top-level source/anchor option.
The model is described once and common factors are staged once. Every case's
prepared base and source inputs are authenticated and checked against the
declared input contract before the first forward pass. The checkpoint remains
resident while cases run sequentially. Within each case, baseline/source capture is
followed by all arms' integrity controls, then their dose sweeps. Captured
numeric arrays are released between cases; files remain available for later
analysis.

Campaign reports use `frob.wm.intervention-campaign/1`. Their `cases` list
preserves each case's inputs, baseline/source, controls, and observations.
Top-level `measurements` rows additionally carry `case` and `group_id`, so
effects retain their pairing and grouping identities. Shared descriptions,
configuration, requests, artifacts, marks, and shutdown evidence are recorded
once for the campaign. Every case contributes to the same array quota and
wall-time deadline. Privacy and licence marks join all case inputs, common
factors, and both manifests.

A campaign supports up to 64 cases, subject to preflight caps of 4,096 forward
passes, 65,536 measurement rows, and 262,144 output arrays. These caps include
all control arms and doses. Malformed case metadata, input-contract violations,
and exceeded plans are refused before the first forward pass. If a later case
fails during inference or an integrity
check, earlier partial arrays remain for diagnosis and no successful campaign
report is published. A successful report requires every case to complete and
the shared worker to shut down successfully.

Campaign metadata has a separate 128 MiB default budget, adjustable with
`--metadata-quota-bytes` up to 512 MiB. This covers generated mark sidecars and
the final report, in addition to the array quota. The runner checks projected
sidecar storage before inference and accounts for metadata as it writes it;
the final JSON report is streamed within the remaining budget. A campaign
that exceeds either storage budget cannot publish a successful report.

## Existing one-shot caller

Without `--serve`, the existing request form remains supported:

```json
{
  "schema": "frob.wm.ipc/1",
  "frames_npy": "/launcher/selected/frames.npy",
  "out_dir": "/launcher/selected/output",
  "seed": 42,
  "tap_layers": ["block_mid"]
}
```

The worker returns exactly one response and exits without waiting for the
caller to close stdin. Original latent filenames and the 16 MiB legacy
frame cap are preserved. Host-path requests are rejected in `--serve` mode.

## Verification and remaining integration

Run the real subprocess protocol tests with:

```sh
python3 -m unittest discover -s scripts/workers/tests -p 'test_*.py' -v
```

The tests exercise the shipped worker, repeated requests, EOF/shutdown,
legacy compatibility, output hashes, collision checks, quotas and refusals.
All model data is labelled synthetic. They do not validate a released
checkpoint or satisfy the complete UWM gates.

When NumPy and PyTorch are installed, `test_nexar_wm_torch.py` also executes
small local neural networks to check random-weight reproducibility, independent
forward seeds, model switching, failed-initialization recovery and hook cleanup.
Only the Hugging Face loader factories are replaced in those tests; tensor
operations, random initialization and forward hooks use PyTorch. These tests
skip explicitly when the optional numerical dependencies are absent.

`test_nexar_wm_edits.py` checks the hand-calculated oblique update
`(1, 0) -> (3, 1)`, downstream prediction changes, dose responses, zero-edit
and self-anchor controls, tokenwise anchors, cleanup, authenticated input
consumption and bounded array handling using small real PyTorch networks.

`test_nexar_wm_heads.py` checks scalar and multidimensional head shapes, array
hashes, latent-only models, shared output quotas, name collisions, unit-aware
scalar aliases, and edited trajectories using small real PyTorch networks.

`test_nexar_wm_inputs.py` checks declared tensor shapes, float32 rounding,
float64 promotion, conversion byte limits and overflow refusals using NumPy.
Its declaration tests also run without numerical dependencies.

When Transformers and Safetensors are also installed,
`test_nexar_wm_checkpoint.py` creates a small local checkpoint and exercises
the real Hugging Face loaders through the shipped worker subprocess. It checks
float64 input transport into actual float32 weights, input shape and overflow
refusals, declared outputs, causal edits, random-weight repeatability,
initialization switching and restoration of pretrained weights with network
access disabled.
It does not download or validate a released Nexar checkpoint.

`test_nexar_wm_client.py` exercises the shipped persistent synthetic worker and
deliberately faulty subprocesses, including incomplete frames, overwritten or
unlisted files, corrupted arrays, blocked reads/writes, bounded stderr,
descendant cleanup and shutdown failures. `test_nexar_wm_interventions.py`
checks experiment decisions, controls, quotas, identity drift and lineage with
an explicitly identified client double.

`test_nexar_wm_interventions_checkpoint.py` runs the complete experiment CLI
against a locally saved nonlinear Hugging Face checkpoint, with the real
client and worker and network access disabled. It checks hand-calculated
prediction changes, reproducible array identities, an edited unused coordinate
that leaves every head unchanged, and rejection of a stateful checkpoint whose
zero-edit control fails. It is an integration fixture, not released-model evidence.

Live mode requires locally installed NumPy, PyTorch and Transformers, plus
an admitted local checkpoint. Checkpoint code runs with `trust_remote_code`
and must be reviewed by the launcher before use. The process supervisor
remains responsible for the machine envelope and watchdog. Rust adoption of
persistent jobs and generic head arrays, manifest/description comparison,
edited-cache keys, native privacy
mark propagation, automatic edit self-check admission and the full causal audit
pipeline remain separate work. The worker now supplies random-backbone controls,
activation edits and declared prediction heads, but these do not close UWM-02
or UWM-08 or establish a
released model's physical capabilities. No release-specific preprocessing or
head set is inferred from the Nexar name.
