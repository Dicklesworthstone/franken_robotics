//! Numerical proposals for the two linear cases in §33.18, row 13.
//! The polynomial is private to the airlock. The caller must independently
//! retain and check its own coefficients, including any tiny leading term.

use crate::bounds::Proposed;

/// Probe the residual of a constant lower-bound claim with no square terms.
pub struct LinearProbe {
    poly: fs_sos::Poly,
    intercept: f64,
}

impl LinearProbe {
    #[must_use]
    pub fn new(intercept: f64, slope: f64) -> Option<Self> {
        if !intercept.is_finite() || !slope.is_finite() {
            return None;
        }
        Some(Self {
            poly: fs_sos::Poly::new(vec![intercept, slope]),
            intercept,
        })
    }

    #[must_use]
    pub fn retained_linear_term(&self) -> bool {
        self.poly.degree() == 1
    }

    /// A refusal by the sibling remains a refusal, even for a zero residual.
    #[must_use]
    pub fn proposal(&self, radius: f64) -> Option<Proposed<f64>> {
        if !radius.is_finite() || radius <= 0. {
            return None;
        }
        fs_sos::SosCertificate {
            squares: Vec::new(),
            lower_bound: self.intercept,
        }
        .certified_bound_on(&self.poly, radius)
        .filter(|v| v.is_finite())
        .map(Proposed::new)
    }
}

#[cfg(test)]
mod probe_sos_bounds {
    use super::LinearProbe;

    #[test]
    fn trim_threshold_arithmetic() {
        let tiny = 2_f64.powi(-50);
        assert!(tiny < 1e-15 && 1e-15 < 2. * tiny);
        let probe = LinearProbe::new(1., -tiny).expect("finite polynomial");
        let returned = probe.proposal(2_f64.powi(28)).expect("first probe");
        let unwrapped = fs_sos::SosCertificate {
            squares: vec![],
            lower_bound: 1.,
        }
        .certified_bound_on(&fs_sos::Poly::new(vec![1., -tiny]), 2_f64.powi(28))
        .expect("upstream reference");
        assert_eq!(returned.inner().to_bits(), unwrapped.to_bits());
        assert_eq!(probe.retained_linear_term(), probe.poly.coeffs().len() == 2);
    }

    #[test]
    fn probe2_rounding_arithmetic() {
        let radius = 2_f64.powi(-55);
        assert_eq!(1. - radius / 2., 1.);
        assert_eq!(1_f64.next_down(), 1. - 2_f64.powi(-53));
        let probe = LinearProbe::new(1., -0.5).expect("finite polynomial");
        assert!(probe.retained_linear_term());
        let actual = probe.proposal(radius).expect("second probe");
        let raw = fs_sos::SosCertificate {
            squares: vec![],
            lower_bound: 1.,
        }
        .certified_bound_on(&fs_sos::Poly::new(vec![1., -0.5]), radius)
        .expect("upstream reference");
        assert_eq!(actual.inner().to_bits(), raw.to_bits());
        assert!(probe.proposal(0.).is_none());
        assert!(probe.proposal(f64::INFINITY).is_none());
        assert!(LinearProbe::new(f64::NAN, -0.5).is_none());
    }
}
