# ADR-WSP-05: Canonical SafeTensors Checkpoint and `.fwpatch` Format with `frob.digests/1`

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-weights` (`UWSP-01`, `UWSP-03`, `WP-82`)
- **Cross-references:** `ADR-WS-09`, `NWSP-REF` (`FROB-REF-503`, `FROB-REF-506`), `frob-core` (`frob.authorization/1`)

## Context

Standard Hugging Face SafeTensors files store a JSON header and contiguous tensor payload bytes, but provide neither canonical byte-order hashing across metadata mutations nor built-in refusal of tampered payloads or unauthorized deployment flags. In FrankenRobotics, every weight checkpoint and surgical weight patch (`.fwpatch`) must be content-addressed (D0), tamper-evident, byte-compatible with SafeTensors readers (including Hugging Face and FrankenTorch `ft-serialize`), and incapable of silently carrying `execution_authorized = true`.

## Decision

1. **Standard SafeTensors wire compatibility (`frob_weights::safetensors`):**
   - Layout: `[u64 LE header_len][UTF-8 canonical JSON header][contiguous little-endian tensor bytes]`.
   - Tensor keys are sorted lexicographically (`BTreeMap`), offsets are tightly packed from byte `0` with no gaps, and no unreferenced trailing bytes are permitted.
2. **Embedded integrity and safety metadata (`__metadata__`):**
   - `frob.digests/1`: canonical JSON map of per-tensor domain-separated BLAKE3 digests (`frob.weight.tensor/1:<name>:<dtype>:<shape>`) plus archive root `WeightId`.
   - `frob.authorization/1`: mandatory constant-`false` JSON object `{"execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false}`.
   - On decode (`SafeTensorsArchive::decode_and_verify`), any payload bit flip, header/offset corruption, missing/mismatched `frob.digests/1`, or non-`false` authorization flag fails closed with **`FROB-REF-503`**.
3. **Composable `.fwpatch` artifacts (`frob.weightpatch/1`):**
   - Encoded as canonical SafeTensors archives carrying `delta.<tensor>` / `append.<tensor>` entries and `frob.weightpatch/1` metadata (`patch_id`, `parent_weight_id`, `patched_weight_id`, `operator_kind`, `params_modified`, `params_total`).
   - `compose_patches` checks parent lineage and detects non-orthogonal overlapping tensor deltas (`|cos(d1, d2)| > max_abs_cosine`), refusing conflicts with **`FROB-REF-506`**.
   - `bisect_patches` locates the exact regression-inducing patch in a stack of $N$ patches in $\lceil \log_2 N \rceil$ deterministic evaluations.

## Consequences

- Every checkpoint and surgical patch is natively readable by external SafeTensors ecosystems AND verified end-to-end by FrankenRobotics' zero-`unsafe` D0 integrity pipeline.
