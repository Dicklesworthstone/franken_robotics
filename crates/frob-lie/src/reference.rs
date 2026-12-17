//! Scalar-generic `SO(3)` and `SE(3)` reference implementation over `fs_ad::Real` (`BD-010`).
//!
//! Operates purely on fixed-size arrays (`[S; 3]`, `[S; 4]`, `[S; 6]`, `[[S; 3]; 3]`,
//! `[[S; 6]; 6]`) with zero private vector, quaternion, or pose structs (ADR-MARROW-01,
//! ADR-MARROW-04). Instantiated at `f64` to cross-check against `fs-ga`, at `fs_ad::Dual`
//! for forward-AD derivative laws, and at test-only `f32` wrappers for single-precision checks.
//!
//! Component conventions match `fs-ga` and `frob-lie` identically:
//! - Quaternion: `[w, x, y, z]`
//! - Pose: `(q, p)` with `q = [w, x, y, z]`, `p = [px, py, pz]`
//! - Twist: `[wx, wy, wz, vx, vy, vz]` (angular first)
//! - Wrench / momentum: `[tx, ty, tz, fx, fy, fz]` (torque / angular momentum first)

use fs_ad::Real;

/// 3-vector addition `a + b`.
#[inline]
#[must_use]
pub fn vec3_add<S: Real>(a: [S; 3], b: [S; 3]) -> [S; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// 3-vector subtraction `a - b`.
#[inline]
#[must_use]
pub fn vec3_sub<S: Real>(a: [S; 3], b: [S; 3]) -> [S; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// 3-vector scaling `k * v`.
#[inline]
#[must_use]
pub fn vec3_scale<S: Real>(v: [S; 3], k: S) -> [S; 3] {
    [v[0] * k, v[1] * k, v[2] * k]
}

/// 3-vector dot product `a . b`.
#[inline]
#[must_use]
pub fn vec3_dot<S: Real>(a: [S; 3], b: [S; 3]) -> S {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// 3-vector cross product `a x b`.
#[inline]
#[must_use]
pub fn vec3_cross<S: Real>(a: [S; 3], b: [S; 3]) -> [S; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Canonicalize a quaternion `[w, x, y, z]` under `fs-ga`'s non-negative-scalar
/// hemisphere rule with lexicographic tie-break at `w == 0` and `-0.0` clearing.
#[inline]
#[must_use]
pub fn quat_canonicalize<S: Real>(q: [S; 4]) -> [S; 4] {
    let w = q[0].value();
    let x = q[1].value();
    let y = q[2].value();
    let z = q[3].value();
    let negate = if w < 0.0 {
        true
    } else if w == 0.0 {
        if x != 0.0 {
            x < 0.0
        } else if y != 0.0 {
            y < 0.0
        } else {
            z < 0.0
        }
    } else {
        false
    };
    let signed = if negate {
        [-q[0], -q[1], -q[2], -q[3]]
    } else {
        q
    };
    // Clear negative-zero primal values cleanly without dropping dual tangents.
    [
        clear_neg_zero(signed[0]),
        clear_neg_zero(signed[1]),
        clear_neg_zero(signed[2]),
        clear_neg_zero(signed[3]),
    ]
}

#[inline]
fn clear_neg_zero<S: Real>(x: S) -> S {
    if x.value() == 0.0 && x.value().is_sign_negative() {
        x + S::zero()
    } else {
        x
    }
}

/// Hamilton quaternion product `a * b` in `[w, x, y, z]` order.
#[inline]
#[must_use]
pub fn quat_mul<S: Real>(a: [S; 4], b: [S; 4]) -> [S; 4] {
    let [aw, ax, ay, az] = a;
    let [bw, bx, by, bz] = b;
    [
        aw * bw - ax * bx - ay * by - az * bz,
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
    ]
}

/// Quaternion conjugate `[w, -x, -y, -z]` (inverse for unit quaternions).
#[inline]
#[must_use]
pub fn quat_conjugate<S: Real>(q: [S; 4]) -> [S; 4] {
    [q[0], -q[1], -q[2], -q[3]]
}

/// Convert a unit quaternion `[w, x, y, z]` into its 3x3 rotation matrix `R` (row-major).
#[inline]
#[must_use]
pub fn quat_to_mat3<S: Real>(q: [S; 4]) -> [[S; 3]; 3] {
    let [w, x, y, z] = q;
    let one = S::one();
    let two = S::from_f64(2.0);
    let xx = two * x * x;
    let yy = two * y * y;
    let zz = two * z * z;
    let xy = two * x * y;
    let xz = two * x * z;
    let yz = two * y * z;
    let wx = two * w * x;
    let wy = two * w * y;
    let wz = two * w * z;
    [
        [one - yy - zz, xy - wz, xz + wy],
        [xy + wz, one - xx - zz, yz - wx],
        [xz - wy, yz + wx, one - xx - yy],
    ]
}

/// Apply a row-major 3x3 matrix `m` to a 3-vector `v`.
#[inline]
#[must_use]
pub fn mat3_apply<S: Real>(m: [[S; 3]; 3], v: [S; 3]) -> [S; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Apply a row-major 6x6 matrix `m` to a 6-vector `v`.
#[inline]
#[must_use]
pub fn mat6_apply<S: Real>(m: [[S; 6]; 6], v: [S; 6]) -> [S; 6] {
    let mut out = [S::zero(); 6];
    for r in 0..6 {
        out[r] = m[r][0] * v[0]
            + m[r][1] * v[1]
            + m[r][2] * v[2]
            + m[r][3] * v[3]
            + m[r][4] * v[4]
            + m[r][5] * v[5];
    }
    out
}

/// Skew-symmetric hat matrix `[v]_x` such that `[v]_x u = v x u`.
#[inline]
#[must_use]
pub fn skew3<S: Real>(v: [S; 3]) -> [[S; 3]; 3] {
    let z = S::zero();
    [[z, -v[2], v[1]], [v[2], z, -v[0]], [-v[1], v[0], z]]
}

/// Rotate a 3-vector `v` by unit quaternion `q`: `R(q) v`.
#[inline]
#[must_use]
pub fn so3_rotate<S: Real>(q: [S; 4], v: [S; 3]) -> [S; 3] {
    mat3_apply(quat_to_mat3(q), v)
}

/// `SO(3)` group composition with canonical hemisphere sign.
#[inline]
#[must_use]
pub fn so3_compose<S: Real>(q_a: [S; 4], q_b: [S; 4]) -> [S; 4] {
    quat_canonicalize(quat_mul(q_a, q_b))
}

/// `SO(3)` group inverse with canonical hemisphere sign.
#[inline]
#[must_use]
pub fn so3_inverse<S: Real>(q: [S; 4]) -> [S; 4] {
    quat_canonicalize(quat_conjugate(q))
}

// Twelve terms keep the first omitted term of B and C below 5e-20
// on theta^2 <= 4, before ordinary floating-point evaluation error.
// The quaternion series use theta^2 / 4, so their remainder is smaller.
const EXP_SERIES_TERMS: usize = 12;
const EXP_SERIES_MAX_ANGLE_SQUARED: f64 = 4.0;
const EXP_COS_COEFFICIENTS: [f64; EXP_SERIES_TERMS] = exp_series_coefficients(0);
const EXP_SINC_COEFFICIENTS: [f64; EXP_SERIES_TERMS] = exp_series_coefficients(1);
const EXP_B_COEFFICIENTS: [f64; EXP_SERIES_TERMS] = exp_series_coefficients(2);
const EXP_C_COEFFICIENTS: [f64; EXP_SERIES_TERMS] = exp_series_coefficients(3);

/// Coefficients of sum_k (-z)^k / (2k + offset)!.
const fn exp_series_coefficients(offset: usize) -> [f64; EXP_SERIES_TERMS] {
    let mut factorial = 1.0;
    let mut i = 2;
    while i <= offset {
        factorial *= i as f64;
        i += 1;
    }
    let mut coefficients = [0.0; EXP_SERIES_TERMS];
    coefficients[0] = 1.0 / factorial;
    let mut k = 1;
    while k < EXP_SERIES_TERMS {
        coefficients[k] = -coefficients[k - 1] / ((2 * k + offset - 1) * (2 * k + offset)) as f64;
        k += 1;
    }
    coefficients
}

#[inline]
fn exp_even_series<S: Real>(z: S, coefficients: &[f64; EXP_SERIES_TERMS]) -> S {
    let mut value = S::from_f64(coefficients[EXP_SERIES_TERMS - 1]);
    for coefficient in coefficients[..EXP_SERIES_TERMS - 1].iter().rev() {
        value = value * z + S::from_f64(*coefficient);
    }
    value
}

/// Norm on the nonzero-angle arm, without squaring unscaled coordinates.
/// The primal scale is constant for AD; it cancels from the norm's derivative.
#[inline]
fn exp_angular_norm<S: Real>(omega: [S; 3]) -> S {
    let scale = omega
        .iter()
        .fold(0.0_f64, |scale, value| scale.max(value.value().abs()));
    let scale = S::from_f64(scale);
    let scaled = [omega[0] / scale, omega[1] / scale, omega[2] / scale];
    vec3_dot(scaled, scaled).sqrt() * scale
}

/// Raw quaternion exponential with scalar-generic, differentiable coefficients.
///
/// On theta^2 <= 4 the even series evaluate cos(theta/2) and
/// sin(theta/2)/theta directly in theta^2. In particular, no sqrt(0) or
/// division by a zero angle enters forward or nested dual evaluation.
/// Outside that interval the elementary functions dispatch through Real.
///
/// This reference assumes finite inputs with a representable angular norm.
/// It neither canonicalizes quaternion sign nor projects onto the unit sphere;
/// canonicalization remains an explicit boundary operation.
#[inline]
#[must_use]
pub fn so3_exp<S: Real>(omega: [S; 3]) -> [S; 4] {
    let theta_squared = vec3_dot(omega, omega);
    if theta_squared.value() <= EXP_SERIES_MAX_ANGLE_SQUARED {
        let quarter_theta_squared = theta_squared * S::from_f64(0.25);
        let scalar = exp_even_series(quarter_theta_squared, &EXP_COS_COEFFICIENTS);
        let factor =
            S::from_f64(0.5) * exp_even_series(quarter_theta_squared, &EXP_SINC_COEFFICIENTS);
        [
            scalar,
            factor * omega[0],
            factor * omega[1],
            factor * omega[2],
        ]
    } else {
        let theta = exp_angular_norm(omega);
        let half = theta * S::from_f64(0.5);
        let sine = half.sin();
        [
            half.cos(),
            (omega[0] / theta) * sine,
            (omega[1] / theta) * sine,
            (omega[2] / theta) * sine,
        ]
    }
}

/// Quaternion Cayley map `normalize([2, omega])` (`BD-011`).
///
/// Scaling before normalization avoids squaring a large angular component. The
/// scale is selected from primal values and treated as a constant: it cancels
/// from the normalized quaternion, so its derivative is unnecessary even at a
/// change of the largest component.
///
/// This raw reference assumes finite inputs. Compose its result with [`quat_mul`]
/// to keep raw quaternion state sign-continuous; canonicalization is an explicit
/// boundary operation. The production map validates finite inputs.
#[inline]
#[must_use]
pub fn so3_cay<S: Real>(omega: [S; 3]) -> [S; 4] {
    let scale = omega
        .iter()
        .fold(2.0_f64, |scale, x| scale.max(x.value().abs()));
    let inverse_scale = 1.0 / scale;
    let s = S::from_f64(inverse_scale);
    let q = [
        S::from_f64(2.0 * inverse_scale),
        omega[0] * s,
        omega[1] * s,
        omega[2] * s,
    ];
    let norm = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    [q[0] / norm, q[1] / norm, q[2] / norm, q[3] / norm]
}

/// Algebraic inverse Cayley map `omega = 2 * q.vector / q.scalar`.
///
/// The caller supplies a unit quaternion away from the chart cut `q.scalar = 0`.
/// This raw reference leaves chart admission and covering-chart selection to the
/// production operation. Negating all four components leaves the result unchanged.
#[inline]
#[must_use]
pub fn so3_cay_inv<S: Real>(q: [S; 4]) -> [S; 3] {
    let two = S::from_f64(2.0);
    [
        (q[1] / q[0]) * two,
        (q[2] / q[0]) * two,
        (q[3] / q[0]) * two,
    ]
}

/// `SO(3)` adjoint matrix `Ad_R = R`.
#[inline]
#[must_use]
pub fn so3_adjoint<S: Real>(q: [S; 4]) -> [[S; 3]; 3] {
    quat_to_mat3(q)
}

/// `so(3)` Lie bracket `[omega, eta] = omega x eta`.
#[inline]
#[must_use]
pub fn so3_bracket<S: Real>(omega: [S; 3], eta: [S; 3]) -> [S; 3] {
    vec3_cross(omega, eta)
}

/// `so(3)` infinitesimal adjoint matrix `ad_omega = [omega]_x`.
#[inline]
#[must_use]
pub fn so3_ad<S: Real>(omega: [S; 3]) -> [[S; 3]; 3] {
    skew3(omega)
}

/// `so(3)` infinitesimal coadjoint `ad*_omega(mu) = (ad_omega)^T mu = mu x omega` (no minus sign).
#[inline]
#[must_use]
pub fn so3_coad<S: Real>(omega: [S; 3], mu: [S; 3]) -> [S; 3] {
    vec3_cross(mu, omega)
}

/// `so(3)` dual pairing `<mu, omega> = mu . omega`.
#[inline]
#[must_use]
pub fn so3_pair<S: Real>(omega: [S; 3], mu: [S; 3]) -> S {
    vec3_dot(mu, omega)
}

/// `SE(3)` group composition: `(R_a, p_a) * (R_b, p_b) = (R_a R_b, R_a p_b + p_a)`.
#[inline]
#[must_use]
pub fn se3_compose<S: Real>(
    q_a: [S; 4],
    p_a: [S; 3],
    q_b: [S; 4],
    p_b: [S; 3],
) -> ([S; 4], [S; 3]) {
    let q = so3_compose(q_a, q_b);
    let p = vec3_add(so3_rotate(q_a, p_b), p_a);
    (q, p)
}

/// `SE(3)` group inverse: `(R, p)^{-1} = (R^T, -R^T p)`.
#[inline]
#[must_use]
pub fn se3_inverse<S: Real>(q: [S; 4], p: [S; 3]) -> ([S; 4], [S; 3]) {
    let q_inv = so3_inverse(q);
    let rp = so3_rotate(q_inv, p);
    (q_inv, [-rp[0], -rp[1], -rp[2]])
}

/// Raw SE(3) exponential in angular-first coordinates.
///
/// The translation is `J_l(omega) v = v + B (omega x v) + C (omega x (omega x v))`,
/// where `B = (1 - cos(theta))/theta^2` and `C = (theta - sin(theta))/theta^3`.
/// Both coefficient series use
/// twelve terms on theta^2 <= 4, including their dual derivatives at zero.
///
/// The nonzero-angle arm uses parallel/perpendicular projections around the
/// unit axis instead of forming powers of a potentially large angular vector.
/// Perpendicular translations are divided by theta before multiplication by
/// bounded trigonometric factors, retaining representable products even when
/// a coefficient alone would underflow. The caller admits finite inputs and
/// representable outputs; this raw reference performs no production refusals.
#[inline]
#[must_use]
pub fn se3_exp<S: Real>(xi: [S; 6]) -> ([S; 4], [S; 3]) {
    let omega = [xi[0], xi[1], xi[2]];
    let linear = [xi[3], xi[4], xi[5]];
    let q = so3_exp(omega);
    let theta_squared = vec3_dot(omega, omega);
    let translation = if theta_squared.value() <= EXP_SERIES_MAX_ANGLE_SQUARED {
        let b = exp_even_series(theta_squared, &EXP_B_COEFFICIENTS);
        let c = exp_even_series(theta_squared, &EXP_C_COEFFICIENTS);
        let first = vec3_cross(omega, linear);
        let second = vec3_cross(omega, first);
        vec3_add(
            linear,
            vec3_add(vec3_scale(first, b), vec3_scale(second, c)),
        )
    } else {
        let theta = exp_angular_norm(omega);
        let axis = [omega[0] / theta, omega[1] / theta, omega[2] / theta];
        let parallel = vec3_scale(axis, vec3_dot(axis, linear));
        let perpendicular = vec3_sub(linear, parallel);
        let cross = vec3_cross(axis, linear);
        let sine = theta.sin();
        let half_sine = (theta * S::from_f64(0.5)).sin();
        let one_minus_cosine = S::from_f64(2.0) * half_sine * half_sine;
        let perpendicular_part = [
            (perpendicular[0] / theta) * sine,
            (perpendicular[1] / theta) * sine,
            (perpendicular[2] / theta) * sine,
        ];
        let cross_part = [
            (cross[0] / theta) * one_minus_cosine,
            (cross[1] / theta) * one_minus_cosine,
            (cross[2] / theta) * one_minus_cosine,
        ];
        vec3_add(parallel, vec3_add(perpendicular_part, cross_part))
    };
    (q, translation)
}

/// `SE(3)` Cayley map with angular-first algebra coordinates (`BD-011`).
///
/// For rotation quaternion `(w, u)`, the translation is
/// `(w^2 I + w [u]_x + u u^T) v = (I - [omega]_x / 2)^-1 v`.
/// Products are factored before accumulation: `w * (w * v)` retains a small
/// representable translation even when `w * w` would underflow. Grouping by input
/// coordinate bounds intermediate coefficients; opposite-sign row terms are
/// summed first to avoid overflow that a later cancellation would undo.
///
/// No quaternion sign flip is applied to the returned raw representation.
#[inline]
#[must_use]
pub fn se3_cay<S: Real>(xi: [S; 6]) -> ([S; 4], [S; 3]) {
    let q = so3_cay([xi[0], xi[1], xi[2]]);
    let u = [q[1], q[2], q[3]];
    let v = [xi[3], xi[4], xi[5]];
    let wv = vec3_scale(v, q[0]);
    let mut p = [S::zero(); 3];
    for i in 0..3 {
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        let diagonal = q[0] * wv[i] + u[i] * (u[i] * v[i]);
        let from_j = u[i] * (u[j] * v[j]) - u[k] * wv[j];
        let from_k = u[i] * (u[k] * v[k]) + u[j] * wv[k];
        p[i] = sum3_opposite_first(diagonal, from_j, from_k);
    }
    (q, p)
}

/// Algebraic inverse `SE(3)` Cayley map on a caller-admitted rotation chart.
///
/// Returns `(omega, v)` in angular-first order, where
/// `v = (I - [omega]_x / 2) p`. See [`so3_cay_inv`] for the chart precondition.
#[inline]
#[must_use]
pub fn se3_cay_inv<S: Real>(q: [S; 4], p: [S; 3]) -> [S; 6] {
    let omega = so3_cay_inv(q);
    let mut v = vec3_sub(p, vec3_scale(vec3_cross(omega, p), S::from_f64(0.5)));
    for (i, component) in v.iter_mut().enumerate() {
        if !component.value().is_finite() {
            *component = recover_inverse_translation(omega, p, i);
        }
    }
    [omega[0], omega[1], omega[2], v[0], v[1], v[2]]
}

/// The unhalved cross product can overflow even when the final coordinate
/// fits. Work in units of 2^24 (the admitted half-angle ratios are < 2^22).
/// Keep the arithmetic in S, including the product and addition residuals.
#[cold]
fn recover_inverse_translation<S: Real>(omega: [S; 3], p: [S; 3], i: usize) -> S {
    fn two_sum<S: Real>(a: S, b: S) -> (S, S) {
        let sum = a + b;
        let part = sum - a;
        (sum, (a - (sum - part)) + (b - part))
    }

    const SCALE: f64 = (1_u32 << 24) as f64;
    let j = (i + 1) % 3;
    let k = (i + 2) % 3;
    let b = -omega[j] * S::from_f64(0.5 / SCALE);
    let c = omega[k] * S::from_f64(0.5 / SCALE);
    let left = b * p[k];
    let right = c * p[j];
    let (cross, carry) = two_sum(left, right);
    let tail = carry + (b.mul_add(p[k], -left) + c.mul_add(p[j], -right));
    if cross.value() == 0.0 && tail.value() == 0.0 {
        // Leave a subnormal p[i] intact. A zero primal cross product can
        // still carry nonzero derivatives with respect to both other axes.
        return p[i] + (cross + tail) * S::from_f64(SCALE);
    }
    let (value, error) = two_sum(cross, p[i] * S::from_f64(1.0 / SCALE));
    (value + (error + tail)) * S::from_f64(SCALE)
}

#[inline]
fn sum3_opposite_first<S: Real>(a: S, b: S, c: S) -> S {
    if a.value().is_sign_negative() != b.value().is_sign_negative() {
        (a + b) + c
    } else if a.value().is_sign_negative() != c.value().is_sign_negative() {
        (a + c) + b
    } else {
        (b + c) + a
    }
}

/// `SE(3)` point action `x_a = R x_b + p`.
#[inline]
#[must_use]
pub fn se3_transform_point<S: Real>(q: [S; 4], p: [S; 3], point: [S; 3]) -> [S; 3] {
    vec3_add(so3_rotate(q, point), p)
}

/// `SE(3)` free-vector action `v_a = R v_b`.
#[inline]
#[must_use]
pub fn se3_transform_vector<S: Real>(q: [S; 4], vec: [S; 3]) -> [S; 3] {
    so3_rotate(q, vec)
}

/// `SE(3)` adjoint matrix `Ad_g = [[R, 0], [[p]_x R, R]]`.
#[inline]
#[must_use]
pub fn se3_adjoint_matrix<S: Real>(q: [S; 4], p: [S; 3]) -> [[S; 6]; 6] {
    let r = quat_to_mat3(q);
    let px = skew3(p);
    let px_r = mat3_mul(px, r);
    let z = S::zero();
    let mut out = [[z; 6]; 6];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = r[i][j];
            out[i + 3][j] = px_r[i][j];
            out[i + 3][j + 3] = r[i][j];
        }
    }
    out
}

/// `SE(3)` adjoint action on a twist `xi = (omega, v)`: `Ad_g(omega, v) = (R omega, R v + p x R omega)`.
#[inline]
#[must_use]
pub fn se3_adjoint_twist<S: Real>(q: [S; 4], p: [S; 3], xi: [S; 6]) -> [S; 6] {
    let omega = [xi[0], xi[1], xi[2]];
    let lin = [xi[3], xi[4], xi[5]];
    let r_omega = so3_rotate(q, omega);
    let r_lin = so3_rotate(q, lin);
    let v_out = vec3_add(r_lin, vec3_cross(p, r_omega));
    [
        r_omega[0], r_omega[1], r_omega[2], v_out[0], v_out[1], v_out[2],
    ]
}

/// `SE(3)` group coadjoint matrix `Ad*_g = (Ad_g)^{-T} = [[R, [p]_x R], [0, R]]`.
#[inline]
#[must_use]
pub fn se3_coadjoint_matrix<S: Real>(q: [S; 4], p: [S; 3]) -> [[S; 6]; 6] {
    let r = quat_to_mat3(q);
    let px_r = mat3_mul(skew3(p), r);
    let z = S::zero();
    let mut out = [[z; 6]; 6];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = r[i][j];
            out[i][j + 3] = px_r[i][j];
            out[i + 3][j + 3] = r[i][j];
        }
    }
    out
}

/// `SE(3)` group coadjoint action on a wrench `w = (tau, f)`: `Ad*_g(tau, f) = (R tau + p x R f, R f)`.
#[inline]
#[must_use]
pub fn se3_coadjoint_wrench<S: Real>(q: [S; 4], p: [S; 3], w: [S; 6]) -> [S; 6] {
    let tau = [w[0], w[1], w[2]];
    let f = [w[3], w[4], w[5]];
    let r_tau = so3_rotate(q, tau);
    let r_f = so3_rotate(q, f);
    let tau_out = vec3_add(r_tau, vec3_cross(p, r_f));
    [tau_out[0], tau_out[1], tau_out[2], r_f[0], r_f[1], r_f[2]]
}

/// `SE(3)` wrench pull-back `Ad*_{g^{-1}}(w)`.
#[inline]
#[must_use]
pub fn se3_pullback_wrench<S: Real>(q: [S; 4], p: [S; 3], w: [S; 6]) -> [S; 6] {
    let (q_inv, p_inv) = se3_inverse(q, p);
    se3_coadjoint_wrench(q_inv, p_inv, w)
}

/// `se(3)` Lie bracket `[xi, eta] = (omega x eta_omega, omega x eta_v + v x eta_omega)`.
#[inline]
#[must_use]
pub fn se3_bracket<S: Real>(xi: [S; 6], eta: [S; 6]) -> [S; 6] {
    let w1 = [xi[0], xi[1], xi[2]];
    let v1 = [xi[3], xi[4], xi[5]];
    let w2 = [eta[0], eta[1], eta[2]];
    let v2 = [eta[3], eta[4], eta[5]];
    let w = vec3_cross(w1, w2);
    let v = vec3_add(vec3_cross(w1, v2), vec3_cross(v1, w2));
    [w[0], w[1], w[2], v[0], v[1], v[2]]
}

/// `se(3)` infinitesimal adjoint matrix `ad_xi = [[[omega]_x, 0], [[v]_x, [omega]_x]]`.
#[inline]
#[must_use]
pub fn se3_ad_matrix<S: Real>(xi: [S; 6]) -> [[S; 6]; 6] {
    let wx = skew3([xi[0], xi[1], xi[2]]);
    let vx = skew3([xi[3], xi[4], xi[5]]);
    let z = S::zero();
    let mut out = [[z; 6]; 6];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = wx[i][j];
            out[i + 3][j] = vx[i][j];
            out[i + 3][j + 3] = wx[i][j];
        }
    }
    out
}

/// `se(3)` infinitesimal coadjoint `ad*_xi(pi, ell) = (pi x omega + ell x v, ell x omega)`
/// (NO minus sign; ADR-MARROW-05).
#[inline]
#[must_use]
pub fn se3_coad<S: Real>(xi: [S; 6], mu: [S; 6]) -> [S; 6] {
    let omega = [xi[0], xi[1], xi[2]];
    let v = [xi[3], xi[4], xi[5]];
    let pi = [mu[0], mu[1], mu[2]];
    let ell = [mu[3], mu[4], mu[5]];
    let pi_out = vec3_add(vec3_cross(pi, omega), vec3_cross(ell, v));
    let ell_out = vec3_cross(ell, omega);
    [
        pi_out[0], pi_out[1], pi_out[2], ell_out[0], ell_out[1], ell_out[2],
    ]
}

/// `se(3)` dual pairing `<w, xi> = tau . omega + f . v`.
#[inline]
#[must_use]
pub fn se3_pair<S: Real>(xi: [S; 6], w: [S; 6]) -> S {
    vec3_dot([w[0], w[1], w[2]], [xi[0], xi[1], xi[2]])
        + vec3_dot([w[3], w[4], w[5]], [xi[3], xi[4], xi[5]])
}

#[inline]
fn mat3_mul<S: Real>(a: [[S; 3]; 3], b: [[S; 3]; 3]) -> [[S; 3]; 3] {
    let z = S::zero();
    let mut out = [[z; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}
