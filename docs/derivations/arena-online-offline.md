+++
rows = ["KA-596"]
carrier = "N24a-07"
pending = "N24a-07"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24a-07, N24a-08, N24a-09, BD-121, N24c-10)"]
+++
# Online and Offline Evaluator Agreement Known Answer (KA-596)

- **Section:** `§24.5`, `§24.16` | **Owner gate:** `GATE-ARENA-03` | **Due:** `M1`
- **Tier / site:** `G1 · host` | **Tolerance:** `exact` (bit-for-bit equality)
- **Carriers:** `N24a-07`, `N24a-08`, `N24a-09`, `BD-121`, `N24c-10` (battery row 8)

## Analytic Derivation

- For every past-time STL operator (`H`, `O`, `S`) evaluated over a finite trace `x[0..T]`, the streaming deque monitor and the definitional offline evaluator compute the same extrema over the exact clipped prefix window `[max(0, t - b), t - a]`.
- At the terminal sample `t = T`, the online monitor value must match the offline evaluator bit for bit (`f64::to_bits`).
- **Negative control:** a monitor that zero-pads or sentinel-pads windows shorter than `b` diverges from the offline evaluator on short prefixes.
