# Shared nuisance parameters and the four-law probe

**reproduced** for [PILOT-NUISANCE-01](PILOT-NUISANCE-01.md), N25e-40, GATE-AUGUR-34 pilot reading.

The modeled exposure-time ceiling was fixed at **5/3** against direct measurement (1.25 s versus 0.75 s) and **1** against an expert given the same four laws.

The falsifier holds if a margin misses by more than 0.001 N or a reading or gap by more than 0.0001, an enclosure contradicts the grid, any dwell up to 1/4 s separates the two decisions, or any of the three probes scores below 900/900.

## KA-978 — margins in newtons

The 201 × 201 grid shares q and τ within a trial. The independent column lets the pads take opposite extremes. Bounds are rounded outward.

| Law | Shared min | At (q, τ in s) | Shared max | Shared bounds | Independent min | Independent bounds |
| --- | ---: | --- | ---: | --- | ---: | --- |
| V | 4.499383 | (0.1800, 0.9000) | 5.342545 | [4.498894412, 5.342926756] | 0.283572 | [0.283572460, 9.558354548] |
| P | -13.059775 | (0.1800, 0.9000) | -10.016168 | [-13.060243270, -10.015854803] | -15.075140 | [-15.075140326, -8.000803216] |
| C | 4.499383 | (0.1800, 0.9000) | 5.342545 | [4.498894412, 5.342926756] | 0.283572 | [0.283572460, 9.558354548] |
| D | 4.723981 | (0.1800, 1.1000) | 5.119423 | [4.723494378, 5.119915492] | -0.077624 | [-0.077623826, 9.928109523] |

Agreement with Appendix K (D at least 4.07 N shared, −0.0776 N independent) is **true**.

## KA-979 — least-cost separating probes

The gap includes ±0.02 on each opposing envelope of one observation. 0 candidates at or below 1/4 s separated P from D or the full opposing class.

| Radius | Dwell (s) | Least P | Greatest V, C, D | Gap | Lower bound | Cost (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 3/2 | 1/2 | 0.820591 | 0.767717 | 0.012874 | 0.012873815 | 0.75 |
| 2 | 1/2 | 0.893666 | 0.787427 | 0.066239 | 0.066239278 | 0.75 |
| 3 | 1/2 | 0.950913 | 0.801938 | 0.108975 | 0.108974907 | 0.75 |

Largest gap at minimum cost selects r = 3 at 1/2 s.

## Correct decisions out of 225 trials per law

| Schedule | V | P | C | D | D wrong | D refusals | All laws |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| four_law_r3_2_t500ms | 225 | 225 | 225 | 225 | 0 | 0 | 900/900 |
| four_law_r2_t500ms | 225 | 225 | 225 | 225 | 0 | 0 | 900/900 |
| four_law_r3_t500ms | 225 | 225 | 225 | 225 | 0 | 0 | 900/900 |
| three_law_r2_t125ms | 225 | 225 | 225 | 0 | 225 | 0 | 675/900 |
| direct_mission_dwell | 225 | 225 | 225 | 225 | 0 | 0 | 900/900 |

BD-043's PILOT-PT-03 gives 675/675 in class and 0/225 on withheld D at r = 2 and 1/8 s (KA-639 and CX-279). Direct measurement uses both noisy readings.

## Negative controls

- d-as-p caught = true. 0 separating probes at 1/2 s. r=3/2, t=1/2, max VCD is 0.85732117, expected 0.7677
- tau-shared-q-indep caught = true. V 3.157768 N, P -13.544845 N, C 3.157768 N, D 3.509487 N

## Scope and provenance

This synthetic fixture cannot establish physical performance. A fifth law can reverse the decision. The frozen protocol identifies the earlier exploratory Python and Rust evaluations. The compiled Rust example produced the reported values.

- Protocol `blake3:288cc4d8f19380837114adc900fe53d71330b73fca06bf975b3e5c8c1a80467f`
- Truth `fixtures/augur/pad-relaxation/truth.json` (`blake3:c35b7f2debf243ccc2e124d410d35dfca63f24fd2f252c1065c7a90ce87b45a2`, `sha256:a0a4f282c774160e769c70c5c6a658f02e00fe5409fb2f4eccf5a2bf1047e9ef`)
- Receipt `receipts/pilots/9c52cfa242c1fc5d2b6ac5167d053fe0d182ad42c68bd08e6a72ded84126f2a7.json`
