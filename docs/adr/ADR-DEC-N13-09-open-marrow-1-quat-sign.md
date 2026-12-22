# ADR-DEC-N13-09: Rotation Quaternion Sign Convention (`OPEN-MARROW-1`)

- **ID:** `ADR-DEC-N13-09`
- **Status:** `accepted (2026-12-21)`
- **Governing bead:** `N13-09` (`frob-n13-09-e4q`)
- **Open question:** `OPEN-MARROW-1` (blocks `GATE-MARROW-01`)
- **Downstream impact:** 2,652 open beads
- **First milestone:** `M0`
- **Plan references:** `ADR-MARROW-01`, `N13-12` (batched/device layouts), `GATE-MARROW-01`

## Context & Verified Ground Truth

1. Unit quaternions double-cover $SO(3)$ ($q$ and $-q$ denote the same physical rotation).
2. **Verified FrankenSim substrate behavior (`frankensim/crates/fs-ga/src/lie.rs` & `fs-mbd/src/articulated/motion.rs`):** `fs_ga::So3` canonicalizes on every construction (`compose`, `exp`), negating when $w < 0$ (or $w = 0$ and first non-zero of $(x,y,z)$ is negative) and flushing $-0.0 \to +0.0$. Therefore host `frob-lie` values and CPU referee floating-base rotations stored as `So3` are **already canonical**.
3. The live decision scope is strictly Marrow's **raw batched/device quaternion state** (`N13-12`, generated group-update kernels, raw `frob-fsim` state buffers outside `So3`) and cross-tier comparison boundaries.

## Recommended Decision

**Keep raw batched/device quaternion state continuous (non-canonicalized in storage); canonicalize deterministically ONLY at digest, equality, and cross-tier comparison boundaries via `canonical_representative()` using FrankenSim's exact sign rule.**

- Eliminates silent jump discontinuities of norm $2$ in batched/device rollouts, finite-difference Jacobians, and policy observations.
- Guarantees bitwise agreement with host `fs_ga::So3` at every referee-vs-device parity check, digest boundary, and serialization surface through one shared `canonical_representative(q)` function (negate if $w < 0$, or $w = 0$ and first non-zero $(x,y,z) < 0$, flushing $-0.0 \to +0.0$).
- Consumers requiring sign-free observations use sign-invariant features (projected gravity, rotation matrices, or group actions).

## Fail-Closed Interim Posture (Until Owner Ratification)

Matches `registries/open.toml` row `OPEN-MARROW-1`: raw batched state remains continuous; comparisons test $q = \pm q'$ via `canonical_representative()`.

## Alternatives Excluded

- **Canonicalize raw batched/device state in-place every step:** Injects rounding-dependent sign flips of magnitude $2$ across $w = 0$, causing spurious backend-vs-backend bitwise divergence one step earlier/later without physical divergence.
- **Fork `fs_ga::So3` to stop canonicalizing on host:** Breaks reuse of FrankenSim (`ADR-MARROW-01`).

## Enforced by

- `N13-09` testkit reference `raw_quat_step` and `canonical_representative()` parity tests against `fs_ga::So3`.
- `GATE-MARROW-01` M0/M1 Gauntlet tests.

## Revisit when

- `GATE-MARROW-01` is measured at M1 if raw device digests without boundary canonicalization prove a measurable bottleneck.

## Ratification (2026-12-21)

**Accepted as recommended.** The project owner delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21. The `open.toml` row changes with `N13-09`, together with the tests that Bead names.
