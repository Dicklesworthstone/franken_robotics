use super::*;
use crate::{
    dispatch::{CommonArgs, InputSchema, Pipeline, Request as Asked},
    envelope::{Outcome, Schema, embedded_registry},
    registry::{lookup, lookup_schema, parse_arguments},
};
use std::fmt::Write as _;

const PAIRED: &str = "--rule paired-clopper-pearson/1";

/// Asks as the command line does, from the words after `frob eval preanalyze`, and checks the answer against its schema.
/// A request that the schemas do not take is an `Err` with the code of that.
fn ask(words: &str) -> Result<Tree, (String, RefusalFields)> {
    let entry = lookup(VERB).unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let words: Vec<String> = words
        .split_whitespace()
        .filter(|word| *word != "--json")
        .map(str::to_owned)
        .collect();
    let shape = Tree::parse(raw.as_bytes()).unwrap();
    let args = parse_arguments(&shape, &entry.common_properties(), &words)
        .map_err(|(name, reason)| ("FROB-REF-802".to_owned(), argument_fields(&name, reason)))?;
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(VERB.to_owned(), schema)].into(),
        refusals.clone(),
    );
    let asked = Asked::new(VERB, args).with_common(CommonArgs::default());
    let asked = match pipeline.prepare(&asked).unwrap() {
        Ok(asked) => asked,
        Err(refused) => {
            let code = refused.refusal_code().unwrap().to_owned();
            return Err((code, argument_fields("", "")));
        }
    };
    let envelope = match answer(&asked.args) {
        Ok(envelope) => envelope,
        Err(HandlerFault::Refused { code, fields }) => return Err((code, fields)),
        Err(other) => panic!("{other:?}"),
    };
    let Outcome::Completed { result, completion } = envelope.outcome() else {
        panic!("not completed: {envelope:?}")
    };
    assert_eq!(completion.exit().code(), 0);
    let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(result.tree()).unwrap();
    let wire = Tree::parse(envelope.to_canonical().unwrap().as_bytes()).unwrap();
    let evidence = wire.get("evidence").unwrap();
    assert_eq!(string(evidence, "class"), "Tested");
    assert_eq!(string(evidence, "determinism"), "D0");
    assert!(evidence.get("origin").is_none(), "{evidence:?}");
    Ok(result.tree().clone())
}

fn string<'a>(tree: &'a Tree, name: &str) -> &'a str {
    tree.get(name).and_then(Tree::as_str).unwrap()
}

fn whole(tree: &Tree, name: &str) -> i64 {
    tree.get(name).and_then(Tree::as_int53).unwrap()
}

fn canonical(tree: &Tree) -> String {
    tree.to_canonical().unwrap().as_str().to_owned()
}

/// The record and its hash were worked out by a separate program in exact fractions, and hashed with `b3sum`.
#[test]
fn the_record_inside_the_answer_is_the_one_the_library_makes() {
    let words = format!("{PAIRED} --n 64 --alternatives 0.17:0,0.25:0.02");
    let answer = ask(&words).unwrap();
    let inside = canonical(&answer);
    let read = PreAnalysis::parse(inside.as_bytes()).unwrap();
    assert_eq!(read.to_bytes().unwrap(), inside.as_bytes());
    assert_eq!(
        string(&answer, "hash"),
        "b3:574256e158db44ee095f4196e4c7cbf32380925aa01db4d12e8be95cfb9de9e3"
    );
    assert_eq!(read.hash().unwrap(), string(&answer, "hash"));
    // The level and the margin were filled in, and the spelling of a number makes no difference.
    let same = format!(
        "{PAIRED} --n 64 --level 1/20 --margin 0.050 --alternatives=0.170:0 --alternatives=0.25:0.020"
    );
    assert_eq!(ask(&same).unwrap(), answer);
}

#[test]
fn preanalyze_schema_round_trip() {
    let answer = ask(&format!(
        "{PAIRED} --n 86 --declared-verdicts promote,inferior,practical-tie,inconclusive"
    ))
    .unwrap();
    let text = canonical(&answer);
    assert_eq!(canonical(&Tree::parse(text.as_bytes()).unwrap()), text);
    let counts = &answer.get("counts").and_then(Tree::as_object);
    let mut names: Vec<_> = counts.unwrap().iter().map(|(name, _)| &**name).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["inconclusive", "inferior", "practical-tie", "promote"]
    );
    for words in [
        "--n 64 --declared-verdicts tie",
        "--n 64 --declared-verdicts promote,promote",
        "--n 0",
        "--n 64 --level 0",
        "--n 64 --level 1",
        "--n 64 --margin 1/3",
        "--n 64 --margin 1",
        "--n 64 --alternatives 0.17",
        "--n 64 --alternatives 0.6:0.5",
        "--n 64 --first-reachable-up-to 1025",
        // The question about a training run's cadence is another one.
        "--n 64 --cadence 50x30",
        "",
    ] {
        let (code, _) = ask(&format!("{PAIRED} {words}")).unwrap_err();
        assert_eq!(code, "FROB-REF-802", "{words}");
    }
    let (code, _) = ask("--rule mcnemar/1 --n 64").unwrap_err();
    assert_eq!(code, "FROB-REF-802");
}

#[test]
fn refusal_532_unreachable_verdict() {
    let wanted = "--declared-verdicts promote,inferior,practical-tie";
    let (code, fields) = ask(&format!("{PAIRED} --n 64 {wanted}")).unwrap_err();
    assert_eq!(code, "FROB-REF-532");
    assert_eq!(fields.pointer, "/declared_verdicts");
    let observed = Tree::parse(fields.observed.as_bytes()).unwrap();
    let reachable = observed.get("reachable").and_then(Tree::as_array).unwrap();
    let reachable: Vec<_> = reachable.iter().filter_map(Tree::as_str).collect();
    assert_eq!(reachable, ["promote", "inferior", "inconclusive"]);
    let first = observed.get("first_reachable").unwrap();
    assert_eq!(canonical(first), r#"{"practical-tie":86}"#);
    assert!(
        fields.message.contains("allows it is 86."),
        "{}",
        fields.message
    );
    assert!(
        fields.message.contains("\u{3b1} = 0.05"),
        "{}",
        fields.message
    );

    // Each repair is a command. Every one of them is taken, in this order: more pairs, fewer verdicts, another rule.
    let asked: Vec<_> = fields
        .repairs
        .iter()
        .map(|repair| {
            let words = repair.action.strip_prefix("frob eval preanalyze ").unwrap();
            let answer = ask(words).unwrap_or_else(|(code, _)| panic!("{words}: {code}"));
            (whole(&answer, "n"), string(&answer, "rule").to_owned())
        })
        .collect();
    let paired = "paired-clopper-pearson/1".to_owned();
    assert_eq!(
        asked,
        [
            (86, paired.clone()),
            (64, paired),
            (64, "paired-total-discordance/1".to_owned())
        ]
    );
}

#[test]
fn a_verdict_out_of_sight_has_no_sample_size_to_offer() {
    // Nothing is a tie with a margin of zero, at any number of pairs and under any rule.
    let words = format!("{PAIRED} --n 64 --margin 0 --declared-verdicts practical-tie");
    let (code, fields) = ask(&words).unwrap_err();
    assert_eq!(code, "FROB-REF-532");
    let observed = Tree::parse(fields.observed.as_bytes()).unwrap();
    let first = observed.get("first_reachable").unwrap();
    assert_eq!(canonical(first), r#"{"practical-tie":null}"#);
    assert_eq!(fields.repairs.len(), 1, "{:?}", fields.repairs);
    let left = &fields.repairs[0].action;
    assert!(!left.contains("declared"), "{left}");

    // The rule about one design has two answers. The others are never among them.
    let words =
        "--rule one-sided-binomial-bound/1 --n 200 --level 0.05/2 --declared-verdicts inferior";
    assert_eq!(ask(words).unwrap_err().0, "FROB-REF-532");
    let words =
        "--rule one-sided-binomial-bound/1 --n 200 --level 0.05/2 --declared-verdicts promote";
    let answer = ask(words).unwrap();
    assert_eq!(whole(&answer, "largest_count"), 3);
}

#[test]
fn more_units_than_can_be_worked_out_are_refused_with_their_bits() {
    let (code, fields) = ask(&format!("{PAIRED} --n 1025")).unwrap_err();
    assert_eq!((code.as_str(), &*fields.pointer), ("FROB-REF-215", "/n"));
    let observed = Tree::parse(fields.observed.as_bytes()).unwrap();
    assert_eq!(whole(&observed, "budget_bits"), 49_200);
    assert_eq!(whole(&observed, "cap_bits"), 49_152);
}

#[test]
fn a_person_reads_every_number_beside_its_level() {
    let answer = ask(&format!("{PAIRED} --n 64")).unwrap();
    let lines = preanalysis_lines(&answer).unwrap();
    let (last, table) = lines.split_last().unwrap();
    assert!(table.iter().all(|line| line.contains("\u{3b1} = 0.05")));
    assert!(
        table
            .iter()
            .any(|line| line.contains("97.5%") && line.contains("0.0662"))
    );
    assert!(table.iter().any(|line| line.contains("n = 86")));
    assert_eq!(*last, format!("Record {}", string(&answer, "hash")));
    assert_eq!(preanalysis_lines(&Tree::Obj(vec![])), None);
}

const TABLES: &str =
    include_str!("../../../../registries/preanalysis/paired-clopper-pearson-1.toml");

/// Written from the answers of the verb in the layout of the file. A separate program in exact fractions wrote the file.
#[test]
fn the_committed_tables_are_what_the_verb_gives() {
    let split = TABLES.find("[[enumeration]]").unwrap();
    let mut found = TABLES[..split].to_owned();
    assert!(found.contains("rule = \"paired-clopper-pearson/1\"\nmargin = \"0.05\"\n"));
    let verdicts = ["promote", "inferior", "practical-tie", "inconclusive"];
    let counts = |out: &mut String, record: &Tree| {
        for name in verdicts {
            let count = whole(record.get("counts").unwrap(), name);
            writeln!(out, "{name} = {count}").unwrap();
        }
        out.push('\n');
    };
    for n in [64, 86, 128, 256] {
        let answer = ask(&format!("{PAIRED} --n {n}")).unwrap();
        let record = &answer;
        let (level, outcomes) = (string(record, "level"), whole(record, "outcomes"));
        writeln!(
            found,
            "[[enumeration]]\nn = {n}\nlevel = \"{level}\"\noutcomes = {outcomes}"
        )
        .unwrap();
        counts(&mut found, record);
    }
    for n in [64, 128, 256] {
        let words = "--alternatives 0.17:0,0.25:0.02,0.40:0.02,0.02:0.02,0:0";
        let answer = ask(&format!("{PAIRED} --n {n} {words}")).unwrap();
        let record = &answer;
        for row in record.get("power").and_then(Tree::as_array).unwrap() {
            let pair = row.get("alternative").and_then(Tree::as_array).unwrap();
            let [b, a] = pair else { panic!("{pair:?}") };
            writeln!(
                found,
                "[[power]]\nn = {n}\nlevel = \"{}\"\nalternative = [\"{}\", \"{}\"]",
                string(record, "level"),
                b.as_str().unwrap(),
                a.as_str().unwrap()
            )
            .unwrap();
            for name in verdicts {
                writeln!(found, "{name} = \"{}\"", string(row, name)).unwrap();
            }
            found.push('\n');
        }
    }
    for level in ["0.1", "0.05", "0.05/2", "0.05/110", "0.05/250500"] {
        let answer = ask(&format!("{PAIRED} --n 64 --level {level}")).unwrap();
        let record = &answer;
        writeln!(
            found,
            "[[level]]\nlevel = \"{}\"\nfirst-practical-tie = {}\nn = 64",
            string(record, "level"),
            whole(record.get("first_reachable").unwrap(), "practical-tie")
        )
        .unwrap();
        counts(&mut found, record);
    }
    for (line, (found, committed)) in found.lines().zip(TABLES.lines()).enumerate() {
        assert_eq!(found, committed, "line {}", line + 1);
    }
    assert_eq!(found.trim_end(), TABLES.trim_end());
}
