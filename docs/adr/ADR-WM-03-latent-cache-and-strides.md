# ADR-WM-03: Content-Addressed `.npy` Latent Cache and Typed Stride Boundary

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-worldmodel` (`UWM-01`, `UWM-02`, `WP-83`)
- **Cross-references:** `ADR-WSP-04`, `BD-036`, `CX-218`

## Context

Running a 1B video world model repeatedly across hundreds of probe regressions, symmetry sweeps, and surgical patch ablations is slow and wasteful when the frozen backbone latent tensor $z_t$ is invariant across downstream head edits. Furthermore, exchanging `.npy` buffers between NumPy/Python workers and Rust linear algebra risks the `BD-036` byte-stride vs element-stride aliasing defect.

## Decision

1. **Content-addressed `LatentCache` (`frob_worldmodel::npy`):**
   - Cache key is domain-separated `BLAKE3("frob.wm.latent_cache/1" || model_weight_id || clip_digest || window_spec || sorted_tap_layers)`.
   - On cache hit, `SubprocessWorldModel` returns the verified `.npy` latent tensors directly without spawning or invoking the worker (100×–1000× speedup for `wm.probe-latent` and `frob-weights` surgery).
2. **Pure-Rust `.npy` v1.0 codec routed through `frob_weights::stride::ByteStrides`:**
   - Supports C-contiguous and Fortran-contiguous arrays cleanly by translating explicit byte strides through `frob_weights::stride::ByteStrides::to_element_strides()` (`BD-036`).

## Consequences

- Downstream latent probing (`UWM-02`) and weight-space surgery (`UWSP-02`/`UWSP-03`) run entirely on fast pure-Rust CPU once latents are cached.
