# Crate Contract: `frob-control`

Layer 4, Rank 2 — Decision plane — Tier Solid+Frontier (`RCB-07C`, `RCB-19`, §22; scope cap 16,000 lines of Rust including tests).

## Purpose

BD-114 estimates the pose of an IMU, its velocity, its bias and up to four planted feet with `estimate::InvariantEkf` on $SE_{2+k}(3)$. Its wheel model uses $k=0$. The same packets drive the quaternion comparator.

`frob-control` implements the Right-Invariant Extended Kalman Filter on $SE_2(3)$ with $\chi^2$ Normalized Innovation Squared (NIS) foot-slip rejection (`iekf_se23.rs`), the Galois-Connection Actuator Safety Shield certifying `Proposed<TorqueCmd>` into `Checked<TorqueCmd>` via `frob-actuate` limits (`shield.rs`), deterministic Threshold Cart & Quadruped controllers (`synth.rs`, `cart_ctrl.rs`, `quad_ctrl.rs`), and warm-started log-domain Sinkhorn–Knopp Schrödinger-Bridge policy morphing (`schrodinger_morph.rs`, Lever M18).

`baseline` (RC2-14) works a controller out from the mechanism alone: a linear-quadratic regulator for a robot balancing on one axle, path following for wheels, and stance forces with a trot for legs. The class follows from what touches the floor and what drives it, never from a name.

## Inputs

- The model specifies gravity, IMU lever, sensor-card provenance, noise and bias walks, prior, contact capacity and slip parameters. `at_rest` obtains tilt from specific force and starts at zero position and yaw. The contact stream supplies stable identities, body levers, derivatives and encoder covariance after switch hysteresis. Wheel measurements supply body velocity, covariance and slip speed.
- `estimate` compares proprioceptive estimators on identical time-stamped IMU increments and body-frame contact kinematics. The scorer alone receives trajectory truth and optional planted IMU biases.
- IMU angular velocity / specific force measurements and foot-contact velocity observations for $SE_2(3)$ IEKF updates.
- Biped replay takes contiguous IMU intervals and zero, one, or two loaded sole-centre positions in the IMU frame. The instrumented kitchen adapter derives those positions from encoder angles and the robot model. It uses simulated base poses only to check kinematics, derive specific force and supply the separate scoring stream.
- Actuator electrical/thermal envelopes from `frob-actuate` and controller `Proposed<TorqueCmd>` outputs.
- Source and target discrete policy distributions plus transport cost matrices and entropic regularization $\varepsilon > 0$ for log-domain Sinkhorn morphing.

- `baseline` takes a `frob_core::mechanism::Mechanism`, its actuator inputs, the control period and delay, gravity, friction, and a `Plant` that advances the robot's simulation by one control period.

## Outputs

- The invariant observer exposes the canonical model digest, inertial pose, lever-corrected base pose, active landmarks, bias and full $15+3k$ covariance in the requested left or right chart. Each joint innovation carries accepted dimensions, per-foot speeds and down-weighted rows. A `contact-downweighted` event gives the foot, speed and threshold.
- Each scoring column includes a manifest digest, packet counts, first-sample gauge and drift, secondary least-squares RMS, observable and relative-position coverage, normalized innovations and terminal observable estimation error. Drift and overconfidence have independent flags.
- Filtered `Se23State` estimates with explicit `NisGateOutcome` (`Accepted` vs `SlipRejected`).
- `iekf_se23::landmarks::LandmarkFilter` additionally estimates body-frame IMU biases, world contact positions, the $15+3k$ dimensional right-invariant covariance and a joint innovation with per-foot down-weighting flags. This is an opt-in, imperfect-invariant estimator for the biped replay.
- Sealed `Checked<TorqueCmd>` envelopes certified by `frob_core::m1_contracts::ShieldGate`.
- Converged doubly-stochastic Schrödinger-Bridge transport plans (`MorphOutcome::Converged`) or fail-closed `MorphOutcome::CbfSafeStopFallback` when Sinkhorn iteration budget `K` is insufficient.

- `baseline::pilot::synthesize` returns a class with its controller, or a reason and the mode that no rule here can hold. `run` returns the errors of a drive, and `limits` the largest lean, speed and slope it came back from.

## Invariants

- One table of dimensionless weights serves every robot of a class. No design has weights of its own. The balance gains come from a discrete Riccati equation at the robot's control period, over a model measured on its own simulation.

- For right error $\hat X X^{-1}$ the attitude-to-velocity block is $g^\wedge$. A common translation of position and feet, and a rotation about gravity, leave every observation unchanged. The observer retains all covariance cross terms under the adjoint. It corrects simultaneous contacts from one prior with one Joseph update and exponential. Touchdown adds a correlated landmark and liftoff takes a marginal. Slip inflates process and measurement variance together.
- A trajectory gets one initial yaw and translation. The score removes this same gauge from the covariance using the propagated cross-covariance with the anchor. Only tilt and body velocity enter the terminal consistency test. Innovations may be pooled over time. Terminal errors may be pooled only over independent seeds.
- INV-REFLEX-04 ties a controller only within Γ_use. The controller intersects the licensed observation action with gravity, boundary conditions, instantaneous contact roles and commanded twist. A separate stride token checks the contact sequence with phase shifts. Measured gravity uses the reported invariant direction within its declared angular tolerance.
- Linear reductions require a current instant token. Rational gain projection must agree exactly with the independent gain. For operators up to order 128, the commutator check precedes block analysis and a one-to-one comparison with the full spectrum at absolute tolerance 1e-12. A cyclic subgroup pairs conjugate characters into real blocks without assuming any reflection.
- Spectrum evaluation separates exact strongly connected components before balancing. When QR finds no outside pole in a component, an outward-rounded bound on the infinity norm of a matrix power must confirm that its spectral radius is at most one. An inconclusive bound refuses classification. Matching the projected spectrum must preserve every outside pole even when the numerical distance is below tolerance. For a signed permutation, the physical transition is an exact isometry, and the full-spectrum match checks its projected poles. A unit-circle pole alone gives no guarantee of asymptotic stability or bounded transient gain.
- The allocation controller intersects Γ_use with signed active intervals, motor envelopes and active saturation faces. It issues a full solve at each boundary, including a skipped tick. Reuse requires a fresh full comparison within 1e-12 N m, the same active set and a checked original-system residual at most 1e-12. Pure rotations of order above two and the identity use the full solver. Missing evidence, stale acquisitions, singular maps and base refusals issue no command. The Galois shield certifies each applied effort after active constraints.
- Sharing also requires zero measured commutator and strict row diagonal dominance. On each new right-hand side the outward-rounded residual and the smallest diagonal margin must bound both shaft effort and one-step work error within half the comparison tolerance. Failure to establish that bound selects the dense path for this sample.
- The quasi-static stance schedule requires a centered rectangular support plane, positive center-of-mass height, downward gravity and feasible nonnegative minimum-norm loads. It scales the existing joint PD law by relative load at one part per million resolution and transforms it to motor order through signed gear ratios. Swing legs retain nominal tracking. Each proposed torque is checked against the independent full command within 1e-12 N m. The reported gravity effect compares to the measured direction before any replacement.
- **Right-Invariant $SE_2(3)$ state integrity:** Rotation matrices stay orthogonal on $SO(3)$ ($\|R^T R - I\|_F < 10^{-11}$) and high-NIS slip outliers are rejected before corrupting velocity/position estimates.
- **Biped observation update.** Every simultaneous velocity gate uses the same prior. The landmark estimator removes released feet, propagates process noise through the extended-pose adjoint, applies one stacked Joseph update for maintained feet and augments touchdowns. It inflates both process and measurement variance on slip. A clock gap, nonfinite state or failed positive-definiteness check leaves state and history unchanged.
- **Sealed torque typestate (L-1):** Controllers emit `Proposed<TorqueCmd>`; only `GaloisActuatorShield::certify` produces `Checked<TorqueCmd>`.
- **Zero-NaN log-domain Sinkhorn (`RCB-19`):** Stabilization via `log-sum-exp` produces finite, non-negative, marginal-conserving plans at $\varepsilon = 10^{-3}$ with zero IEEE-754 underflow, and falls back to `cbf-safe-stop-fallback` whenever `max_iters` is exhausted (`K = 1` negative control).
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 4, rank 2, decision plane (zero upward dependency on Layer-5 `frob-shield` or Layer-6 `frob-chronicle`); zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

The invariant filter rejects a wrong sensor model, excess contact index, duplicate or out-of-order tick, nonfinite input and invalid covariance. Failed propagation and correction preserve the state before that operation. Observability diagnostics require fixed support over a window with enough rows.

Scoring with a fitted scale, full rotation or time warp raises FROB-REF-464. Invalid packet clocks and non-positive innovation pivots fail before a measurement correction can enter the report.

The sensing guard raises FROB-REF-443 on a stale or unlicensed observation request before FROB-REF-461 checks context containment. Invalid torque dimensions and non-finite inputs propagate FROB-REF-701 from `ShieldGate`.

## Determinism class

`D2` applies to the contact and wheel observers with fixed f64 packet bytes, sensor card and model digest. The battery compares transcripts twice in each build profile.

`D2` scoring is conditional on the recorded packet and truth streams and the content-hashed scoring manifest.

`D1` (deterministic IEEE-754) for IEKF state estimation, controller stepping, and log-domain Sinkhorn iterations.

## Evidence class of outputs

BD-114 reports model-level `Tested` evidence on synthetic data. Bias estimation and slip handling carry the `imperfect-invariant` label. Only the bias-free, delay-free propagation has the exact log-linear guarantee.

The quaternion comparator and estimator scores are `Tested` on synthetic recordings.

`Tested` for verified $SE_2(3)$ NIS rejection, Galois torque clamping, and log-domain Sinkhorn marginal convergence.

## Validity domain

- The integrated origin is the IMU, its axes parallel to the body. Gravity points down world z. Foot switches and encoder noise belong to the sensor model. The wheel velocity observation presumes rolling, with a separately measured slip signal. The finite-rank diagnostic requires enough excitation to observe the bias components.
- The quaternion error-state model accepts up to four ordered foot identities, a positive IMU period and metric covariance in SI units. A stationary trajectory has no drift fraction. Relative-position coverage excludes the zero-variance anchor.
- Finite IMU/contact measurements, positive-definite covariance diagonals, valid `frob-actuate` motor envelopes, and non-empty finite probability simplexes (`sum == 1`) with $\varepsilon > 0$.

## Oracles

- `crates/frob-verbs/tests/control_baseline.rs` drives the `baseline` controllers in the referee, which this crate may not link. It checks that names, step length, handedness and size change nothing, and carries the controls NC-2883, NC-2884 and NC-2885. `scripts/e2e/control_synth.sh` runs whole drives.
- `tests/inekf.rs` checks KA-553 and KA-555 on 1,000 excited fixed-support windows and 50 independent 20-second trots. It also checks the D.7 rational Cayley recursion, finite differences, a batch least-squares update, 10,000 covariance transports and a two-lap wheel fixture. `scripts/e2e/reflex_inekf.sh` records measured thresholds and positive and adverse controls. Only the designated downstream gate owner can register GATE-REFLEX-03.
- `tests/symmetry_parity.rs` compares the acquired screw and gear maps with a 15-coordinate coupled torso and point-foot step at stance. Both uniform-sign mutations must fail. The `symmetry::parity` doctest checks that a design mirror cannot become an SE(3) frame.
- `tests/equivariance_in_law.rs` enumerates the two-latch conditional distribution, checks shared and independent Philox draws in 10,000 worlds and compares 64 paired slippery-strip worlds. The strip trial uses a planar body, four simultaneous diagonal contact blocks and a common straight-ahead command. Each foot sees the local world field. The control receives equal traction estimates at all four feet. The score integrates squared velocity error and yaw rate over one second. Neither this comparison nor the exact latch plant authorizes hardware commands.
- `tests/estimator_scoring.rs` covers KA-084, KA-554, the bias control of KA-555 and CX-234. `scripts/e2e/reflex_estimator_scoring.sh` logs the synthetic gauge, chi-square, linear Kalman and real quaternion fixtures in debug and release.
- `tests/use_group.rs` and `tests/symmetric_reduce.rs` cover sensor priority, stride versus instant permissions, exact gain projection, labelled real and complex spectra, the rotated three-cycle, a ten-degree slope and both sides of a stand-to-trot transition with a stale controller mutation.
- `scripts/e2e/control_symmetry.sh` runs those tests and `tests/residual_subgroup.rs`. It requires twelve synthetic six-module ticks and sixteen native quadruped ticks, each paired with an unrestricted run. The latter integrates hip and two-link sagittal chains with the certified motor commands. Contact roles are prescribed. The replay makes no claim about a floating torso, closed-loop slip estimation or hardware authorization.

- $SE_2(3)$ NIS slip-rejection & Galois torque-shield clamping tests (`tests/iekf_and_shield.rs`).
- `tests/contact_replay.rs` checks covariance, gauge, interval continuity, simultaneous measurements and support changes. `tools/pilots/contact_measurements.test.ts` independently reconstructs the IMU increments from loaded G1 and Optimus turns. Generate fresh captures with `bun --smol tools/pilots/contact_measurements.ts NEW_DIR` and replay with the `contact_replay` example on that directory. Seeded measurement noise, clocks and fault windows are shared by the ungated, NIS-gated and landmark estimators. A single initial yaw and translation align the trajectories. A loss in any reported error or a wall-time regression retains the NIS baseline.
- Log-domain Sinkhorn at $\varepsilon = 10^{-3}$ (`K <= 32`) + `K = 1` `cbf-safe-stop-fallback` negative control (`tests/schrodinger_morph_cbf.rs`).

## Known gaps

- The synthetic trot tests IMU and forward-kinematic inputs derived from analytic motion. It cannot establish hardware calibration, contact detection quality, or a right to mirror a physical task.
- The biped pilot uses simulated isotropic, post-kinematic position noise. It does not establish calibration, synthetic battery gates, wheel odometry or hardware transfer. Layer-5 `frob-shield` CBF composition remains downstream.
