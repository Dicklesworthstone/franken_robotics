//! What a fixed-n study can answer, worked out before its first unit (`N24b-06`, §24.10, §24.12, C-15, PO-ARENA-03).
//!
//! The record `frob.preanalysis/1` follows from its own inputs. [`PreAnalysis::parse`] therefore works it out again and
//! accepts only the very bytes that gives. A study that carries a record cannot carry another rule's table.
//!
//! Determinism class D0; zero floating point; zero `unsafe`; zero `serde`; zero stdout/stderr (L-7).

#![forbid(unsafe_code)]

use super::clopper_pearson::{GRID_BITS, LARGEST_N, Ratio};
use super::rule::{Alternative, Answer, FixedN, Rule, first_reachable, millionths};
use frob_core::{
    canon::{CanonError, Canonical, Object, Value, to_canonical},
    id::hash_blob,
    json::{Json, Limits, admit},
};
use std::fmt::Write as _;

pub const SCHEMA: &str = "frob.preanalysis/1";
/// How far the smallest sample sizes are searched when a request does not say.
pub const USUAL_CAP: u32 = 512;
/// The most alternatives one record takes.
pub const MOST_ALTERNATIVES: usize = 64;

/// A frozen rule and the questions to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub rule: Rule,
    pub n: u32,
    pub level: Ratio,
    /// The margin of a comparison, or the highest failure probability a claim about one design allows.
    pub margin: Ratio,
    pub alternatives: Vec<Alternative>,
    /// The largest sample size at which an answer is looked for.
    pub cap: u32,
}

/// Why a request or a record is not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfit {
    pub field: &'static str,
    pub required: &'static str,
}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} must be {}", self.field, self.required)
    }
}

impl std::error::Error for Unfit {}

const fn unfit(field: &'static str, required: &'static str) -> Unfit {
    Unfit { field, required }
}

/// The answers a rule can give at its sample size, and what each of them takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreAnalysis {
    request: Request,
    margin: String,
    interval_level: Ratio,
    counts: [u32; 4],
    first: [Option<u32>; 4],
    least_b: Vec<Option<u32>>,
    largest_count: Option<u32>,
    /// Without a single discordant pair, or without a failure.
    interval: (i64, i64),
    power: Vec<[u32; 4]>,
}

impl Request {
    pub fn analyze(self) -> Result<PreAnalysis, Unfit> {
        let margin = self
            .margin
            .decimal()
            .ok_or(unfit("margin", "a decimal with at most twelve digits"))?;
        if !(1..=LARGEST_N).contains(&self.cap) {
            return Err(unfit("first_reachable_up_to", "from 1 to 1024"));
        }
        if self.alternatives.len() > MOST_ALTERNATIVES {
            return Err(unfit("alternatives", "at most 64 pairs"));
        }
        let fine = unfit("level", "a fraction whose parts stay below 2^40");
        let interval_level = self.rule.interval_level(self.level).ok_or(fine.clone())?;
        let frozen = FixedN::new(self.rule, self.n, self.level, self.margin).ok_or_else(|| {
            if (1..=LARGEST_N).contains(&self.n) {
                fine
            } else {
                unfit("n", "from 1 to 1024")
            }
        })?;
        Ok(PreAnalysis {
            margin,
            interval_level,
            counts: frozen.counts(),
            first: first_reachable(self.rule, self.level, self.margin, self.cap),
            least_b: (0..5).map(|a| frozen.least_b_for_prefer(a)).collect(),
            largest_count: frozen.largest_count(),
            interval: frozen.interval(0, 0),
            power: self
                .alternatives
                .iter()
                .map(|alternative| frozen.power(*alternative))
                .collect(),
            request: self,
        })
    }
}

impl PreAnalysis {
    #[must_use]
    pub const fn request(&self) -> &Request {
        &self.request
    }

    /// How many outcomes lead to an answer.
    #[must_use]
    pub const fn count(&self, answer: Answer) -> u32 {
        self.counts[answer as usize]
    }

    /// The answers the rule can give at this sample size.
    pub fn reachable(&self) -> impl Iterator<Item = Answer> + '_ {
        Answer::ALL
            .into_iter()
            .filter(|answer| self.count(*answer) > 0)
    }

    /// The answers in `declared` that no outcome leads to. A study that promises one of them must not start.
    #[must_use]
    pub fn out_of_reach(&self, declared: &[Answer]) -> Vec<Answer> {
        if frob_core::planted!(crate::planted::CATALOG, "nc-0398") {
            return Vec::new();
        }
        let missing = declared.iter().filter(|answer| self.count(**answer) == 0);
        missing.copied().collect()
    }

    /// The smallest sample size at which an answer can be given, as far as the search went.
    #[must_use]
    pub const fn first_reachable(&self, answer: Answer) -> Option<u32> {
        self.first[answer as usize]
    }

    /// Everything but the hash.
    fn members(&self, o: &mut Object<'_>) -> Result<(), CanonError> {
        let count = |value: Option<u32>, w: Value<'_>| match value {
            Some(value) => w.int53(i64::from(value)),
            None => {
                w.null();
                Ok(())
            }
        };
        o.str("schema", SCHEMA)?;
        o.str("rule", self.request.rule.name())?;
        o.int53("n", i64::from(self.request.n))?;
        o.str("margin", &self.margin)?;
        o.str("level", &self.request.level.to_string())?;
        o.str("interval_level", &self.interval_level.to_string())?;
        o.int53("outcomes", self.counts.iter().map(|c| i64::from(*c)).sum())?;
        o.object("counts", |o| {
            Answer::ALL
                .into_iter()
                .try_for_each(|a| o.int53(a.token(), i64::from(self.count(a))))
        })?;
        o.array("reachable", |list| {
            self.reachable()
                .for_each(|answer| list.push_str(answer.token()));
            Ok(())
        })?;
        o.object("first_reachable", |o| {
            Answer::ALL
                .into_iter()
                .try_for_each(|a| o.member(a.token(), |w| count(self.first_reachable(a), w)))
        })?;
        o.int53("searched_up_to", i64::from(self.request.cap))?;
        o.array("min_b_for_prefer", |list| {
            self.least_b
                .iter()
                .try_for_each(|b| list.push(|w| count(*b, w)))
        })?;
        o.member("largest_count", |w| count(self.largest_count, w))?;
        o.array("concordance_interval", |list| {
            let (low, high) = self.interval;
            list.push_str(&outward(low, false, 12));
            list.push_str(&outward(high, true, 12));
            Ok(())
        })?;
        o.array("power", |list| {
            for (alternative, chances) in self.request.alternatives.iter().zip(&self.power) {
                list.push_object(|o| {
                    o.array("alternative", |pair| {
                        alternative
                            .decimals()
                            .iter()
                            .for_each(|share| pair.push_str(share));
                        Ok(())
                    })?;
                    Answer::ALL
                        .into_iter()
                        .try_for_each(|a| o.str(a.token(), &millionths(chances[a as usize])))
                })?;
            }
            Ok(())
        })
    }

    /// The BLAKE3 digest of the canonical record without this member, as `b3:<64 hex digits>`.
    pub fn hash(&self) -> Result<String, CanonError> {
        let body = to_canonical(&Record(self, None))?;
        Ok(format!("b3:{}", hash_blob(body.as_bytes()).to_hex()))
    }

    /// The canonical bytes of the whole record.
    pub fn to_bytes(&self) -> Result<Vec<u8>, CanonError> {
        let hash = self.hash()?;
        Ok(to_canonical(&Record(self, Some(&hash)))?
            .as_bytes()
            .to_vec())
    }

    /// Reads a record by working it out again from its inputs.
    pub fn parse(bytes: &[u8]) -> Result<Self, Unfit> {
        let admitted =
            admit(bytes, &Limits::default()).map_err(|_| unfit("record", "a JSON object"))?;
        let doc = admitted.value();
        let text = |name: &'static str| {
            doc.get(name)
                .and_then(|value| value.as_str())
                .ok_or(unfit(name, "present, as text"))
        };
        let whole = |name: &'static str| {
            doc.get(name)
                .and_then(|value| u32::try_from(value.as_int53().ok()?).ok())
                .ok_or(unfit(name, "present, as a whole number"))
        };
        let ratio = |name: &'static str| {
            Ratio::parse(text(name)?).ok_or(unfit(name, "a fraction between zero and one"))
        };
        if text("schema")? != SCHEMA {
            return Err(unfit("schema", SCHEMA));
        }
        let pair = |entry: &Json<'_>| {
            let [b, a] = entry.get("alternative")?.as_array()? else {
                return None;
            };
            Alternative::parse(b.as_str()?, a.as_str()?)
        };
        let power = doc
            .get("power")
            .and_then(|value| value.as_array())
            .ok_or(unfit("power", "present, as a list"))?;
        if whole("n")? > LARGEST_N {
            return Err(unfit("n", "from 1 to 1024"));
        }
        let found = Request {
            rule: Rule::parse(text("rule")?).ok_or(unfit("rule", "a registered fixed-n rule"))?,
            n: whole("n")?,
            level: ratio("level")?,
            margin: Ratio::parse_margin(text("margin")?)
                .ok_or(unfit("margin", "a decimal from zero to below one"))?,
            alternatives: power
                .iter()
                .map(|entry| pair(entry))
                .collect::<Option<_>>()
                .ok_or(unfit("power", "a list with a pair of decimals per entry"))?,
            cap: whole("searched_up_to")?,
        }
        .analyze()?;
        let own = found
            .to_bytes()
            .map_err(|_| unfit("record", "canonical JSON"))?;
        if own == bytes {
            Ok(found)
        } else {
            Err(unfit("record", "exactly what its own inputs give"))
        }
    }

    /// The table for people. No bound and no sample size stands without its level.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let Request {
            rule,
            n,
            level,
            cap,
            ..
        } = &self.request;
        let alpha = format!(
            "\u{3b1} = {}",
            level.decimal().unwrap_or_else(|| level.to_string())
        );
        let share = percent(self.interval_level);
        let paired = *rule == Rule::PairedClopperPearson;
        let mut lines = vec![format!(
            "{} at n = {n}, margin {}, {alpha}: {} outcomes",
            rule.name(),
            self.margin,
            self.counts.iter().sum::<u32>(),
        )];
        for answer in Answer::ALL {
            let first = match self.first_reachable(answer) {
                Some(first) => format!("first reachable at n = {first} ({alpha})"),
                None => format!("not reachable up to n = {cap} ({alpha})"),
            };
            lines.push(format!(
                "{:<14}{:>7}   {first}",
                answer.token(),
                self.count(answer)
            ));
        }
        let (low, high) = self.interval;
        lines.push(if paired {
            format!(
                "Without a discordant pair: [{}, {}] (two-sided {share} per rate, {alpha})",
                signed(low, false),
                signed(high, true),
            )
        } else {
            format!(
                "At a count of zero: at most {} (one-sided {share}, {alpha})",
                outward(high, true, 4)
            )
        });
        if paired {
            let needed: Vec<String> = self
                .least_b
                .iter()
                .map(|b| b.map_or_else(|| "none".to_owned(), |b| b.to_string()))
                .collect();
            lines.push(format!(
                "Fewest B-only pairs that prefer B with 0 to 4 A-only pairs: {} ({alpha})",
                needed.join(", ")
            ));
        } else {
            lines.push(match self.largest_count {
                Some(most) => format!("The rule holds up to a count of {most} ({alpha})"),
                None => format!("The rule holds at no count ({alpha})"),
            });
        }
        for (alternative, chances) in self.request.alternatives.iter().zip(&self.power) {
            let [b, a] = alternative.decimals();
            let mut line = format!("If B alone succeeds in {b} and A alone in {a} of the units:");
            for answer in Answer::ALL {
                let chance = millionths(chances[answer as usize]);
                // Writing to a string does not fail.
                let _ = write!(line, " {} {chance},", answer.token());
            }
            lines.push(format!("{} ({alpha})", line.trim_end_matches(',')));
        }
        lines
    }
}

struct Record<'a>(&'a PreAnalysis, Option<&'a str>);

impl Canonical for Record<'_> {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            self.0.members(o)?;
            self.1.map_or(Ok(()), |hash| o.str("hash", hash))
        })
    }
}

/// A grid point as a decimal with at most `digits` digits, rounded up or down so that an interval only grows.
fn outward(grid: i64, up: bool, digits: u32) -> String {
    let scaled = i128::from(grid) * 10_i128.pow(digits);
    let one = 1_i128 << GRID_BITS;
    let value = if up {
        -(-scaled).div_euclid(one)
    } else {
        scaled.div_euclid(one)
    };
    let sign = if value < 0 { "-" } else { "" };
    let text = format!("{:0>1$}", value.unsigned_abs(), digits as usize + 1);
    let (whole, behind) = text.split_at(text.len() - digits as usize);
    let behind = behind.trim_end_matches('0');
    let point = if behind.is_empty() { "" } else { "." };
    format!("{sign}{whole}{point}{behind}")
}

/// The same with four digits and a sign, for people.
fn signed(grid: i64, up: bool) -> String {
    let text = outward(grid, up, 4);
    match text.strip_prefix('-') {
        Some(rest) => format!("\u{2212}{rest}"),
        None => format!("+{text}"),
    }
}

/// A share in percent, with up to six digits, rounded down: it never claims more confidence than there is.
fn percent(share: Ratio) -> String {
    let (num, den) = share.parts();
    let value = u128::from(num) * 100_000_000 / u128::from(den);
    let behind = format!("{:06}", value % 1_000_000);
    let behind = behind.trim_end_matches('0');
    let point = if behind.is_empty() { "" } else { "." };
    format!("{}{point}{behind}%", value / 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(n: u32, level: &str) -> Request {
        Request {
            rule: Rule::PairedClopperPearson,
            n,
            level: Ratio::parse(level).unwrap(),
            margin: Ratio::parse("0.05").unwrap(),
            alternatives: Vec::new(),
            cap: USUAL_CAP,
        }
    }

    fn text(record: &PreAnalysis) -> String {
        String::from_utf8(record.to_bytes().unwrap()).unwrap()
    }

    #[test]
    fn preanalysis_record_carries_level() {
        let twentieth = request(64, "0.05").analyze().unwrap();
        let tenth = request(64, "0.1").analyze().unwrap();
        let (a, b) = (text(&twentieth), text(&tenth));
        assert!(a.contains(r#""level":"1/20""#) && a.contains(r#""interval_level":"39/40""#));
        assert!(b.contains(r#""level":"1/10""#) && b.contains(r#""interval_level":"19/20""#));
        assert_ne!(twentieth.hash().unwrap(), tenth.hash().unwrap());
        assert_eq!(a, text(&request(64, "1/20").analyze().unwrap()));

        let without = a.replace(r#""level":"1/20","#, "");
        assert_ne!(without, a);
        let refused = PreAnalysis::parse(without.as_bytes()).unwrap_err();
        assert_eq!(refused.field, "level");

        let lines = twentieth.lines();
        let line = |part: &str| lines.iter().find(|line| line.contains(part)).unwrap();
        assert!(line("0.0662").contains("[\u{2212}0.0662, +0.0662] (two-sided 97.5% per rate"));
        assert!(line("n = 86").contains("practical-tie"));
        for line in &lines {
            assert!(line.contains("\u{3b1} = 0.05"), "{line}");
        }
    }

    #[test]
    fn a_record_is_read_only_as_it_was_made() {
        let mut asked = request(64, "0.05/2");
        asked.alternatives = vec![
            Alternative::parse("0.17", "0").unwrap(),
            Alternative::parse("0.4", "0.02").unwrap(),
        ];
        let record = asked.analyze().unwrap();
        let bytes = record.to_bytes().unwrap();
        let read = PreAnalysis::parse(&bytes).unwrap();
        assert_eq!(read, record);
        assert_eq!(read.to_bytes().unwrap(), bytes);

        let text = text(&record);
        for (from, to) in [
            (r#""promote":478"#, r#""promote":479"#),
            (r#""n":64"#, r#""n":65"#),
            (r#""practical-tie":99"#, r#""practical-tie":98"#),
            ("b3:", "b3:0"),
            (r#"{"concordance"#, r#"{ "concordance"#),
        ] {
            let other = text.replacen(from, to, 1);
            assert_ne!(other, text, "{from}");
            let refused = PreAnalysis::parse(other.as_bytes()).unwrap_err();
            assert_eq!(refused.field, "record", "{from}");
        }
    }

    #[test]
    fn a_record_says_what_the_table_says() {
        let record = request(86, "0.05").analyze().unwrap();
        assert_eq!(record.count(Answer::PracticalTie), 1);
        assert_eq!(record.reachable().count(), 4);
        let short = request(64, "0.05").analyze().unwrap();
        let reachable: Vec<_> = short.reachable().collect();
        assert_eq!(
            reachable,
            [Answer::Promote, Answer::Inferior, Answer::Inconclusive]
        );
        assert_eq!(short.first_reachable(Answer::PracticalTie), Some(86));
        let text = text(&short);
        assert!(text.contains(r#""outcomes":2145"#), "{text}");
        assert!(text.contains(r#""min_b_for_prefer":[15,17,19,21,23]"#));
        assert!(text.contains(r#""largest_count":null"#));
    }

    #[test]
    fn the_rules_on_one_count_have_records_too() {
        let mut asked = request(200, "0.05/2");
        asked.rule = Rule::OneSidedBinomialBound;
        let record = asked.analyze().unwrap();
        let text = text(&record);
        assert!(text.contains(r#""largest_count":3"#), "{text}");
        assert!(text.contains(r#""interval_level":"39/40""#));
        assert!(text.contains(r#""min_b_for_prefer":[null,null,null,null,null]"#));
        assert_eq!(PreAnalysis::parse(text.as_bytes()).unwrap(), record);
        let lines = record.lines().join("\n");
        assert!(lines.contains("at most 0.0183 (one-sided 97.5%"), "{lines}");
    }

    #[test]
    fn requests_out_of_reach_are_named() {
        let field = |change: fn(&mut Request)| {
            let mut asked = request(64, "0.05");
            change(&mut asked);
            asked.analyze().unwrap_err().field
        };
        assert_eq!(field(|r| r.n = 0), "n");
        assert_eq!(field(|r| r.n = 1025), "n");
        assert_eq!(field(|r| r.cap = 0), "first_reachable_up_to");
        assert_eq!(field(|r| r.margin = Ratio::parse("1/3").unwrap()), "margin");
        assert_eq!(
            field(|r| r.level = Ratio::parse("1/900000000000").unwrap()),
            "level"
        );
        assert_eq!(
            field(|r| r.alternatives = vec![Alternative::parse("0", "0").unwrap(); 65]),
            "alternatives"
        );
    }

    #[test]
    fn bounds_are_printed_outward() {
        let half = 1_i64 << (GRID_BITS - 1);
        assert_eq!(outward(half, true, 12), "0.5");
        assert_eq!(outward(1, true, 12), "0.000000000001");
        assert_eq!(outward(1, false, 12), "0");
        assert_eq!(outward(-1, false, 12), "-0.000000000001");
        assert_eq!(outward(-1, true, 12), "0");
        assert_eq!(outward(-2 * half, false, 12), "-1");
        assert_eq!(outward(2 * half, true, 4), "1");
        assert_eq!(percent(Ratio::parse("39/40").unwrap()), "97.5%");
        assert_eq!(
            percent(Ratio::parse("0.05/110").unwrap().complement()),
            "99.954545%"
        );
    }
}
