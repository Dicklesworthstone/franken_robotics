# ADR-DEC-N36-25: Frozen Incumbent Comparator Set & Warm Configurations (`OPEN-PERF-2` / `OPEN-GAUNT-4` Comparator Half)

- **ID:** `ADR-DEC-N36-25`
- **Status:** `accepted (2026-12-21)`
- **Governing bead:** `N36-25` (`frob-n36-25-boin`)
- **Open questions:** `OPEN-PERF-2` (blocks `GATE-SPARK-21`) and comparator half of `OPEN-GAUNT-4` (`N38b-35`, blocks `GATE-GAUNT-05`)
- **Downstream impact:** 2,349 open beads
- **First milestone:** `M0`
- **Plan references:** `ADR-GAUNT-04`, `BD-039` (`crates/frob-conformance/registry/comparators.toml`), `BD-040`, `GATE-SPARK-21`, `GATE-GAUNT-05`

## Context & Verified Ground Truth

1. Every throughput and training-time parity claim is a ratio against an incumbent simulator run on our own hardware (`trj` 2x RTX 4090 / M5 Ultra). If incumbent versions or warm-cache configurations drift after our numerator is known, parity ratios are invalid.
2. `OPEN-PERF-2` and the comparator half of `OPEN-GAUNT-4` govern the exact same set and share this single decision record.
3. `crates/frob-conformance/registry/comparators.toml` (`BD-039`, scaffolded under `RCB-05C`) holds the machine-checked pins, container digests, and `[[pin_move]]` records.

## Recommended Decision

**Freeze the source-register incumbent set at exact release/commit pins and OCI container digests in `crates/frob-conformance/registry/comparators.toml`, paired strictly in each incumbent's strongest warm/cached configuration tuned on development fixtures only:**

- **CPU & Rigid-Body Reference:** `MuJoCo` `4.0.1` (exact C/Python wheel & SHA-256 lock in `scripts/admission/requirements-oracle.lock`), `Drake` `1.58.0`.
- **GPU Batched Physics:** `MuJoCo Warp` `4.0.1` + `Warp` `1.19.0`, `Newton` `1.8.0`, `Genesis` `1.4.7`, `Isaac Lab` `3.0.0`, `ManiSkill` `3.0.1`.
- **RL / Benchmark Harnesses:** `mjlab` and `MuJoCo Playground` pinned to exact benchmark commit SHAs.
- **Freeze Rule:** No floating tags (`latest`, `main`, `>=`); a pin move during an open study voids all spanning runs unless recorded as a `[[pin_move]]` row with full re-run.

## Fail-Closed Interim Posture (Until Owner Ratification)

Matches `registries/open.toml` row `OPEN-PERF-2`: `GATE-SPARK-21` carries `blocked: OPEN-PERF-2`; published literature numbers remain `published-context` and are never cited as paired parity ratios until each arm's freeze record exists in `comparators.toml`.

## Alternatives Excluded

- **Rolling "latest at run time":** Invalidates cross-milestone comparability and enables denominator drift.
- **Cold / default incumbent configs:** Artificially flatters FrankenRobotics ratios.

## Enforced by

- `BD-039` loader in `frob-conformance` rejecting floating references and mid-study pin moves.
- `GATE-GAUNT-05` (oracle hygiene) and `GATE-SPARK-21` (parity baseline).

## Revisit when

- A major incumbent release changes steady-state parity by >15% between completed milestone studies (requires `[[pin_move]]` + full re-pairing).

## Ratification (2026-12-21)

**The incumbent set, the strongest-warm-configuration rule and the freeze rule are accepted.** The project owner delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21.

The version numbers in the list above are not a freeze. An arm is frozen when `comparators.toml` holds its exact revision and container digest, resolved from the source register on the day of the record. Until then the arm reports `not run`.
