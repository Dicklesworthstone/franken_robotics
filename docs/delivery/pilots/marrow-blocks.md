# PILOT-MARROW-01 · How many weights are free?

On 2026-12-19 UTC FoggyBeaver will compare hand counts for BD-325 with
independent rational elimination on one CPU core. This host experiment
(N13-23, WP-29, §13.5) tests the representation and parity conventions
before implementing the layer. BoldMaple will check the arithmetic
independently. There is no simulator or training in the pilot.

## Predictions frozen before computation

For a complex character χ, the Frobenius–Schur indicator averages χ(g²)
over the group. Indicator +1 contributes one real coefficient per input
and output copy pair. For indicator zero, combine the conjugate pair and
count two coefficients per pair of copies. No quaternionic constituent
occurs in these six cases. In symbols the predicted dimension is
Σᵢ cᵢ mᵢⁱⁿ mᵢᵒᵘᵗ, with cᵢ equal to one or two as above.

| Case | Input → output | Hand count | What distinguishes the case |
| --- | --- | ---: | --- |
| cyclic | C₃ on three legs → same | 3 | A constant and one conjugate pair, 1 + 2 |
| quadruped | C₂ × C₂ regular → same | 4 | Four distinct real signs |
| radial | D₆ on six vertices → same | 4 | Two lines and two real planes, each once |
| regular | D₆ regular → same | 12 | Four lines and two planes with multiplicities 1 and 2, giving 4 + 4 + 4 |
| signed | C₂ × C₂ on roll axes → same | 4 | Negating both mirrors preserves the regular character (4,0,0,0) |
| axial_to_polar | C₂ × C₂ base angular → linear velocity | 2 | Only the xy and yx coefficients survive |

For C₃ the circulant with first row (0,1,−1) maps x to
(x₂−x₃, x₃−x₁, x₁−x₂). It must be fixed by cyclic averaging. Adding
reflections gives D₃, which exchanges the two off-diagonal coefficients,
so its two-dimensional image must exclude this map. Replacing the complex
pair by a scalar must miss only the first case.

For the quadruped, two regular copies on each side give 4 × 2 × 2 = 16
by direct rank. For 64 on each side the same multiplicity rule predicts
16,384 free weights among 65,536. We extrapolate this last count from
the multiplicities to avoid constructing a 65,536-square matrix.

The six-vertex character of D₆ is (6,0,0,0,2,0) on the identity, ±60°,
±120°, 180°, vertex mirrors and edge mirrors. Constant and alternating
modes give the two lines. Frequencies one and two each give a real plane.
Equivalently the entries of an intertwiner depend only on the folded
vertex distance 0, 1, 2 or 3.

For the identity, left-right mirror, fore-aft mirror and half-turn,
the polar action P has traces (3,1,1,−1). The axial action det(P)P has
traces (3,−1,−1,−1). The character inner product is (9−1−1+1)/4 = 2.
Dropping the determinant must give the three diagonal maps instead.
A sign on both sides of the roll-joint case cancels, so that case alone
cannot detect the error.

## Measurement and decision

Use CPython 3.11 or later and the standard library. The frozen
`tools/pilots/marrow_blocks/rank.py` has BLAKE3
`b795fc54ea8d06b5edeed642c5e350844d04e69f32da6cd864add8e63b90aa40`. Run
`/bin/bash scripts/e2e/pilot_marrow_blocks.sh` with the RCH-built
`pilots` example. Verify that the registered protocol blocks BD-325
before the run. Keep the first measurement and its digest. Repeat after
appending the result to check byte identity and the funding query.

For each input unit matrix Eᵢⱼ, store the rational column obtained by
averaging B(g) Eᵢⱼ A(g)ᵀ over the explicit signed permutation matrices.
Compute the image basis and rank by exact Gaussian elimination. Require
R² = R on every column, all six ranks, both membership tests, the copy
count and both planted errors above. Any disagreement triggers
`falsifier-holds` and a review of the offending convention before work
on BD-325. Keep f64 Reynolds projection as the tested fallback under
KILL-MARROW-BLOCKS. Only complete agreement yields `falsifier-rejected`.

The free-parameter ceiling for regular layers is the group order,
2 with a forward sensor, 4 for a blind symmetric quadruped and 12 for
a blind radial hexapod. These counts promise no gain over augmentation
in samples or time. That question belongs to the paired learning study.
