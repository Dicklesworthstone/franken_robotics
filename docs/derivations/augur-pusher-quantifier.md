+++
rows = ["KA-628"]
carrier = "BD-131, N25a-03, N25a-22, N25d-37"
+++

# augur-pusher-quantifier (KA-628)

- **KA-628** (`GATE-AUGUR-02`, `M1`, `DESIGN`): Pusher y = max(0, g*u - d), g in [1/2, 2], u in [0, 2], d in [0, 1/4], target y in [3/4, 5/4] -> Per-build command set: all of [1/2, 2]; shared command set: empty. Control: The prefix forall g exists u offered for exists u forall g is rejected (FROB-REF-826 by auditor; FROB-REF-881 by verb) (BD-131, N25a-03).
  - Derivation: Per-build u = 1/g achieves g*u = 1 so y in [3/4, 1]. Shared u needs u >= 2 at g=1/2 and u <= 5/8 at g=2 -> empty.
