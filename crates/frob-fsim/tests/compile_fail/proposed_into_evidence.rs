use frob_fsim::bounds::{CheckedLowerBound, Proposed};

fn unchecked(proposal: Proposed<f64>) -> CheckedLowerBound {
    proposal.into()
}

fn main() {}
