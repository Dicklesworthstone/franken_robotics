//! Exclusion refutation witnesses and counterexample guards (`N25a-01`, `N25a-09`, `RCB-07E`).
//!
//! Composes directly with `crate::exact::search_exact_farkas_1d` so only verified exact
//! rational Farkas duals certify `CellStatus::Excluded`; solver failures remain `Unresolved`
//! (`INV-AUGUR-06`).

use crate::exact::{ExactFarkasWitness, FarkasSearchOutcome, search_exact_farkas_1d};
use crate::kernel::CellStatus;
use crate::lower::static_lp::LoweredLinear1D;

/// Reason a solver exclusion claim is refused rather than accepted (`INV-AUGUR-06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefutationGuard {
    NumericalFailureRemainsUnresolved,
    TimeoutRemainsUnresolved,
}

/// Outcome of attempting to refute (exclude) a cell via exact-rational Farkas dual search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellRefutationOutcome {
    ExcludedByExactFarkas(ExactFarkasWitness),
    CertifiedFeasible,
    RemainsUnresolved {
        guard: RefutationGuard,
        status: CellStatus,
    },
}

/// Attempt to certify cell exclusion via exact-rational Farkas dual search (`INV-AUGUR-06`).
#[must_use]
pub fn try_refute_linear_cell(
    sys: &LoweredLinear1D,
    max_evaluations: usize,
) -> CellRefutationOutcome {
    match search_exact_farkas_1d(&sys.a_col, &sys.b, max_evaluations) {
        FarkasSearchOutcome::Refuted(w) => CellRefutationOutcome::ExcludedByExactFarkas(w),
        FarkasSearchOutcome::Feasible(_) => CellRefutationOutcome::CertifiedFeasible,
        FarkasSearchOutcome::UnknownBudgetExhausted { .. } => {
            CellRefutationOutcome::RemainsUnresolved {
                guard: RefutationGuard::TimeoutRemainsUnresolved,
                status: CellStatus::Unresolved,
            }
        }
    }
}
