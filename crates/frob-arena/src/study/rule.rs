//! The three fixed-n decision rules and everything their finite outcome sets say in advance (`N24b-06`, §24.10, C-15).
//!
//! A rule is frozen at a sample size, a level and a margin. Each outcome is a pair of counts: `a` pairs in which only the
//! baseline succeeds and `b` pairs in which only the candidate does. The two rules that look at one count read `a + b`.
//!
//! Determinism class D0; zero floating point; zero `unsafe`; zero `serde`; zero stdout/stderr (L-7).

#![forbid(unsafe_code)]

use super::clopper_pearson::{
    GRID, GRID_BITS, LARGEST_N, Low, Ratio, lower, upper, upper_is_above,
};
use frob_core::canon::Int;
use std::cmp::Ordering;

/// What a rule can answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Answer {
    /// The candidate is better by more than the margin, or the claim about one design holds.
    Promote,
    Inferior,
    PracticalTie,
    Inconclusive,
}

impl Answer {
    pub const ALL: [Self; 4] = [
        Self::Promote,
        Self::Inferior,
        Self::PracticalTie,
        Self::Inconclusive,
    ];

    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Promote => "promote",
            Self::Inferior => "inferior",
            Self::PracticalTie => "practical-tie",
            Self::Inconclusive => "inconclusive",
        }
    }

    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|answer| answer.token() == token)
    }
}

/// A registered fixed-n rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    /// Two exact intervals, one for each way a pair can disagree, and their difference against the margin.
    PairedClopperPearson,
    /// The share of disagreeing pairs bounds the difference: a tie when its upper bound is within the margin.
    PairedTotalDiscordance,
    /// One design: the claim that its failure probability is at most the margin.
    OneSidedBinomialBound,
}

impl Rule {
    pub const ALL: [Self; 3] = [
        Self::PairedClopperPearson,
        Self::PairedTotalDiscordance,
        Self::OneSidedBinomialBound,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::PairedClopperPearson => "paired-clopper-pearson/1",
            Self::PairedTotalDiscordance => "paired-total-discordance/1",
            Self::OneSidedBinomialBound => "one-sided-binomial-bound/1",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|rule| rule.name() == name)
    }

    /// The probability a single endpoint may err with at this level.
    fn tail(self, level: Ratio) -> Option<Ratio> {
        match self {
            // Half the level for each of the two intervals, half of that for each of its ends.
            Self::PairedClopperPearson => {
                level.split(if frob_core::planted!(crate::planted::CATALOG, "nc-2912") {
                    2
                } else {
                    4
                })
            }
            Self::PairedTotalDiscordance | Self::OneSidedBinomialBound => Some(level),
        }
    }

    /// The confidence of one printed interval or bound.
    #[must_use]
    pub fn interval_level(self, level: Ratio) -> Option<Ratio> {
        match self {
            Self::PairedClopperPearson => Some(level.split(2)?.complement()),
            Self::PairedTotalDiscordance | Self::OneSidedBinomialBound => Some(level.complement()),
        }
    }

    /// The answer a rule on one count gives when its bound is within the margin.
    const fn holds(self) -> Answer {
        match self {
            Self::OneSidedBinomialBound => Answer::Promote,
            Self::PairedClopperPearson | Self::PairedTotalDiscordance => Answer::PracticalTie,
        }
    }
}

/// The chances of an outcome in one unit, in millionths: only the candidate succeeds, only the baseline does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Alternative {
    b_only: u32,
    a_only: u32,
}

const MILLION: u32 = 1_000_000;

impl Alternative {
    /// Two decimals with at most six digits each and a sum of at most one.
    #[must_use]
    pub fn parse(b_only: &str, a_only: &str) -> Option<Self> {
        let read = |text: &str| -> Option<u32> {
            let (whole, behind) = match text.split_once('.') {
                Some((_, "")) => return None,
                Some(parts) => parts,
                None => (text, ""),
            };
            let plain = matches!(whole, "0" | "1")
                && behind.len() <= 6
                && behind.bytes().all(|b| b.is_ascii_digit());
            plain.then(|| format!("{whole}{behind:0<6}").parse().ok())?
        };
        let out = Self {
            b_only: read(b_only)?,
            a_only: read(a_only)?,
        };
        (out.b_only + out.a_only <= MILLION).then_some(out)
    }

    /// The two chances as shortest decimals, in the order [`Self::parse`] takes them.
    #[must_use]
    pub fn decimals(self) -> [String; 2] {
        [self.b_only, self.a_only].map(millionths)
    }
}

/// A number of millionths up to one as its shortest decimal.
#[must_use]
pub fn millionths(value: u32) -> String {
    if value.is_multiple_of(MILLION) {
        return (value / MILLION).to_string();
    }
    let digits = format!("{:06}", value % MILLION);
    format!("{}.{}", value / MILLION, digits.trim_end_matches('0'))
}

/// A rule frozen at its sample size, level and margin, with every endpoint it will ever compare.
#[derive(Debug, Clone)]
pub struct FixedN {
    rule: Rule,
    n: u32,
    margin: Ratio,
    /// The upper endpoint of each count from 0 to n.
    upper: Vec<u64>,
}

impl FixedN {
    /// None when `n` is zero or above [`LARGEST_N`], or the level is too fine to be split.
    #[must_use]
    pub fn new(rule: Rule, n: u32, level: Ratio, margin: Ratio) -> Option<Self> {
        let tail = rule.tail(level)?;
        (1..=LARGEST_N).contains(&n).then(|| Self {
            rule,
            n,
            margin,
            upper: (0..=n).map(|k| upper(n, k, tail)).collect(),
        })
    }

    /// The upper endpoint for a count, on the grid.
    ///
    /// # Panics
    /// When `count` exceeds the sample size.
    #[must_use]
    pub fn bound(&self, count: u32) -> u64 {
        self.upper[count as usize]
    }

    /// The interval of the difference for a pair of counts, on the grid; for a rule on one count, from zero to its bound.
    ///
    /// # Panics
    /// When the counts exceed the sample size.
    #[must_use]
    pub fn interval(&self, a: u32, b: u32) -> (i64, i64) {
        if self.rule != Rule::PairedClopperPearson {
            return (0, self.bound(a + b) as i64);
        }
        let low = |k: u32| (GRID - self.bound(self.n - k)) as i64;
        let high = |k: u32| self.bound(k) as i64;
        (low(b) - high(a), high(b) - low(a))
    }

    /// The answer to a pair of counts. A hard limit that only the candidate violates is judged by the study, not here.
    ///
    /// # Panics
    /// When the counts exceed the sample size.
    #[must_use]
    pub fn decide(&self, a: u32, b: u32) -> Answer {
        let (low, high) = self.interval(a, b);
        let within = |end: i64| self.margin.compare_grid(end) != Ordering::Greater;
        if self.rule != Rule::PairedClopperPearson {
            return if within(high) {
                self.rule.holds()
            } else {
                Answer::Inconclusive
            };
        }
        if !within(low) {
            Answer::Promote
        } else if !within(-high) {
            Answer::Inferior
        } else if within(high) && within(-low) {
            Answer::PracticalTie
        } else {
            Answer::Inconclusive
        }
    }

    /// Every outcome once.
    fn outcomes(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let widest = match self.rule {
            Rule::PairedClopperPearson => self.n,
            _ => 0,
        };
        (0..=widest).flat_map(|a| (0..=self.n - a).map(move |b| (a, b)))
    }

    /// How many outcomes lead to each answer, in the order of [`Answer::ALL`].
    #[must_use]
    pub fn counts(&self) -> [u32; 4] {
        let mut counts = [0; 4];
        for (a, b) in self.outcomes() {
            counts[self.decide(a, b) as usize] += 1;
        }
        counts
    }

    /// The fewest candidate-only pairs that make the paired rule prefer the candidate, for `a` baseline-only pairs.
    #[must_use]
    pub fn least_b_for_prefer(&self, a: u32) -> Option<u32> {
        let room = self.n.checked_sub(a)?;
        (self.rule == Rule::PairedClopperPearson)
            .then(|| (0..=room).find(|b| self.decide(a, *b) == Answer::Promote))?
    }

    /// The largest count at which a rule on one count still holds.
    #[must_use]
    pub fn largest_count(&self) -> Option<u32> {
        (self.rule != Rule::PairedClopperPearson)
            .then(|| (0..=self.n).rfind(|count| self.decide(0, *count) != Answer::Inconclusive))?
    }

    /// The answer the study will give however its `remaining` units turn out, or none while that is open. `same` units
    /// agreed. None too when the counts do not add up to the sample size.
    #[must_use]
    pub fn curtail(&self, a: u32, b: u32, same: u32, remaining: u32) -> Option<Answer> {
        let sum = [a, b, same, remaining]
            .into_iter()
            .try_fold(0_u32, u32::checked_add)?;
        if sum != self.n {
            return None;
        }
        let answer = self.decide(a, b);
        (0..=remaining)
            .all(|more_a| {
                (0..=remaining - more_a).all(|more_b| self.decide(a + more_a, b + more_b) == answer)
            })
            .then_some(answer)
    }

    /// The chance of each answer under an alternative, in millionths, halves to the even one.
    #[must_use]
    pub fn power(&self, alternative: Alternative) -> [u32; 4] {
        // A rule on one count sees only the sum.
        let (x, y) = match self.rule {
            Rule::PairedClopperPearson => (alternative.b_only, alternative.a_only),
            _ => (alternative.b_only + alternative.a_only, 0),
        };
        let chances = [x, y, MILLION - x - y];
        // P(a, b) = n! * (x^b / b!) * (y^a / a!) * (z^c / c!), each factor from the one before it.
        let factors = chances.map(|chance| {
            let mut row = vec![Some(Low::of(1))];
            for i in 1..=self.n {
                let before = row[i as usize - 1].filter(|_| chance > 0);
                row.push(before.map(|value| {
                    value
                        .times(Low::of(u64::from(chance)))
                        .over(u64::from(i) * u64::from(MILLION))
                }));
            }
            row
        });
        let mut sums = [None::<Low>; 4];
        for (a, b) in self.outcomes() {
            let [bs, as_, cs] = &factors;
            let term = (|| {
                Some(
                    bs[b as usize]?
                        .times(as_[a as usize]?)
                        .times(cs[(self.n - a - b) as usize]?),
                )
            })();
            if let Some(term) = term {
                let sum = &mut sums[self.decide(a, b) as usize];
                *sum = Some(sum.map_or(term, |sum| sum.plus(term)));
            }
        }
        let scale = Low::factorial(self.n).times(Low::of(u64::from(MILLION)));
        // Two steps for each factor, one for each term of a sum and for each factor of n!, and a few products.
        let steps = self.n * self.n + 8 * self.n + 16;
        Answer::ALL.map(|answer| {
            let Some(sum) = sums[answer as usize] else {
                return 0;
            };
            let low = sum.times(scale);
            let (down, up) = (low.nearest(), low.raised(steps).nearest());
            if down == up {
                down as u32
            } else {
                self.power_exactly(chances, answer)
            }
        })
    }

    /// The same chance in big integers: `sum of n!/(a! b! c!) x^b y^a z^c` over `10^(6 n)`.
    fn power_exactly(&self, chances: [u32; 3], answer: Answer) -> u32 {
        let int = |value: u32| Int::from_u64(u64::from(value));
        let powers = chances.map(|chance| {
            let mut row = vec![Int::one()];
            for i in 0..self.n as usize {
                row.push(&row[i] * &int(chance));
            }
            row
        });
        let binomials = |n: u32| {
            let mut row = vec![Int::one()];
            for k in 0..n {
                let next = (&row[k as usize] * &int(n - k)).div_rem(&int(k + 1));
                row.extend(next.map(|(quotient, _)| quotient));
            }
            row
        };
        let first = binomials(self.n);
        let mut sum = Int::from_u64(0);
        let mut row: (u32, Vec<Int>) = (0, first.clone());
        for (a, b) in self.outcomes() {
            if self.decide(a, b) != answer {
                continue;
            }
            if row.0 != a {
                row = (a, binomials(self.n - a));
            }
            let ways = &first[a as usize] * &row.1[b as usize];
            let chance = &(&powers[0][b as usize] * &powers[1][a as usize])
                * &powers[2][(self.n - a - b) as usize];
            sum = &sum + &(&ways * &chance);
        }
        let whole = (0..self.n).fold(Int::one(), |product, _| &product * &int(MILLION));
        let Some((quotient, rest)) = (&sum * &int(MILLION)).div_rem(&whole) else {
            return 0;
        };
        let quotient = quotient.magnitude_u64().unwrap_or(0);
        let up = match rest.times_pow2(1).cmp(&whole) {
            Ordering::Greater => true,
            Ordering::Equal => quotient & 1 == 1,
            Ordering::Less => false,
        };
        (quotient + u64::from(up)) as u32
    }
}

/// The smallest sample size up to `cap` at which each answer can be given at all, in the order of [`Answer::ALL`].
#[must_use]
pub fn first_reachable(rule: Rule, level: Ratio, margin: Ratio, cap: u32) -> [Option<u32>; 4] {
    let cap = cap.min(LARGEST_N);
    let Some(tail) = rule.tail(level) else {
        return [None; 4];
    };
    let within = |grid: i64| margin.compare_grid(grid) != Ordering::Greater;
    // One unit that speaks for the candidate (or fails) settles nothing: its interval reaches from below zero to one.
    let inconclusive = (cap >= 1).then_some(1);
    if rule != Rule::PairedClopperPearson {
        let holds = (1..=cap).find(|n| within(upper(*n, 0, tail) as i64));
        let mut out = [None, None, None, inconclusive];
        out[rule.holds() as usize] = holds;
        return out;
    }
    // The strongest outcome is unanimous: L(n) - U(0), and U(0) is 1 - L(n).
    let decided = (1..=cap).find(|n| !within(2 * lower(*n, *n, tail) as i64 - GRID as i64));
    // If (a, b) is a tie, so is the pair with the smaller count twice: its interval lies inside. So a tie is reachable
    // exactly when some U(k) - L(k) with 2k <= n is within the margin.
    let tie = (1..=cap).find(|&n| {
        (0..=n / 2).any(|k| {
            // L(k) is at most k / n. When U(k) lies more than the margin above that, no endpoint needs working out.
            let (num, den) = margin.parts();
            let reach =
                (u128::from(k) * u128::from(den) + u128::from(num) * u128::from(n)) << GRID_BITS;
            let beside = reach.div_ceil(u128::from(n) * u128::from(den)) as u64;
            if beside < GRID && upper_is_above(n, k, beside, tail) {
                return false;
            }
            within((upper(n, k, tail) - lower(n, k, tail)) as i64)
        })
    });
    [decided, decided, tie, inconclusive]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ratio(text: &str) -> Ratio {
        Ratio::parse(text).unwrap()
    }

    fn paired(n: u32, level: &str) -> FixedN {
        FixedN::new(Rule::PairedClopperPearson, n, ratio(level), ratio("0.05")).unwrap()
    }

    fn near(grid: u64, expected: f64) {
        let value = grid as f64 / GRID as f64;
        assert!(
            (value - expected).abs() <= 1e-6,
            "{value} is not {expected}"
        );
    }

    #[test]
    fn rule_enumeration_counts() {
        for (n, counts) in [
            (64, [521, 521, 0, 1_103]),
            (86, [1_031, 1_031, 1, 1_765]),
            (128, [2_517, 2_517, 4, 3_347]),
            (256, [11_384, 11_384, 39, 10_346]),
        ] {
            let found = paired(n, "0.05").counts();
            assert_eq!(found, counts, "{n}");
            assert_eq!(found.iter().sum::<u32>(), (n + 1) * (n + 2) / 2);
        }
    }

    #[test]
    fn rule_min_b_for_prefer_at_64() {
        let rule = paired(64, "0.05");
        let least = [0, 1, 2, 3, 4].map(|a| rule.least_b_for_prefer(a));
        assert_eq!(least, [15, 17, 19, 21, 23].map(Some));
        assert_eq!(rule.decide(0, 14), Answer::Inconclusive);
        assert_eq!(rule.least_b_for_prefer(64), None);
        assert_eq!(rule.least_b_for_prefer(65), None);
    }

    fn first_tie(level: &str) -> Option<u32> {
        let rule = Rule::PairedClopperPearson;
        first_reachable(rule, ratio(level), ratio("0.05"), 512)[2]
    }

    #[test]
    fn rule_tie_first_reachable() {
        assert_eq!(first_tie("0.05"), Some(86));
        assert_eq!(paired(85, "0.05").counts()[2], 0);
        assert_eq!(paired(86, "0.05").decide(0, 0), Answer::PracticalTie);
        assert!((0.9_f64.powi(86) - 0.000_116_106).abs() < 1e-9);
        let short = first_reachable(Rule::PairedClopperPearson, ratio("0.05"), ratio("0.05"), 85);
        assert_eq!(short[2], None);
    }

    #[test]
    fn rule_level_dependence() {
        assert_eq!(first_tie("0.05/2"), Some(99));
        assert_eq!(first_tie("0.05/110"), Some(178));
        assert_eq!(first_tie("0.05/250500"), Some(328));
        assert_eq!(paired(64, "0.05/2").counts(), [478, 478, 0, 1_189]);
    }

    #[test]
    fn rule_level_tenth() {
        near(paired(64, "0.1").bound(0), 0.056_009);
        assert_eq!(paired(71, "0.1").counts(), [721, 721, 0, 1_186]);
        assert_eq!(paired(72, "0.1").counts(), [740, 740, 1, 1_220]);
        assert_eq!(first_tie("0.1"), Some(72));
    }

    /// A margin of zero asks which design is better at all. No interval is a single point, so there is no tie.
    #[test]
    fn a_margin_of_zero_asks_for_any_difference() {
        let (level, margin) = (ratio("0.05"), Ratio::parse_margin("0").unwrap());
        let paired = Rule::PairedClopperPearson;
        let rule = FixedN::new(paired, 64, level, margin).unwrap();
        assert_eq!(rule.counts(), [601, 601, 0, 943]);
        let least = [0, 1, 2, 3, 4].map(|a| rule.least_b_for_prefer(a));
        assert_eq!(least, [10, 13, 15, 17, 19].map(Some));
        assert_eq!(
            first_reachable(paired, level, margin, 256),
            [Some(7), Some(7), None, Some(1)]
        );
    }

    /// The shortcuts of the search against the enumeration of every outcome, sample size by sample size.
    #[test]
    fn the_first_sample_size_is_the_one_the_enumeration_finds() {
        for (level, margin) in [("0.05", "0.2"), ("0.1", "0.1"), ("0.3", "0.35")] {
            for rule in Rule::ALL {
                let (level, margin) = (ratio(level), ratio(margin));
                let mut expected = [None; 4];
                for n in 1..=45 {
                    let counts = FixedN::new(rule, n, level, margin).unwrap().counts();
                    for (first, count) in expected.iter_mut().zip(counts) {
                        if count > 0 && first.is_none() {
                            *first = Some(n);
                        }
                    }
                }
                assert_eq!(
                    first_reachable(rule, level, margin, 45),
                    expected,
                    "{rule:?}"
                );
            }
        }
    }

    #[test]
    fn symmetry_of_rule() {
        let rule = paired(64, "0.05");
        for (a, b) in rule.outcomes() {
            let mirrored = match rule.decide(b, a) {
                Answer::Promote => Answer::Inferior,
                Answer::Inferior => Answer::Promote,
                same => same,
            };
            assert_eq!(rule.decide(a, b), mirrored, "{a}, {b}");
        }
    }

    fn chance(rule: &FixedN, b_only: &str, a_only: &str, answer: Answer) -> f64 {
        let alternative = Alternative::parse(b_only, a_only).unwrap();
        f64::from(rule.power(alternative)[answer as usize]) / 1e6
    }

    #[test]
    fn rule_power_table() {
        use Answer::{PracticalTie as Tie, Promote};
        let at = [64, 128, 256].map(|n| paired(n, "0.05"));
        for (rule, b, a, answer, expected) in [
            (&at[0], "0.17", "0", Promote, 0.1165),
            (&at[0], "0.25", "0.02", Promote, 0.4061),
            (&at[0], "0.40", "0.02", Promote, 0.9624),
            (&at[1], "0.17", "0", Promote, 0.7753),
            (&at[1], "0.25", "0.02", Promote, 0.9060),
            (&at[2], "0.17", "0", Promote, 0.9975),
            (&at[1], "0.02", "0.02", Tie, 0.0720),
            (&at[2], "0.02", "0.02", Tie, 0.4267),
        ] {
            let found = chance(rule, b, a, answer);
            assert!((found - expected).abs() <= 5e-5, "{b}, {a}: {found}");
        }
        assert_eq!(chance(&at[0], "0.02", "0.02", Tie), 0.0);
        assert_eq!(chance(&at[0], "0", "0", Tie), 0.0);
        assert_eq!(chance(&at[1], "0", "0", Tie), 1.0);
        assert!(chance(&at[1], "0.40", "0.02", Promote) > 0.999);
        assert!(chance(&at[2], "0.25", "0.02", Promote) > 0.999);
    }

    #[test]
    fn the_quick_power_is_the_exact_one() {
        for (n, b, a) in [
            (1, "0.5", "0.25"),
            (2, "0.0005", "0.001"),
            (17, "0.3", "0.299999"),
            (64, "0.17", "0"),
            (64, "0.000001", "0.999999"),
        ] {
            let rule =
                FixedN::new(Rule::PairedClopperPearson, n, ratio("0.3"), ratio("0.2")).unwrap();
            let alternative = Alternative::parse(b, a).unwrap();
            let (x, y) = (alternative.b_only, alternative.a_only);
            let chances = [x, y, MILLION - x - y];
            assert_eq!(
                rule.power(alternative),
                Answer::ALL.map(|answer| rule.power_exactly(chances, answer)),
                "{n}: {b}, {a}"
            );
        }
    }

    #[test]
    fn alternatives_are_plain_decimals_that_leave_room() {
        let both = Alternative::parse("0.40", "0.02").unwrap();
        assert_eq!(both.decimals(), ["0.4", "0.02"]);
        assert_eq!(Alternative::parse("1", "0").unwrap().decimals(), ["1", "0"]);
        for (b, a) in [
            ("0.6", "0.5"),
            ("1.1", "0"),
            ("-0.1", "0"),
            ("0.1234567", "0"),
            ("", "0"),
            ("0.", "0"),
            ("2", "0"),
            ("0.1e1", "0"),
        ] {
            assert_eq!(Alternative::parse(b, a), None, "{b}, {a}");
        }
    }

    #[test]
    fn equivalence_rule_zero_of_64() {
        let rule = Rule::PairedTotalDiscordance;
        let frozen = FixedN::new(rule, 64, ratio("0.05"), ratio("0.05")).unwrap();
        near(frozen.bound(0), 0.045_730);
        assert_eq!(frozen.decide(0, 0), Answer::PracticalTie);
        assert_eq!(frozen.counts(), [0, 0, 1, 64]);
        assert_eq!(frozen.largest_count(), Some(0));
        assert_eq!(frozen.least_b_for_prefer(0), None);
        // Which arm the discordant pairs speak for makes no difference.
        assert_eq!(frozen.interval(2, 1), frozen.interval(0, 3));
    }

    #[test]
    fn absolute_rule_200_units() {
        let rule = Rule::OneSidedBinomialBound;
        let frozen = FixedN::new(rule, 200, ratio("0.05/2"), ratio("0.05")).unwrap();
        near(frozen.bound(0), 0.018_275);
        near(frozen.bound(3), 0.043_208);
        near(frozen.bound(4), 0.050_414);
        assert_eq!(frozen.largest_count(), Some(3));
        assert_eq!(frozen.counts(), [4, 0, 0, 197]);
        assert_eq!(frozen.decide(0, 3), Answer::Promote);
    }

    #[test]
    fn curtailment_only_when_unanimous() {
        let rule = paired(64, "0.05");
        assert_eq!(rule.curtail(0, 15, 29, 20), None);
        assert_eq!(rule.curtail(0, 40, 22, 2), Some(Answer::Promote));
        assert_eq!(rule.curtail(40, 0, 22, 2), Some(Answer::Inferior));
        assert_eq!(rule.curtail(0, 14, 50, 0), Some(Answer::Inconclusive));
        assert_eq!(rule.curtail(0, 40, 22, 3), None, "65 units are not 64");
        assert_eq!(rule.curtail(u32::MAX, 1, 0, 0), None);
    }

    #[test]
    fn curtailment_tie_region_not_monotone() {
        let rule = paired(256, "0.05");
        assert_eq!(rule.decide(5, 6), Answer::PracticalTie);
        for (a, b) in [(0, 6), (0, 11)] {
            assert_eq!(rule.decide(a, b), Answer::Inconclusive, "{a}, {b}");
        }
        assert_eq!(rule.curtail(0, 6, 245, 5), None);
    }

    #[test]
    fn a_rule_refuses_sample_sizes_it_cannot_work_out() {
        for n in [0, LARGEST_N + 1] {
            for rule in Rule::ALL {
                assert!(FixedN::new(rule, n, ratio("0.05"), ratio("0.05")).is_none());
            }
        }
        assert_eq!(Rule::parse("paired-clopper-pearson/2"), None);
        assert_eq!(Answer::parse("tie"), None);
        for answer in Answer::ALL {
            assert_eq!(Answer::parse(answer.token()), Some(answer));
        }
    }
}
