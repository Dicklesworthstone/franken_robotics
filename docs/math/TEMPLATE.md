# Construction Contract Template (`C-nn`)

Every construction specification (`docs/math/C-nn.md`, `C-01` through `C-40`) MUST contain these exact ten sections in this exact order (`N10a-01`, §9 D-2, §10).

Closed evidence / proof classes (never use the word for blanket confirmation outside these four):
- `Proved`: a general statement accepted by a Lean kernel.
- `Certified`: an instance accepted by a checker with an offline-checkable certificate.
- `Tested`: held on a stated set of cases.
- `Estimated`: a number from a model or a statistical procedure.

## 1. Object and definitions

State the mathematical object, its domain, and define every symbol used in the contract.

- Object: `<name and carrier type>`
- Symbols: `<symbol>`: `<meaning and dimension / units>`

## 2. What it replaces and the payoff

State what naive or ad-hoc mechanism this construction replaces, the expected payoff, the generic comparator (D-17), and the gate or milestone date that measures the payoff.

- Replaces: `<baseline or ad-hoc mechanism>`
- Generic comparator: `<off-the-shelf baseline for D-17>`
- Payoff: `<measured quantity and gate id or milestone by>` (threshold: `<criterion>` TARGET)

## 3. Conventions fixed

Fix all sign, frame, ordering, unit, and tie-breaking conventions so that no host and subsystem implementation can disagree.

- Frames and handedness: `<right-handed SI conventions>`
- Matrix / vector ordering: `<explicit layout>`
- Determinism class: `<D0 / D1 / D2>`

## 4. Statements

Every statement carries a stable identifier `C-nn.Sk`, a kind (`identity`, `conservation`, `symmetry`, `inequality`, `enumeration`, or `verdict`), a closed proof class (`Proved`, `Certified`, `Tested`, or `Estimated`), its route and checker, the integration test path, and the registered negative control.

| id | kind | statement | proof class | route and checker | test | negative control |
|---|---|---|---|---|---|---|
| C-00.S1 | identity | Example algebraic identity checked by exact rational arithmetic | Tested | exact rational reference in `tests/support/` | `frob-conformance::laws_c00::s1_example` | `NC-0001` |

## 5. Formulas

Provide complete, self-contained formulas matching Section 3 conventions and every statement in Section 4.

- Formula (C-00.S1): `<complete mathematical expression>`
- Tolerance / acceptance bound: `|r| <= 1e-12` TARGET

## 6. Fixtures and known answers

List every hand-checkable fixture and known-answer row (`KA-nnn`) with its derivation file under `docs/derivations/`. Every numeric constant in this section MUST be tagged `exact`, `DESIGN`, or `FACT`; each `exact` figure is reproduced by a rational-arithmetic unit test.

- `KA-000` (`docs/derivations/example.md`): fixture parameter `a = 3/4` exact, reference output `y = 9/16` exact.
- Planning-scale reference budget `N = 64` DESIGN; literature reference value `0.95` FACT (`SRC-001`).

## 7. Failure cases, refusals and the retirement condition

State every failure mode, its typed refusal code (`FROB-REF-nnn`), its honest limits, and (where applicable) the `retired_when` observation that withdraws the optimization.

- Failure case: `<degenerate or out-of-domain input>` -> refusal `FROB-REF-nnn`.
- Threshold for fallback / kill trigger: `<trigger condition>` TARGET.
- Retired when: `<observation that withdraws the optimization, or "not applicable (Solid)">`.

## 8. What it does not claim

State the explicit scope boundaries and honest limits where evidence narrows or excludes claims.

- Does not claim `<out-of-scope physical regime or unmeasured transfer>`.
- Does not substitute for `<required downstream gate or reality measurement>`.

## 9. Foundations

Every foundation line MUST state repository, path, commit pin, observation date (`YYYY-MM-DD`), and its admission gate (`INT-...`) or `"not admitted"` (Reading Rule 1, FACT).

- FACT: repo `frankensim`, path `crates/fs-math/src/lib.rs`, pin `483d09c682f2`, date `2026-11-21`, admission `INT-FSIM-01`.
- FACT: repo `frankensympy`, path `crates/fsym-core/src/lib.rs`, pin `29f847c1`, date `2026-11-21`, admission `not admitted`.

## 10. Implementation map

Map this construction to its owning crates, types, verbs, gates, theorem cards, analyses, and (when tier contains `F` or `M`) its pilot and ceiling.

- Tier: `<S / F / M>`
- Crates: `<owning crate(s)>`
- Rust type: `<crate::path::TypeName>`
- Verb: `<verb.name>`
- Gates: `<GATE-...>` (every gate must exist in `registries/gates.toml`; this contract defines none)
- Theorem cards: `<T-nn>`
- Analyses: `<A-nn>`
- Pilot and ceiling: `<PILOT-... and ceiling statement, or "not applicable (Solid)">`
