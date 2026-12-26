# Robotics conventions

These rules apply to host code, kernels, cards, artifacts and certificates. Convert a foreign value once, at the boundary in the table. A consumer can then use the value without guessing its frame, order or units. Change a rule by ADR and update this document and its test in the same commit.

The boundary column names the operation responsible for conversion. A row with no permitted conversion names the operation that enforces the invariant. The host battery in [conventions.rs](../crates/frob-conformance/tests/conventions.rs) uses these row numbers. A registered owner and a passing test are separate facts.

| # | Concept | Convention | Boundary | Owner |
|---|---|---|---|---|
| 1 | World frame | Right-handed, z up, lengths in metres. Gravity points along −z. A passive basis change rotates gravity and every extrinsic together. | Scene import and compilation | frob-io, frob-scene |
| 2 | Transform names | `a_from_b` takes coordinates in b to coordinates in a. Cancel the inner names in `a_from_b · b_from_c`. A pose g = (R, p) acts by xₐ = R xᵦ + p. | `Transform::new` | BD-010, BD-047 |
| 3 | Twist | ξ = (ω, v), angular first, as in `fs_ga::Twist::new(angular, linear)`. Use body velocity ξ = g⁻¹ġ by default and perturb on the right. | `frob_lie::twist` at the fs-mbd airlock | BD-010 |
| 4 | Wrench | w = (τ, f), torque first, as in `fs_ga::Wrench::new(torque, force)`. Power is ⟨w, ξ⟩ = τ·ω + f·v in watts, at the same origin in the same frame. Convert the mixed fs-mbd world force and body torque at the frob-fsim airlock. | `frob_lie::wrench` after frame conversion | BD-010, BD-047 |
| 5 | Adjoint and coadjoint | Ad_g transports twists and Ad_g⁻ᵀ transports wrenches. The algebra dual is ad*_ξ = ad_ξᵀ. Use distinct types for a twist map, wrench pushforward and wrench pullback. | `LieAlgebra::coad` and typed frame maps, no alternate convention | BD-010, BD-011, BD-047 |
| 6 | Reflection | Under an orthogonal matrix P, polar vectors map by P and axial vectors by det(P) P. | `Isometry::axial` and `Isometry::polar` | N13-02 |
| 7 | Rotation storage | Store a unit quaternion in (w, x, y, z) order. Host values use the FrankenSim representative. Raw device trajectories stay continuous. Canonicalize at comparison, digest and serialization boundaries. | `So3Ops::try_from_quat_lie` | BD-010, N13-09 |
| 8 | Revolute coordinate | Store a unit complex pair (c, s) and an integer number of turns k. Keep the raw angle out of state. | `So2::from_angle` and `So2::lifted_angle` | BD-012, N13-35 |
| 9 | Link numbering | Number links topologically. Every nonroot parent λ(i) is less than i. Precompute depth levels. | Model compiler | frob-model, BD-148 |
| 10 | Inertia | Use pseudo-inertia about the body-frame origin. A declared wall thickness specifies a shell. | Geometry and inertia functor at import | frob-model, frob-algebra, N13-04 |
| 11 | Connection | ξ = −𝔸(s) ṡ and (D𝔸)ᵢⱼ = ∂ᵢ𝔸ⱼ − ∂ⱼ𝔸ᵢ − [𝔸ᵢ, 𝔸ⱼ]. | `curvature_form`, no alternate convention | N13-05 |
| 12 | Units | Use SI and fs-qty dimensions at public physical APIs. Record dimensions of raw f32 GPU values in the buffer schema. Give each tolerance its dimension. Angles, impulses and temperatures cannot share a unitless epsilon. | `frob_core::qty` and kernel buffer schema | frob-core, frob-kir |
| 13 | Time | Integer ticks of a rational base unit. Every periodic process has a rational period and an integer phase accumulator, even when its period is a fractional number of physics steps. | Clock admission | frob-sense, N13-06 |
| 14 | Instants | Track sample, exposure, timestamp, arrival, decision, command and actuation for each datum. | Observation service | frob-sense, N13-06 |
| 15 | Windows | Use [open, close). The boundary event belongs to the exposure that starts there. Every sensor and oracle uses the same membership predicate. | Sensor window membership | frob-sense, N13-06, N20a-49 |
| 16 | Comparators | Each predicate declares strict, non-strict or equality comparison. Evaluate the declared relation exactly. | Requirement predicate evaluation | frob-spec, N13-10 |
| 17 | World address | WorldAddr = (run_seed, world, episode). Key each stream by (WorldAddr, step, stream_id). Assign a fork its own address. Key noise by logical sensor, episode, sample and component. | Addressed draw kernel | frob-kernels, BD-180 |
| 18 | Anchored position | Store an integer cell index and a centred f32 offset in [−4, 4) m for an 8 m cell. Shifts by one cell in either direction are exact. | K-anchor at scene compilation | frob-kernels, BD-179 |
| 19 | Tier names | The four spellings are `referee`, `batch-cpu`, `gpu-cuda` and `gpu-metal`. | Verb registry tier parser | frob-core |
| 20 | Identities | DesignId, ModelId, SceneId, KernelId, PolicyId and EpisodeId are BLAKE3 content hashes computed with fs-blake3. An identity names bytes and carries no verdict. | `frob_core::id` | frob-core |
| 21 | Exact numbers in artifacts | Reduce rational pairs and keep denominators positive. Round interval endpoints outward and declare the implementation and precision. Encode integers above 2⁵³ as strings. | Canonical reader and writer | frob-core, frob-cert |

## Checks by hand

### Poses and power

A quarter turn about +z takes eₓ to eᵧ. Adding p = (1, 0, 0) gives (1, 1, 0) in a. The inverse reading sends eₓ to the origin. A body increment on the right of g adds R δp to the translated point. A world increment on the left adds δp directly.

With ω = (0, 0, 5) rad/s, v = (7, 0, 0) m/s, τ = (0, 0, 2) N·m and f = (3, 0, 0) N the power is 10 + 21 = **31 W**. Swapping the halves of just the twist gives 0 W. For a mixed fs-mbd wrench, express the world force in the body frame before pairing with the body twist. A change of reference point also transports the moment.

### Row 5 and the sign of the dual

Write p̂ x = p × x, g = (R, p) = a_from_b, ξ = (ω, v) and μ = (π, ℓ). The two group maps below go from b to a.

```text
Ad_g   = [[R, 0], [p̂ R, R]]      Ad_g ξ   = (Rω, Rv + p × Rω)
Ad_g⁻ᵀ = [[R, p̂ R], [0, R]]      Ad_g⁻ᵀ w = (Rτ + p × Rf, Rf)
ad_ξ   = [[ω̂, 0], [v̂, ω̂]]        [ξ, η]   = (ω × η_ω, ω × η_v + v × η_ω)
ad*_ξ  = ad_ξᵀ                    ad*_ξ μ  = (π × ω + ℓ × v, ℓ × ω)
μ̇      = ad*_ξ μ + w              (π̇, ℓ̇)   = (π × ω + ℓ × v + τ, ℓ × ω + f)
```

The definition ⟨ad*_ξ μ, η⟩ = ⟨μ, [ξ, η]⟩ fixes the plus sign. Write the negative transpose explicitly as −ad_ξᵀ when a different calculation needs it. The group coadjoint uses the **inverse** transpose, as in `fs_ga::Se3::coadjoint`. The reverse wrench map pulls a load back by Ad_gᵀ.

* A translation eₓ and a unit z force give p × f = −eᵧ N·m. The twist map would lose the whole moment.
* With inertia diag(1, 2, 3) and ω = (1, 1, 0), π = (1, 2, 0) and π × ω = (0, 0, −1). With unit mass and v = ℓ = e_z, v̇ = v × ω. Thus d(Rv)/dt = R(ω × v + v̇) = 0. Using the other sign at R = I gives (2, −2, 0).

### Mirrors, rotations and turns

For the sagittal mirror P = diag(1, −1, 1), det(P) = −1. A polar eᵧ reverses. Axial eᵧ stays fixed and axial e_z reverses. A reflected joint axis therefore preserves the sign of pitch and reverses yaw.

For a host quaternion negate all four components if w < 0, or if w = 0 and the first nonzero vector component is negative. Write every signed zero as +0. The representatives of (0, −1, 0, 0) and (−½, ½, ½, ½) are (0, 1, 0, 0) and (½, −½, −½, −½). The [sign decision](adr/ADR-DEC-N13-09-open-marrow-1-quat-sign.md) preserves continuity of raw batched state across w = 0. PO-MARROW-01 captures the raw and stored values for two poses per record. The test checks those values, including the ties, against the capture's field order.

The lifted encoder angle is atan2(s, c) + 2πk with the principal branch in (−π, π]. Both π and −π have (c, s) = (−1, 0). Their respective turns are 0 and −1. The host type for this revolute coordinate is `So2`.

### Other boundary cases

* A change of basis applied to a free fall preserves its direction relative to gravity. At rest in the world frame, g = 9.80665 m/s² gives Δz = −4.903325 m in one second.
* Moving the reference frame by G carries pseudo-inertia J to G J Gᵀ. For a point mass m translated from the origin to p, its first moment changes from zero to mp.
* With constant connection columns eₓ and eᵧ the curvature is −e_z. A small positively oriented rectangle of area A rotates by +A about z to leading order.
* At 1,200 ticks/s, 400 Hz and 30 Hz have periods 3 and 40 ticks. A 0.2 N·s impulse at the shared edge of two 10 ms exposures contributes 0 N to the earlier average and 20 N to the later one. [ADR-DEC-N20a-49](adr/ADR-DEC-N20a-49-exposure-window-boundary.md) supersedes the earlier (a, b] wording.
* At equality, < is false and ≤ is true. A +4 m offset carries to the next cell as −4 m. The value 9,007,199,254,740,993 travels as the string `"9007199254740993"`.

## Running the contract

`scripts/e2e/conventions.sh --milestone m0` checks rows 2, 3, 4, 5, 7 and 8 on the host. Each other row reports `not run` with its owner and milestone. Probing reflection and curvature controls separately does not discharge their rows. N13-07 requires all 21 rows and the tier runs at M2.
