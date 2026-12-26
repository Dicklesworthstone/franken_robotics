//! The two enumerations of the fixed-n rules against each other (`N24b-06`, PO-ARENA-03): the one behind
//! `frob eval preanalyze` in exact integers, the other in double precision from the incomplete beta function.

#[allow(dead_code)] // Its main program has no caller here.
#[path = "../examples/preanalysis_reference.rs"]
mod reference;

use frob_arena::study::{
    clopper_pearson::{GRID, Ratio, lower, upper},
    rule::{FixedN, Rule},
};
use reference::{DISCORDANCE, ONE_COUNT, PAIRED, counts, number, uppers};

fn ratio(text: &str) -> Ratio {
    Ratio::parse(text).unwrap()
}

#[test]
fn both_enumerations_agree_on_every_count() {
    for (rule, n, level, margin) in [
        (PAIRED, 64, "0.05", "0.05"),
        (PAIRED, 85, "0.05", "0.05"),
        (PAIRED, 86, "0.05", "0.05"),
        (PAIRED, 128, "0.05", "0.05"),
        (PAIRED, 256, "0.05", "0.05"),
        (PAIRED, 71, "0.1", "0.05"),
        (PAIRED, 72, "0.1", "0.05"),
        (PAIRED, 64, "0.05/2", "0.05"),
        (PAIRED, 178, "0.05/110", "0.05"),
        (PAIRED, 328, "0.05/250500", "0.05"),
        (PAIRED, 40, "0.3", "0.35"),
        (DISCORDANCE, 64, "0.05", "0.05"),
        (DISCORDANCE, 300, "0.01", "0.2"),
        (ONE_COUNT, 200, "0.05/2", "0.05"),
        (ONE_COUNT, 1_024, "0.05", "0.5"),
    ] {
        let exact = FixedN::new(Rule::parse(rule).unwrap(), n, ratio(level), ratio(margin));
        let second = counts(
            rule,
            n as usize,
            number(margin).unwrap(),
            number(level).unwrap(),
        );
        assert_eq!(
            exact.unwrap().counts(),
            second.unwrap(),
            "{rule}, n = {n}, level {level}, margin {margin}"
        );
    }
}

/// The exact interval is rounded outward by at most one part in 2^48. The second one errs by a few parts in 10^13, so that is
/// how closely the first can be seen to contain it.
#[test]
fn every_interval_contains_the_one_of_the_second_enumeration() {
    let blur = 1e-11;
    let shown = |grid: u64| grid as f64 / GRID as f64;
    for n in [1, 2, 7, 64, 86, 256, 1_024] {
        for tail in ["1/80", "1/40", "0.05/4", "0.05/1002000", "0.5"] {
            let second = uppers(n as usize, number(tail).unwrap());
            for k in 0..=n {
                let above = second[k as usize];
                let below = 1.0 - second[(n - k) as usize];
                let (l, u) = (
                    shown(lower(n, k, ratio(tail))),
                    shown(upper(n, k, ratio(tail))),
                );
                assert!(
                    l <= below + blur && above <= u + blur,
                    "{k} of {n}, tail {tail}: [{l}, {u}] and [{below}, {above}]"
                );
                assert!(
                    below - l <= blur && u - above <= blur,
                    "{k} of {n}, tail {tail}: [{l}, {u}] is wider than [{below}, {above}]"
                );
            }
        }
    }
}

#[test]
fn numbers_of_the_reference_are_plain() {
    assert_eq!(number("0.05/2"), Some(0.025));
    assert_eq!(number("1/20"), Some(0.05));
    assert_eq!(number("0"), Some(0.0));
    for wrong in ["", "1", "-0.1", "1e-3", "inf", "NaN", "1/0", "0.1/x"] {
        assert_eq!(number(wrong), None, "{wrong}");
    }
}
