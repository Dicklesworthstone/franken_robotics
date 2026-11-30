# ADR-WM-02: Out-of-Tree Checkpoint Storage, License Admission, and Authorization Lock

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-worldmodel` (`UWM-01`, `UWM-02`, `WP-83`)
- **Cross-references:** `ADR-WM-01`, `NWM-REF` (`FROB-REF-511`, `FROB-REF-512`)

## Context

1B-parameter checkpoints (~2–4 GiB in `bf16`/`f32`) and real driving video clips must never be committed into git, and external open-weights releases carry varying license classes (e.g., Apache-2.0, MIT, CC-BY-NC, or custom research/partner licenses) that require explicit verification before admission.

## Decision

1. **Out-of-tree storage:** All large model weights and real video corpora live strictly under `${BIG_SCRATCH}` (never in git).
2. **Mandatory license & integrity gate (`wm.load`, `FROB-REF-511`):**
   - Every checkpoint directory MUST contain `model_license.toml` declaring `license_id`, `spdx_or_custom`, `commercial_ok`, `redistribution_ok`, and pinned file BLAKE3 digests.
   - Missing license, unapproved license class, or any file digest mismatch refuses closed with `FROB-REF-511`.
3. **Manifest & constant-`false` authorization lock (`FROB-REF-512`):**
   - `model_manifest.toml` (`schema = "frob.worldmodel/1"`) must declare valid window dimensions, data-driven `tap_layers`, and `execution_authorized = false`, `hardware_safety_signoff = false`, `sim_to_real_certified = false`.
   - Any malformed manifest or `true` authorization flag refuses immediately with `FROB-REF-512`.

## Consequences

- Prevents accidental ingestion of unlicensed, tampered, or unauthorized checkpoints while keeping git lightweight and reproducible.
