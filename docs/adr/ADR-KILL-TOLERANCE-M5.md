# ADR-KILL-TOLERANCE-M5: Kill-Gate Decision for `KILL-TOLERANCE`

> Enacted early in Wave 1 (`RCB-09A`, `WP-84`) under `N40-03` / `KNOWN_DRIFTS.md` Conventions 4 and 10 because `PILOT-FOUNDRY-01` (`N31b-08`) already ran and recorded `verdict = "falsifier-holds"` on both falsifier clauses. Enacting this ADR now prevents M1–M4 implementers from building dead sensitivity-driven tolerance allocation code that the pilot has already refuted.
>
> **Registry sync note:** The exact `decision` entry for `registries/gates.toml` is specified in `## Downstream Changes` and lands alongside `cargo xtask check-generated --write` once `RCB-01` clears the upstream sibling workspace lock.

## Metadata

- **Kill gate:** `KILL-TOLERANCE`
- **Milestone:** `M5`
- **Reading:** `primary`
- **Scope (if `scope_kind` set):** `whole-row`
- **Date (ISO-8601 UTC):** `2026-12-18T07:38:00Z`
- **Recording session:** `sess-rcb09a-independent-20261218`
- **Implementer sessions excluded:** `sess-n31b08-foundry-tolerance-20261213, vmi1153651-pilot-author`

## Trigger and Amendments Applied

- **Trigger as registered:** `GATE-FOUNDRY-08 fails, or band-extreme checks fail on more than a fifth of features in the pilot`
- **Amendments applied (`[[amendment]]`):** `none`

## Measured Values and Receipts

| Read Gate / Pilot | Trigger Bound | Measured Value | Receipt Hash (`receipts/gates/` or `receipts/pilots/`) |
|---|---|---|---|
| `PILOT-FOUNDRY-01` (`band-extreme failing_feature_share`) | `<= 0.200000` (at most 1/5 of 8 features; `max_band_discrepancy_um <= 30.0`) | `0.875000` (7/8 features attributed: `L1, L2, L3, L4, x_O4, y_O4, cy`; `max_band_discrepancy_um = 30.547378 um` at corner mask `0b10000110` at `40 deg`) — **FALSIFIER HOLDS** | `8a1ed395ba899f6e093f88bb986fd811655fc3321cd0a3319748e58d2d6e466c` |
| `PILOT-FOUNDRY-01` (`held-out coverage_allocated`) | `>= 0.996918` (`p* = 0.9973` minus one-sided 99% binomial tolerance at `N = 100,000` draws) | `0.996630` (99% Wilson CI `[0.996124, 0.997070]`; equal-tolerance null control passed at `0.997040 >= 0.996918`; near-singular potency control caught at `0.982530`; zero-sensitivity and seed-reuse controls refused) — **FALSIFIER HOLDS** | `8a1ed395ba899f6e093f88bb986fd811655fc3321cd0a3319748e58d2d6e466c` |

Protocol provenance: `docs/pilots/foundry-tolerance.md` (`blake3:19a7519b8f10a109ff69eb9e13fe81dadbc947fd32e067c0a7483264c9bdda54`, frozen `2026-12-13`, `ledger_seq = "0001"`), registered under schema `frob.gauntlet.pilot/1` in `crates/frob-conformance/registry/pilots.toml`, cross-verified bit-identical across Linux x86_64 hosts `vmi1153651` and `hz4` against `frankensim@efa657c166071826221ebf8936254fd28947fca7`.

Root cause established directly by the pilot: single-angle first-order allocation at `40 deg` loosened `L1` and `x_O4` 9.4× to `±1845.26 um` (`3.69 mm` combined ground-pivot shift), inducing a `30.547 um > 30.0 um` nonlinear cross-term discrepancy at corner mask `0b10000110` attributing 7 of 8 features (`0.875 > 0.2`), while loosening `cy` to `443.45 um` (where sensitivity rises 1.86× by `120 deg`) widened the joint 5-angle Monte Carlo tail to `0.996630 < 0.996918`.

## Outcome

- **Outcome:** `fired`
- **If `deferred`:** `n/a`
- **Fallback in force (if `fired`):** `Worst-case boxes per interface`
- **Capability name carried from now on:** `worst-case boxes per interface (interval tolerance enclosure, §31.11 fallback)`

## Beads Re-Read

Every gated and decision bead for `PILOT-FOUNDRY-01` / `KILL-TOLERANCE` carries an explicit disposition per `N40-03` step 6 and `N41-17` rule 5:

- `N31a-31`: `superseded by this ADR` (`sensitivity-driven single-pose tolerance allocator is unfunded; interface tolerances ship via worst-case boxes per interface`)
- `N31a-32`: `superseded by this ADR` (`cost-weighted 1/t sensitivity allocation path is unfunded after PILOT-FOUNDRY-01 falsifier-holds`)
- `N31a-33`: `stands on the fallback` (`band-extreme nonlinear enclosure verification applies to worst-case interface boxes`)
- `N31a-56`: `stands on the fallback` (`build-packet tolerance table emits worst-case interface boxes with explicit interval provenance instead of allocated statistical bands`)
- `BD-406`: `stands on the fallback` (`Foundry II tolerance gate verifies worst-case boxes per interface rather than sensitivity-allocated statistical stackup`)
- `N31b-18`: `superseded by this ADR` (`KILL-TOLERANCE decision enacted early from verified PILOT-FOUNDRY-01 receipt 8a1ed395...; re-opening requires a redesigned multi-pose bounded-loosen pilot under ADR-KILL-TOLERANCE-M5-reopened.md`)

## Downstream Changes

- **Gates becoming `killed` or `superseded`:** `GATE-FOUNDRY-08` (sensitivity-driven statistical tolerance allocation clause) becomes `superseded` by the worst-case interface box check; `KILL-TOLERANCE` records `outcome = "fired"` with `adr = "docs/adr/ADR-KILL-TOLERANCE-M5.md"` and `receipts = ["8a1ed395ba899f6e093f88bb986fd811655fc3321cd0a3319748e58d2d6e466c"]` in `registries/gates.toml` once `cargo xtask check-generated --write` runs post-`RCB-01`.
- **Release cells withdrawn:** `none` (Foundry tolerance verification continues on the conservative `Worst-case boxes per interface` fallback; no robot morphology release cell is withdrawn).
- **Wording removed from README and reports:** Replace any claim of *"sensitivity-driven tolerance allocation"* or *"1/t statistical tolerance cost reduction"* with *"worst-case boxes per interface (interval tolerance fallback, ADR-KILL-TOLERANCE-M5)"* in `README.md`, `docs/delivery/pilots.md`, `docs/delivery/risks.md`, and `docs/delivery/register/REGISTER.md`.
- **Rolling re-read line (if `mode = "rolling"` and exit > `decided`):** `n/a (mode = "exit", decided = "M5")`.
