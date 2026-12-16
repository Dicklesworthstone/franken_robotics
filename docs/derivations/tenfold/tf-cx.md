# Ten-Fold Harness Counterexample Derivations (`CX-401` to `CX-427`)

Owner bead: `N39-CX` (`§39.9, §39.14, §39.16, §39.17, §39.20, §39.21, §39.22`).
Allocation block: `CX-401`..=`CX-427` (27 entries in `crates/frob-conformance/registry/allocations.toml`, mapped in table order; lasting working slugs retained solely in each entry's `slug` field in `counterexamples.toml`).
Determinism class: `D0` (exact rational arithmetic for binomial tails and ratios; double-precision transcendental evaluations where closed forms require `erfc` or roots).

Reused plan-time entries (owned by `N00-CX`, attached to `GATE-TENFOLD-03`):
- `CX-003`: declaring ten-fold when the point estimate is at least 10 on every brief confirms a true ratio of 10 in at most 18% of simulated campaigns.
- `CX-008`: reporting speed only on finished missions caps the restricted mean ratio by $R \le 1/q$ ($q = 0.12 \implies R \le 25/3 = 8.333\ldots$).

## Summary of Expected Defect Observations vs Truth (`CX-401` to `CX-427`)

Every planted defect yields an observation strictly separated from the true value or verdict of its case:

| Entry | Plant | Expected defective observation | True value / required verdict | Gates |
|---|---|---|---|---|
| `CX-401` | `N39a-27:avg_ratios` | Mean of per-family ratios $= (6 + 7 + 6.857 + 7.714 + 0.8125 + 9)/6 = 6.23$ | Ratio of sums $= 2.647$ | `GATE-TENFOLD-03` |
| `CX-402` | `N39a-27:drop_censored` | Dropping censored family 5 gives $42\,300 / 6\,000 = 7.05$ | Censored ratio of sums (charging horizon $H$) $= 2.647$ (`INV-TENFOLD-05`) | `GATE-TENFOLD-03` |
| `CX-403` | `N39a-37:wrong_arm_ceiling` | Own ledger train share $10\%$ gives ceiling $1/(1 - 0.10) = 1.111\ldots$ (`1.11`) | Rival closed-ledger train share $54.67\%$ gives ceiling $1/(1 - 0.5467) = 2.206$ | `GATE-TENFOLD-03`, `GATE-TENFOLD-09` |
| `CX-404` | `N39a-17:limit_as_warm` | Warm limit $= 8.617$ quoted without $S$ and $N^*$ | Amortized warm verdict $R_{\text{warm}}(10) = 2.120$ | `GATE-TENFOLD-03` |
| `CX-405` | `N39a-17:standing_asset_omitted` | Setting $S_A = 0$ gives $8.617$ at every $N$ and $N^* = 1$ | True break-even $N^* = 5$ with standing cost $S_A$ declared; rejected | `GATE-TENFOLD-03` |
| `CX-406` | `N39a-29:normal_guard` | Uncorrected normal tail passes $4/4, 9/12, 21/32$ ($\alpha=0.05$) and $6/6, 10/12$ ($\alpha=0.0125$) | Exact binomial guard requires unreachable, $10/12, 22/32$ ($0.05$) and unreachable, $11/12$ ($0.0125$) | `GATE-TENFOLD-03` |
| `CX-407` | `N39a-33:four_family_cell` | Confirmatory cell with $m = 4$ opened (4/4 exact tail $= 1/16 = 0.0625 > 0.05$) | Verdict unreachable; refused or opened descriptive | `GATE-TENFOLD-03`, `GATE-TENFOLD-04` |
| `CX-408` | `N39a-30:bootstrap_zero_counts` | Percentile bootstrap on 24 zeros gives interval width $0$ | Exact zero-count upper bound $1 - 0.05^{1/24} = 0.117346$ (printed $0.1174$, rounded up) | `GATE-TENFOLD-03` |
| `CX-409` | `N39a-35:peek_verdict` | Fixed-$n$ verdict requested at sequential monitor's stopping time | Study types never mixed (`INV-TENFOLD-07`); rejected | `GATE-TENFOLD-03` |
| `CX-410` | `N39a-35:futility_on_running_p` | Stops after 7 families below 3 with $E = 1.5^7 = 17.0859375$ (`17.09`) $< 20$ | Valid anytime futility stop requires $E \ge 20$ (8 families: $1.5^8 = 25.62890625$, `25.63`) | `GATE-TENFOLD-03` |
| `CX-411` | `N39a-07:false_certificate` | False certificate passed by builder checker | Contradicted at sealed probe point; disqualifies arm | `GATE-TENFOLD-03` |
| `CX-412` | `N39b-02:canary_in_transcript` | Sealed-world canary appears in arm transcript | Any leak voids touched cells and retires families | `GATE-TENFOLD-03` |
| `CX-413` | `N39a-24:ledger_three_percent_open` | Ledger with $3\%$ unattributed kept in ceilings | Exceeds $2\%$ closure rule: flagged `ledger-open`, excluded from ceilings (`INV-TENFOLD-04`) | `GATE-TENFOLD-03`, `GATE-TENFOLD-02` |
| `CX-414` | `N39a-18:freeze_after_open` | Arm freeze timestamp strictly after suite opening | Rejected; all arms frozen before suite opening (`INV-TENFOLD-03`) | `GATE-TENFOLD-03`, `GATE-TENFOLD-04` |
| `CX-415` | `N39a-08:judge_in_tuning_logs` | Tuning access log invokes adjudicating simulator | Disqualifies arm for judge-isolation breach | `GATE-TENFOLD-03`, `GATE-TENFOLD-05` |
| `CX-416` | `N39b-35:bootstrap_population_ratio` | Percentile bootstrap certifies ten-fold in $78.6\%$ of 24-family rare-tail suites | True population ratio $1.8215$; valid contrast test certifies $0\%$ | `GATE-TENFOLD-10` |
| `CX-417` | `N39b-35:rate_as_time_ratio` | 25-mission decision-rate ratio $R_{\text{rate}} = 9.677$ quoted as time ratio | Required estimand $R_{\text{time}} = 10.081$ | `GATE-TENFOLD-10` |
| `CX-418` | `N39b-34:missions_as_units` | 24 missions on 1 site entered as $24$ independent units | 1 family replicate (not 24); refused by `eval.preanalyze` | `GATE-TENFOLD-10`, `GATE-TENFOLD-12` |
| `CX-419` | `N39b-18:private_kit_input` | Kit input marked `private` accepted | Non-redistributable/private kit input refused | `GATE-TENFOLD-08` |
| `CX-420` | `N39b-37:pack_digest_changed` | Arm pack digest changed after audit sign-off | Digest mismatch voids the arm | `GATE-TENFOLD-11` |
| `CX-421` | `N39b-41:missed_withdrawal` | Amendment sequence has $1$ missed withdrawal | Scoped claim requires $0$ missed withdrawals; fails | `GATE-TENFOLD-12` |
| `CX-422` | `N39b-45:ablation_above_bound` | Information-only replay reports ratio $1.6$ with $70\%$ unremoved training | Ceiling $1/0.7 = 10/7 \approx 1.4286$ (`1.43`); $1.6 > 1.43$ voids stratum | `GATE-TENFOLD-13` |
| `CX-423` | `N39b-43:word_against_declared_only` | Awards ten-fold using $F/B = 12$ alone | Composed incumbent $W$ beats $B$ with $F/W = 4$; verdict governed by $\min(F/B, F/W) = 4$ | `GATE-TENFOLD-13`, `GATE-TENFOLD-06` |
| `CX-424` | `N39a-18:arm_patched_after_open` | Defect fixed in frozen arm A after suite opened | Affected cells voided and re-run at next gate | `GATE-TENFOLD-03` |
| `CX-425` | `N39bp3-01:pin_moved_in_freeze` | Sibling/incumbent pin advanced between paired runs in open freeze | `tenfold.protocol-breach`: spanning runs/cells marked `void: stack moved` | `GATE-TENFOLD-07` |
| `CX-426` | `N39a-35:tournament_futility_stop` | Futility stop requested at M7 after 8 families below 3 ($E = 25.63$) | Tournament monitor reports `futility-crossing` without stopping; `stop-cell` refused | `GATE-TENFOLD-07` |
| `CX-427` | `N39b-08:incumbent_pin_drift` | Incumbent container digest differs from audited pin | Stops before any timing; incomplete disclosure refused with `FROB-REF-862` | `GATE-TENFOLD-01` |

## Exact Arithmetic Derivation for `CX-406` (Binomial Guard vs Normal Tail)

For $m$ independent family comparisons under the null sign law $K \sim \operatorname{Bin}(m, 1/2)$, the exact upper tail is the exact rational:

$$P(K \ge k) = \frac{1}{2^m} \sum_{j=k}^{m} \binom{m}{j}.$$

The critical count $k^*_{\text{exact}}(m, \alpha)$ is the smallest integer $k \in \{0, \dots, m\}$ with $P(K \ge k) \le \alpha$, or `none` if $P(K = m) = 2^{-m} > \alpha$.

The uncorrected normal approximation uses $z(k) = (k - m/2)/(\sqrt{m}/2)$ and tail $\bar{\Phi}(z) = \frac{1}{2} \operatorname{erfc}(z/\sqrt{2})$.
The continuity-corrected normal approximation uses $z_c(k) = (k - 1/2 - m/2)/(\sqrt{m}/2)$.

### Guard Table at $\alpha = 0.05 = 1/20$

| $m$ | Exact binomial $k^*$ (exact tail) | Uncorrected normal $k_u$ ($z$, normal tail, exact tail) | Continuity-corrected $k_c$ | Uncorrected vs exact |
|---:|---|---|---:|---|
| 4 | none (4/4 = 1/16 = 0.062500) | 4 (z = 2.0000, tail = 0.022750, exact = 1/16 = 0.062500) | none | **DIFFERS** |
| 5 | 5 (1/32 = 0.031250) | 5 (z = 2.2361, tail = 0.012674, exact = 1/32 = 0.031250) | 5 | agrees |
| 6 | 6 (1/64 = 0.015625) | 6 (z = 2.4495, tail = 0.007153, exact = 1/64 = 0.015625) | 6 | agrees |
| 8 | 7 (9/256 = 0.035156) | 7 (z = 2.1213, tail = 0.016947, exact = 9/256 = 0.035156) | 7 | agrees |
| 12 | 10 (79/4096 = 0.019287) | 9 (z = 1.7321, tail = 0.041632, exact = 299/4096 = 0.072998) | 10 | **DIFFERS** |
| 16 | 12 (2517/65536 = 0.038406) | 12 (z = 2.0000, tail = 0.022750, exact = 2517/65536 = 0.038406) | 12 | agrees |
| 24 | 17 (536155/16777216 = 0.031957) | 17 (z = 2.0412, tail = 0.020613, exact = 536155/16777216 = 0.031957) | 17 | agrees |
| 32 | 22 (107594213/4294967296 = 0.025051) | 21 (z = 1.7678, tail = 0.038550, exact = 236618693/4294967296 = 0.055092) | 22 | **DIFFERS** |

At $\alpha = 0.05$:
- Uncorrected normal differs from exact binomial on **exactly three rows**: $m \in \{4, 12, 32\}$:
  - $m = 4$: passes $4/4$ ($z = 2.0000$, normal tail $0.0228 \le 0.05$) whereas exact tail $1/16 = 0.0625 > 0.05$ (unreachable, hiding `CX-407`).
  - $m = 12$: passes $9/12$ ($z = 1.7321$, normal tail $0.0416 \le 0.05$) whereas exact tail $299/4096 = 0.0730 > 0.05$ and $10/12$ ($79/4096 = 0.0193$) is needed.
  - $m = 32$: passes $21/32$ ($z = 1.7678$, normal tail $0.0385 \le 0.05$) whereas exact tail $236\,618\,693/2^{32} = 0.0551 > 0.05$ and $22/32$ ($107\,594\,213/2^{32} = 0.0251$) is needed.
- Uncorrected normal **agrees** on $m \in \{5, 6, 8, 16, 24\}$ (mutant is not caught on those rows).
- Continuity-corrected normal agrees with exact binomial on **every** $m \in \{4, 5, 6, 8, 12, 16, 24, 32\}$ at $\alpha = 0.05$, so only the uncorrected normal mutant is a usable control.

### First Holm Step (Four Cells) at $\alpha = 0.0125 = 1/80$

| $m$ | Exact binomial $k^*$ (exact tail) | Uncorrected normal $k_u$ ($z$, normal tail, exact tail) | Continuity-corrected $k_c$ | Uncorrected vs exact |
|---:|---|---|---:|---|
| 4 | none (4/4 = 1/16 = 0.062500) | none | none | agrees |
| 5 | none (5/5 = 1/32 = 0.031250) | none | none | agrees |
| 6 | none (6/6 = 1/64 = 0.015625) | 6 (z = 2.4495, tail = 0.007153, exact = 1/64 = 0.015625) | none | **DIFFERS** |
| 8 | 8 (1/256 = 0.003906) | 8 (z = 2.8284, tail = 0.002339, exact = 1/256 = 0.003906) | 8 | agrees |
| 12 | 11 (13/4096 = 0.003174) | 10 (z = 2.3094, tail = 0.010461, exact = 79/4096 = 0.019287) | 11 | **DIFFERS** |
| 16 | 13 (697/65536 = 0.010635) | 13 (z = 2.5000, tail = 0.006210, exact = 697/65536 = 0.010635) | 13 | agrees |
| 24 | 18 (190051/16777216 = 0.011328) | 18 (z = 2.4495, tail = 0.007153, exact = 190051/16777216 = 0.011328) | 18 | agrees |
| 32 | 23 (43081973/4294967296 = 0.010031) | 23 (z = 2.4749, tail = 0.006664, exact = 43081973/4294967296 = 0.010031) | 23 | agrees |

At $\alpha = 0.0125$:
- Uncorrected normal differs from exact binomial on **exactly two rows**: $m \in \{6, 12\}$:
  - $m = 6$: passes $6/6$ ($z = 2.4495$, normal tail $0.0072 \le 0.0125$) whereas exact tail $1/64 = 0.0156 > 0.0125$ (no critical count exists).
  - $m = 12$: passes $10/12$ ($z = 2.3094$, normal tail $0.0105 \le 0.0125$) whereas exact tail $79/4096 = 0.0193 > 0.0125$ and $11/12$ ($13/4096 = 0.0032$) is needed.
- Uncorrected normal **agrees** on $m \in \{4, 5, 8, 16, 24, 32\}$ (including $m = 4, 5$ both unreachable and $m = 8, 16, 24, 32$ matching critical counts).

Across both levels ($0.05$ and $0.0125$), the uncorrected normal mutant differs on **exactly the five rows**: $(m=4, 0.05)$, $(m=12, 0.05)$, $(m=32, 0.05)$, $(m=6, 0.0125)$, and $(m=12, 0.0125)$, and on zero agreeing rows.

## Additional Exact Checks

- `CX-401`: $(6 + 7 + 48/7 + 54/7 + 13/16 + 9)/6 = (22 + 102/7 + 13/16)/6 = (2464 + 1632 + 91)/(112 \cdot 6) = 4187/672 = 6.23065476\ldots \approx 6.23 \neq 2.647$.
- `CX-402`: $42\,300 / 6\,000 = 141/20 = 7.05 \neq 2.647$.
- `CX-403`: $1/(1 - 1/10) = 10/9 = 1.111\ldots$ (`1.11`) vs $1/(1 - 0.5467) = 10000/4533 = 2.20604\ldots$ (`2.206`).
- `CX-408`: $1 - 0.05^{1/24} = 0.11734605\ldots$, rounded up as an upper bound to $0.1174$, strictly greater than the zero-width percentile bootstrap ($0$).
- `CX-410`: $(3/2)^7 = 2187/128 = 17.0859375 < 20$ (`17.09`); $(3/2)^8 = 6561/256 = 25.62890625 \ge 20$ (`25.63`).
- `CX-422`: $1 / 0.7 = 10/7 = 1.42857\ldots$ (`1.43`) $< 1.6$.
