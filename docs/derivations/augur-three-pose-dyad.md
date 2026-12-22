+++
rows = ["KA-653"]
carrier = "N25d-16, N25d-17, N25d-19, BD-361, N25d-38"
+++

# augur-three-pose-dyad (KA-653)

- **KA-653** (`GATE-AUGUR-17`, `M4`, `DESIGN`): Three-pose dyad through (0, 0), (2, 0), (0, 2) -> Pivot (1, 1), radius^2 = 2. Control: none stated.
  - Derivation: Circumcenter of (0,0), (2,0), (0,2) is (1,1) with r^2 = 2. DESIGN proposed control (N25-KA/N38b-33): centroid (2/3, 2/3) gives unequal squared distances 8/9, 20/9, 20/9.

What the control gives (`N38b-33`, `KA-653`, `NC-2679`, linked owner `N25-KA`/`N25d-38`, `frob-conformance/nc-2679`, due `M4`): returning the triangle centroid `(2/3, 2/3)` in place of the exact circumcentre `(1, 1)` (`r^2 = 2`) fails the three-pose dyad pivot check.
