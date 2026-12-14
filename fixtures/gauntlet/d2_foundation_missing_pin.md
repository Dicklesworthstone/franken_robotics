<!-- fixture: synthetic -->
# Planted Contract Defect: Foundation Line Missing Pin (`NC-0453`, `N10a-01` plant e)

## 1. Object and definitions

- Object: synthetic test construction.

## 2. What it replaces and the payoff

- Payoff: synthetic threshold `<= 1e-6` TARGET.

## 3. Conventions fixed

- Determinism class: D0.

## 4. Statements

| id | kind | statement | proof class | route and checker | test | negative control |
|---|---|---|---|---|---|---|
| C-01.S1 | identity | Synthetic identity | Tested | synthetic | `frob-conformance::g0_doctrine::d2_reading_rules` | `NC-0453` |

## 5. Formulas

- Identity: `x = x`.

## 6. Fixtures and known answers

- Fixture constant `x = 1` exact.

## 7. Failure cases, refusals and the retirement condition

- None (synthetic fixture).

## 8. What it does not claim

- Synthetic negative-control fixture only.

## 9. Foundations

- FACT: repo `frankensim`, path `crates/fs-math/src/lib.rs`, date `2026-11-21`, admission `INT-FSIM-01`.

## 10. Implementation map

- Gates: `GATE-GAUNT-01`.
