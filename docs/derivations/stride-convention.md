+++
[[row]]
id = "KA-007"
tests = ["numpy_torch_stride_conversion (BD-036)"]
carrier = "BD-036"
+++

# Stride Convention Between `franken_numpy` and `frankentorch` (`stride-convention`, KA-007)

- **Authority:** §1.7, §33.11, §33.17, Appendix M.2, `N00-KA`.
- **Classification:** `FACT` — reported cross-sibling convention trap; stays `obligation: rerun`
  until `BD-036` reproduces and records a live receipt at the pinned commits.

## Defect report and pinned sibling commits

- **Sibling repositories:** `franken_numpy` (`FD-FNP`) and `frankentorch` (`FD-FT`) in `franken-stack.lock`.
- **Pinned sibling commits in `franken-stack.lock`:**
  - `franken_numpy`: `1c6450814adedf930d57985256f38b30a4def450`
  - `frankentorch`: `d138a752cf7fe4abd5ba4baae3f6597c2202461e`
- **Reported defect (§1.7):** `franken_numpy` records strides in bytes while `frankentorch` indexes
  strides in elements. A contiguous `2×2` `f32` view has byte strides `(8, 4)` and element strides `(2, 1)`.
  Index `[1, 1]` is element `1·2 + 1·1 = 3`. Copying the byte strides unconverted addresses element
  `1·8 + 1·4 = 12`, which is in bounds in a 16-element buffer, so nothing faults (§33.11, `KA-777`).
