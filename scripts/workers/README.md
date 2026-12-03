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

`stage_file` snapshots a float32 or float64 NPY file; `stage_array` accepts a
NumPy array of either dtype. Neither overwrites existing files. `read_array`
loads the exact immutable byte snapshot whose digest was verified, preserving
shape, layout and dtype. Its independent NPY parser checks header, dimensions,
finite numeric values and exact payload length before NumPy creates a view.

The client checks response schema and job identity, constant-false
authorization flags, unique output names, aggregate byte quota, every file's
length and BLAKE3 digest, and head-to-file shape consistency. A well-formed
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
controls retain the original tensor. Tensor outputs and plain tuple/list
outputs whose first element is a tensor are supported; other output structures
are refused. The selected write hook must actually execute. Every hook is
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

Live mode requires locally installed NumPy, PyTorch and Transformers, plus
an admitted local checkpoint. Checkpoint code runs with `trust_remote_code`
and must be reviewed by the launcher before use. The process supervisor
remains responsible for the machine envelope and watchdog. Rust adoption of
persistent jobs and generic head arrays, manifest/description comparison,
edited-cache keys, privacy
mark joins, automatic edit self-check admission and the full causal audit
pipeline remain separate work. The worker now supplies random-backbone controls,
activation edits and declared prediction heads, but these do not close UWM-02
or UWM-08 or establish a
released model's physical capabilities. No release-specific preprocessing or
head set is inferred from the Nexar name.
