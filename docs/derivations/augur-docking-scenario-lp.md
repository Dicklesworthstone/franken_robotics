+++
rows = ["KA-657"]
carrier = "N25c-20, N25c-22, BD-127, N25d-37"
+++

# augur-docking-scenario-lp (KA-657)

- **KA-657** (`GATE-AUGUR-04`, `M1`, `FACT: planning pilot 51 scenario-tree LPs (to be re-run before a gate cites it)`): Docking family against a scenario-tree program -> 51 linear programs agree with the exact answer. Control: none stated.
  - Derivation: DESIGN proposed control (N25-KA/N38b-33): shifting actuator bound by U+1/32 shifts optimum by 1/32 or 1/64.

What the control gives (`N38b-33`, `KA-657`, due `M1`): `NC-2681` (owner `N25-KA`/`N25d-37` first control, `frob-conformance/nc-2681`, neighbour actuator bound / first-command coefficient `2` for `5/2`) and `NC-2682` (second record, `frob-conformance/nc-2682`, omitting the packet-timing branch from the scenario tree) both break `51/51` agreement with the exact docking oracle.
