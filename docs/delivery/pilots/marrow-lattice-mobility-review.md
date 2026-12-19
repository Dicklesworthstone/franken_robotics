# PILOT-C-01 review · 19 December 2026 UTC

**Decision.** The subgroup method explained one degree of freedom on
both Sarrus assemblies and the planar foot. It abstained at all five
Bennett poses, which have one degree of freedom by exact rank. This
rejects the registered falsifier and supports the advisory N13-28
implementation. Exact rank remains the method of record. There was
no speed comparison, model training or hardware experiment.

The [protocol](marrow-lattice-mobility.md) and
[program](../../../pilots/c01-lattice-mobility/mobility.py) were committed
in `793dcf5acc66a978628ae1636cda6ce5fb54c92f` at 08:31:18 UTC.
Construction C-01 linked to the registration in `341f64d6`.
The first host run started at 08:31:47 UTC under E0 with one CPU core,
CPython 3.15.0 and exact fractions. The command was
`python3 -I -B pilots/c01-lattice-mobility/mobility.py`.
The program BLAKE3 was
`ba11c3f8eeb5eab2dc0c5c1a99da4221248a48f96c498cbc3ae85b51d83856d3`.
An independent run matched all 12,125 bytes of the
[first output](../../../receipts/pilots/7cb1dbfdfc3630014c94c1cd38bdc8d6e0b1e70e1db1776f5c2d19ef8ce92ea8.json). The output includes
the ordered joint screws, loop products, nonzero Jacobian minors and
subgroup intersections at the admitted samples.

| Geometry | Exact closures | Spatial count | Rank | Mobility by rank | Lattice |
| --- | ---: | ---: | ---: | ---: | --- |
| Sarrus | 5/5 | 0 | 5 | 1 | 1 |
| Sarrus with 3–4–5 links | 5/5 | 0 | 5 | 1 | 1 |
| Bennett | 5/5 | −2 | 3 | 1 | undecided |
| Parallelogram foot | 5/5 | −2 | 3 | 1 | 1 |

The two Sarrus limbs fill three-dimensional planar-gliding groups
whose intersection consists of vertical translation. For Bennett,
each pair of skew revolutes generates a six-dimensional algebra
that two coordinates cannot fill. Taking the dimension of that
intersection as a mobility would return six. Guessing one would
agree with rank but violate the registered obligation to abstain.

## Assembly sensitivity and controls

The length-only Bennett edit could not assemble at any of its five
poses. The protocol proves why no zero-offset assembly exists.
The separate control at u = 1 changed the first length to 31/10
and solved offsets (2/5, −1/8, 13/40, 0). It closed exactly. Only
the second joint screw changed, the rank became four and mobility
became zero. Assigning zero mobility to the unassembled length-only
edit would have been invalid.

All 23 named program checks passed, including refusal of v = 6/u.
The driver `/bin/bash scripts/e2e/pilot_c01.sh` verified the original
registration and measured 121 passing assertions. Its second run,
with the receipt in the register, checked all 122 assertions including
byte identity with the first digest. The planted Bennett-number rule
triggered five findings in five poses. The planted Sarrus-plane rule
triggered ten findings in ten poses. These are pilot-specific controls.
The gate recorder makes any separate GATE-GAUNT-08 decision.
