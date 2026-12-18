//! Static linear and conic program lowering ([S], `N25a-01`, `N25a-06`, `RCB-07E`).

use frob_core::proof::Ratio;

/// Classification of a lowered static mathematical program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticProgramForm {
    Linear,
    SecondOrderCone,
}

/// Lowered 1D linear system `a_col[i] * x <= b[i]` ready for exact-rational Farkas refutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoweredLinear1D {
    pub form: StaticProgramForm,
    pub a_col: Vec<Ratio>,
    pub b: Vec<Ratio>,
}

/// Lower a 1D static torque-margin requirement `avail_push >= required_push` into an exact-rational
/// linear inequality system `a_i * x <= b_i` for Farkas refutation (`D0`).
#[must_use]
pub fn lower_threshold_push_lp(
    avail_tread_push_n: Ratio,
    required_push_n: Ratio,
) -> LoweredLinear1D {
    // Variable x = delivered horizontal push:
    //   1 * x <= avail_tread_push_n
    //  -1 * x <= -required_push_n
    // System is infeasible iff avail_tread_push_n < required_push_n, with exact Farkas dual y = [1, 1]!
    let req_den = i128::try_from(required_push_n.denom()).unwrap_or(1).max(1);
    let neg_req =
        Ratio::new(-required_push_n.numer(), req_den).unwrap_or_else(|_| Ratio::from_int(0));
    LoweredLinear1D {
        form: StaticProgramForm::Linear,
        a_col: vec![Ratio::from_int(1), Ratio::from_int(-1)],
        b: vec![avail_tread_push_n, neg_req],
    }
}
