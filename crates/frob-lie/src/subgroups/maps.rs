//! One host map for every joint class. Preparation preserves the declared
//! generator order and excludes the extra directions created by closure.

use super::{
    Budget, ClassifyError, HerveClass, Q, ScrewBasis, classification, closure, host_budget,
};
use crate::{LieError, LieGroup, Se3, Se3Ops, So2, Twist, Vec3, cay_step, frames::compose_pose};
use frob_core::exact::{Error as Arithmetic, Int};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Coordinate {
    Revolute(So2),
    Scalar(f64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum MapError {
    Exact(ClassifyError),
    Arity { expected: usize, actual: usize },
    CoordinateKind { index: usize, revolute: bool },
    Unrepresentable { index: usize, component: usize },
    NonFinite { index: usize },
    Lie(LieError),
}

#[derive(Clone, Copy, Debug)]
enum Parameter {
    Revolute { winding: u128 },
    Scalar,
}

#[derive(Clone, Debug)]
pub struct JointMap {
    factors: Vec<(Twist, Parameter)>,
}

// Round n/d directly, without first rounding a large numerator and
// denominator to infinity. The input already passed the host bit cap.
// Reject overflow and nonzero values that would be rounded away entirely.
fn binary64(q: &Q) -> Option<f64> {
    if let Ok(x) = q.to_f64_exact() {
        return Some(x);
    }
    let n = q.numerator().abs();
    let d = q.denominator();
    let mut e = n.bit_len() as i32 - d.bit_len() as i32;
    let lower = if e >= 0 {
        n < d.times_pow2(e as usize)
    } else {
        n.times_pow2((-e) as usize) < *d
    };
    if lower {
        e -= 1;
    }
    if !(-1075..=1023).contains(&e) {
        return None;
    }
    let e = e.max(-1022);
    let shift = 52 - e;
    let (a, b) = if shift >= 0 {
        (n.times_pow2(shift as usize), d.clone())
    } else {
        (n, d.times_pow2((-shift) as usize))
    };
    let (integral, remainder) = a.div_rem(&b)?;
    let mut m = integral.magnitude_u64()?;
    let half = remainder.times_pow2(1).cmp(&b);
    if half == Ordering::Greater || (half == Ordering::Equal && m & 1 != 0) {
        m += 1;
    }
    // m includes the leading bit when normal. Addition also handles a
    // rounding carry across a binade, including the subnormal boundary.
    let bits = (((e + 1022) as u64) << 52) + m;
    let sign = u64::from(q.numerator().is_negative()) << 63;
    let value = f64::from_bits(sign | bits);
    (value.is_finite() && value != 0.).then_some(value)
}

/// Fractional part of |ω| to 128 binary places. An encoder turn advances
/// the physical axis by |ω| turns, which need not be rational. Compute
/// floor(sqrt(floor(2^256 · ω²))) once by descending integer Newton steps.
/// The square root of a truncated positive radicand has the same floor.
/// The phase truncation after any signed 64-bit count is below 2^-65 turns.
fn winding(norm_sq: &Q) -> Result<u128, Arithmetic> {
    if norm_sq == &Q::from(1) {
        return Ok(0);
    }
    let (radicand, _) = norm_sq
        .numerator()
        .times_pow2(256)
        .div_rem(norm_sq.denominator())
        .ok_or(Arithmetic::DivisionByZero)?;
    let mut root = Int::one().times_pow2(radicand.bit_len().div_ceil(2));
    while !root.is_zero() {
        let (quotient, _) = radicand.div_rem(&root).ok_or(Arithmetic::DivisionByZero)?;
        let next = (&root + &quotient).trunc_pow2(1);
        if next >= root {
            break;
        }
        root = next;
    }
    Ok(root
        .magnitude_limbs()
        .iter()
        .take(4)
        .rev()
        .fold(0_u128, |acc, &limb| (acc << 32) | u128::from(limb)))
}

fn parameter(s: &super::Screw, budget: &mut Budget) -> Result<Parameter, ClassifyError> {
    Ok(
        if classification::factor(s, budget)? == HerveClass::Rotation {
            let w = &s[..3];
            Parameter::Revolute {
                winding: winding(&closure::dot(w, w, budget)?)?,
            }
        } else {
            Parameter::Scalar
        },
    )
}

impl JointMap {
    pub(super) fn prepare(basis: &ScrewBasis) -> Result<Self, MapError> {
        let mut factors = Vec::with_capacity(basis.screws.len());
        let mut budget = host_budget();
        for (index, s) in basis.screws.iter().enumerate() {
            let kind = parameter(s, &mut budget).map_err(MapError::Exact)?;
            let mut data = [0.; 6];
            for (component, (x, q)) in data.iter_mut().zip(s).enumerate() {
                *x = binary64(q).ok_or(MapError::Unrepresentable { index, component })?;
            }
            let [a, b, c, x, y, z] = data;
            factors.push((Twist::new(Vec3::new(a, b, c), Vec3::new(x, y, z)), kind));
        }
        Ok(Self { factors })
    }

    pub fn generators(&self) -> impl ExactSizeIterator<Item = Twist> + '_ {
        self.factors.iter().map(|&(xi, _)| xi)
    }

    fn arity(&self, actual: usize) -> Result<(), MapError> {
        let expected = self.factors.len();
        if actual != expected {
            return Err(MapError::Arity { expected, actual });
        }
        Ok(())
    }

    /// Lift declared scalar coordinates into the appropriate representation.
    /// A revolute encoder retains its turns. A helical encoder is linear in
    /// the angle because each turn adds a physical translation.
    pub fn coordinates(&self, values: &[f64]) -> Result<Vec<Coordinate>, MapError> {
        self.arity(values.len())?;
        values
            .iter()
            .zip(&self.factors)
            .enumerate()
            .map(|(index, (&x, (_, p)))| {
                if !x.is_finite() {
                    return Err(MapError::NonFinite { index });
                }
                match p {
                    Parameter::Revolute { .. } => So2::from_angle(x)
                        .map(Coordinate::Revolute)
                        .map_err(|error| MapError::Lie(error.in_factor(index))),
                    Parameter::Scalar => Ok(Coordinate::Scalar(x)),
                }
            })
            .collect()
    }

    fn factor(&self, index: usize, coordinate: Coordinate) -> Result<Se3, MapError> {
        let (xi, p) = self.factors[index];
        let x = match (p, coordinate) {
            (Parameter::Scalar, Coordinate::Scalar(x)) => x,
            (Parameter::Revolute { winding }, Coordinate::Revolute(angle)) => {
                let w = xi.angular;
                let rate = w.x.hypot(w.y).hypot(w.z);
                if !rate.is_finite() {
                    return Err(MapError::NonFinite { index });
                }
                if angle.turns() == 0 {
                    angle.principal_angle_rad()
                } else if rate < 2_f64.powi(-64) {
                    // No winding at this scale even for i64::MIN turns.
                    angle.lifted_angle()
                } else {
                    // Reduce modulo one turn *before* conversion to f64.
                    // Two's complement selects the signed nearest residue
                    // and handles negative counters without negating MIN.
                    let phase = winding.wrapping_mul(angle.turns() as u128) as i128;
                    let turns = phase as f64 * 2_f64.powi(-128);
                    angle.principal_angle_rad() + (std::f64::consts::TAU * turns) / rate
                }
            }
            _ => {
                return Err(MapError::CoordinateKind {
                    index,
                    revolute: matches!(p, Parameter::Revolute { .. }),
                });
            }
        };
        if !x.is_finite() {
            return Err(MapError::NonFinite { index });
        }
        <Se3 as LieGroup>::exp(xi.scale(x)).map_err(|error| MapError::Lie(error.in_factor(index)))
    }

    /// Ordered product of exponentials in the joint frame.
    pub fn joint_transform(&self, q: &[Coordinate]) -> Result<Se3, MapError> {
        self.arity(q.len())?;
        let mut g = Se3::identity();
        for (index, &coordinate) in q.iter().enumerate() {
            g = compose_pose(g, self.factor(index, coordinate)?)
                .map_err(|error| MapError::Lie(error.in_factor(index)))?;
        }
        Ok(g)
    }

    /// Body-frame Jacobian. Before visiting k, the accumulated transform
    /// is the inverse of the suffix strictly following k.
    pub fn motion_subspace(&self, q: &[Coordinate]) -> Result<Vec<Twist>, MapError> {
        self.arity(q.len())?;
        let mut inverse = Se3::identity();
        let mut result = Vec::with_capacity(q.len());
        for (index, &coordinate) in q.iter().enumerate().rev() {
            let factor = self.factor(index, coordinate)?;
            let column = inverse.adjoint_twist(self.factors[index].0);
            if !column.to_array().iter().all(|x| x.is_finite()) {
                return Err(MapError::NonFinite { index });
            }
            result.push(column);
            if index > 0 {
                let invert = <Se3 as LieGroup>::inverse(factor)
                    .map_err(|error| MapError::Lie(error.in_factor(index)))?;
                inverse = compose_pose(inverse, invert)
                    .map_err(|error| MapError::Lie(error.in_factor(index)))?;
            }
        }
        result.reverse();
        Ok(result)
    }

    /// One ordered, bounded Cayley step per declared screw.
    pub fn joint_step(&self, rates: &[f64], seconds: f64) -> Result<Se3, MapError> {
        self.arity(rates.len())?;
        if !seconds.is_finite() || seconds < 0. {
            return Err(MapError::Lie(LieError::InvalidStep {
                step_seconds: seconds,
            }));
        }
        let mut g = Se3::identity();
        for (index, (&rate, (xi, _))) in rates.iter().zip(&self.factors).enumerate() {
            if !rate.is_finite() {
                return Err(MapError::NonFinite { index });
            }
            g = cay_step(g, xi.scale(rate), seconds)
                .map_err(|error| MapError::Lie(error.in_factor(index)))?;
        }
        Ok(g)
    }
}
