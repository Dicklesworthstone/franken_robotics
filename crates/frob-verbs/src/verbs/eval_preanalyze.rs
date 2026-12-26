//! `frob eval preanalyze`: what a fixed-n study can answer, worked out before its first unit (`N24b-06`, GATE-ARENA-05).
//!
//! The answer is the record `frob.preanalysis/1` unchanged, so the hash in it is the one a study plan cites. The cadence of
//! a training run (`N23b-34`) and a ten-fold plan (`N39b-34`) are modes of their own.
#![allow(clippy::result_large_err)]

#[cfg(test)]
#[path = "eval_preanalyze_tests.rs"]
mod tests;

use std::sync::Arc;

use frob_arena::runner::issue_tested_preanalysis_claim;
use frob_arena::study::{
    clopper_pearson::{GRID_BITS, LARGEST_N, Ratio},
    preanalysis::{PreAnalysis, Request, SCHEMA, Unfit},
    rule::{Alternative, Answer, FixedN, Rule},
};
use frob_core::refusal::Repair;

use crate::dispatch::in_process::FnHandler;
use crate::dispatch::{DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};
use crate::operator::argument_fields;

const VERB: &str = "eval.preanalyze";
const FRACTION: &str =
    "a number between zero and one, as a decimal or a fraction, such as 0.05, 1/20 or 0.05/2";

pub(super) fn register(table: &mut HandlerTable) {
    table.register("eval.preanalyze", Arc::new(FnHandler(preanalyze)));
}

fn text(s: impl ToString) -> Tree {
    Tree::Str(s.to_string())
}

fn num(n: impl ToString) -> Tree {
    Tree::Num(n.to_string())
}

fn object<const N: usize>(entries: [(&str, Tree); N]) -> Tree {
    Tree::Obj(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn tokens(answers: impl IntoIterator<Item = Answer>) -> Tree {
    Tree::Arr(answers.into_iter().map(|a| text(a.token())).collect())
}

fn unmapped(error: impl ToString) -> HandlerFault {
    HandlerFault::Unmapped(error.to_string())
}

fn bad_input(argument: &str, observed: impl ToString, required: &str) -> HandlerFault {
    HandlerFault::Refused {
        code: "FROB-REF-802".to_owned(),
        fields: RefusalFields {
            observed: observed.to_string(),
            required: required.to_owned(),
            ..argument_fields(argument, &format!("{argument} must be {required}"))
        },
    }
}

fn preanalyze(
    _: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    answer(&req.args)
}

fn answer(args: &Tree) -> Result<Envelope, HandlerFault> {
    let request = read(args)?;
    let declared = declared(args)?;
    let record = request.analyze().map_err(|Unfit { field, required }| {
        let observed = args.get(field).map(Tree::to_canonical);
        let observed = observed.and_then(Result::ok);
        bad_input(
            field,
            observed.as_ref().map_or("", |o| o.as_str()),
            required,
        )
    })?;
    let missing = record.out_of_reach(&declared);
    if !missing.is_empty() {
        return Err(unreachable(&record, &declared, &missing)?);
    }
    let bytes = record.to_bytes().map_err(unmapped)?;
    let result = Tree::parse(&bytes).map_err(|e| HandlerFault::Unmapped(format!("{e:?}")))?;
    let claims = issue_tested_preanalysis_claim(&record).map_err(unmapped)?;
    // No robot is involved. What identifies the answer is the record.
    let model = record.hash().map_err(unmapped)?;
    let evidence = EvidenceBlock::from_claim_product(&claims, &model).map_err(unmapped)?;
    Envelope::completed(
        VERB,
        JsonBody::from_term(&result).map_err(unmapped)?,
        evidence,
        Cost::ZERO,
    )
    .map_err(unmapped)
}

fn read(args: &Tree) -> Result<Request, HandlerFault> {
    let string = |name: &str| args.get(name).and_then(Tree::as_str).unwrap_or_default();
    let whole = |name: &str| args.get(name).and_then(Tree::as_int53).unwrap_or_default();
    let n = whole("n");
    if n > i64::from(LARGEST_N) {
        return Err(too_large(n));
    }
    let pair = |entry: &Tree| {
        let [b, a] = entry.as_array()? else {
            return None;
        };
        Alternative::parse(b.as_str()?, a.as_str()?)
    };
    let alternatives = args
        .get("alternatives")
        .and_then(Tree::as_array)
        .unwrap_or_default()
        .iter()
        .map(|entry| {
            pair(entry).ok_or_else(|| {
                bad_input(
                    "alternatives",
                    entry.to_canonical().map_or_else(|_| String::new(), |c| c.as_str().to_owned()),
                    "pairs of decimals with at most six digits and a sum of at most one: the share of units in which only B succeeds, and in which only A does",
                )
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(Request {
        rule: Rule::parse(string("rule"))
            .ok_or_else(|| bad_input("rule", string("rule"), "a registered fixed-n rule"))?,
        n: u32::try_from(n).unwrap_or_default(),
        level: Ratio::parse(string("level"))
            .ok_or_else(|| bad_input("level", string("level"), FRACTION))?,
        margin: Ratio::parse_margin(string("margin"))
            .ok_or_else(|| bad_input("margin", string("margin"), "zero or a decimal below one"))?,
        alternatives,
        cap: u32::try_from(whole("first_reachable_up_to")).unwrap_or_default(),
    })
}

fn declared(args: &Tree) -> Result<Vec<Answer>, HandlerFault> {
    args.get("declared_verdicts")
        .and_then(Tree::as_array)
        .unwrap_or_default()
        .iter()
        .map(|token| {
            let token = token.as_str().unwrap_or_default();
            Answer::parse(token).ok_or_else(|| {
                bad_input(
                    "declared_verdicts",
                    token,
                    "promote, inferior, practical-tie or inconclusive",
                )
            })
        })
        .collect()
}

/// The tails of a sample of `n` are integers of `48 n` binary digits.
fn too_large(n: i64) -> HandlerFault {
    let bits = |n: i128| n * i128::from(GRID_BITS);
    let observed = object([
        ("expression", text("the binomial tails of a fixed-n rule")),
        ("ranges", object([("n", num(n))])),
        ("budget_bits", num(bits(i128::from(n)))),
        ("cap_bits", num(bits(i128::from(LARGEST_N)))),
    ]);
    HandlerFault::Refused {
        code: "FROB-REF-215".to_owned(),
        fields: RefusalFields {
            message: format!(
                "Fixed-n rules are worked out exactly for up to {LARGEST_N} units, and this study has {n}."
            ),
            observed: observed
                .to_canonical()
                .map_or_else(|_| n.to_string(), |c| c.as_str().to_owned()),
            required: format!("n of at most {LARGEST_N}"),
            unit: "bits".to_owned(),
            repairs: vec![
                Repair::new(format!("Plan at most {LARGEST_N} units")),
                Repair::with_detail(
                    "frob eval compare --help",
                    "Use an anytime-valid comparison, which has no sample size to enumerate",
                ),
            ],
            ..argument_fields("n", "")
        },
    }
}

/// The refusal of a study that names an answer it cannot return.
fn unreachable(
    record: &PreAnalysis,
    declared: &[Answer],
    missing: &[Answer],
) -> Result<HandlerFault, HandlerFault> {
    let request = record.request();
    let Request { rule, n, .. } = *request;
    let (level, margin) = (request.level, request.margin.decimal().unwrap_or_default());
    let alpha = level.decimal().unwrap_or_else(|| level.to_string());
    let kept = declared.iter().filter(|answer| !missing.contains(answer));
    let kept: Vec<Answer> = kept.copied().collect();
    let list = |answers: &[Answer]| {
        let answers: Vec<_> = answers.iter().map(|a| a.token()).collect();
        answers.join(", ")
    };
    let first: Vec<_> = missing
        .iter()
        .map(|answer| record.first_reachable(*answer))
        .collect();
    let command = |rule: Rule, n: u32, declared: &[Answer]| {
        let declared = match declared {
            [] => String::new(),
            some => format!(" --declared-verdicts {}", list(some).replace(", ", ",")),
        };
        format!(
            "frob eval preanalyze --rule {} --n {n} --margin {margin} --level {level}{declared} --json",
            rule.name()
        )
    };
    let mut repairs = Vec::new();
    let mut later = String::new();
    // Each answer that can be given at some sample size can be given at every larger one.
    if let Some(Some(n)) = first
        .iter()
        .copied()
        .max()
        .filter(|_| !first.contains(&None))
    {
        later = format!(" The first sample size that allows it is {n}.");
        repairs.push(Repair::with_detail(
            command(rule, n, declared),
            format!("Raise n to {n}"),
        ));
    }
    repairs.push(Repair::with_detail(
        command(rule, n, &kept),
        format!(
            "Take {} out of the declared verdicts, which says that this study cannot return it",
            list(missing)
        ),
    ));
    let tie = [Answer::PracticalTie];
    let other = Rule::PairedTotalDiscordance;
    if rule == Rule::PairedClopperPearson
        && missing.contains(&Answer::PracticalTie)
        && FixedN::new(other, n, level, request.margin)
            .is_some_and(|frozen| frozen.decide(0, 0) == Answer::PracticalTie)
    {
        repairs.push(Repair::with_detail(
            command(other, n, &tie),
            "Ask for equivalence with its own rule, registered before any result is seen",
        ));
    }
    let observed = object([
        ("declared", tokens(declared.iter().copied())),
        ("reachable", tokens(record.reachable())),
        (
            "first_reachable",
            Tree::Obj(
                missing
                    .iter()
                    .zip(&first)
                    .map(|(answer, n)| (answer.token().to_owned(), n.map_or(Tree::Null, num)))
                    .collect(),
            ),
        ),
        ("searched_up_to", num(request.cap)),
        ("n", num(n)),
        ("level", text(level)),
    ]);
    let reachable: Vec<_> = record.reachable().collect();
    Ok(HandlerFault::Refused {
        code: "FROB-REF-532".to_owned(),
        fields: RefusalFields {
            message: format!(
                "No outcome of {} at n = {n} and \u{3b1} = {alpha} is {}. It can only return {}.{later}",
                rule.name(),
                list(missing),
                list(&reachable),
            ),
            observed: observed
                .to_canonical()
                .map_err(unmapped)?
                .as_str()
                .to_owned(),
            required: "only verdicts that some outcome of the rule leads to".to_owned(),
            repairs,
            ..argument_fields("declared_verdicts", "")
        },
    })
}

/// What a person reads in the place of the record, or none when the result is not one of this verb. Every bound and every
/// sample size stands beside its level.
#[must_use]
pub fn preanalysis_lines(result: &Tree) -> Option<Vec<String>> {
    if result.get("schema").and_then(Tree::as_str) != Some(SCHEMA) {
        return None;
    }
    let bytes = result.to_canonical().ok()?;
    let record = PreAnalysis::parse(bytes.as_bytes()).ok()?;
    let mut lines = record.lines();
    lines.push(format!("Record {}", record.hash().ok()?));
    Some(lines)
}
