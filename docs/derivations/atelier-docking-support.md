+++
rows = ["KA-701"]
pilot = "PILOT-PT-07"
carrier = "BD-347, N28a-23, BD-041"
+++

# KA-701: atelier-docking-support (§28.13)

- **Owner gate:** `GATE-ATEL-11` | **Due:** `M4` | **Tier:** `G1` | **Label:** `FACT: planning pilot BD-041 docking support enlargement (34,590 positive decisions; to be re-run before a gate cites it)`
- **Case:** Revalidation, enlarging hypothesis support of docking fixture (gains {1, 2}) by gain 33/32
- **Truth:** Indistinguishable from gain 1 at error radius 1/64; every one of the 34,590 positive decisions on each test grid is withdrawn
- **Negative control:** A hash match taken as verdict transfer (BD-347, N28a-23)

For first pulse `p`, the two readings are `p` and `33p/32`. Their midpoint
`65p/64` lies `|p|/64` from either reading. Since `|p| ≤ 3/4`, both errors
are at most `3/256 < 1/64`. The same observation can therefore come from either gain.
BD-041 reran the midpoint and two-grid checks in `PILOT-PT-07`.
The [reproduction archive](../../planning/astra-10x-reproduction.zip) contains
`followups/docking_support.txt`, `sha256:32e9f60edcfc93cc0e3dfd6648d5d230088066d7fd3daa1df7e838c91acaf1ba`.
