+++
rows = ["KA-967", "KA-968"]
carrier = "N25e-10, N25e-12, N25e-11"
+++

# augur-leg-power-dual (KA-967, KA-968)

- **KA-967** (`GATE-AUGUR-27`, `M3`, `DESIGN`): Leg holds 12 kg * 9.81 = 117.72 N at lever arm l and moves foot at 1.5 m/s with 2 N*m, 80 rad/s motor -> Multipliers (1, 1) give 8829/8000 > 1 (176.58 W vs 160 W), infeasible; with 2.5 N*m product 8829/10000 and l=0.2 m, N=10 satisfies both (0.94176, 0.9375). Control: Relaxation dropping coupling multiplier admits infeasible 2 N*m motor (N25e-10, N25e-12).
- **KA-968** (`GATE-AUGUR-27`, `M3`, `DESIGN`): Two-term relaxation cases (0.6, 0.6) and (0.9, 0.15) -> Exact two-term relaxation enclosure separates feasible and infeasible cases. Control: Single-term relaxation merges (0.6, 0.6) and (0.9, 0.15) (N25e-11, N25e-12).
