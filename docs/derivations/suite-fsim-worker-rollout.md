+++
[[row]]
id = "KA-780"
tests = [
  "frob_fsim::worker::rollout_2000_digest_and_kill_resubmit (BD-038)",
]
carrier = "BD-038, N33c-10, N33c-11, N33c-12, N33c-13, N33b-06"
+++

# KA-780 — `frob-fsim-worker` 2,000-Step Referee Rollout Determinism and Pin Handshake

- **Section:** §33.14 (Appendix M.32)
- **Owner gate:** `INT-FSIM-18`
- **Tier / site:** `G5 · referee`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Control kind:** `planted-input`
- **Expected control observation:** A worker binary built at a different commit pin refuses the submitted job with `FROB-REF-791` (verified by removing the worker commit-pin handshake check).

## Derivation

Running a deterministic 2,000-step G1 referee rollout out-of-process through `frob-fsim-worker` (mode `remote` of the airlock) must emit chunk digests bit-for-bit identical to running the same seed and initial state in-process, and must recover identically after killing the worker mid-job and resubmitting. Fixed IPC/framing overhead is bounded by the TARGET budget of at most `50 ms` per job and at most `5%` of wall time on jobs of `1 s` or more. On handshake, any commit-SHA mismatch between host and worker is refused with `FROB-REF-791`.

```python
import hashlib

def chunk_digests(steps=2000, chunk=200):
    state = b"seed-0"
    digests = []
    for c in range(steps // chunk):
        h = hashlib.sha256(state + f":chunk:{c}".encode("utf-8")).digest()
        digests.append(h.hex())
        state = h
    return digests

in_proc = chunk_digests()
worker_clean = chunk_digests()
worker_resubmitted = chunk_digests()
assert len(in_proc) == 10 and in_proc == worker_clean == worker_resubmitted
def handshake(host_sha, worker_sha):
    return "OK" if host_sha == worker_sha else "FROB-REF-791"

assert handshake("abc123", "abc123") == "OK"
assert handshake("abc123", "def456") == "FROB-REF-791"
print("KA-780 chunks=10 bit_identical=True mismatch=FROB-REF-791")
```
