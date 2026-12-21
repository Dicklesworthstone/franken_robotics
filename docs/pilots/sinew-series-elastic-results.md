# Pilot Results: Two-Mass Resonance by Hand for Series Elasticity (`PILOT-SINEW-01`)

**Bead:** `N15b-19` (`WP-33`, Milestone M6, Tier `F`)
**Frozen protocol:** [`docs/pilots/sinew-series-elastic.md`](sinew-series-elastic.md) (`blake3:0c179dc5f73bc539ac1b44d57df6a7351e6ef44a7b83c04de5b67898f908ca24`, registered in commit `2dcbfb02`)
**Stepping tool:** [`tools/pilots/sinew_series_elastic.py`](../../tools/pilots/sinew_series_elastic.py) (`blake3:97ab6bc781b36d689575edc97fa48741185fe6a063c90b46a4cac0f3a22aa465`)
**Committed receipt:** [`receipts/pilots/8c1fed1e8dc2b134292629d8c43c64f68cb7dfa65d202080dc7d7cd5540c130c.json`](../../receipts/pilots/8c1fed1e8dc2b134292629d8c43c64f68cb7dfa65d202080dc7d7cd5540c130c.json)
**Date / Session:** `2026-12-21` (`AntigravityPrime`, host Darwin arm64, CPython 3, single CPU thread under E0; independent of any future `N15b-18` implementation session)

---

## 1. Ceiling Restated Before Result

- **Ceiling:** Fidelity where a resonance lies inside the control bandwidth; nil for stiff drives (`value = "none on speed"`).
- **Precondition:** A measured stiffness card is still required before funding `N15b-18`; this pilot does not supply hardware stiffness measurements.

## 2. Hand Values and Maximum Admissible Midpoint Step (1% Bound)

Reflected rotor inertia $J_1 = N^2 J_r = 9^2 \times 10^{-4} = 0.0081\text{ kg}\cdot\text{m}^2$, $\omega = \sqrt{k(J_1 + J_2)/(J_1 J_2)}$, 1% midpoint threshold $\omega h \le 0.3490 \le 0.35$:

| Case | Description | $k$ (N·m/rad) | $J_1$ (kg·m²) | $J_2$ (kg·m²) | Hand $\omega$ (rad/s) | $f$ (Hz) | Inside 50 Hz ref | $\omega h$ (2 ms) | Pred $\omega_h/\omega$ (2 ms) | Pred $\omega_h/\omega$ (1/480 s) | $h_{\max,1\%}$ (ms) |
|---|---|---:|---:|---:|---:|---:|:---:|---:|---:|---:|---:|
| A | Soft series spring | 100 | 0.0081 | 0.02 | 131.7030 | 20.96 | Yes | 0.2634 | 0.9943 | 0.9938 | 2.654 |
| B | Stiffer spring | 400 | 0.0081 | 0.02 | 263.4060 | 41.92 | Yes | 0.5268 | 0.9778 | 0.9760 | 1.327 |
| C | Belt stretch | 2,000 | 0.0081 | 0.02 | 588.9937 | 93.74 | No | 1.1780 | 0.9037 | 0.8970 | 0.593 |
| D | Mid-stiffness spring | 500 | 0.0081 | 0.02 | 294.4969 | 46.87 | Yes | 0.5890 | 0.9725 | 0.9703 | 1.187 |
| E | Heavy link | 2,000 | 0.0081 | 0.20 | 506.8664 | 80.67 | No | 1.0137 | 0.9255 | 0.9201 | 0.690 |

## 3. Stepped Implicit-Midpoint Results (200 Periods, $\delta(0) = 0.01\text{ rad}$)

Across all 30 implicit-midpoint runs (`{A, B, C, D, E} × {2 ms, 1/480 s} × {h/2, h, 2h}`):
- Maximum relative energy drift: **$1.75 \times 10^{-14}$** (`< 10^-12`).
- Maximum total angular momentum drift: **$1.39 \times 10^{-17}\text{ N}\cdot\text{m}\cdot\text{s}$** (`< 10^-12`).
- Maximum zero-crossing vs. closed-form $(2/h)\arctan(\omega h/2)$ disagreement: **$6.76 \times 10^{-5}$** (`< 10^-4`).
- Second-order convergence ratio $|\omega_{h/2}/\omega - 1| / |\omega_h/\omega - 1|$: **0.2519** (Case A), **0.2577** (Case B), **0.2595** (Case D) at 2 ms — all within 10% of $1/4 = 0.25$.

### Base step $h = 2\text{ ms}$ (500 Hz default referee step)

| Case | Step | $h$ (ms) | $\omega_{\text{stepped}}$ (rad/s) | Closed-form $\omega_h$ (rad/s) | $\omega_h / \omega$ | Rel error | Method agree | Energy drift | 1% Verdict |
|---|---|---:|---:|---:|---:|---:|---:|---:|:---:|
| A | $h/2$ | 1.000 | 131.5131 | 131.5131 | 0.9986 | 0.14% | $3.0 \times 10^{-8}$ | $8.8 \times 10^{-15}$ | PASS |
| A | $h$ | 2.000 | 130.9493 | 130.9493 | 0.9943 | 0.57% | $2.4 \times 10^{-7}$ | $1.8 \times 10^{-14}$ | **PASS** |
| A | $2h$ | 4.000 | 128.7781 | 128.7779 | 0.9778 | 2.22% | $1.7 \times 10^{-6}$ | $9.2 \times 10^{-15}$ | FAIL |
| B | $h/2$ | 1.000 | 261.8986 | 261.8987 | 0.9943 | 0.57% | $2.4 \times 10^{-7}$ | $1.8 \times 10^{-14}$ | PASS |
| B | $h$ | 2.000 | 257.5562 | 257.5557 | 0.9778 | 2.22% | $1.7 \times 10^{-6}$ | $9.2 \times 10^{-15}$ | **FAIL** |
| B | $2h$ | 4.000 | 242.4325 | 242.4332 | 0.9204 | 7.96% | $3.0 \times 10^{-6}$ | $4.3 \times 10^{-15}$ | FAIL |
| C | $h/2$ | 1.000 | 572.8009 | 572.8008 | 0.9725 | 2.75% | $8.7 \times 10^{-8}$ | $6.5 \times 10^{-15}$ | FAIL |
| C | $h$ | 2.000 | 532.2981 | 532.2873 | 0.9037 | 9.63% | $2.0 \times 10^{-5}$ | $5.3 \times 10^{-15}$ | **FAIL** |
| C | $2h$ | 4.000 | 433.4531 | 433.4690 | 0.7359 | 26.41% | $3.7 \times 10^{-5}$ | $6.1 \times 10^{-15}$ | FAIL |
| D | $h/2$ | 1.000 | 292.3957 | 292.3957 | 0.9929 | 0.71% | $7.3 \times 10^{-8}$ | $7.5 \times 10^{-15}$ | PASS |
| D | $h$ | 2.000 | 286.4004 | 286.4004 | 0.9725 | 2.75% | $8.7 \times 10^{-8}$ | $6.5 \times 10^{-15}$ | **FAIL** |
| D | $2h$ | 4.000 | 266.1491 | 266.1437 | 0.9037 | 9.63% | $2.0 \times 10^{-5}$ | $5.3 \times 10^{-15}$ | FAIL |
| E | $h/2$ | 1.000 | 496.4159 | 496.4146 | 0.9794 | 2.06% | $2.6 \times 10^{-6}$ | $6.1 \times 10^{-15}$ | FAIL |
| E | $h$ | 2.000 | 469.1157 | 469.1257 | 0.9255 | 7.45% | $2.1 \times 10^{-5}$ | $8.5 \times 10^{-15}$ | **FAIL** |
| E | $2h$ | 4.000 | 396.1218 | 396.1088 | 0.7815 | 21.85% | $3.3 \times 10^{-5}$ | $5.7 \times 10^{-15}$ | FAIL |

### Base step $h = 1/480\text{ s}$ (480 Hz sibling humanoid rollout step)

| Case | Step | $h$ (ms) | $\omega_{\text{stepped}}$ (rad/s) | Closed-form $\omega_h$ (rad/s) | $\omega_h / \omega$ | Rel error | Method agree | Energy drift | 1% Verdict |
|---|---|---:|---:|---:|---:|---:|---:|---:|:---:|
| A | $h/2$ | 1.042 | 131.4970 | 131.4970 | 0.9984 | 0.16% | $3.7 \times 10^{-8}$ | $9.5 \times 10^{-15}$ | PASS |
| A | $h$ | 2.083 | 130.8859 | 130.8859 | 0.9938 | 0.62% | $4.4 \times 10^{-8}$ | $8.7 \times 10^{-15}$ | **PASS** |
| A | $2h$ | 4.167 | 128.5397 | 128.5396 | 0.9760 | 2.40% | $6.8 \times 10^{-7}$ | $3.5 \times 10^{-15}$ | FAIL |
| B | $h/2$ | 1.042 | 261.7718 | 261.7719 | 0.9938 | 0.62% | $4.4 \times 10^{-8}$ | $8.7 \times 10^{-15}$ | PASS |
| B | $h$ | 2.083 | 257.0794 | 257.0792 | 0.9760 | 2.40% | $6.8 \times 10^{-7}$ | $3.5 \times 10^{-15}$ | **FAIL** |
| B | $2h$ | 4.167 | 240.9097 | 240.9084 | 0.9146 | 8.54% | $5.0 \times 10^{-6}$ | $5.0 \times 10^{-15}$ | FAIL |
| C | $h/2$ | 1.042 | 571.4954 | 571.4956 | 0.9703 | 2.97% | $3.3 \times 10^{-7}$ | $6.0 \times 10^{-15}$ | FAIL |
| C | $h$ | 2.083 | 528.2943 | 528.2999 | 0.8969 | 10.31% | $1.0 \times 10^{-5}$ | $7.1 \times 10^{-15}$ | **FAIL** |
| C | $2h$ | 4.167 | 425.7553 | 425.7630 | 0.7229 | 27.71% | $1.8 \times 10^{-5}$ | $9.3 \times 10^{-15}$ | FAIL |
| D | $h/2$ | 1.042 | 292.2194 | 292.2194 | 0.9923 | 0.77% | $1.3 \times 10^{-8}$ | $6.4 \times 10^{-15}$ | PASS |
| D | $h$ | 2.083 | 285.7477 | 285.7478 | 0.9703 | 2.97% | $3.3 \times 10^{-7}$ | $6.0 \times 10^{-15}$ | **FAIL** |
| D | $2h$ | 4.167 | 264.1472 | 264.1499 | 0.8969 | 10.31% | $1.0 \times 10^{-5}$ | $7.1 \times 10^{-15}$ | FAIL |
| E | $h/2$ | 1.042 | 495.5612 | 495.5607 | 0.9777 | 2.23% | $1.1 \times 10^{-6}$ | $3.9 \times 10^{-15}$ | FAIL |
| E | $h$ | 2.083 | 466.3450 | 466.3534 | 0.9201 | 7.99% | $1.8 \times 10^{-5}$ | $5.3 \times 10^{-15}$ | **FAIL** |
| E | $2h$ | 4.167 | 390.0290 | 390.0554 | 0.7695 | 23.05% | $6.8 \times 10^{-5}$ | $4.6 \times 10^{-15}$ | FAIL |

## 4. Remedies Tested (All Five Cases at $h = 2\text{ ms}$ and $h = 1/480\text{ s}$)

| Case | Plain midpoint (2 ms) | Sub-step ×2 (2 ms) | Sub-step ×4 (2 ms) | Exact exponential (2 ms) | Exact exponential (1/480 s) |
|---|---:|---:|---:|---:|---:|
| A | 0.57% (PASS) | 0.14% (PASS) | 0.04% (PASS) | $1.5 \times 10^{-5}\%$ (PASS) | $5.0 \times 10^{-5}\%$ (PASS) |
| B | 2.22% (FAIL) | 0.57% (PASS) | 0.14% (PASS) | $1.5 \times 10^{-4}\%$ (PASS) | $3.4 \times 10^{-4}\%$ (PASS) |
| C | 9.63% (FAIL) | 2.75% (FAIL) | 0.71% (PASS) | $9.4 \times 10^{-4}\%$ (PASS) | $4.8 \times 10^{-3}\%$ (PASS) |
| D | 2.75% (FAIL) | 0.71% (PASS) | 0.18% (PASS) | $3.4 \times 10^{-5}\%$ (PASS) | $9.7 \times 10^{-5}\%$ (PASS) |
| E | 7.45% (FAIL) | 2.06% (FAIL) | 0.53% (PASS) | $1.1 \times 10^{-3}\%$ (PASS) | $4.3 \times 10^{-4}\%$ (PASS) |

All 10 exact-exponential runs and all 10 sub-step ×4 runs pass the 1% bound with energy drift $\le 2.10 \times 10^{-13}$ (`< 10^-12`).

## 5. Negative Controls (Both Caught)

1. **`explicit-euler`** (Case A, $h = 2\text{ ms}$, 200 periods): relative energy drift **$9.87 \times 10^{138}$** (`>> 10^-12`) — **CAUGHT**.
2. **`unreflected-rotor`** (Case D with unreflected $J_1 = 10^{-4}\text{ kg}\cdot\text{m}^2$): hand frequency **$2{,}241.65\text{ rad/s}$** vs. reflected **$294.50\text{ rad/s}$** (relative error **$661.2\% \gg 1\%$**) — **CAUGHT**.

## 6. Decision, Remedy, Stiffness Bounds per Tier, and Consequence for `N15b-18`

- **Per-case verdict under plain implicit midpoint:** Case A **PASS**; Cases B, C, D, E **FAIL** at both $h = 2\text{ ms}$ and $h = 1/480\text{ s}$. Because Cases B ($41.9\text{ Hz}$) and D ($46.9\text{ Hz}$) lie inside the 50 Hz DESIGN control-bandwidth reference, **`N15b-18` MUST NOT be funded in plain implicit-midpoint form**.
- **Overall pilot verdict:** **`falsifier-rejected`** (survived with remedy): Case A passes plain midpoint, and two remedies inside the referee's design — **exact exponential linear update** for the two-mass spring-inertia pair and **sub-stepping ×4** — bring all five cases A–E cleanly inside 1% at both $2\text{ ms}$ and $1/480\text{ s}$ with energy drift $< 10^{-12}$.
- **Chosen remedy and stiffness bounds per tier (to apply to `N15b-18` when funded via `N15bp4-01`):**
  1. **Referee tier (`L4`, $h = 2\text{ ms}$ or $1/480\text{ s}$):** use the **exact exponential update** for the linear spring-inertia pair (unbounded stiffness fidelity on linear elements, zero frequency warp up to Nyquist $\omega h < \pi$). Where coupled nonlinearities force implicit midpoint, enforce $\omega h_{\text{sub}} \le 0.35$ via automatic sub-stepping ($m = 2$ for $\omega \le 350\text{ rad/s}$, $m = 4$ for $\omega \le 700\text{ rad/s}$).
  2. **Batched / GPU tiers (`L3`, $h = 2\text{ ms}$ or $1/480\text{ s}$ without sub-stepping):** admit series-elastic cards only within the 1% midpoint validity bound $\omega h \le 0.35$ (for the standard fixture $J_1 = 0.0081, J_2 = 0.02\text{ kg}\cdot\text{m}^2$: $k_{\max} \le 176.6\text{ N}\cdot\text{m/rad}$ at $2\text{ ms}$, $k_{\max} \le 162.7\text{ N}\cdot\text{m/rad}$ at $1/480\text{ s}$; with $m = 4$ sub-stepping at $2\text{ ms}$, $k_{\max} \le 2{,}824.9\text{ N}\cdot\text{m/rad}$). Cards above the tier bound are either sub-stepped/exact-updated or refused on that tier.
  3. **Fallback path (`KILL-SINEW-SEA`, Round-4 Note #1 lead ruling):** `frob-actuate::card::ActuatorCard` (`BD-069`) admits optional descriptive `series_stiffness_nm_per_rad` / `series_stiffness`, and `ActuatorCard::l3_result_flags(compliance_modelled = false)` emits `"compliance not modelled"` whenever an L3 result binds a card declaring compliance while the compliant element is absent from the build.
  4. **Scope revision notice for `N15b-18`:** Per AGENTS.md staging-file rules, this session does not edit `planning/fable/beads/defs/`; the required scope update for `N15b-18` (replacing plain implicit midpoint with the exact exponential linear update + $\omega h_{\text{sub}} \le 0.35$ tier stiffness bound) is recorded here, in `pilots.toml` (`[[pilot.result]].limits`), and in `docs/provenance/review_log.toml` Round 21 for `N15bp4-01` and the `N15b-18` staging update.
