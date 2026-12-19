# Crate Contract: `frob-lie`

Layer 1, Rank 1 — Compute plane — Tier Solid (`BD-010`, ADR-MARROW-01, ADR-MARROW-05).

## Purpose

`frob-lie` owns FrankenRobotics's Lie-theoretic vocabulary for rigid-body kinematics, dynamics, estimation, and control. In `BD-010` it establishes the `LieGroup` and `LieAlgebra` traits, binds `SO(3)` and `SE(3)` directly onto FrankenSim's bedrock-direct `fs-ga` representation with zero duplicate vector, quaternion, or pose structs (ADR-MARROW-01), introduces the infinitesimal coadjoint `coad` (`ad*_xi = (ad_xi)^T`, no minus sign, ADR-MARROW-05), and provides a scalar-generic reference implementation over `fs_ad::Real` for forward-AD differentiation and cross-precision verification.

The first BD-011 retraction slice implements `cay`, `cay_inv`, `dcay`, and `dcay_inv` for both groups, plus explicit four-chart recovery for logarithms and inverse Cayley maps.

The exponential slice adds `dexp` and `dexp_inv` to the same `LieGroup` interface for both groups, with scalar-generic exponential maps as independent automatic-differentiation references.

The bounded stepping slice adds `LieGroup::cay_step` and the generic `cay_step` function: they advance a pose by a body-frame Cayley increment when the exact angular predicate admits it, or return an admitting subdivision proposal.

`frames` (BD-047) tracks source and destination frames in the type of a rigid pose. Its motion map pushes twists forward. Its two load maps carry wrenches in opposite directions. A screw column moved to a point includes the angular contribution to point velocity. The two Jacobian transposes therefore take different inputs, a wrench at the frame origin and a force at the tool point. The runtime `FrameTag` checks serve model assembly. Matching static markers have no runtime representation.

Composition, inverse, point action and wrench pullback propagate the host motor's numerical errors. Jacobian applications reject a non-finite input, an unrepresentable result or a mismatched joint count. The two use-site mutations `cx-099` and `cx-117` require the debug-only gauntlet features.

The `Isometry` design action (N13-02) retains the declared determinant separately from the orthogonal matrix. Free linear vectors use the orthogonal part, while angular quantities include the determinant. Twists and loads include the offset of the origin. A proper action converts to a frame change by an explicit checked operation. Signed-axis mappings use checked integer arithmetic so a sensor or motor permutation never rounds a large counter through floating point. The independent `cx-100` and `cx-124` controls exercise angular parity and joint-coordinate bookkeeping.

## Inputs

- The optional `testkit` feature takes a law, group, scalar and case budget. Its Philox streams are keyed by seed, law, case, component and channel. Boundary cases include raw quaternion sign pairs, the planar cut and its neighbours, a 33 m translation and a singular full-turn twist with the same translation.
- Host `f64` group and algebra values represented directly by `fs-ga` types: `So3`, `Se3`, `So3Tangent`, `Twist`, `Wrench`, `Quat`, `Vec3`, `Motor`, `Mat3`, and `Mat6`.
- For `cay_step`, algebra coordinates are body angular velocity in radians/second and linear velocity in metres/second, and `h` is a finite nonnegative duration in seconds. Reverse motion uses negated velocity. Both signs of zero duration return the unchanged pose after input validation.
- Generic scalar inputs over any `S: fs_ad::Real` (including `f64`, `fs_ad::Dual<T, N>`, and test-only `f32` wrappers) passed as fixed-size arrays (`[S; 3]`, `[S; 4]`, `[S; 6]`) to `frob_lie::reference`.
- All quantities follow SI units: radians, metres, rad/s, m/s, N·m, N, and watts (`frob_core::qty::Power`).

## Outputs

- Each `testkit::run_law` report records actual case, boundary and expected-refusal counts, the worst residual and the earliest failed case. Its NDJSON line includes replayable input bits and both compared words. Fewer than 1,000,000 cases sets `partial`. The test driver attaches the source revision and toolchain to records under `target/marrow-laws/`.
- Group elements (`So3`, `Se3`), Lie-algebra elements (`So3Tangent`, `Twist`), dual elements (`Vec3`, `Wrench`), adjoint and coadjoint linear operators (`Mat3`, `Mat6`), and SI power pairings (`frob_core::qty::Power`).
- Fallible operations (`compose`, `Se3::inverse`, `exp`, `try_from_quat_lie`, `from_parts_lie`, `try_from_motor_lie`, `rotate_vec`, `transform_point_lie`, `pullback_wrench`) return `Result<_, LieError>` carrying the underlying `fs_ga::GaError` cause without panicking or silently renormalizing.
- `LieGroup::log`, `cay_inv`, `dcay_inv`, and `dexp_inv` return chart-cut diagnostics when their requested local chart is outside its admitted domain. The inherent upstream `log` and `log_exact` retain their original parity semantics.
- `frob_lie::reference` returns generic scalar arrays matching the `fs-ga` `f64` host path within 64 ULP on valid finite inputs. Cayley and exponential reference kernels support forward AD and preserve raw quaternion sign. Exponential references retain first and nested second derivatives at zero without evaluating `sqrt(0)` or dividing by a zero angle.

## Invariants

- Law tests evaluate fixed boundaries before random cases and reduce up to eight contiguous shards in index order. Maximum tolerances are 64 ULP for binary64, 16 ULP for binary32 and zero for exact rows. A unit quantity has scale floor one. A vector uses its infinity norm. Non-finite comparisons fail regardless of tolerance.
- **ADR-MARROW-01 (No private vector/quaternion/pose vocabulary):** `frob-lie` defines no public vector, quaternion, or pose struct of its own; `So3`, `Se3`, `Twist`, `Wrench`, `Quat`, `Vec3`, `Motor`, `Mat3`, and `Mat6` are re-exported directly from `fs-ga`.
- **Normative conventions:** `g = (R, p)` is `a_from_b` acting as `x_a = R x_b + p`; twists are `xi = (omega, v)` angular-first; wrenches are `w = (tau, f)` torque-first; `Ad_g(omega, v) = (R omega, R v + p x R omega)`; `Ad*_g = (Ad_g)^{-T}` maps `(tau, f)` to `(R tau + p x R f, R f)`; `[xi, eta] = (omega x eta_omega, omega x eta_v + v x eta_omega)`.
- **ADR-MARROW-05 (Infinitesimal coadjoint sign):** `ad*_xi = (ad_xi)^T` with no minus sign, satisfying `<ad*_xi mu, eta> = <mu, [xi, eta]>` identically: on `so(3)`, `coad_omega(mu) = mu x omega`; on `se(3)`, `coad_xi(pi, ell) = (pi x omega + ell x v, ell x omega)`.
- **Deterministic double-cover sign rule:** `frob-lie` adopts `fs-ga`'s canonical hemisphere rule verbatim (negating when `w < 0` or `w == 0` with first non-zero of `(x, y, z)` negative, then clearing `-0.0` to `+0.0`) and never defines a second rule.
- **Cayley convention:** `cay(omega) = normalize([2, omega])`; for SE(3), `p = (I - hat(omega)/2)^-1 v`. The differential is left-trivialized: `dcay_x(dx) = cay(x)^-1 D cay(x)[dx]`, with angular-first ordering.
- **Bounded Cayley update:** an admitted step is `g * cay(h * xi)`, with the increment on the body side and the full SE(3) translation-rotation coupling. An excessive step is refused without clamping or silently subdividing it.
- **Exact angular admission:** `steps::cayley_admitted` decides `(omega dot omega) * h^2 <= kappa` exactly on the stored binary64 inputs, with `kappa` fixed to the nearest binary64 value to `0.04`. A bounded integer-mantissa/exponent calculation covers finite inputs including subnormals; rounded products, squared-norm overflow and a square-root comparison never determine the decision. Translation does not enter this angular predicate.
- **Exponential convention:** `dexp_x(dx) = exp(x)^-1 D exp(x)[dx]`, with angular-first ordering. This is `fs-ga`'s **right** Jacobian; `dexp(-x)` is its left Jacobian. The SO(3) host matrices retain upstream bits on admitted coordinates. SE(3) uses the closed block form `[[J, 0], [Q, J]]` and inverse `[[J^-1, 0], [-J^-1 Q J^-1, J^-1]]`; no translation-norm cutoff is inherited from the upstream series.
- **Translation-linear coupling:** `Q` is the Frechet derivative of the SO(3) right Jacobian in the translation direction. Its three component contributions are combined independently, so a small representable component is not erased by scaling with an unrelated large one. Inverse block products precede multiplication by translation components.
- **Exponential coefficient evaluation:** the reference maps and the SE(3) coupling use twelve-term even series through degree eleven in `theta^2` on `theta^2 <= 4`. Outside that interval they use deterministic elementary functions and normalized angular axes. SO(3) host differentials retain `fs-ga`'s coefficient policy. The reference maps remain raw mathematical kernels; production input and output admission belongs to the host methods.
- **Explicit chart coordinates:** the four bases are identity and the three axial half-turns. A coordinate represents `b^-1 g`; restoring the original element multiplies by `b`. For SE(3), chart changes rotate the translation too. The largest absolute quaternion component chooses a chart with local angle at most `2*pi/3`, with deterministic tie order.
- **Zero `unsafe` and zero stdout/stderr printing (L-7):** `#![forbid(unsafe_code)]`; pure compute-plane library.
- **Release mutation guard (N38b-04):** Enabling `conformance` or any negative-control feature (`twist-swap`, `ad-inverse`, `bracket-swap`, `coadjoint-inverse`) fails compilation under release builds (`not(debug_assertions)`).

## Refusals

- A law can expect one named refusal on a fixed boundary. An omitted, duplicated or unavailable boundary, a wrong or missing refusal and every unexpected error prevent a passing run. A 33 m pure translation has a finite differential. Its full-turn counterpart exercises the inverse differential's actual singularity.
- Non-finite inputs, degenerate norms, and unit-norm or PGA-study-condition defects above `fs_ga::UNIT_TOLERANCE` (`4e-12`, with translation-relative tolerance beyond 1 m for `Se3`) are refused as `LieError::Host(GaError)` without panicking or silent renormalization.
- `FROB-REF-212` (`LieError::CayleyBound`) reports an excessive Cayley increment with its angular velocity, duration, proposed substep count and substep duration. The returned duration is computed as `h / (substeps as f64)` and checked with the same exact predicate; callers admit each proposed substep again. The ranked repairs are subdivision, then the exponential on a tier that provides it.
- Invalid stepping durations have a distinct typed error. A proposal requiring more than the supported `u64` subdivision count has a distinct unsupported-count error, never a saturated count presented as admitting the step. These are input/planning-domain limits, not singular poses.
- `FROB-REF-213` (`LieError::ChartCut`) retains the original quaternion and optional translation, requested chart, margin, covering-chart mask, and suggested chart. `log` and `cay_inv` exclude rotations within `2^-20` radians of their chart cut; `dcay_inv` and `dexp_inv` use the `2^-10` conditioning margin. No operation silently switches charts.
- `dexp_inv` also retains upstream `GaError::IllConditioned` refusals at nonzero full-turn singularities. It evaluates the original algebra coordinate, never `log(exp(x))`; an identity group element does not imply an invertible exponential differential.
- Exponential differentials refuse non-finite coefficient intermediates or matrix outputs with `GaError::NonFinite`. In particular, an overflowing `theta^3` denominator in the pinned SO(3) implementation is detected before it can return a finite but incorrect matrix. This is an arithmetic evaluation limit, not a claim that the pose is singular.
- Bare `cay` admits finite angular inputs without an integrator step-angle bound. Scaling avoids overflow in the angular norm. Non-finite or unrepresentable SE(3) outputs are refused through the host error; this is not a promise that every finite algebra input has a representable host pose.

## Determinism class

`D2` (per-platform bit-deterministic across debug and release builds, targeting FrankenSim's cross-ISA class via `fs_math::det` on both host `fs-ga` operations and `fs_ad::Real` reference paths).

## Evidence class of outputs

`Tested` — outputs are raw mathematical values with no certificate or proof claim attached. `PO-MARROW-01` bit-parity tests execute as G2 parity checks on host without writing to any ledger.

## Validity domain

- Finite IEEE-754 binary64 coordinates.
- Unit quaternions satisfying `| ||q||^2 - 1 | <= 4e-12` and unit PGA motors satisfying `fs-ga`'s unit/study tolerance (including translations up to `10^6` m verified in the `PO-MARROW-01` boundary set).
- Non-finite or off-manifold inputs are outside the validity domain and are refused via `LieError::Host`.
- Cayley stepping admits only the exact stored-number angular bound, conventionally written `||omega|| h <= 0.2`; the stored value `0.2` itself can lie outside the squared bound. An accepted step also requires a representable scaled algebra increment and host pose. Finite translation has no independent angle or norm cutoff.
- The exponential differential host lane additionally requires representable `theta^2` and `theta^3` coefficient intermediates and a finite output matrix. Its translation domain has no fixed norm cutoff; pure translations, including mixed component scales, have the exact nilpotent form `I - ad_x/2` and inverse `I + ad_x/2` whenever the entries are representable.

## Oracles

- **`frankensim-referee` (`fs-ga`):** Standalone capture binary `tools/oracle/marrow_fsga_capture` (linking `fs-ga`, `fs-rand`, and `fs-blake3`, never `frob-lie`) generates `tests/fixtures/oracle/marrow/po_marrow_01.frobfix` (1,000 records: 64 boundary cases + 936 Philox-seeded transforms with seed `0x4D41_5252_4F57_0001`). `tests/po_marrow_01.rs` asserts 0-ULP bit equality across all 1,000 records (`KA-256`).
- **Analytic known answers:** `KA-193` (wrench push-forward moment arm) and `KA-229` (infinitesimal coadjoint components), plus exact integer-valued adjoint/coadjoint transpose identities.
- **Cayley oracles:** exact rational quarter-turn and general SE(3) answers; independent `fs_ad::Dual64` derivatives of generic retractions; two-sided differential inversion; six-column body-frame finite differences; chart reconstruction, non-finite admission, and extreme finite-coordinate regressions.
- **Cayley stepping oracles:** exact rational SO(3)/SE(3) body-composition answers; independently computed dyadic boundary fixtures, exact equality and adjacent floats; sign/permutation invariance; overflowing and underflowing naive evaluations; zero and reverse motion; and re-admission of the actual recommended substep duration.
- **Exponential oracles:** an analytic screw motion; independent `fs_ad::Dual64` derivatives of generic exponential maps, including first and nested second derivatives at zero; SO(3) host bit parity and SE(3) series parity in its admitted range; two-sided differential inversion; exact 33 m and large-translation nilpotent answers; coefficient transition, chart-cut, full-turn singularity, mixed-scale translation, and arithmetic-overflow regressions.
- **Unit-test conventions (`STD-TEST`):** [docs/testing/CONVENTIONS.md](../../docs/testing/CONVENTIONS.md) governs test placement, registry-bound naming, the no-mocks rule, and determinism lanes.

## Known gaps

- N13-08 supplies the runner and group composition tests. A passing composition row cannot establish all seventeen Marrow rows. Long repeated-step membership, the remaining group-specific stages and the final gate are separate work. The device guarded predicate and step planner are separate work items.
- Additional groups (`SO(2)` in `BD-012`; `SE(2)`, `SE_2(3)`, `SE_{2+k}(3)`, products in `BD-045`; joint subgroups in `BD-046`), frame-typed wrappers (`BD-047`), reflections (`N13-02`), exact predicate classes (`N13-10`), and single-layout descriptions (`N13-12`) are out of scope for `BD-010`.
- `fs_ad::Real` is implemented upstream for `f64` and `Dual<T, N>` only; `f32` testing in `BD-010` wraps `f32` locally in test code without modifying `../frankensim`.
