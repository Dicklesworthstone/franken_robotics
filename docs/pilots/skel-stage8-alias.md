# Pilot Protocol: Preflight Stage 8 Observation-Alias Search (`PILOT-SKEL-04`)

- **Pilot ID:** `PILOT-SKEL-04`
- **Mechanism:** preflight stage 8 observation-alias search (`frob-analyze`, §14.15, §14.11, §20.12)
- **Tier:** `F` (Frontier)
- **Owner:** §14.15
- **Pilot bead:** `N14b-15`
- **Gated beads:** `N14b-13` (preflight stage 8: observation-alias search and refusal 120 with its repair)
- **Work package:** `WP-38`
- **Milestone:** `M3`
- **Kill gate:** `KILL-SKEL-ALIAS`
- **Freeze date:** `2026-12-03`
- **Registration ledger sequence:** `0001`
- **Plan provenance:** §14.15, §14.11, §20.12, §0.7, §38.5; KA-274, KA-275

---

## 1. Frozen Machine-Readable Protocol Parameters

`tools/pilots/stage8_alias.py` (invoked via `scripts/pilots/stage8_alias.sh`) hashes this entire file with BLAKE3 and embeds the digest into its NDJSON stream and JSON receipt.

```toml
schema = "frob.skel.stage8-alias-pilot-protocol/1"
pilot_id = "PILOT-SKEL-04"
bead = "N14b-15"
beacon_positions = [[-1, 0], [1, 0]]
third_beacon_position = [0, 2]
beacon_world_a = [0, 1]
beacon_world_b = [0, -1]
beacon_error_separating = "2/5"
beacon_error_overlapping = "3/2"
payload_probe_correct_prob = "3/4"
payload_prior_left = "1/2"
payload_independent_read_counts = [1, 3, 5, 7]
payload_shared_error_read_counts = [1, 3, 5, 7]
negative_control_mutants = ["instant-only"]
```

---

## 2. Stated Benefit Ceiling (Frozen Before Any Measurement)

Preflight stage 8 removes missions that no policy can solve on the given sensors; the gain is the training not spent on them.

---

## 3. Fixtures and Nine Registered Hand Predictions (Frozen Before Script Exists)

### Fixture 1: Range Beacons (KA-274)

- Two range beacons at $(-1, 0)$ and $(1, 0)$.
- World `A` places the robot at $(0, 1)$; World `B` places the robot at $(0, -1)$.
- Safe action sets are disjoint: `{"decrease_y"}` in World `A` vs `{"increase_y"}` in World `B` (moving toward the opposite side of the beacon line in the world's convention).
- Both worlds read exact range $\sqrt{2}$ from each beacon (`squared_distance = 2`).
- Local Fisher / observability information matrix at $(0, 1)$ (sum of outer products of unit range gradients $\frac{1}{\sqrt{2}}(1, 1)$ and $\frac{1}{\sqrt{2}}(-1, 1)$):
  $$J(0, 1) = \tfrac{1}{2}\begin{bmatrix}1 & 1\\ 1 & 1\end{bmatrix} + \tfrac{1}{2}\begin{bmatrix}1 & -1\\ -1 & 1\end{bmatrix} = \begin{bmatrix}1 & 0\\ 0 & 1\end{bmatrix} = I_2$$
  (full rank `2`, identical at $(0, -1)$ — proving a local observability check passes even though a global discrete observation alias exists).
- Optional third beacon at $(0, 2)$ reads exact range $1$ in World `A` and exact range $3$ in World `B`, separating the two worlds whenever bounded range error $\varepsilon < 1$ (since $[1 - \varepsilon, 1 + \varepsilon] \cap [3 - \varepsilon, 3 + \varepsilon] = \emptyset \iff \varepsilon < 1$).

### Fixture 2: Left-or-Right Payload (KA-275)

- A payload sits to the robot's left in World `L` and to its right in World `R`.
- Baseline sensing: one forward range sensor whose field of view covers neither side, plus proprioception (identical initial transcripts before the decision).
- Safe actions: `{"left"}` in World `L` and `{"right"}` in World `R` (disjoint).
- Variants:
  - Baseline (forward sensor only, no probe): alias under every probe; best equal-prior success is $1/2$.
  - Side-looking sensor added (control variant): worlds separate passively (`no-alias`, joint success `1`).
  - Permitted active probe `"rotate 90° and look"` (2-step history): passive transcripts match, active probe separates worlds (`aliased-passive`, causal policy tree succeeds in both worlds).
  - Binary probe reading the payload side correctly with exact probability $p = 3/4$ (error $1 - p = 1/4$), evaluated under $k \in \{1, 3, 5, 7\}$ independent reads and under $k \in \{1, 3, 5, 7\}$ reads sharing one common error bit. By Le Cam's bound (KA-275), no policy (deterministic or randomized) exceeds $\frac{1 + \mathrm{TV}(P_L, P_R)}{2}$ under equal priors.

### Table of Nine Registered Hand Predictions

| Case ID | Fixture & Regime | Registered Prediction |
|---|---|---|
| `C1_beacons_two_no_probe` | Beacons, two beacons, no probe | `alias`; local info matrix = $I_2$, yet no deterministic policy succeeds in both worlds (`0` joint, equal-prior best `1/2`) |
| `C2_beacons_third_err_0.4` | Beacons, third beacon at `(0, 2)`, range error `0.4` | `no-alias`; disjoint intervals `[3/5, 7/5]` vs `[13/5, 17/5]`, policy succeeds in both worlds (`1/1`) |
| `C3_beacons_third_err_1.5` | Beacons, third beacon at `(0, 2)`, range error `1.5` | `alias`; intervals `[-1/2, 5/2]` and `[3/2, 9/2]` overlap on `[3/2, 5/2]`, no policy succeeds across all admitted readings (`0` joint, `1/2` equal-prior on overlap) |
| `C4_payload_forward_only` | Payload, forward sensor only, no probe | `alias` under every probe; best equal-prior success `1/2` (`0` joint) |
| `C5_payload_rotate_probe` | Payload, `"rotate 90° and look"` probe permitted | `aliased-passive`; passive transcripts match, active probe separates worlds, causal probing policy succeeds in both worlds (`1/1`) |
| `C6_payload_binary_1_read` | Payload, binary probe `p = 3/4`, `1` read | `TV = 1/2`; exact Bayes bound `(1 + 1/2)/2 = 3/4`, attained by exhaustive deterministic policy enumeration |
| `C7_payload_binary_3_indep` | Payload, binary probe `p = 3/4`, `3` independent reads | Count laws `(1, 9, 27, 27)/64` vs `(27, 27, 9, 1)/64`; `TV = 44/64 = 11/16`; exact Bayes bound `27/32`, attained by majority vote over all `2^8 = 256` deterministic policies |
| `C8_payload_binary_5_and_7_indep` | Payload, binary probe `p = 3/4`, `5` and `7` independent reads | `k = 5`: `TV = 203/256`, exact Bayes bound `459/512` (`(270 + 405 + 243)/1024`); `k = 7`: `TV = 1759/2048`, exact Bayes bound `3807/4096` |
| `C9_payload_binary_shared_error` | Payload, binary probe `p = 3/4`, reads sharing one error bit | `TV = 1/2` and exact Bayes bound `3/4` for every read count `k in {1, 3, 5, 7}` |

---

## 4. Candidate Alias Rule, Falsifier, and Negative Control

- **Candidate alias rule:**
  - Compare full causal observation transcripts (including permitted probe actions and their returned observations) across the admitted world pair $(W_1, W_2)$ together with their safe action sets $(S_1, S_2)$:
    - If there exists a reachable admissible observation transcript shared by both worlds under EVERY permitted probe sequence AND $S_1 \cap S_2 = \emptyset$: return **`alias`** (witness = `(W_1, W_2, shared_transcript)`).
    - If passive (no-probe) transcripts overlap with $S_1 \cap S_2 = \emptyset$ while at least one permitted active probe produces disjoint transcripts across $(W_1, W_2)$: return **`aliased-passive`** (no active-alias refusal; repair names the separating probe).
    - If passive transcripts are already disjoint (or for noisy probes where $\mathrm{TV}(P_L, P_R) > 0$): return **`no-alias`** (or **`noisy-bounded`** with exact Bayes ceiling $(1 + \mathrm{TV})/2$).
- **Falsifier (grounds to reject funding):**
  - Any returned **`alias`** witness $(W_1, W_2)$ for which exhaustive enumeration of deterministic causal policy trees finds a policy that succeeds in **both** worlds $W_1$ and $W_2$ (on the witness's admitted reading schedule).
- **Second reportable metric (usefulness, not falsifier):**
  - `missed_aliases`: count of world pairs where exhaustive enumeration shows no policy succeeds in both worlds, yet the rule fails to return an `alias` witness.
- **Negative control inside the pilot (`--mutant instant-only`):**
  - A deliberately broken rule that compares transcripts only at the decision instant (ignoring probe history before the decision) falsely returns an **`alias`** witness on `C5_payload_rotate_probe`.
  - The exhaustive causal policy-tree enumerator then exhibits the probing policy (`step 0: rotate_90_look -> if side==left: left else right`) that succeeds in both worlds `L` and `R`, tripping `falsifier_holds = true` and returning non-zero exit code `2`.

---

## 5. Explicit Scope Limits (What This Pilot Does Not Do)

This pilot intentionally excludes:

- No physics simulator or rigid-body dynamics.
- No sensor rendering/raycasting pipeline (exact finite discrete/interval observation models only).
- No clocks, timing jitter, scheduling, or sensor latency.
- No continuous world family search (exact two worlds per fixture only).
- Randomized policies are covered via the exact Bayes/Le Cam bound (no randomized policy beats the best deterministic policy against a fixed prior).
- No production workspace code (`frob-analyze` stage 8 observation-alias engine and refusal 120 are deferred to `N14b-13` and `BD-244`).
