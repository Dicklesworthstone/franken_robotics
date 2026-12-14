<!-- fixture: synthetic -->
# Planted Contract Defect: Forbidden Proof Class (`NC-0451`, `N10a-01` plant c)

## 1. Object and definitions

- Object: synthetic test construction.

## 2. What it replaces and the payoff

- Payoff: synthetic threshold `<= 1e-6` TARGET.

## 3. Conventions fixed

- Determinism class: D0.

## 4. Statements

| id | kind | statement | proof class | route and checker | test | negative control |
|---|---|---|---|---|---|---|
| C-01.S1 | identity | Planted statement with forbidden proof class | Verified | synthetic | `frob-conformance::g0_doctrine::d2_contract_shape` | `NC-0451` |

## 5. Formulas

- Identity: `x = x`.

## 6. Fixtures and known answers

- Fixture constant `x = 1` exact.

## 7. Failure cases, refusals and the retirement condition

- None (synthetic fixture).

## 8. What it does not claim

- Synthetic negative-control fixture only.

## 9. Foundations

- FACT: repo `frankensim`, path `crates/fs-math/src/lib.rs`, pin `483d09c682f2`, date `2026-11-21`, admission `INT-FSIM-01`.

## 10. Implementation map

- Gates: `GATE-GAUNT-01`.
