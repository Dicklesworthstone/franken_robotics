# ADR-WSP-04: Typed Byte-Stride vs Element-Stride Boundary and Dtype-Aware ULP Guard

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-weights` (`UWSP-01`, `WP-82`)
- **Cross-references:** `BD-036`, `CX-218`, `NWSP-REF` (`FROB-REF-504`), `FROB-REF-617`

## Context

Two silent numerical bugs routinely destroy weight-space edits across framework boundaries:
1. **Stride convention mismatch (`BD-036`, `CX-218`):** NumPy / `.npy` and FrankenNumPy use signed **byte** strides (`isize` bytes), whereas PyTorch / SafeTensors / FrankenTorch use unsigned **element** strides (`usize` elements). Passing byte strides as element strides on a `2x2` `f32` tensor reads flat offset `12` instead of `3` (silent memory/logic corruption).
2. **Sub-ULP underflow in `bf16` / `f16` (`FROB-REF-504`):** Frontier 1B video world models are commonly stored in `bf16` (7 significand bits, $\text{ULP}(1.0) = 2^{-7} = 0.0078125$) or `f16` (10 significand bits, $\text{ULP}(1.0) = 2^{-10} = 9.77\times 10^{-4}$). Computing a mathematically valid low-rank edit $\Delta W$ in `f64` and blindly casting $W + \Delta W$ back to `bf16` can silently round $\Delta W$ to zero (a "phantom patch" that changes zero bits of the model).

## Decision

1. **Zero-confusion typed stride wrappers (`frob_weights::stride`):**
   - `ByteStrides` (`Vec<isize>`, `elem_size`, `origin_bytes`) and `ElementStrides` (`Vec<usize>`, `origin_elems`) are distinct Rust types that cannot be implicitly interchanged.
   - `ByteStrides::to_element_strides()` enforces exact divisibility by `elem_size` and rejects negative strides under `NegativeStridePolicy::RefuseZeroCopy` (matching `FROB-REF-617`), or explicitly materializes a contiguous row-major copy under `NegativeStridePolicy::MaterializeCopy`.
   - `crates/frob-weights` includes a mandatory regression test asserting that a `2x2` `f32` buffer with byte strides `(8, 4)` reads element index `3`, never `12`.
2. **Exact IEEE 754 Round-to-Nearest-Even ULP guard (`frob_weights::ulp`):**
   - Pure safe Rust IEEE 754 `bf16` and `f16` round-to-nearest-even (RNE) conversion without `unsafe` or hardware-specific intrinsics.
   - Every additive weight edit checks `check_ulp_fidelity` before committing: if the post-quantization Frobenius norm $\|\operatorname{quant}(W + \Delta W) - \operatorname{quant}(W)\|_F$ is zero or retains $< 50\%$ of $\|\Delta W\|_F$, `apply_surgical_patch` refuses with **`FROB-REF-504`**, instructing promotion to `f32` or switching to an `f32` `SafeResidualSlot`.

## Consequences

- Eliminates silent phantom patches in `bf16`/`f16` world models and eliminates byte-vs-element stride aliasing across `.npy`, SafeTensors, FrankenNumPy, and FrankenTorch boundaries.
