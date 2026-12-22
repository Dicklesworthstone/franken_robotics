+++
rows = ["KA-636"]
carrier = "BD-129, BD-134, N25c-22, N25d-37"
+++

# augur-docking-late (KA-636)

- **KA-636** (`GATE-AUGUR-03`, `M1`, `DESIGN`): Docking, packet late -> No common command vector; all 561 late-packet cells excluded. Control: none stated.
  - Derivation: Common vector gives positions s and 2s, cannot both equal 1. DESIGN proposed control (N25-KA/N38b-33): lowering where late packet is usable before second command returns 344 admitted cells.

What the control gives (`N38b-33`, `KA-636`, `NC-2673`, linked owner `N25-KA`/`N25d-37`, `frob-conformance/nc-2673`, due `M1`): treating the late velocity packet as usable before the second command admits `344` cells instead of excluding all `561` late-packet cells.
