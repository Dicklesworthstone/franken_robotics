+++
rows = ["KA-601"]
carrier = "BD-195"
pending = "BD-195"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: BD-195, N24a-16)"]
+++
# Settled-Pose Reset Cache Known Answer (KA-601)

- **Section:** `§24.7` (`GATE-ARENA-08`) | **Owner gate:** `GATE-ARENA-08` | **Due:** `M2`
- **Tier / site:** `G1 · lockstep` | **Tolerance:** `gate(GATE-ARENA-08)` (<= 0.5 mm penetration, impulse within 5% of static support)
- **Carriers:** `BD-195`, `N24a-16`

## Analytic Derivation

- Every cached settled pose across all 64 initial states per reference robot satisfies maximum contact penetration `<= 0.5 mm` and first-step normal impulse `|J_1 - m*g*dt| / (m*g*dt) <= 0.05`.
- **Negative control:** any edit to the robot design manifest changes the cache key and invalidates prior settled-pose entries.
