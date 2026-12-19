# PILOT-MARROW-03 · Review of the inertia transport pilot

**The geodesic remained positive definite at all 20 points.** Both
computations of the translated path agreed at all ten forward points.
At t = 1/2 the three moments are 1/300 and the mass is 2. Entrywise
interpolation of the shifted pair instead puts xx strictly above 1/120.
The linear extrapolation loses the yy and zz moments at t = 16/15 and
mass at t = 4/3. The minimum principal minor is already negative at 1.1.

The [registration](marrow-inertia-geodesic.md) landed in
`5488a67f9e63ef5757acf2bff1ce0647213875ef` before the first evaluation
on 2026-12-19. Running `scripts/e2e/pilot_marrow_inertia.sh` on a Darwin
arm64 CPU with CPython 3.15.0 produced 82 successful assertions, 60 metrics
and seven passing unit tests in 2.735 s including logging. The two independent
replays yielded the same [43,600-byte receipt](../../../receipts/pilots/8a14f6a9397fd1b0f093ae5586a90732ec0421d869c940abc6bd2d71a32aec11.json).
The tool BLAKE3 is `8db9ead74796b5cf1f69d1e501bdf0233d204202236d3297929df92b28dfbd06`.
The first log BLAKE3 is `1f3828b26d7cefbe46547157528c43afdf64505ed9a66dfd28e3eba81dd0a645`.

## Measured points

The xx moment of the unshifted path is 1/300 throughout. The table rounds
the other two identical moments, the mass and the smallest leading minor
of each matrix for display in the declared SI coordinates. Minors of
different orders have different dimensions. Their signs are the test.
The last column is the largest enclosure width on either side of the
transport equation in units of 2⁻²⁰⁰. The receipt retains all endpoints.

| Direction | t | yy = zz | Mass | Geodesic minimum | Linear minimum | Shift width |
|---|---:|---:|---:|---:|---:|---:|
| A → B | 1/10 | 0.00109958993 | 1.14869835 | 4.030327e-9 | 1.446759e-8 | 5328 |
| A → B | 1/5 | 0.00145091761 | 1.31950791 | 7.017206e-9 | 3.703704e-8 | 10978 |
| A → B | 3/10 | 0.00191449726 | 1.51571657 | 1.221767e-8 | 7.002315e-8 | 17101 |
| A → B | 2/5 | 0.00252619428 | 1.74110113 | 2.127219e-8 | 1.134259e-7 | 23779 |
| A → B | 1/2 | 0.00333333333 | 2 | 3.703704e-8 | 1.672454e-7 | 31107 |
| A → B | 3/5 | 0.00439835970 | 2.29739671 | 6.448523e-8 | 2.314815e-7 | 39201 |
| A → B | 7/10 | 0.00580367042 | 2.63901582 | 1.122753e-7 | 3.061343e-7 | 48180 |
| A → B | 4/5 | 0.00765798903 | 3.03143313 | 1.954827e-7 | 3.912037e-7 | 58207 |
| A → B | 9/10 | 0.0101047771 | 3.48220225 | 3.403551e-7 | 4.866898e-7 | 69450 |
| A → B | 1 | 0.0133333333 | 4 | 5.925926e-7 | 5.925926e-7 | 82113 |
| B → A | 11/10 | 0.000631548569 | 0.870550563 | 1.157407e-9 | -0.000001388889 | — |
| B → A | 6/5 | 0.000478624315 | 0.757858283 | 5.787037e-10 | -0.000005555556 | — |
| B → A | 13/10 | 0.000362729401 | 0.659753955 | 2.893519e-10 | -0.000009722222 | — |
| B → A | 7/5 | 0.000274897481 | 0.574349177 | 1.446759e-10 | -0.00001388889 | — |
| B → A | 3/2 | 0.000208333333 | 0.5 | 7.233796e-11 | -0.00001805556 | — |
| B → A | 8/5 | 0.000157887142 | 0.435275282 | 3.616898e-11 | -0.00002222222 | — |
| B → A | 9/5 | 0.0000906823503 | 0.329876978 | 9.042245e-12 | -0.00003055556 | — |
| B → A | 2 | 0.0000520833333 | 0.25 | 2.260561e-12 | -0.00003888889 | — |
| B → A | 5/2 | 0.0000130208333 | 0.125 | 7.064254e-14 | -0.00005972222 | — |
| B → A | 3 | 0.00000325520833 | 0.0625 | 2.207579e-15 | -0.00008055556 | — |

## Independent check and decision

BoldMaple used 380-bit integer fifth-root brackets for the mass from
m⁵ = 2ᵏ or 2¹⁰⁻ᵏ, where k = 10t. The moments follow from yy = zz = m²/1200,
and translation leaves the determinant equal to yy²m/300. All 300 bounds
enclosed the independent results and all 160 straight-line entries and
minors agreed exactly. The largest transport width was below 2⁻¹⁸³.
The incorrect xx result enclosed √((7/1200)(1/75)), disjoint from 1/120.

The verdict is `falsifier-rejected`. This addresses positivity and frame
transport for the specified pair. It gives no speed or identification
advantage. An application still needs a support bound and the separate
PILOT-C-03 comparison required by KILL-MARROW-INERTIA.
