//! Constructive demonstration used only by the example and its tests.
//!
//! Production proof search belongs to frob-mission. This module is not exported
//! by frob-lemma: the library writer remains independent of candidate generation.

use std::fmt;

use frob_core::proof::Ratio;
use frob_lemma::bundle::stance::{LoadBox, StanceBundleInput, StanceContext, StanceVertex};

/// Ports are positioned at (+a,+b), (+a,-b), (-a,+b), (-a,-b), in that order.
#[derive(Debug, Clone)]
pub struct RectangularStanceInput {
    pub context: StanceContext,
    pub half_length_m: Ratio,
    pub half_width_m: Ratio,
    pub capacities_newton: [Ratio; 4],
    pub force_floors_newton: [Ratio; 4],
    pub weight_newton: Ratio,
    pub load_box: LoadBox,
}

/// Exhausting checked arithmetic is different from finding an empty feasible
/// interval. Neither outcome is an independently audited exclusion certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstructionError {
    InvalidInput {
        field: &'static str,
        detail: &'static str,
    },
    ArithmeticOverflow {
        operation: &'static str,
    },
    InfeasibleCorner {
        moment: Box<[Ratio; 2]>,
        minimum_t: Ratio,
        maximum_t: Ratio,
    },
}

impl fmt::Display for ConstructionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { field, detail } => write!(f, "invalid {field}: {detail}"),
            Self::ArithmeticOverflow { operation } => write!(
                f,
                "exact rational {operation} exceeds the constructor's integer range"
            ),
            Self::InfeasibleCorner {
                moment,
                minimum_t,
                maximum_t,
            } => write!(
                f,
                "load corner ({}, {}) requires f_pp >= {minimum_t} and f_pp <= {maximum_t}",
                moment[0], moment[1],
            ),
        }
    }
}

impl std::error::Error for ConstructionError {}

fn invalid(field: &'static str, detail: &'static str) -> ConstructionError {
    ConstructionError::InvalidInput { field, detail }
}

fn overflow(operation: &'static str) -> ConstructionError {
    ConstructionError::ArithmeticOverflow { operation }
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn signed(
    magnitude: u128,
    negative: bool,
    operation: &'static str,
) -> Result<i128, ConstructionError> {
    if negative && magnitude == (1_u128 << 127) {
        return Ok(i128::MIN);
    }
    let value = i128::try_from(magnitude).map_err(|_| overflow(operation))?;
    Ok(if negative { -value } else { value })
}

/// The core Ratio constructor represents denominator 2^127 via i128::MIN.
/// Reduce first, so signed-range handling never rounds or truncates a value.
fn from_parts(num: i128, den: u128, operation: &'static str) -> Result<Ratio, ConstructionError> {
    if den == 0 {
        return Err(invalid("arithmetic.divisor", "division by zero"));
    }
    if num == 0 {
        return Ok(Ratio::zero());
    }
    let divisor = gcd(num.unsigned_abs(), den);
    let num = signed(num.unsigned_abs() / divisor, num < 0, operation)?;
    let den = den / divisor;
    if den == (1_u128 << 127) {
        return Ratio::new(
            num.checked_neg().ok_or_else(|| overflow(operation))?,
            i128::MIN,
        )
        .map_err(|_| overflow(operation));
    }
    let den = i128::try_from(den).map_err(|_| overflow(operation))?;
    Ratio::new(num, den).map_err(|_| overflow(operation))
}

fn scaled_num(num: i128, scale: u128, operation: &'static str) -> Result<i128, ConstructionError> {
    let magnitude = num
        .unsigned_abs()
        .checked_mul(scale)
        .ok_or_else(|| overflow(operation))?;
    signed(magnitude, num < 0, operation)
}

fn add_or_sub(a: Ratio, b: Ratio, subtract: bool) -> Result<Ratio, ConstructionError> {
    let op = if subtract { "subtraction" } else { "addition" };
    let shared = gcd(a.denom(), b.denom());
    let left = scaled_num(a.numer(), b.denom() / shared, op)?;
    let right = scaled_num(b.numer(), a.denom() / shared, op)?;
    let num = if subtract {
        left.checked_sub(right)
    } else {
        left.checked_add(right)
    }
    .ok_or_else(|| overflow(op))?;
    if num == 0 {
        return Ok(Ratio::zero());
    }
    let cancel = gcd(num.unsigned_abs(), shared);
    let num = signed(num.unsigned_abs() / cancel, num < 0, op)?;
    let den = (a.denom() / shared)
        .checked_mul(b.denom() / cancel)
        .ok_or_else(|| overflow(op))?;
    from_parts(num, den, op)
}

fn add(a: Ratio, b: Ratio) -> Result<Ratio, ConstructionError> {
    add_or_sub(a, b, false)
}
fn sub(a: Ratio, b: Ratio) -> Result<Ratio, ConstructionError> {
    add_or_sub(a, b, true)
}

fn div(a: Ratio, b: Ratio) -> Result<Ratio, ConstructionError> {
    if b.is_zero() {
        return Err(invalid("arithmetic.divisor", "division by zero"));
    }
    if a.is_zero() {
        return Ok(Ratio::zero());
    }
    let op = "division";
    let numerator_cancel = gcd(a.numer().unsigned_abs(), b.numer().unsigned_abs());
    let denominator_cancel = gcd(a.denom(), b.denom());
    let magnitude = (a.numer().unsigned_abs() / numerator_cancel)
        .checked_mul(b.denom() / denominator_cancel)
        .ok_or_else(|| overflow(op))?;
    let den = (a.denom() / denominator_cancel)
        .checked_mul(b.numer().unsigned_abs() / numerator_cancel)
        .ok_or_else(|| overflow(op))?;
    let num = signed(magnitude, a.is_neg() != b.is_neg(), op)?;
    from_parts(num, den, op)
}

fn neg(value: Ratio) -> Result<Ratio, ConstructionError> {
    value.neg_exact().map_err(|_| overflow("negation"))
}

fn construct_vertex(
    input: &RectangularStanceInput,
    moment: [Ratio; 2],
) -> Result<StanceVertex, ConstructionError> {
    let two = Ratio::from_int(2);
    let sx = div(
        add(input.weight_newton, div(moment[0], input.half_length_m)?)?,
        two,
    )?;
    let sy = div(
        add(input.weight_newton, div(moment[1], input.half_width_m)?)?,
        two,
    )?;
    let base = sub(sub(input.weight_newton, sx)?, sy)?;
    let floor = input.force_floors_newton;
    let cap = input.capacities_newton;
    // f = [t, Sx-t, Sy-t, W-Sx-Sy+t]. Every floor and capacity contributes.
    let lower = [
        floor[0],
        sub(sx, cap[1])?,
        sub(sy, cap[2])?,
        sub(floor[3], base)?,
    ];
    let upper = [
        cap[0],
        sub(sx, floor[1])?,
        sub(sy, floor[2])?,
        sub(cap[3], base)?,
    ];
    let minimum_t = lower.into_iter().fold(lower[0], Ratio::max);
    let maximum_t = upper.into_iter().fold(upper[0], Ratio::min);
    if minimum_t > maximum_t {
        return Err(ConstructionError::InfeasibleCorner {
            moment: Box::new(moment),
            minimum_t,
            maximum_t,
        });
    }
    Ok(StanceVertex {
        first_moment: moment,
        support_torque: [moment[1], neg(moment[0])?, Ratio::zero()],
        forces_newton: vec![
            minimum_t,
            sub(sx, minimum_t)?,
            sub(sy, minimum_t)?,
            add(base, minimum_t)?,
        ],
    })
}

/// Derive the four allocations, choosing the lowest feasible f_pp at each corner.
/// Bilinear convex interpolation covers the whole load box for fixed coordinates
/// and force bounds. Arithmetic uses checked i128/u128 intermediates, and may
/// refuse a representable final result if an intermediate exceeds that range.
pub fn construct_rectangular_stance(
    input: &RectangularStanceInput,
) -> Result<StanceBundleInput, ConstructionError> {
    if input.context.ports.len() != 4 {
        return Err(invalid("ports", "four ordered ports required"));
    }
    if input.half_length_m <= Ratio::zero() || input.half_width_m <= Ratio::zero() {
        return Err(invalid(
            "geometry",
            "both half lengths must be strictly positive",
        ));
    }
    if input.weight_newton <= Ratio::zero() {
        return Err(invalid("weight_newton", "weight must be strictly positive"));
    }
    if input.load_box.px[0] >= input.load_box.px[1] || input.load_box.py[0] >= input.load_box.py[1]
    {
        return Err(invalid(
            "load_box",
            "both moment ranges must have positive width",
        ));
    }
    if input
        .force_floors_newton
        .iter()
        .zip(input.capacities_newton)
        .any(|(lo, hi)| lo.is_neg() || *lo > hi)
    {
        return Err(invalid(
            "force_bounds",
            "every port requires 0 <= floor <= capacity",
        ));
    }
    let [px0, px1] = input.load_box.px;
    let [py0, py1] = input.load_box.py;
    let a = input.half_length_m;
    let b = input.half_width_m;
    let minus_a = neg(a)?;
    let minus_b = neg(b)?;
    Ok(StanceBundleInput {
        context: input.context.clone(),
        coordinates_m: vec![[a, b], [a, minus_b], [minus_a, b], [minus_a, minus_b]],
        capacities_newton: input.capacities_newton.to_vec(),
        force_floors_newton: input.force_floors_newton.to_vec(),
        weight_newton: input.weight_newton,
        load_box: input.load_box.clone(),
        vertices: [
            construct_vertex(input, [px1, py1])?,
            construct_vertex(input, [px1, py0])?,
            construct_vertex(input, [px0, py1])?,
            construct_vertex(input, [px0, py0])?,
        ],
    })
}

#[cfg(test)]
mod arithmetic_tests {
    use super::*;

    #[test]
    fn checked_rationals_cancel_before_products_and_keep_signed_extremes() {
        let max = Ratio::from_int(i128::MAX);
        let min = Ratio::from_int(i128::MIN);
        assert_eq!(div(max, max).unwrap(), Ratio::one());
        assert_eq!(div(min, min).unwrap(), Ratio::one());
        assert_eq!(sub(min, min).unwrap(), Ratio::zero());
        assert_eq!(add(min, max).unwrap(), Ratio::from_int(-1));
        let tiny = Ratio::new(1, i128::MIN).unwrap();
        assert_eq!(
            add(tiny, tiny).unwrap(),
            Ratio::new(-1, 1_i128 << 126).unwrap()
        );
        assert_eq!(div(tiny, tiny).unwrap(), Ratio::one());
        assert_eq!(
            div(
                Ratio::new(i128::MAX, 2).unwrap(),
                Ratio::new(i128::MAX, 4).unwrap()
            )
            .unwrap(),
            Ratio::from_int(2)
        );
    }

    #[test]
    fn checked_rational_exhaustion_is_never_a_numeric_answer() {
        assert!(matches!(
            add(Ratio::from_int(i128::MAX), Ratio::one()),
            Err(ConstructionError::ArithmeticOverflow { .. })
        ));
        assert!(matches!(
            neg(Ratio::from_int(i128::MIN)),
            Err(ConstructionError::ArithmeticOverflow { .. })
        ));
        assert!(matches!(
            div(
                Ratio::from_int(i128::MAX),
                Ratio::new(1, i128::MAX).unwrap()
            ),
            Err(ConstructionError::ArithmeticOverflow { .. })
        ));
        assert!(matches!(
            div(Ratio::one(), Ratio::zero()),
            Err(ConstructionError::InvalidInput { .. })
        ));
    }
}
