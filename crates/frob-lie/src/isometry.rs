//! Rigid motions and reflections acting on points, screws and loads (N13-02).
//!
//! A reflection is an action on the robot design. Only an explicitly
//! checked proper isometry can serve as a rigid frame change.
//!
//! ```compile_fail,E0308
//! use frob_lie::{Frame, Isometry, Transform};
//! enum Link {} impl Frame for Link {}
//! fn move_link(_: Transform<Link,Link>) {}
//! let s = Isometry::from_signed_axes([[1,0,0],[0,-1,0],[0,0,1]]).unwrap();
//! move_link(s);
//! ```
//! ```compile_fail,E0277
//! use frob_lie::{Frame, Isometry, Transform};
//! enum Link {} impl Frame for Link {}
//! let s = Isometry::from_signed_axes([[1,0,0],[0,-1,0],[0,0,1]]).unwrap();
//! let _: Transform<Link,Link> = s.into();
//! ```

use crate::{Frame, GaError, Mat3, Quat, Se3, So3, Transform, Twist, Vec3, Wrench};
use core::fmt;

/// Sign of the orthogonal part, retained even for a rounded composition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Parity {
    Proper,
    Improper,
}

impl Parity {
    #[must_use]
    pub const fn sign(self) -> i8 {
        match self {
            Self::Proper => 1,
            Self::Improper => -1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IsometryError {
    NonFinite,
    ZeroNormal,
    NotOrthogonal,
    NotSignedAxes,
    WrongParity,
    Improper,
    Host(GaError),
}

impl fmt::Display for IsometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NonFinite => "non-finite isometry coefficient",
            Self::ZeroNormal => "mirror normal has no direction",
            Self::NotOrthogonal => "orthogonality defect exceeds four ulp",
            Self::NotSignedAxes => "expected one signed unit per row and column",
            Self::WrongParity => "orthogonal matrix disagrees with its declared parity",
            Self::Improper => "a reflection cannot be a rigid frame change",
            Self::Host(e) => return write!(f, "invalid rigid pose: {e:?}"),
        })
    }
}

impl std::error::Error for IsometryError {}

impl From<GaError> for IsometryError {
    fn from(e: GaError) -> Self {
        Self::Host(e)
    }
}

/// The affine action `x ↦ P x + t`. Fields are private so callers must state
/// the orientation class at the point where a general matrix enters the API.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Isometry {
    p: Mat3,
    t: Vec3,
    det: Parity,
}

fn finite(t: Vec3) -> bool {
    t.x.is_finite() && t.y.is_finite() && t.z.is_finite()
}

fn orientation(p: Mat3) -> Parity {
    let [a, b, c, d, e, f, g, h, i] = p.m;
    if Vec3::new(a, b, c)
        .cross(Vec3::new(d, e, f))
        .dot(Vec3::new(g, h, i))
        < 0.
    {
        Parity::Improper
    } else {
        Parity::Proper
    }
}

impl Isometry {
    /// Uses the same rotation and offset as the fs-ga adjoint, bit for bit.
    #[must_use]
    pub fn from_transform<A: Frame, B: Frame>(g: Transform<A, B>) -> Self {
        let pose = g.raw();
        Self {
            p: pose.rotation().matrix(),
            t: pose.translation(),
            det: Parity::Proper,
        }
    }

    /// Check the Gram matrix on the unit scale, including the off-diagonal
    /// entries whose exact value is zero. Never project a noisy matrix.
    pub fn from_orthogonal(p: Mat3, t: Vec3, det: Parity) -> Result<Self, IsometryError> {
        if !finite(t) || !p.m.iter().all(|x| x.is_finite()) {
            return Err(IsometryError::NonFinite);
        }
        if p.transpose()
            .compose(p)
            .m
            .into_iter()
            .zip(Mat3::identity().m)
            .any(|(got, want)| !got.is_finite() || (got - want).abs() > 4. * f64::EPSILON)
        {
            return Err(IsometryError::NotOrthogonal);
        }
        if orientation(p) != det {
            return Err(IsometryError::WrongParity);
        }
        Ok(Self { p, t, det })
    }

    /// Exact signed-permutation action on Cartesian components, rows first.
    pub fn from_signed_axes(rows: [[i8; 3]; 3]) -> Result<Self, IsometryError> {
        let mut columns = 0u8;
        for row in rows {
            let mut units = 0;
            for (j, x) in row.into_iter().enumerate() {
                if x == 0 {
                    continue;
                }
                if !matches!(x, 1 | -1) || columns & (1 << j) != 0 {
                    return Err(IsometryError::NotSignedAxes);
                }
                columns |= 1 << j;
                units += 1;
            }
            if units != 1 {
                return Err(IsometryError::NotSignedAxes);
            }
        }
        let p = Mat3 {
            m: core::array::from_fn(|i| f64::from(rows[i / 3][i % 3])),
        };
        Ok(Self {
            p,
            t: Vec3::default(),
            det: orientation(p),
        })
    }

    /// Reflect in `normal · x = offset`. Scale before squaring to handle
    /// very large and subnormal normals representing the very same plane.
    pub fn mirror_through_plane(normal: Vec3, offset: f64) -> Result<Self, IsometryError> {
        if !finite(normal) || !offset.is_finite() {
            return Err(IsometryError::NonFinite);
        }
        let k = normal.x.abs().max(normal.y.abs()).max(normal.z.abs());
        if k == 0. {
            return Err(IsometryError::ZeroNormal);
        }
        let n = [normal.x / k, normal.y / k, normal.z / k];
        let v = Vec3::new(n[0], n[1], n[2]);
        let norm2 = fs_math::eft::dot2(&n, &n);
        let factor = 2. / norm2;
        let p = Mat3 {
            m: core::array::from_fn(|i| {
                let (r, c) = (i / 3, i % 3);
                if r == c {
                    // Avoid subtracting a rounded ratio from one, especially
                    // for almost axis-aligned normals.
                    let mut signed = n;
                    signed[r] = -signed[r];
                    fs_math::eft::dot2(&signed, &n) / norm2
                } else {
                    -2. * n[r] * n[c] / norm2
                }
            }),
        };
        // Order the two scalings so an intermediate overflow or subnormal
        // rounding does not spoil a representable translation. The largest
        // component of v has magnitude one.
        let magnitude = if (k >= 1. && (factor <= 1. || offset.abs() <= f64::MAX / factor))
            || (k < 1. && offset.abs() > f64::MAX * k)
        {
            (factor * offset) / k
        } else {
            factor * (offset / k)
        };
        let t = v.scale(magnitude);
        if !finite(t) {
            return Err(IsometryError::NonFinite);
        }
        Ok(Self {
            p,
            t,
            det: Parity::Improper,
        })
    }

    #[must_use]
    pub const fn parity(self) -> Parity {
        self.det
    }
    #[must_use]
    pub const fn matrix(self) -> Mat3 {
        self.p
    }
    #[must_use]
    pub const fn translation(self) -> Vec3 {
        self.t
    }

    /// P is applied to a free vector. Translation only enters point action.
    #[must_use]
    pub fn polar(self, value: Vec3) -> Vec3 {
        self.p.apply(value)
    }

    #[must_use]
    pub fn axial(self, value: Vec3) -> Vec3 {
        self.polar(value).scale(f64::from(self.axial_sign()))
    }

    fn axial_sign(self) -> i8 {
        // N13-18 M4 / CX-100. Test the dual and primal together, including
        // a separate point-force moment so the two sign errors cannot cancel.
        if frob_core::planted!(crate::planted::CATALOG, "cx-100") {
            1
        } else {
            self.det.sign()
        }
    }

    /// Signed selection is exact even above 2^53. Combine signs first so
    /// two negations of i64::MIN are representable. Refuse a general matrix
    /// even if its action on this particular input happens to be integral.
    fn grid(self, input: [i64; 3], parity: i8) -> Option<[i64; 3]> {
        let mut result = [0; 3];
        let mut columns = 0u8;
        for (out, row) in result.iter_mut().zip(self.p.m.as_chunks::<3>().0) {
            let mut unit = false;
            for (j, x) in row.iter().copied().enumerate() {
                if x == 0. {
                    continue;
                }
                if unit || x.abs() != 1. || columns & (1 << j) != 0 {
                    return None;
                }
                unit = true;
                columns |= 1 << j;
                *out = if x == f64::from(parity) {
                    input[j]
                } else {
                    input[j].checked_neg()?
                };
            }
            if !unit {
                return None;
            }
        }
        Some(result)
    }

    #[must_use]
    pub fn polar_exact(self, value: [i64; 3]) -> Option<[i64; 3]> {
        self.grid(value, 1)
    }
    #[must_use]
    pub fn axial_exact(self, value: [i64; 3]) -> Option<[i64; 3]> {
        self.grid(value, self.axial_sign())
    }

    #[must_use]
    pub fn point(self, point: Vec3) -> Vec3 {
        self.polar(point) + self.t
    }

    #[must_use]
    pub fn twist(self, x: Twist) -> Twist {
        let angular = self.axial(x.angular);
        Twist::new(angular, self.polar(x.linear) + self.t.cross(angular))
    }

    #[must_use]
    pub fn wrench(self, w: Wrench) -> Wrench {
        let force = self.polar(w.force);
        Wrench::new(self.axial(w.torque) + self.t.cross(force), force)
    }

    /// Composition applies rhs first. Parity is multiplied exactly.
    /// Recheck the Gram matrix so that squaring a tiny admitted scale
    /// defect cannot eventually return an unbounded "isometry".
    pub fn compose(self, rhs: Self) -> Result<Self, IsometryError> {
        let det = if self.det == rhs.det {
            Parity::Proper
        } else {
            Parity::Improper
        };
        Self::from_orthogonal(self.p.compose(rhs.p), self.point(rhs.t), det)
    }

    pub fn inverse(self) -> Result<Self, IsometryError> {
        let p = self.p.transpose();
        let t = if frob_core::planted!(crate::planted::CATALOG, "group-inverse") {
            self.t.scale(-1.)
        } else {
            p.apply(self.t).scale(-1.)
        };
        if !finite(t) {
            return Err(IsometryError::NonFinite);
        }
        Ok(Self {
            p,
            t,
            det: self.det,
        })
    }

    /// Extract the largest quaternion coordinate first. This remains
    /// conditioned at half turns, including the product of orthogonal mirrors.
    pub fn try_transform<A: Frame, B: Frame>(self) -> Result<Transform<A, B>, IsometryError> {
        if self.det != Parity::Proper {
            return Err(IsometryError::Improper);
        }
        let [a, b, c, d, e, f, g, h, i] = self.p.m;
        // Four times the quaternion outer product in (w,x,y,z) order.
        let qq = [
            [1. + a + e + i, h - f, c - g, d - b],
            [h - f, 1. + a - e - i, b + d, c + g],
            [c - g, b + d, 1. - a + e - i, f + h],
            [d - b, c + g, f + h, 1. - a - e + i],
        ];
        let mut k = 0;
        for j in 1..4 {
            if qq[j][j] > qq[k][k] {
                k = j;
            }
        }
        let denom = 2. * fs_math::det::sqrt(qq[k][k]);
        let [w, x, y, z] = qq[k].map(|v| v / denom);
        let r = So3::try_from_quat(Quat { w, x, y, z })?;
        Ok(Transform::new(Se3::from_parts(r, self.t)?))
    }

    /// The quaternion vector part is axial. This action preserves the
    /// input representative's sign, including the two covers of identity.
    #[must_use]
    pub fn quaternion(self, q: Quat) -> Quat {
        let v = self.axial(Vec3::new(q.x, q.y, q.z));
        Quat {
            w: q.w,
            x: v.x,
            y: v.y,
            z: v.z,
        }
    }

    /// Re-express both endpoints by S. S g S^-1 always has positive parity.
    pub fn conjugate<A: Frame, B: Frame>(
        self,
        g: Transform<A, B>,
    ) -> Result<Transform<A, B>, IsometryError> {
        let pose = g.raw();
        let r = So3::try_from_quat(self.quaternion(*pose.rotation().as_quat()))?;
        let t = self.point(pose.translation()) - r.matrix().apply(self.t);
        Ok(Transform::new(Se3::from_parts(r, t)?))
    }

    /// Rotational inertia about the corresponding point (no parallel-axis shift).
    #[must_use]
    pub fn rotational_inertia(self, inertia: Mat3) -> Mat3 {
        self.p.compose(inertia).compose(self.p.transpose())
    }

    /// Congruence by the full homogeneous action, including first moments.
    /// For a symmetric input evaluate each independent entry once, preserving
    /// symmetry down to the last bit. The homogeneous coordinate keeps mass.
    #[must_use]
    pub fn pseudo_inertia(self, j: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
        let [a, b, c, d, e, f, g, h, i] = self.p.m;
        let s = [
            [a, b, c, self.t.x],
            [d, e, f, self.t.y],
            [g, h, i, self.t.z],
            [0., 0., 0., 1.],
        ];
        let mut out = [[0.; 4]; 4];
        let symmetric = (0..4).all(|r| (0..r).all(|c| j[r][c] == j[c][r]));
        for r in 0..4 {
            let row: [f64; 4] = core::array::from_fn(|k| {
                let col = [j[0][k], j[1][k], j[2][k], j[3][k]];
                fs_math::eft::dot2(&s[r], &col)
            });
            for (c, axis) in s.iter().enumerate() {
                out[r][c] = if symmetric && c < r {
                    out[c][r]
                } else {
                    fs_math::eft::dot2(&row, axis)
                };
            }
        }
        out
    }

    /// Return the declared image axis and the coordinate bookkeeping for it.
    #[must_use]
    pub fn mirror_joint(self, axis: Vec3, convention: AxisConvention) -> MirroredJoint {
        let (axis, sign) = match convention {
            AxisConvention::Axial => (self.axial(axis), JointSign::Keep),
            AxisConvention::Prismatic => (self.polar(axis), JointSign::Keep),
            AxisConvention::PolarRevolute => {
                // CX-124 is independent of the axial vector mutation M4.
                let reverse = self.det == Parity::Improper
                    && !frob_core::planted!(crate::planted::CATALOG, "cx-124");
                (
                    self.polar(axis),
                    if reverse {
                        JointSign::Negate
                    } else {
                        JointSign::Keep
                    },
                )
            }
        };
        MirroredJoint { axis, sign }
    }

    /// Transform an entire screw, including its moment and pitch. Reversing
    /// the coordinate negates both parts, so the same motion is generated.
    #[must_use]
    pub fn mirror_screw(self, screw: Twist, convention: AxisConvention) -> (Twist, JointSign) {
        let sign = self.mirror_joint(screw.angular, convention).sign;
        (self.twist(screw).scale(f64::from(sign.sign())), sign)
    }
}

/// Convention used by the receiving design for its joint coordinate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AxisConvention {
    /// Revolute or helical axis written with the angular image.
    Axial,
    /// Revolute or helical axis written with the polar image.
    PolarRevolute,
    /// A translational degree of freedom.
    Prismatic,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirroredJoint {
    pub axis: Vec3,
    pub sign: JointSign,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointSign {
    Keep,
    Negate,
}

impl JointSign {
    #[must_use]
    pub const fn sign(self) -> i8 {
        match self {
            Self::Keep => 1,
            Self::Negate => -1,
        }
    }
    #[must_use]
    pub const fn fields_to_negate(self) -> &'static [&'static str] {
        match self {
            Self::Keep => &[],
            Self::Negate => &["coordinate", "limits", "encoder_sign", "gear_sign"],
        }
    }
    /// Same rule for coordinate, velocity, effort, encoder and gear signs.
    #[must_use]
    pub fn apply(self, value: f64) -> f64 {
        match self {
            Self::Keep => value,
            Self::Negate => -value,
        }
    }
    #[must_use]
    pub fn limits(self, [lower, upper]: [f64; 2]) -> [f64; 2] {
        match self {
            Self::Keep => [lower, upper],
            Self::Negate => [-upper, -lower],
        }
    }
}
