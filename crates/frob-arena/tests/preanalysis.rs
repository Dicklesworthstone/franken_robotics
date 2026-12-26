//! What the controls of `N24b-06` break: the endpoints of an interval, the level of its tails, the kind of interval, and
//! the check of what a study promises.

use frob_arena::runner::issue_tested_preanalysis_claim;
use frob_arena::study::{
    clopper_pearson::{GRID, GRID_BITS, Ratio, lower, upper},
    preanalysis::{PreAnalysis, Request, USUAL_CAP},
    rule::{Answer, FixedN, Rule},
};
use frob_core::canon::Int;
use frob_core::evidence::{DetClass, EvidenceClass, RealityScope, TierMeet};
use frob_core::id::hash_blob;

fn ratio(text: &str) -> Ratio {
    Ratio::parse(text).unwrap()
}

/// Whether P(X >= k) exceeds `tail` for X ~ Binomial(n, j / 2^48), summed term by term from Pascal's triangle.
fn above(n: u32, k: u32, j: u64, tail: Ratio) -> bool {
    let mut row = vec![Int::one()];
    for _ in 0..n {
        let mut next = vec![Int::one()];
        next.extend(row.windows(2).map(|pair| &pair[0] + &pair[1]));
        next.push(Int::one());
        row = next;
    }
    let power = |base: u64, exponent: u32| {
        (0..exponent).fold(Int::one(), |product, _| &product * &Int::from_u64(base))
    };
    let sum = (k..=n).fold(Int::from_u64(0), |sum, i| {
        let chance = &power(j, i) * &power(GRID - j, n - i);
        &sum + &(&row[i as usize] * &chance)
    });
    let (num, den) = tail.parts();
    &sum * &Int::from_u64(den) > Int::from_u64(num).times_pow2((GRID_BITS * n) as usize)
}

#[test]
fn every_endpoint_lies_outside_the_exact_interval() {
    for (n, k) in [(1, 0), (1, 1), (5, 2), (20, 19), (30, 7), (64, 1), (64, 15)] {
        for tail in ["1/80", "1/160", "0.05/440", "0.4"].map(ratio) {
            // P(X <= k | u) = P(Y >= n - k | 1 - u).
            let low = k == 0 || !above(n, k, lower(n, k, tail), tail);
            let high = k == n || !above(n, n - k, GRID - upper(n, k, tail), tail);
            assert!(
                low && high,
                "N24b-06 an endpoint lies inside the exact interval"
            );
        }
    }
}

fn pairs_64() -> FixedN {
    let rule = Rule::PairedClopperPearson;
    FixedN::new(rule, 64, ratio("0.05"), ratio("0.05")).unwrap()
}

#[test]
fn the_outcomes_of_64_pairs_are_the_known_ones() {
    assert!(
        pairs_64().counts() == [521, 521, 0, 1_103],
        "N24b-06 the outcomes of 64 pairs lead to other answers"
    );
}

#[test]
fn no_outcome_of_64_pairs_is_a_tie() {
    let rule = pairs_64();
    assert!(
        (0..=64).all(|a| (0..=64 - a).all(|b| rule.decide(a, b) != Answer::PracticalTie)),
        "N24b-06 an outcome of 64 pairs is a tie"
    );
}

fn worked_out(n: u32) -> PreAnalysis {
    let request = Request {
        rule: Rule::PairedClopperPearson,
        n,
        level: ratio("0.05"),
        margin: ratio("0.05"),
        alternatives: Vec::new(),
        cap: USUAL_CAP,
    };
    request.analyze().unwrap()
}

/// The claim covers the exact bytes of the record, and nothing about a robot. A record whose numbers were changed does
/// not read back, so it never gets this far.
#[test]
fn a_worked_out_record_is_tested_and_a_changed_one_is_none() {
    let record = worked_out(64);
    let bytes = record.to_bytes().unwrap();
    let claim = issue_tested_preanalysis_claim(&record).unwrap();
    assert_eq!(claim.class(), EvidenceClass::Tested);
    assert_eq!(claim.tier(), &TierMeet::Static);
    assert_eq!(claim.determinism(), DetClass::D0Exact);
    assert_eq!(claim.reality(), &RealityScope::NoClaim);
    assert_eq!(claim.weakest().digest, hash_blob(&bytes));
    let changed = String::from_utf8(bytes).unwrap().replacen("521", "522", 1);
    assert!(PreAnalysis::parse(changed.as_bytes()).is_err());
}

#[test]
fn a_tie_is_not_promised_to_64_pairs() {
    let missing = |n: u32| worked_out(n).out_of_reach(&Answer::ALL);
    assert!(missing(86).is_empty());
    assert!(
        missing(64) == [Answer::PracticalTie],
        "N24b-06 a tie is promised to 64 pairs"
    );
}
