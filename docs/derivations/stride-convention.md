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
  strides in elements. For a 4-byte (`f32`) array with a 3-element row stride, an unconverted byte
  stride reads `12`, whereas the converted element stride reads `3` (`12 / 4 = 3`).
