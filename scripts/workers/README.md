# Track-A world-model worker

`nexar_wm_worker.py` implements the Python side of the `frob.wm.ipc/1`
airlock. Its persistent job interface is a partial implementation of the
`UWM-01` and `UWM-02` staging beads. The current Rust `SubprocessWorldModel`
still uses the compatible one-shot interface described below.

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
| `infer` | One hash-checked NPY input; `seed`, `tap_layers`, `init`, `init_seed` | Predictions and a list of generated latent files |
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
has a scratch-relative `name`, `bytes` and `blake3`. Latent files are named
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

The current live adapter requires scalar `speed_mps` and `collision_risk`
outputs. Missing or non-finite heads and non-finite tap activations are refused
before files are published; absent heads are never interpreted as zero.
Support for other release-declared head shapes remains separate integration work.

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

Live mode requires locally installed NumPy, PyTorch and Transformers, plus
an admitted local checkpoint. Checkpoint code runs with `trust_remote_code`
and must be reviewed by the launcher before use. The process supervisor
remains responsible for the machine envelope and watchdog. Rust adoption of
persistent jobs, manifest/description comparison, edited-cache keys, privacy
mark joins, automatic edit self-check admission and the full causal audit
pipeline remain separate work. The worker now supplies random-backbone controls
and activation edits, but these do not close UWM-02 or UWM-08 or establish a
released model's physical capabilities. No release-specific preprocessing or
head set is inferred from the Nexar name.
