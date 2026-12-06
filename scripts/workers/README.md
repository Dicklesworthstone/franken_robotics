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

The three jobs are:

| Job | Inputs and parameters | Result |
| --- | --- | --- |
| `describe` | Empty `inputs` and `params` | Backend input, head, tap and initialization capabilities |
| `infer` | One hash-checked NPY input; `seed`, `tap_layers`, `init`, `init_seed` | Predictions and a list of generated latent files |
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

Live workers use the single-threaded, in-process `blake3` binding when the
worker interpreter has it installed. Both hashing implementations read the
same bounded chunks from the same open file descriptor. Live workers use
the checked-in reference if the binding is unavailable. On the kitchen
runtime's macOS arm64 CPython 3.12 environment, install the pinned wheel with

```sh
printf '%s\n' 'blake3==1.0.12 --hash=sha256:6e260c7c2757b443df42696c7bf1ad70fa3ae0ea9b50bfbac068d6bb608942ff' |
  uv pip install --python ~/projects/badas3/.venv/bin/python \
    --only-binary=:all: --require-hashes --no-deps -r -
```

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

Live mode requires locally installed NumPy, PyTorch and Transformers, plus
an admitted local checkpoint. Checkpoint code runs with `trust_remote_code`
and must be reviewed by the launcher before use. The process supervisor
remains responsible for the machine envelope and watchdog. Rust adoption
of persistent jobs, manifest/description comparison, the complete bounded
array readers, seeded random-backbone controls and the full audit pipeline
are not all wired through Rust yet; the worker now supplies the random-backbone
control itself. The full audit pipeline remains separate work. No release-specific preprocessing or head set is
inferred from the Nexar name.
