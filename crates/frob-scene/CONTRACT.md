# Crate Contract: `frob-scene`

Layer 2, Rank 5 — Compute plane — Tier Solid (`N19b-01`, §19.4, §19.2, §19.17, §19.20, ADR-HAB-01, ADR-HAB-02).

## Purpose

`frob-scene` owns FrankenRobotics's Habitat scene representation for static geometry signed-distance fields (`φ`, metres, positive outside solids). In `N19b-01` it defines the byte-level codec of a band brick (`8^3` fine samples per coarse cell within truncation distance `T`), the four-entry region palette and packed two-bit selectors, the parallel four-byte metadata word carrying the per-brick error bound and overflow flag, the `BrickDirectory` trait, and the deterministic fixed-order manual trilinear CPU reference sampler against which host consumers and the device kernel `K-np-sdf` are verified.

`terrain` (RC2-15) makes worlds to run robots in from a family, its parameters and a seed: a flat floor, slope, lip, stairs, rough ground, rubble, gaps, patches of another friction, or a course of several. A world is a recipe with its own content address and a list of solid shapes.

## Inputs

- `terrain::World::new` takes a `Family`, a seed, exact quantities with units, and for a course its segments in order. `World::from_bytes` takes a `.fscene` file.

- Parametric field parameters `FieldParams { fine_spacing_m: s, coarse_spacing_m: S, truncation_m: T }` with `s > 0`, `S = 8*s`, `T > 0` (`OPEN-HAB-3`; M2 default `s = 0.02 m`, `S = 0.16 m`, `T = 0.08 m`).
- Finite signed-distance samples `φ ∈ [-T, +T]` (metres) for `encode`, or arbitrary finite distances for the explicit `truncate(φ, T)` operator.
- Per-sample 16-bit region identifiers (`u16`, with `0xFFFF` reserved as unused palette slot).
- Per-brick error components `ε_chart`, `ε_tri`, and `Δq/2` (metres) for the metadata bound word.
- World query coordinates `x ∈ R^3` (or explicit cell coordinates `(coarse, fine, frac)`) evaluated through a `BrickDirectory` and parallel brick record/metadata pool.

## Outputs

- `World::solids` (boxes, rods, height fields and the ground, each with its friction), `steps` where the height changes only in steps, one `Difficulty` per segment, the way to the goal, and the canonical bytes with their `SceneId`.

- **Band-brick record (`1,160` bytes, `KA-428`):**
  1. `[0..1024]`: `512` `u16` little-endian distance samples, `x` fastest, then `y`, then `z` (`idx = i + 8*j + 64*k`, `1,024` bytes).
  2. `[1024..1152]`: `512` two-bit region selectors packed little-endian in the same order (`128` bytes, `12.5%` over the samples; sample `511` occupies bits `[7:6]` of byte `127`).
  3. `[1152..1160]`: four `u16` little-endian region palette entries (`8` bytes; unused entries `0xFFFF`).
- **Parallel metadata word (`4` bytes, outside the `1,160`-byte record; `1,164` pooled bytes total):**
  1. `[0..2]`: `bound_um: u16` little-endian — per-brick error bound in micrometres, rounded up (`ceil`).
  2. `[2..4]`: `flags: u16` little-endian — bit 0 is `palette_overflow`; bits `1..15` are reserved and must be zero.
- **Sample output (`FieldSample<F>`):** interpolated signed distance `value`, explicit `saturated` classification (`None | FarOutside | DeepInside`), conservative per-query `bound`, nearest-sample `region`, and analytic trilinear `gradient` (`[F; 3]`, zero heap allocation).

## Invariants

- **Worlds:** every edge is rounded by a stated radius of at least 0.1 mm. Blocks of rubble never touch, and every other column of them is moved to the side by half a place, so that no track runs between them. The start and the goal are level and free. A parameter scales the irregularities of a seed and never draws new ones. The same recipe gives the same shapes, bit for bit, on every machine, and `from_bytes` refuses a file whose recorded digest its recipe does not give.

- **Range rule (no silent clamping on encode):** With stated range `±T` and step `Δq = 2T / 65,535`, `encode` computes `q = round_ties_even((φ + T) / Δq)` ONLY for `-T ≤ φ ≤ +T` and returns `Err(BrickError::OutOfStatedRange)` for any value outside `±T`. Truncation is exclusively the separate named operator `truncate(φ, T) -> (clamp(φ, -T, +T), was_clamped)`.
- **Quantization error bound (`KA-427`, `CX-188`):** `decode(q, T) = -T + q * Δq` satisfies `|decode(encode(φ, T), T) - φ| ≤ Δq / 2` (`Δq ≈ 2.4414 µm`, half-step `1.2207 µm`, contact ripple `≈ 0.122 N` at `10^5 N/m` for `T = 0.08 m`, compared against the withdrawn `±10 m` range with `0.305 mm` step and `30.5 N` ripple).
- **Bound formula (`KA-426`, `PO-HAB-01`):** Each brick records `bound = ε_chart + ε_tri + Δq/2`, rounded up into `bound_um: u16` micrometres. A-priori Lipschitz-1 worst case for any unit-Lipschitz SDF on a fine cell of spacing `s` is `|f(x) - Σ w_i f(x_i)| ≤ Σ w_i ||x - x_i|| ≤ (√3 / 2) * s` (`17.3205 mm` at `s = 0.02 m`, attained at the centre of a fine cell around a point obstacle; on a flat wall `ε_tri = 0` and only `Δq/2 = 1.22 µm` remains — demonstrating `ADR-HAB-02` why sub-voxel features must be analytic overlays).
- **Manual fixed-order interpolation (`ADR-HAB-01`):** Trilinear interpolation proceeds strictly in order `x`, then `y`, then `z`, with each step computed as `lerp(a, b, t) = (1 - t) * a + t * b` in the target float type without fused multiply-add, yielding exact `a` at `t = 0` and exact `b` at `t = 1` for bit-identical continuity across brick faces, edges, and corners.
- **No-apron node registration (`OPEN-HAB-2` default):** Sample `(i, j, k)` (`i, j, k ∈ 0..8`) sits at `origin + (c*S + (i, j, k)*s)`. Fine index `8` reads sample `0` of neighbour coarse cell `c + 1` through `BrickDirectory::slot`.
- **Saturation safety:** Any query touching a `Slot::FarOutside` or `Slot::DeepInside` sentinel or satisfying `|value| ≥ T - bound` returns `saturated != Saturation::None` so consumers never treat a clamped sentinel value as a bare distance.
- **Content identity:** Brick content hashing covers both the `1,160`-byte record and its `4`-byte metadata word so equal samples with distinct bounds have distinct identities (`BD-164`).
- **Zero `unsafe` and zero printing (L-7):** `#![forbid(unsafe_code)]`; pure compute-plane library with no `println!`/`eprintln!`.
- **Release mutation guard (`N38b-04`):** Enabling `conformance` or any negative-control feature (`halve-bound`, `clamp-on-encode`, `reverse-interp-order`, `ignore-neighbour-brick`) fails compilation under release builds (`not(debug_assertions)`).

## Refusals

- `TerrainError` names the parameter, what was given and what is required: an unknown name, a missing or wrong unit, a value outside its range, an edge radius that does not fit its edge, a world that is too large, soft ground, or a file that this generator did not write. `scene.gen` and `sim.run` turn it into `FROB-REF-802`. Nothing is clamped.

- `BrickError::OutOfStatedRange`: returned by `encode` when `|φ| > T`; never clamps.
- `BrickError::BoundOverflow`: returned when `ceil(bound_m * 1e6) > 65,535 µm` (`> 65.535 mm`); never saturates to `65,535`. Maps to the Habitat ranged-field compile refusal `FROB-REF-303` (registered by `BD-162`).
- `BrickError::ReservedFlagsNonZero`: returned when decoding a metadata word whose reserved flag bits `1..15` are non-zero.
- `BrickError::NonFiniteInput` / `BrickError::InvalidParams` / `BrickError::MissingBrickSlot`: returned on NaN/Inf inputs, non-positive or inconsistent spacing/truncation parameters, or dangling `Slot::Brick(id)` references.

## Determinism class

`D1` (codec encode/decode is exact `D0`; host `f64` reference sampler uses strictly ordered IEEE-754 basic operations without FMA, producing bit-identical outputs across debug/release and Linux/macOS; `f32` sampler provides the CPU reference for `K-np-sdf`).

## Evidence class of outputs

`Tested` — host sample values and error bounds are raw compute-plane outputs checked against analytic known answers and source fields; no certificate or proof claim crosses the agent boundary unaccompanied.

## Validity domain

- Finite IEEE-754 coordinates and signed distances.
- Strictly positive finite `FieldParams` (`s > 0`, `S = 8*s`, `T > 0`).
- Error bounds in `[0, 0.065535]` m representable in `u16` micrometres.
- Non-finite inputs, distances outside `±T` on `encode`, and bounds exceeding `65,535 µm` are refused cleanly.

## Oracles

- **Analytic known answers:** `KA-426` (bound composition `ε_chart + ε_tri + Δq/2`), `KA-427` (`2.4414 µm` quantization step and `0.122 N` half-step ripple at `10^5 N/m`), `KA-428` (`1,024 + 128 + 8 = 1,160`-byte brick layout and `4`-byte metadata word), `CX-188` (`±10 m` withdrawn `0.305 mm` / `30.5 N` arithmetic), exact linear fields `φ(x, y, z) = 0.6x + 0.8z - 0.03`, and the `(√3/2)*s` point-obstacle worst case.
- **Negative controls:** `halve-bound`, `clamp-on-encode`, `reverse-interp-order`, and `ignore-neighbour-brick` verified via `scripts/e2e/brick_codec.sh` and `crates/frob-scene/tests/brick.rs`.
- **Metamorphic & determinism checks:** Integer coarse-cell translation invariance and debug/release cross-profile digest pinning (`eval_order_stability`).

## Known gaps

- `.fscene` manifest (`BD-162`), scene compiler driver & `frob scene compile/show/list` verbs (`BD-163`), shared brick pool & dense directory (`BD-164`), per-brick Certified/Tested `PO-HAB-01` verification (`N19a-14`), nearest-region palette assignment & reporting (`N19a-15`), analytic overlays (`N19a-16`, `N19a-17`), and GPU kernel `K-np-sdf` (`BD-166`) are owned by downstream beads depending on `N19b-01`.
