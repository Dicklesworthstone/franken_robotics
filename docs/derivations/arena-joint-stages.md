+++
rows = ["KA-595"]
carrier = "N24a-11"
pending = "N24a-11"
tests = ["known_answers_arena::arena_registry_loads (N24-KA; carriers: N24a-11, N24c-10, N24a-28, N24a-30)"]
+++
# Joint Stage Accounting Known Answer (KA-595)

- **Section:** `§24.5`, `§24.16` | **Owner gate:** none (carrying bead `N24a-11` records no gate) | **Due:** `M1`
- **Tier / site:** `G1 · host` | **Tolerance:** `exact`
- **Carriers:** `N24a-11`, `N24c-10` (battery row 10), `N24a-28`, `N24a-30`

## Analytic Derivation

- On `N = 20` equiprobable worlds, let `F_1` and `F_2` be the failure sets of stages 1 and 2 with `|F_1| = |F_2| = 1`.
- By inclusion-exclusion, the joint passing set has size `20 - |F_1 U F_2|`.
- If `F_1 != F_2` (disjoint failures), `|F_1 U F_2| = 2`, giving `18/20 = 9/10`.
- If `F_1 = F_2` (coincident failure), `|F_1 U F_2| = 1`, giving `19/20`.
- Naive product `(19/20)^2 = 361/400 = 0.9025` corresponds to `18.05/20`, which is impossible on 20 worlds.
