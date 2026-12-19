# PILOT-MARROW-01 review, 19 December 2026 UTC

[The protocol](marrow-blocks.md) and rank program were frozen in
`06516ed7a2c4c6200bc81ea2992f0d6412d445c5` before the measurement.
The program's BLAKE3 is
`b795fc54ea8d06b5edeed642c5e350844d04e69f32da6cd864add8e63b90aa40`.
On Darwin arm64, CPython 3.15.0 ran
`python3 -I -B tools/pilots/marrow_blocks/rank.py` using rational
arithmetic. The [unaltered first output](../../../receipts/pilots/113578059e40bc91a13531cc213304f5a8c1ab77025bde16604c9455937cf02f.json)
includes both image bases. All checks of R² = R passed.

| Action | Hand derivation | Exact rank |
| --- | --- | ---: |
| C₃, three legs | One constant plus two coefficients for the conjugate pair | 3 |
| C₂ × C₂, legs | Four real sign characters once each | 4 |
| D₆, vertices | The constant, alternating mode and two real frequency planes give one each, as do the four folded distances | 4 |
| D₆, regular | Four lines and two planes give 4 + 2² + 2² | 12 |
| C₂ × C₂, signed roll axes | The only nonzero trace is 4 at the identity, giving one copy of each real sign | 4 |
| C₂ × C₂, angular to linear | The polar and axial traces give (9 − 1 − 1 + 1) / 4 | 2 |

The cyclic basis consists of the identity and the two shifts. Their
difference survives C₃ averaging and vanishes under D₃ averaging. The
scalar-only reading predicts 2 for C₃ and misses that difference. It
gets the other five answers right. In the last row the two independent
coefficients send ωₓ to vᵧ and ωᵧ to vₓ. Dropping the axial determinant
replaces them by the three diagonal entries.

Two copies of the regular quadruped action on both sides have rank
4 × 2² = 16 by elimination. The corresponding prediction for 64 copies
is 4 × 64² = 16,384. A separate signed-orbit calculation by BoldMaple
checked all 65,536 coordinates in that case and reproduced the count.

**Decision.** The specified falsifier was rejected. Proceed to BD-325
at Frontier tier for the registered groups. The six finite checks
establish no learning or runtime advantage. The wider gate still needs
all its presentations, mutations and exact arithmetic limits. Retain
the tested f64 Reynolds fallback under KILL-MARROW-BLOCKS.
