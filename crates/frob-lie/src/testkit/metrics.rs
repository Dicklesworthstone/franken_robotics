//! Scale-aware comparisons. One subnormal spacing is representable in
//! f64 even for binary32 inputs.

pub trait UlpScalar: Copy {
    fn value(self) -> f64;
    fn spacing(self) -> f64;
}

impl UlpScalar for f64 {
    fn value(self) -> f64 {
        self
    }
    fn spacing(self) -> f64 {
        let exponent = (self.abs().to_bits() >> 52) as u32;
        // Normal x with exponent E has ulp 2^(E-52). At the normal /
        // subnormal boundary this is the least positive subnormal.
        if exponent <= 52 {
            f64::from_bits(1_u64 << exponent.saturating_sub(1))
        } else {
            f64::from_bits(u64::from(exponent - 52) << 52)
        }
    }
}

impl UlpScalar for f32 {
    fn value(self) -> f64 {
        f64::from(self)
    }
    fn spacing(self) -> f64 {
        let exponent = (self.abs().to_bits() >> 23).max(1);
        f64::from_bits((u64::from(exponent) + 1023 - 127 - 23) << 52)
    }
}

pub fn ulp_dist<T: UlpScalar>(a: T, b: T, scale_floor: T) -> f64 {
    let (x, y, s) = (a.value(), b.value(), scale_floor.value());
    if !x.is_finite() || !y.is_finite() || !s.is_finite() || s < 0. {
        return f64::INFINITY;
    }
    let spacing = a.spacing().max(b.spacing()).max(scale_floor.spacing());
    let diff = (x - y).abs();
    if diff.is_finite() {
        diff / spacing
    } else {
        (x / spacing - y / spacing).abs()
    }
}

/// The single worst component. Keep both native bit patterns (low 32
/// bits for binary32). No heap allocation occurs for passing cases.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Residual {
    pub ulp: f64,
    pub component: usize,
    pub left: u64,
    pub right: u64,
}
impl Residual {
    pub fn scalar(a: f64, b: f64, floor: f64) -> Self {
        Self {
            ulp: ulp_dist(a, b, floor),
            component: 0,
            left: a.to_bits(),
            right: b.to_bits(),
        }
    }
    pub fn single(actual: f32, reference: f64, floor: f32) -> Self {
        let b = reference as f32;
        Self {
            ulp: ulp_dist(actual, b, floor),
            component: 0,
            left: u64::from(actual.to_bits()),
            right: u64::from(b.to_bits()),
        }
    }
    pub const fn exact(a: u64, b: u64) -> Self {
        Self {
            ulp: if a == b { 0. } else { 1. },
            component: 0,
            left: a,
            right: b,
        }
    }
    pub fn worst(self, rhs: Self) -> Self {
        if !self.ulp.is_finite() || (rhs.ulp.is_finite() && self.ulp >= rhs.ulp) {
            self
        } else {
            rhs
        }
    }
    pub fn components<const N: usize>(a: [f64; N], b: [f64; N], floor: f64) -> Self {
        assert!(N > 0, "an empty vector does not test a law");
        let mut worst = Self::scalar(a[0], b[0], floor);
        for i in 1..N {
            worst = worst.worst(Self {
                component: i,
                ..Self::scalar(a[i], b[i], floor)
            });
        }
        worst
    }
    pub fn vector<const N: usize>(a: [f64; N], b: [f64; N]) -> Self {
        let floor = a.iter().chain(&b).fold(0_f64, |acc, v| acc.max(v.abs()));
        Self::components(a, b, floor)
    }
}
