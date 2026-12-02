// INV-ARENA-01: no reward term may enter a Verdict constructor (compile-fail, E0308).
use frob_spec::verdict::{Verdict, VerdictKind};

struct RewardTerm {
    _scalar_return: f64,
}

fn main() {
    let reward = RewardTerm {
        _scalar_return: 42.0,
    };
    let _v = Verdict::from_trace(VerdictKind::Pass, reward);
}
