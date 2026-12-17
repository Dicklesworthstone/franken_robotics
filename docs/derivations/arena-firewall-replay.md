+++
rows = ["KA-623"]
carrier = "BD-261"
pending = "BD-261"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: BD-261, N24b-17, N24b-19, N24b-24, BD-383, N24b-25)"]
+++
# Qualification Firewall and Replay Known Answer (KA-623)

- **Section:** `§24.13` (`GATE-QUAL-02` at `M3`, `GATE-QUAL-03` replay half at `M5`) | **Owner gate:** `GATE-QUAL-02` | **Due:** `M3`
- **Tier / site:** `G4 · auditor, daemon` | **Tolerance:** `exact`
- **Carriers:** `BD-261`, `N24b-17`, `N24b-19`, `N24b-24` (firewall); `BD-383`, `N24b-25` (replay, M5)

## Analytic Derivation

- All `10^4` fuzzed read attempts across every surface verb leak zero sealed fields.
- Offline replay verifies level series `alpha_i`, request commitments before cluster derivation (`INV-QUAL-04`), and cluster derivation after close; any planted leak, index reorder, request mutation, or cluster reuse is rejected.
