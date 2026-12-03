# Pilot Protocol: Coupling Budgets for Chance and Expectation Transport (`PILOT-COUPLING-01`)

- **Pilot ID:** `PILOT-COUPLING-01`
- **Mechanism:** coupling budgets for chance and expectation claims across `mission.transport` (§25.29, §25.11, C-40)
- **Tier:** `F` (Frontier)
- **Owner:** `§25.29`
- **Pilot bead:** `N25e-01`
- **Gated beads:** `N25e-02`, `N25e-03`, `N25e-05`
- **Integrated gate:** `GATE-AUGUR-25` (finite part, pilot reading)
- **Work package:** `WP-66`
- **Milestone:** `M4`
- **Kill gate:** `KILL-COUPLING` (M4 finite clause decided by `N25ex-01`; M8 tray clause decided by `N25e-06`)
- **Freeze date:** `2026-12-03`
- **Registration ledger sequence:** `0001`
- **Plan provenance:** §25.29, §25.11, §0.7, §10 C-40; known-answer tags `augur-late-01`, `augur-late-02`

---

## 1. Frozen Machine-Readable Protocol Parameters

```toml
schema = "frob.augur.coupling-budget-pilot-protocol/1"
pilot_id = "PILOT-COUPLING-01"
bead = "N25e-01"
integrated_gate = "GATE-AUGUR-25"
kill_gate = "KILL-COUPLING"
binary = "pilot-coupling-budget"
seed_start = 0
seed_end_exclusive = 200
fixture_count = 200
max_kernel_denominator = 1000
state_count_range = [3, 8]
horizon_range = [1, 12]
perturbation_steps = ["0", "1/1000", "3/1000", "1/100", "1/20", "3/10"]
slack_thresholds = ["1/100", "1/50", "1/20"]
known_answer_tags = ["augur-late-01", "augur-late-02"]
negative_controls = ["mean-instead-of-max", "universal-label", "unpreserved-feature"]
determinism_class = "D0"
```

---

## 2. Falsifier and Benefit Ceiling (Frozen Before Any Fixture Is Generated)

- **Falsifier:** one transported bound of the 200 fixtures violated by the exact target value (`LB_chance > P_B(accept)` or `|E_B - E_A| > B * sum_eps`).
- **Stated benefit ceiling:** one qualification study saved per transported skill whose coupling budget `sum_eps` is below the claim's slack; **none on speed** (no simulation time is saved).
- **Fallback (`KILL-COUPLING`):** `mission.transport` ships for universal claims only; chance and expectation claims are re-measured on the target in the qualification lane.

---

## 3. Fixture Model and Exact Arithmetic

Each finite Markov fixture is a tuple `(S_A, S_B, Lambda, ell_A, ell_B, x_A0, x_B0, K_A, K_B, R, T, accept, reward, B)`:

1. Finite state sets `S_A`, `S_B` with surjections `ell_A: S_A -> Lambda` and `ell_B: S_B -> Lambda` onto a shared finite label set `Lambda`, and initial states `(x_A0, x_B0)` with `ell_A(x_A0) = ell_B(x_B0)`.
2. Relation `R = { (x_A, x_B) in S_A x S_B : ell_A(x_A) = ell_B(x_B) }`.
3. Horizon `T >= 1` transition steps (`t = 0 .. T - 1`), with one row-stochastic transition kernel `K_A[t]` and `K_B[t]` per step whose entries are exact rationals (`frob_cert::rational::Rational`) with denominators dividing `1000` (`<= 1000`).
4. Acceptance predicate `accept` on the label history `(ell(s_0), ..., ell(s_T))` (drawn from terminal-label, always-safe-label, and eventually-reach-label predicates) and additive label-history reward `r(ell_0..T) = sum_{t=0}^T w_t(ell_t)` bounded in `[0, B]` on every label history.
5. **Exact coupling budget:** for every step `t in 0..T` and every related pair `(x_A, x_B) in R`, let `p_t` and `q_t` be the successor-label laws `(ell_A)_# K_A[t](x_A)` and `(ell_B)_# K_B[t](x_B)`. Their total-variation distance is
   `TV(p_t, q_t) = (1/2) * sum_{lambda in Lambda} |p_t(lambda) - q_t(lambda)|`,
   and the step budget is `eps_t = max_{(x_A, x_B) in R} TV(p_t, q_t)`. Total budget `sum_eps = sum_{t=0}^{T-1} eps_t`.
6. **Transported bounds:**
   - Chance lower bound: `LB = P_A(accept) - sum_eps` (requires `LB <= P_B(accept)`).
   - Expectation radius: `radius = B * sum_eps` (requires `|E_B - E_A| <= B * sum_eps`).
7. **Exact truth:** `P_A(accept)`, `P_B(accept)`, `E_A`, and `E_B` are computed by exact rational forward propagation of the state (and 2-state DFA where needed) distributions over all `T` steps. Zero floating-point arithmetic is used in any computation or comparison.

---

## 4. Seeded Fixture Suite (`0..200`)

- **Seed 0 (`augur-late-01`, two-outcome reversal):** `|S_A| = |S_B| = 3` (`start`, `fail`, `succ`), `T = 1`, `K_A(start -> succ) = 99/100`, `K_B(start -> succ) = 1/100`. Expected: `sum_eps = 49/50` (`0.98`), `P_A = 99/100`, `LB = 1/100` (`0.01`), `P_B = 1/100`, claim `"at least 95/100"` not transported (refused).
- **Seed 1 (`augur-late-02`, ten-step chain):** `T = 10`, `eps_t = 3/1000` on every step `t = 0..9`, `P_A(accept) = 99/100`. Expected: `sum_eps = 3/100` (`0.03`), `LB = 24/25` (`0.96`), exact `P_B(accept) = (987/1000) * (997/1000)^9 > 24/25`.
- **Seeds `2..199` (198 deterministic seeded random fixtures):** generated with deterministic SplitMix64 from the fixture seed with `|S_A|, |S_B| in [3, 8]`, `|Lambda| in [2, min(|S_A|, |S_B|)]`, `T in [1, 12]`, per-step perturbation drawn from `{0, 1/1000, 3/1000, 1/100, 1/20, 3/10}` applied to the shared label-level kernel and renormalized exactly with denominators dividing `1000`.

---

## 5. Negative Controls (Must Each Produce >= 1 Violated Bound)

1. **`mean-instead-of-max`:** replaces `max_{(x_A, x_B) in R} TV` with the arithmetic mean over `R`. On the planted `T = 1` two-pair fixture (`(a, b)` reached with `TV = 1/2`, `(a', b')` unreached with `TV = 0`, `P_A = 1`, `P_B = 1/2`), the exact max gives `LB = 1/2` (holds with equality), whereas the mean mutant yields `eps = 1/4` and `LB = 3/4 > 1/2` (caught violation).
2. **`universal-label`:** marks the chance claim universal and transports `P_A = 99/100` unchanged on Seed 0 (`LB = 99/100 > 1/100 = P_B`, caught violation).
3. **`unpreserved-feature`:** evaluates an acceptance predicate that reads a raw state index not preserved by `R` (two states share a label with `sum_eps = 0`, `P_A = 1`, `P_B = 0`, giving `LB = 1 > 0`, caught violation).

---

## 6. Explicit Scope Limits

- Finite-state discrete-time Markov fixtures with exact label-equality relation `R` only (no continuous state spaces, no physics dynamics, no non-functional transport coupling LPs).
- Evidence class is `Tested` for `"no violation on 200 fixtures"`; the pilot validates the finite soundness argument and ceiling slack distribution before funding `N25e-02` / `N25e-03`, and proves nothing about physical transfer (covered separately by the tray stage `N25e-04`).
- Determinism class `D0`: exact rational arithmetic, explicit seeds, byte-identical canonical JSON across runs and hosts.
