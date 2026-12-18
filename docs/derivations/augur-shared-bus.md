+++
rows = ["KA-643"]
carrier = "N25c-28, N25c-30, BD-360, N25a-08, N25d-38"
+++

# augur-shared-bus (KA-643)

- **KA-643** (`GATE-AUGUR-16`, `M4`, `DESIGN`): Shared bus: two fingers each need one powered tick; the bus powers one finger per tick -> Zero one-tick schedules; two two-tick schedules. Control: An additive peak rule prunes the feasible two-tick case; local motor limits are identical in both cases (N25c-28, N25c-30, BD-360).
  - Derivation: Two fingers on 1-slot bus: 0 schedules in 1 tick, 2 schedules (1 then 2; 2 then 1) in 2 ticks.
