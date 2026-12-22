# ADR-DEC-N20a-49: Exposure-Window Half-Open Boundary Convention (`[open, close)`)

- **ID:** `ADR-DEC-N20a-49`
- **Status:** `accepted (2026-12-21)`
- **Governing bead:** `N20a-49` (`frob-n20a-49-51hr`)
- **Downstream impact:** 2,537 open beads
- **First milestone:** `M0`
- **Plan references:** Conventions chapter (`KA-204`, `CX-104`, `N13-06`), Sensorium chapter (`KA-475`, `CX-201`, `GATE-SENS-04`, `GATE-SENS-18`, `N20a-06`, `N12-42`)

## Context & Verified Ground Truth

1. Integrating sensors (force-torque, integrating accelerometers, rolling-shutter camera rows) integrate impulses over adjacent exposure windows sharing boundary instant $t$. Every impulse must belong to **exactly one** window (never doubled, never dropped).
2. Two parts of the specification currently conflict at the boundary instant:
   - Conventions chapter (`KA-204`, `CX-104`, `N13-06`): half-open `(a, b]` (instant $t$ belongs to window ending at $t$).
   - Sensorium chapter (`KA-475`, `CX-201`, `GATE-SENS-04`, `GATE-SENS-18`, `N20a-06`): half-open `[open, close)` (instant $t$ belongs to window opening at $t$).
3. The transactional referee's base rational-time intervals are `[t0, t1)` (owning start, excluding end), and latched control commands act over `[t, t + dt)`.

## Recommended Decision

**Standardize on `[open, close)` everywhere behind a single pure exact-rational membership function `window_contains(open, close, t) -> (open <= t && t < close)`.**

- Matches the transactional base-interval partition `[t0, t1)` and all three Sensorium specifications (`KA-475`, `CX-201`, `GATE-SENS-04`, `GATE-SENS-18`).
- Boundary procedure at instant $t$ closes exposures with `close == t` strictly before resolving impulses stamped at $t$ and opening exposures with `open == t`, guaranteeing an impulse at exact instant $t$ is counted once in `[t, close_next)` and zero times in `[open_prev, t)`.
- Align `KA-204`, `CX-104`, and `N13-06` row 4 to the single shared membership function so Conventions and Sensorium cannot diverge.

## Fail-Closed Interim Posture (Until Owner Ratification)

No accumulator in `frob-sense` or oracle in `N12-42` hard-codes an inline inequality; all call the single shared boundary predicate tested by `N20a-49`'s exact-rational model harness before referee implementation.

## Alternatives Excluded

- **`(a, b]`:** Conflicts with three Sensorium statements, four Sensorium gates/rows (`KA-475`, `CX-201`, `GATE-SENS-04`, `GATE-SENS-18`), and the `[t0, t1)` rational-time partition.
- **Closed `[a, b]` or open `(a, b)`:** Double-counts or drops exact boundary impulses (conservation violation).

## Enforced by

- `N20a-49` exact-rational boundary impulse-conservation test (sum of windowed impulses equals total impulse with zero loss/double-count).
- `N20a-06`, `N13-06`, `KA-204`, `KA-475`, `CX-104`, `CX-201`.

## Revisit when

- `N20a-49`'s executable referee replication reveals any non-causality in event-guard ordering at step boundaries.

## Ratification (2026-12-21)

**Accepted as recommended: `[open, close)` everywhere, through one membership function.** The project owner delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21. `KA-204`, `CX-104` and row 4 of `N13-06` change to match. The rows that already say `[open, close)` do not.
