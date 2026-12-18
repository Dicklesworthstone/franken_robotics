+++
rows = ["KA-637"]
carrier = "BD-129, BD-041, N25c-22, N25d-37"
+++

# augur-docking-family (KA-637)

- **KA-637** (`GATE-AUGUR-03`, `M1`, `FACT: planning pilot BD-041 docking grid (to be re-run before a gate cites it)`): Docking family -> Admitted iff eps < (U + 1/2)/4 on U in [1/2, 1]; of 561 cells 344 admitted, 217 excluded, 9 on the boundary; at U = 3/4, eps = 5/16 both worlds can read 15/16. Control: A non-strict comparator admits the equality case (BD-129, BD-041, N25c-22).
  - Derivation: U = 1/2 + i/32 (i=0..16), eps = j/64 (j=0..32): 2j < 32 + i holds in 344/561 cells, equality in 9, excluded in 217.
