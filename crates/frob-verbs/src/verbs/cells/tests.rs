//! The verbs on cells, through their own schemas and on the referee. A sliding box and short episodes keep a debug build
//! quick. Kills, whole robots and thousands of cells are in `scripts/e2e/cell_executor.sh`.
use super::{input::written_out, *};
use crate::{
    dispatch::{
        AdmissionControl, CommonArgs, DispatchCx, HandlerContext, InputSchema, Pipeline, Preflight,
        PreparedRun, ProgressEmit, ProgressFrame, Request, ResolvedRequest, TerminalDecision,
    },
    envelope::{Outcome, Schema, embedded_registry},
    handlers::sim_run::stack_guard::{num, object, text},
    registry::{lookup, lookup_schema},
};
use frob_arena::cells::{CellStore, Done, Edit};
use frob_chronicle::cells::ChronicleCells;
use frob_design::{Design, Family};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

const SLIDER: &str = include_str!("../../../tests/fixtures/slider.xml");
const CART_60: &str = include_str!("../../../../../fixtures/flagship/cart-60.xml");
const CART_75: &str = include_str!("../../../../../fixtures/flagship/cart-75.xml");
const FIVE: &str = r#"{"design":"slider.xml","scene":"flat:0.4","hold":"home","seconds":"0.1","run_seed":7,"worlds":3}
{"design":"slider.xml","scene":"flat:0.2","hold":"home","seconds":"0.1","run_seed":"7","world":5,"worlds":2}
"#;

/// A new directory with the robots and `plan.jsonl`.
pub(super) fn folder(plan: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("frob-cells-{}-{n}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for (name, robot) in [
        ("slider.xml", SLIDER.to_owned()),
        ("a.xml", CART_60.to_owned()),
        ("b.xml", CART_75.to_owned()),
        ("c.xml", CART_60.replace("-1.2 1.2", "-0.9 0.9")),
        ("plan.jsonl", plan.to_owned()),
    ] {
        fs::write(dir.join(name), robot).unwrap();
    }
    dir
}

fn key(key: &str) -> CommonArgs {
    CommonArgs {
        idempotency_key: Some(key.to_owned()),
        ..Default::default()
    }
}

fn budget(name: &str, unit: &str, amount: u64) -> CommonArgs {
    CommonArgs {
        budget: Some(object([(unit, num(amount))])),
        ..key(name)
    }
}

fn request(verb: &str, args: &[(&str, Tree)], common: CommonArgs) -> ResolvedRequest {
    let entry = lookup(verb).unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(verb.to_owned(), schema)].into(),
        refusals.clone(),
    );
    let args = args.iter().map(|(k, v)| ((*k).to_owned(), v.clone()));
    let request = Request::new(verb, Tree::Obj(args.collect())).with_common(common);
    pipeline.prepare(&request).unwrap().unwrap()
}

struct Silent;

impl ProgressEmit for Silent {
    fn emit(&mut self, _: ProgressFrame) {}
}

/// An answer that fits the schema of its verb.
#[derive(Debug)]
struct Answer {
    result: Tree,
    exit: u8,
    /// Not taken from the ledger.
    new: bool,
    /// As the envelope serves it.
    class: String,
    synthetic: bool,
}

impl Answer {
    #[track_caller]
    fn at(&self, path: &str) -> &Tree {
        path.split('/').fold(&self.result, |tree, key| {
            let item = key
                .parse()
                .ok()
                .and_then(|i: usize| tree.as_array()?.get(i));
            item.or_else(|| tree.get(key))
                .unwrap_or_else(|| panic!("no {key} of {path} in {:?}", self.result))
        })
    }

    #[track_caller]
    fn text(&self, path: &str) -> &str {
        self.at(path).as_str().unwrap()
    }

    #[track_caller]
    fn count(&self, path: &str) -> i64 {
        self.at(path).as_int53().unwrap()
    }

    /// The end of every cell that was run.
    fn ends(&self) -> BTreeMap<String, String> {
        let rows = self.at("rows").as_array().unwrap().iter();
        let of = |row: &Tree, name: &str| Some(row.get(name)?.as_str()?.to_owned());
        rows.filter_map(|row| Some((of(row, "cell")?, of(row, "final_digest")?)))
            .collect()
    }
}

fn call(
    dir: &Path,
    verb: &str,
    args: &[(&str, Tree)],
    common: CommonArgs,
) -> Result<Answer, HandlerFault> {
    call_in(&DispatchCx::new(), dir, verb, args, common)
}

fn call_in(
    cx: &DispatchCx,
    dir: &Path,
    verb: &str,
    args: &[(&str, Tree)],
    common: CommonArgs,
) -> Result<Answer, HandlerFault> {
    let req = request(verb, args, common);
    let ledger = dir.join("ledger.db");
    let preflight = match verb {
        "eval.run" if req.args.get("cells").is_some() => run::prepare_at(&req, &ledger, dir)?,
        "eval.run" | "sim.run" => study::prepare_at(&req, &ledger, dir)?,
        "eval.compare" => compare::prepare_at(&req, &ledger, dir)?,
        "sim.replay" => stored::replay(&req, &ledger)?,
        _ => Preflight::Replay(Box::new(stored::show_at(&req, &ledger)?)),
    };
    let ctx = HandlerContext {
        refusals: embedded_registry().unwrap(),
        store_path: Some(&ledger),
    };
    let (envelope, new) = match preflight {
        Preflight::Replay(envelope) => (*envelope, false),
        Preflight::Prepared(work) => (work(cx, &req, &ctx, &mut Silent)?, true),
        Preflight::Proceed => panic!("nothing was prepared"),
    };
    let Outcome::Completed { result, completion } = envelope.outcome() else {
        panic!("not completed: {envelope:?}")
    };
    let schema = lookup_schema(lookup(verb).unwrap().output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(result.tree()).unwrap();
    let served = Tree::parse(envelope.to_canonical().unwrap().as_bytes()).unwrap();
    let evidence = served.get("evidence").unwrap();
    Ok(Answer {
        class: evidence.get("class").and_then(Tree::as_str).unwrap().into(),
        synthetic: evidence.get("origin").is_some(),
        result: result.tree().clone(),
        exit: completion.exit().code(),
        new,
    })
}

fn plan(dir: &Path, common: CommonArgs) -> Result<Answer, HandlerFault> {
    call(dir, "eval.run", &[("cells", text("plan.jsonl"))], common)
}

/// Code, pointer, and what was observed and required.
#[track_caller]
fn refusal(answer: Result<Answer, HandlerFault>) -> (String, String, String) {
    match answer {
        Err(HandlerFault::Refused { code, fields }) => {
            let why = format!("{} | {}", fields.observed, fields.required);
            (code, fields.pointer, why)
        }
        other => panic!("not refused: {other:?}"),
    }
}

/// The cells that these lines name, with `lab` ready to run them.
fn cells(dir: &Path, lines: &str) -> (Lab, Vec<Cell>) {
    fs::write(dir.join("some.jsonl"), lines).unwrap();
    let mut lab = Lab::new(dir);
    let cells = lab.read("some.jsonl", None).unwrap();
    (lab, cells)
}

fn id(cell: &Cell) -> String {
    cell.id().unwrap().to_string()
}

#[test]
fn defaults_that_are_written_out_name_the_same_cell_and_every_change_another() {
    let dir = folder("");
    let (_, ranges) = written_out(Randomization::default()).unwrap();
    fs::write(dir.join("usual.ftask"), ranges).unwrap();
    let line = |more: &str| format!(r#"{{"design":"slider.xml","scene":"flat:0.4"{more}}}"#);
    let one = |line: &str| {
        let (_, cells) = cells(&dir, line);
        assert_eq!(cells.len(), 1, "{line}");
        id(&cells[0])
    };
    let base = one(&line(""));
    for same in [
        r#","seconds":"2","run_seed":0,"world":0,"worlds":1,"episode":0,"half_step":false"#,
        r#","seconds":"2.000","run_seed":"0""#,
        r#","contact_profile":"round-newton","controller":"none""#,
        r#","task":"usual.ftask""#,
    ] {
        assert_eq!(one(&line(same)), base, "{same}");
    }
    assert_eq!(one(r#"{"design":"slider.xml","scene":"flat:0.40"}"#), base);

    let others = [
        r#","seconds":"1""#,
        r#","run_seed":1"#,
        r#","world":1"#,
        r#","episode":1"#,
        r#","half_step":true"#,
        r#","contact_profile":"round-newton-impratio100""#,
        r#","hold":"home""#,
        r#","task":"none""#,
    ];
    let mut ids: BTreeSet<_> = others.iter().map(|more| one(&line(more))).collect();
    ids.insert(one(r#"{"design":"slider.xml","scene":"flat:0.5"}"#));
    ids.insert(one(r#"{"design":"slider.xml"}"#));
    let heavier = SLIDER.replace(r#"mass="2""#, r#"mass="2.5""#);
    fs::write(dir.join("slider.xml"), heavier).unwrap();
    ids.insert(one(&line("")));
    ids.insert(base);
    assert_eq!(ids.len(), others.len() + 4);
}

#[test]
fn a_plan_that_was_cut_short_is_finished_and_then_costs_nothing() {
    let dir = folder(FIVE);
    let cut = plan(&dir, budget("a", "cells", 2)).unwrap();
    assert_eq!((cut.exit, cut.new), (2, true));
    assert_eq!(cut.at("complete"), &Tree::Bool(false));
    assert_eq!((cut.count("found"), cut.count("ran")), (0, 2));
    assert_eq!(cut.count("counts/completed"), 2);
    assert_eq!(cut.count("counts/not-run"), 3);
    assert_eq!(cut.ends().len(), 2);
    assert_eq!(
        cut.text("finish"),
        "frob eval run --cells plan.jsonl --tier referee --key a-on --json"
    );

    let whole = plan(&dir, key("a-on")).unwrap();
    assert_eq!((whole.exit, whole.new), (0, true));
    assert_eq!(whole.at("complete"), &Tree::Bool(true));
    assert_eq!((whole.count("found"), whole.count("ran")), (2, 3));
    assert_ne!(whole.at("result_id"), cut.at("result_id"));

    let again = plan(&dir, key("b")).unwrap();
    assert_eq!((again.count("found"), again.count("ran")), (5, 0));
    assert_eq!(again.at("result_id"), whole.at("result_id"));
    assert_eq!(again.at("rows"), whole.at("rows"));

    // The first key still answers what it answered, and stands for the plan as it was.
    let first = plan(&dir, budget("a", "cells", 2)).unwrap();
    assert_eq!((first.exit, first.new), (2, false));
    assert_eq!(first.result, cut.result);
    fs::write(dir.join("plan.jsonl"), FIVE.replace("0.2", "0.3")).unwrap();
    let (code, ..) = refusal(plan(&dir, budget("a", "cells", 2)));
    assert_eq!(code, "FROB-REF-803");
}

/// The answer of a run past its wall limit is thrown away, so a plan leaves itself the time to write one.
#[test]
fn a_plan_stops_before_the_wall_limit_of_its_run_and_says_how_to_go_on() {
    let dir = folder(FIVE);
    let run = Arc::new(AdmissionControl::new(Instant::now() + run::TO_FINISH / 2));
    let cx = DispatchCx::new().with_admission(Arc::clone(&run));
    let plan = [("cells", text("plan.jsonl"))];
    let cut = call_in(&cx, &dir, "eval.run", &plan, key("a")).unwrap();
    assert_eq!((cut.exit, cut.new), (2, true));
    assert_eq!((cut.count("found"), cut.count("ran")), (0, 0));
    assert_eq!(cut.count("counts/not-run"), 5);
    assert_eq!(
        cut.text("finish"),
        "frob eval run --cells plan.jsonl --tier referee --key a-on --json"
    );
    assert_eq!(run.decision(), TerminalDecision::PublishedCompleted);
}

#[test]
fn neither_the_order_of_a_plan_nor_its_workers_change_a_result() {
    let first = plan(&folder(FIVE), key("a")).unwrap().ends();
    assert_eq!(first.len(), 5);
    let turned: Vec<_> = FIVE.lines().rev().collect();
    for workers in [1, 4, 8] {
        let dir = folder(&turned.join("\n"));
        let args = [("cells", text("plan.jsonl")), ("workers", num(workers))];
        let other = call(&dir, "eval.run", &args, key("a")).unwrap();
        assert_eq!(other.ends(), first, "{workers} workers");
    }
}

#[test]
fn an_estimate_counts_what_is_missing_and_writes_nothing() {
    let dir = folder(FIVE);
    let ask = || {
        let common = CommonArgs {
            estimate_only: true,
            ..Default::default()
        };
        plan(&dir, common).unwrap()
    };
    let before = ask();
    assert!(!dir.join("ledger.db").exists());
    assert_eq!((before.exit, before.new), (0, false));
    let numbers = ["cells", "distinct", "stored", "to_run", "steps_at_most"];
    let of = |answer: &Answer| numbers.map(|name| answer.count(&format!("estimate/{name}")));
    let steps = cells(&dir, FIVE).1[0].ticks as i64;
    assert_eq!(of(&before), [5, 5, 0, 5, 5 * steps]);
    assert_eq!(before.at("estimate/wall_s"), &Tree::Null);
    assert_eq!(
        before
            .at("estimate/never_run_here")
            .as_array()
            .unwrap()
            .len(),
        1
    );

    plan(&dir, budget("a", "cells", 2)).unwrap();
    let after = ask();
    assert_eq!(of(&after), [5, 5, 2, 3, 3 * steps]);
    assert!(after.at("estimate/wall_s").as_f64().unwrap() > 0.);
}

#[test]
fn a_cell_runs_again_from_the_ledger_alone() {
    let dir = folder(FIVE);
    let ran = plan(&dir, key("a")).unwrap();
    let (cell, end) = ran.ends().into_iter().next().unwrap();
    // Neither the plan nor the robot's file is needed any more.
    fs::write(dir.join("plan.jsonl"), "").unwrap();
    fs::write(dir.join("slider.xml"), "").unwrap();

    let shown = call(
        &dir,
        "run.show",
        &[("run", text(&cell))],
        CommonArgs::default(),
    )
    .unwrap();
    assert_eq!(shown.exit, 0);
    assert_eq!(shown.text("cell"), cell);
    assert_eq!(shown.at("results").as_array().unwrap().len(), 1);
    assert_eq!(shown.text("results/0/final_digest"), end);

    let args = [
        ("episode", text(&cell)),
        ("digest_every", num(10)),
        ("dump_step", num(20)),
    ];
    let replay = call(&dir, "sim.replay", &args, key("r")).unwrap();
    assert_eq!((replay.exit, replay.text("result")), (0, "Bitwise"));
    let digests = replay.at("digests").as_array().unwrap();
    assert_eq!(digests.len() as i64, replay.count("to") / 10);
    assert_eq!(digests[1].get("digest"), Some(replay.at("state/digest")));
    assert_eq!(digests.last().unwrap().get("digest"), Some(&text(end)));

    let args = [("run", text(format!("cell:{}", "0".repeat(64))))];
    let (code, pointer, _) = refusal(call(&dir, "run.show", &args, CommonArgs::default()));
    assert_eq!((code.as_str(), pointer.as_str()), ("FROB-REF-802", "/run"));
}

/// The ledger keeps a result that differs, `run show` tells of it, and a replay still compares with the first.
#[test]
fn a_second_result_of_one_address_is_a_finding() {
    let dir = folder(FIVE);
    let ran = plan(&dir, budget("a", "cells", 1)).unwrap();
    let name = ran.ends().into_keys().next().unwrap();
    let mut store = ChronicleCells::open(&dir.join("ledger.db")).unwrap();
    let cell_id = name.parse().unwrap();
    let cell = store.cell(&cell_id).unwrap().unwrap();
    let other = Record {
        final_digest: "another".into(),
        ..store.record(&cell_id).unwrap().unwrap()
    };
    let done = Done {
        id: cell_id,
        cell,
        record: other,
    };
    assert_eq!(store.insert(&[done]).unwrap(), [0]);
    drop(store);
    let shown = call(
        &dir,
        "run.show",
        &[("run", text(&name))],
        CommonArgs::default(),
    )
    .unwrap();
    assert_eq!(shown.exit, 2);
    assert_eq!(shown.text("results/1/final_digest"), "another");
    let replay = call(&dir, "sim.replay", &[("episode", text(&name))], key("r")).unwrap();
    assert_eq!(replay.text("result"), "Bitwise");

    // No plan goes by either of them, not even one that would only be estimated.
    let estimate = CommonArgs {
        estimate_only: true,
        ..Default::default()
    };
    for common in [key("b"), estimate] {
        let (code, _, why) = refusal(plan(&dir, common));
        assert_eq!(code, "FROB-REF-902");
        assert!(why.starts_with(&name), "{why}");
    }
}

/// Lines that overlap name some episodes twice. Each runs once and counts once.
#[test]
fn an_episode_counts_once_however_often_a_plan_names_it() {
    let again = r#"{"design":"slider.xml","scene":"flat:0.4","hold":"home","seconds":"0.1","run_seed":7,"world":1,"worlds":4}"#;
    let dir = folder(&format!("{FIVE}{again}\n"));
    let ran = plan(&dir, key("a")).unwrap();
    assert_eq!(["cells", "found", "ran"].map(|n| ran.count(n)), [7, 0, 7]);
    assert_eq!(ran.count("counts/completed"), 7);
    assert_eq!(ran.count("designs/0/counts/completed"), 7);
    assert_eq!(ran.at("rows").as_array().unwrap().len(), 7);
    let found = plan(&dir, key("b")).unwrap();
    assert_eq!(["cells", "found", "ran"].map(|n| found.count(n)), [7, 7, 0]);
}

/// Two requests with one key can both be at work before either has an answer. The key belongs to the first that has one.
#[test]
fn a_key_that_two_requests_race_for_keeps_one_question() {
    let dir = folder(FIVE);
    let ledger = dir.join("ledger.db");
    let first = FIVE.lines().next().unwrap();
    let start = |plan: &str| {
        fs::write(dir.join("plan.jsonl"), plan).unwrap();
        let req = request("eval.run", &[("cells", text("plan.jsonl"))], key("a"));
        let Preflight::Prepared(work) = run::prepare_at(&req, &ledger, &dir).unwrap() else {
            panic!("nobody has answered this yet")
        };
        (req, work)
    };
    let (one, two) = (start(FIVE), start(first));
    let context = HandlerContext {
        refusals: embedded_registry().unwrap(),
        store_path: Some(&ledger),
    };
    let end = |(req, work): (ResolvedRequest, PreparedRun)| {
        work(&DispatchCx::new(), &req, &context, &mut Silent)
    };
    end(one).unwrap();
    match end(two) {
        Err(HandlerFault::Refused { code, .. }) => assert_eq!(code, "FROB-REF-803"),
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_pose_has_one_spelling() {
    let dir = folder("");
    let of = |hold: &str| {
        let line = format!(r#"{{"design":"slider.xml","hold":"{hold}","seconds":"0.1"}}"#);
        cells(&dir, &line).1.remove(0)
    };
    let one = of("hip=0,knee=-1.5");
    assert_eq!(one.controller, "fixture:hold:hip=0,knee=-1.5");
    for same in ["knee=-1.5,hip=0", "knee=-15e-1,hip=-0.0"] {
        assert_eq!(id(&of(same)), id(&one));
    }
    assert_ne!(id(&of("hip=0,knee=1.5")), id(&one));
    // Every joint of a humanoid fits.
    let all: Vec<_> = (0..29)
        .map(|i| format!("left_shoulder_pitch_joint_{i:02}=-0.123456789"))
        .collect();
    assert!(of(&all.join(",")).controller.len() > 1000);
}

#[test]
fn a_plan_is_refused_by_the_line_that_is_wrong() {
    let dir = folder("");
    let good = r#"{"design":"slider.xml","scene":"flat:0.4","hold":"home","seconds":"0.1"}"#;
    let other = good
        .replace("slider.xml", "a.xml")
        .replace(r#""hold":"home","#, "");
    let address = cells(&dir, &other).1[0].canonical_bytes().unwrap();
    let address = address.as_str();
    let newer = address.replace(r#""runner":"2""#, r#""runner":"3""#);
    assert_ne!(newer, address);
    let with = |field: &str, own: &str, other: &str| {
        let changed = address.replace(
            &format!(r#""{field}":"{own}""#),
            &format!(r#""{field}":"{other}""#),
        );
        assert_ne!(changed, address, "{field}");
        changed
    };
    for (line, why) in [
        (r#"{"design":"slider.xml","speed":3}"#, "speed"),
        (
            r#"{"design":"slider.xml","worlds":0}"#,
            "at least one world",
        ),
        (r#"{"scene":"flat"}"#, "no design"),
        (
            r#"{"design":"slider.xml","seconds":"0.0001"}"#,
            "a whole number of steps",
        ),
        (
            r#"{"design":"slider.xml","start":"rest"}"#,
            "only the sill task",
        ),
        (
            r#"{"design":"a.xml","task":"sill-crossing","scene":"flat"}"#,
            "has its own",
        ),
        ("[1]", "one JSON object"),
        (
            r#"{"design":"a.xml","task":"sill-crossing","episode":1}"#,
            "from seed and world alone",
        ),
        (
            r#"{"design":"slider.xml","world":"18446744073709551615"}"#,
            "at most 4294967295",
        ),
        (
            r#"{"design":"slider.xml","hold":"left hip=1"}"#,
            "visible ASCII",
        ),
        // Nothing here can run these addresses as they are written.
        (&with("sensing", "ideal", "card"), "sensing card"),
        (
            &with("controller", "none", "policy:x"),
            "controller policy:x",
        ),
        (
            &with("controller", "none", "fixture:hold:b=1,a=2"),
            "in the order of their names",
        ),
        // Nobody has kept the robot of this address here.
        (address, "this ledger holds"),
        (&newer, "runner version 2"),
    ] {
        fs::write(dir.join("plan.jsonl"), format!("{good}\n\n{line}\n")).unwrap();
        let (code, pointer, text) = refusal(plan(&dir, key("a")));
        assert_eq!(
            (code.as_str(), pointer.as_str()),
            ("FROB-REF-802", "/cells")
        );
        assert!(
            text.starts_with("line 3: ") && text.contains(why),
            "{line}: {text}"
        );
    }
    assert!(!dir.join("ledger.db").exists());
    fs::write(dir.join("plan.jsonl"), "\n").unwrap();
    assert!(
        refusal(plan(&dir, key("a")))
            .2
            .contains("at least one cell")
    );
    for (unit, amount) in [("wall_s", 0), ("wall_s", 3301), ("worlds", 1)] {
        fs::write(dir.join("plan.jsonl"), good).unwrap();
        let (code, pointer, _) = refusal(plan(&dir, budget("a", unit, amount)));
        assert_eq!(
            (code.as_str(), pointer.as_str()),
            ("FROB-REF-802", "/budget")
        );
    }
}

/// An address that was printed once can stand in a plan, next to lines that name files.
#[test]
fn a_plan_of_addresses_finds_the_same_cells() {
    let dir = folder(FIVE);
    let ran = plan(&dir, key("a")).unwrap();
    let (_, all) = cells(&dir, FIVE);
    let lines: Vec<_> = all
        .iter()
        .map(|cell| cell.canonical_bytes().unwrap().as_str().to_owned())
        .collect();
    fs::write(dir.join("plan.jsonl"), lines.join("\n")).unwrap();
    let found = plan(&dir, key("b")).unwrap();
    assert_eq!((found.count("found"), found.count("ran")), (5, 0));
    assert_eq!(found.at("rows"), ran.at("rows"));
}

#[test]
fn half_an_episode_is_no_result() {
    let dir = folder("");
    let (lab, cells) = cells(&dir, FIVE);
    let ask = |after: usize| {
        let asked = AtomicUsize::new(0);
        let stop = || asked.fetch_add(1, Ordering::Relaxed) >= after;
        let mut watch = |_: u64, _: &mut RefereeScene| ControlFlow::Continue(());
        lab.execute(&cells[0], &stop, &mut watch).unwrap()
    };
    let whole = ask(usize::MAX).unwrap();
    assert_eq!(whole.ticks, cells[0].ticks);
    assert!(ask(10).is_none(), "RC2-11 half an episode has a record");
    assert_eq!(lab.steps(), whole.ticks);
}

#[test]
fn a_plan_that_fails_has_still_paid_for_its_steps() {
    let dir = folder("");
    let (lab, cells) = cells(&dir, FIVE);
    let path = dir.join("ledger.db");
    let mut store = ChronicleCells::open(&path).unwrap();
    let meter = |path: &Path| {
        let meter = crate::envelope_meter::Meter::at(path);
        let steps = meter.snapshot().unwrap().get("worlds_stepped").cloned();
        steps.unwrap().as_int53().unwrap()
    };
    let fault = || bad_input("cells", "a mesh", "a file that exists");
    let same = |fault| refusal(Err(fault));
    // Nothing ran, so there is nothing to book.
    let kept = run::paid_for(&mut store, &lab, fault());
    assert_eq!(same(kept), same(fault()));
    drop(store);
    assert_eq!(meter(&path), 0);
    let ran = lab.execute(&cells[0], &|| false, &mut |_, _| ControlFlow::Continue(()));
    let ticks = ran.unwrap().unwrap().ticks;
    let mut store = ChronicleCells::open(&path).unwrap();
    let kept = run::paid_for(&mut store, &lab, fault());
    assert_eq!(same(kept), same(fault()));
    drop(store);
    assert_eq!(meter(&path), ticks as i64);
}

#[test]
fn an_edit_changes_what_it_names() {
    let dir = folder("");
    let (lab, cells) = cells(&dir, FIVE);
    let edited = |at_tick: u64, field: &str, value: f64| {
        let field = field.to_owned();
        cells[0].clone().with_edits([Edit {
            at_tick,
            field,
            value,
        }])
    };
    let place = |cell: &Cell| {
        let mut input = lab.set_down(cell).unwrap();
        input.scene.link_motion("box").unwrap().position_m
    };
    let from = place(&cells[0]);
    for (i, field) in ["start_x_m", "start_y_m"].into_iter().enumerate() {
        let to = place(&edited(0, field, 0.01));
        for axis in 0..3 {
            let expected = if axis == i { 0.01 } else { 0. };
            let moved = to[axis] - from[axis];
            assert!(
                (moved - expected).abs() < 1e-12,
                "{field}: {moved} along {axis}"
            );
        }
    }
    let gone = |cell: &Cell| {
        let mut watch = |_: u64, _: &mut RefereeScene| ControlFlow::Continue(());
        let record = lab.execute(cell, &|| false, &mut watch).unwrap().unwrap();
        record.measures["gone_m"]
    };
    // Sliding for 0.1 s at friction 0.4 costs 20 mm, of which 3 % are 0.6 mm.
    let less = gone(&edited(0, "friction_times", 0.97)) - gone(&cells[0]);
    assert!((less - 0.0006).abs() < 0.0001, "{less} m farther");
    for (at, field) in [(1, "start_x_m"), (0, "mass_times")] {
        assert!(
            lab.set_down(&edited(at, field, 1.)).is_err(),
            "{field} at {at}"
        );
    }
}

/// The controller is made once. After that the ledger knows its name, and a replay makes it again and compares.
#[test]
fn a_robot_with_the_baseline_controller_is_a_cell_like_any_other() {
    let line = r#"{"design":"cart.fbot","controller":"auto","seconds":"0.1","worlds":2}"#;
    let dir = folder(line);
    let driven = [("rear_left", "driven"), ("rear_right", "driven")];
    let cart = Design::new(Family::Cart)
        .unwrap()
        .edited(&driven)
        .unwrap()
        .0;
    let cart = cart.canonical_bytes().unwrap();
    fs::write(dir.join("cart.fbot"), cart.as_bytes()).unwrap();
    let ran = plan(&dir, key("a")).unwrap();
    assert_eq!((ran.exit, ran.count("ran")), (0, 2));
    let again = plan(&dir, key("b")).unwrap();
    assert_eq!((again.count("found"), again.count("ran")), (2, 0));
    let cell = ran.text("rows/1/cell");
    let shown = call(
        &dir,
        "run.show",
        &[("run", text(cell))],
        CommonArgs::default(),
    )
    .unwrap();
    let name = shown.text("address/controller").strip_prefix(AUTO).unwrap();
    assert_eq!(name.len(), 64);
    let replay = call(&dir, "sim.replay", &[("episode", text(cell))], key("r")).unwrap();
    assert_eq!(replay.text("result"), "Bitwise");
}

#[test]
fn three_carts_are_ranked_on_the_worlds_that_all_of_them_were_run_in() {
    let dir = folder("");
    let designs = Tree::Arr(["a.xml", "b.xml", "c.xml"].map(text).into());
    let args = [
        ("design", designs),
        ("task", text(eval_compare::TASK)),
        ("run_seed", text("1")),
        ("worlds", num(2)),
    ];
    // Five of six cells: the second world is not whole and does not count.
    let cut = call(&dir, "eval.compare", &args, budget("a", "cells", 5)).unwrap();
    assert_eq!((cut.exit, cut.at("complete")), (2, &Tree::Bool(false)));
    assert_eq!((cut.count("ran"), cut.count("counts/not-run")), (5, 1));
    assert_eq!(cut.count("ranking/worlds_used"), 1);
    assert_eq!(cut.text("rows/1/cells/2/status"), "not-run");
    let finish = cut.text("finish");
    assert!(finish.starts_with("frob eval compare --") && finish.ends_with(" --key a-on --json"));
    for part in [
        "--design a.xml --design b.xml --design c.xml",
        "--task sill-crossing",
        "--run-seed 1",
        "--worlds 2",
    ] {
        assert!(finish.contains(part), "{part} is not in {finish}");
    }
    let whole = call(&dir, "eval.compare", &args, key("a-on")).unwrap();
    assert_eq!(
        (whole.exit, whole.count("found"), whole.count("ran")),
        (0, 5, 1)
    );
    assert_eq!(whole.count("ranking/worlds_used"), 2);
    assert_eq!(whole.at("ranking/duels").as_array().unwrap().len(), 2);
    // Two worlds decide nothing between any two designs.
    assert_eq!(
        whole.at("ranking/leader_better_than_all"),
        &Tree::Bool(false)
    );
    for (i, radius) in [0.06, 0.075, 0.06].into_iter().enumerate() {
        let given = whole.at(&format!("designs/{i}/front_radius_m")).as_f64();
        assert!((given.unwrap() - radius).abs() < 1e-12, "{given:?}");
    }

    // The comparison of two designs runs the same worlds in its own way and finds the same.
    let pair = [
        ("baseline", text("a.xml")),
        ("candidate", text("b.xml")),
        ("task", text(eval_compare::TASK)),
        ("run_seed", text("1")),
        ("worlds", num(2)),
        ("world", num(0)),
    ];
    let req = request("eval.compare", &pair, key("p"));
    let old = eval_compare::answer_at(&req, &dir).unwrap();
    let row = |arm: &str| {
        let rows = old.get("rows").and_then(Tree::as_array).unwrap();
        rows[0].get(arm).and_then(Tree::as_str).unwrap().to_owned()
    };
    for (i, arm) in ["baseline", "candidate"].into_iter().enumerate() {
        let now = whole.text(&format!("rows/0/cells/{i}/status"));
        let crossed = row(arm) == "crossed";
        assert_eq!(now == "completed", crossed, "{arm}: {now} and {}", row(arm));
    }
}

#[test]
fn a_comparison_says_what_it_cannot_do() {
    let dir = folder("");
    let ask = |designs: &[&str], more: &[(&str, Tree)]| {
        let designs = Tree::Arr(designs.iter().map(text).collect());
        let mut args = vec![("design", designs), ("run_seed", text("1"))];
        args.extend(more.iter().cloned());
        let (code, pointer, _) = refusal(call(&dir, "eval.compare", &args, key("a")));
        (code, pointer)
    };
    let task = ("task", text(eval_compare::TASK));
    let refused = |code: &str, pointer: &str| (code.to_owned(), pointer.to_owned());
    let two = ["a.xml", "b.xml"];
    // Nothing says what success is.
    assert_eq!(ask(&two, &[]), refused("FROB-REF-802", "/mission"));
    for (name, code) in [
        ("scene", "FROB-REF-724"),
        ("mission", "FROB-REF-802"),
        ("controller", "FROB-REF-802"),
    ] {
        let some = match name {
            "scene" => Tree::Arr(vec![text("some")]),
            _ => text("some"),
        };
        let given = [task.clone(), (name, some)];
        assert_eq!(ask(&two, &given), refused(code, &format!("/{name}")));
    }
    // Two files of one design would be compared with each other.
    fs::write(dir.join("same.xml"), CART_60).unwrap();
    let same = ask(&["a.xml", "b.xml", "same.xml"], &[task]);
    assert_eq!(same, refused("FROB-REF-802", "/design"));
    assert!(!dir.join("ledger.db").exists());
}

/// Half a second in this world, with one requirement.
pub(super) fn mission(world: &str, requirement: &str) -> String {
    format!(
        r#"{{"schema":"frob.task/1","execution_authorized":false,"hardware_safety_signoff":false,
"sim_to_real_certified":false,"name":"test","clock_num_hz":50,"horizon_ticks":25,"ends":"horizon",
"requirements":[{{"name":"it",{requirement}}}],"world":{{{world}}}}}"#
    )
}

/// The box on a slope of 10 degrees, where it may move by 20 mm.
fn slope(friction: &str) -> String {
    let world = format!(
        r#""family":"slope","slope":"10deg","friction":"{friction}","start":{{"segment":1}}"#
    );
    let it = r#""channel":"body.moved","comparator":"<=","threshold":"20mm","scale":"10mm""#;
    mission(&world, it)
}

/// The same mission with another member.
fn with(mission: &str, member: &str) -> String {
    mission.replacen('{', &format!("{{{member},"), 1)
}

#[test]
fn a_run_shows_every_requirement_of_its_mission() {
    let dir = folder("");
    let run = |friction: &str| {
        fs::write(dir.join("m.ftask"), slope(friction)).unwrap();
        let args = [
            ("design", text("slider.xml")),
            ("tier", text("referee")),
            ("mission", text("m.ftask")),
            ("controller", text("none")),
        ];
        call(&dir, "sim.run", &args, key(friction)).unwrap()
    };
    let held = run("0.8");
    assert_eq!((held.exit, held.text("rows/0/status")), (0, "completed"));
    assert_eq!(held.count("rows/0/steps"), 250);
    assert_eq!(held.text("rows/0/margins/0/truth"), "satisfied");
    assert_eq!(
        held.text("contact_profile/name"),
        "round-newton-impratio100"
    );

    let slid = run("0.1");
    assert_eq!(slid.text("rows/0/status"), "failed-task");
    let last = slid.at("rows/0/margins").as_array().unwrap().len();
    assert_eq!(last, 1);
    assert_eq!(slid.text("rows/0/margins/0/truth"), "violated");
    assert_eq!(slid.text("rows/0/margins/0/unit"), "m");
    assert_eq!(slid.text("rows/0/failure/what"), "it");
    // The record says at which step it was decided, and the run ended there.
    let step = slid.count("rows/0/margins/0/step");
    assert_eq!(slid.count("rows/0/failure/tick"), step);
    assert_eq!(slid.count("rows/0/steps"), step);

    let cell = slid.text("rows/0/cell");
    let shown = call(
        &dir,
        "run.show",
        &[("run", text(cell))],
        CommonArgs::default(),
    )
    .unwrap();
    assert_eq!(
        shown.at("results/0/margins").as_array().unwrap().len(),
        last
    );
    let again = call(&dir, "sim.replay", &[("episode", text(cell))], key("d")).unwrap();
    assert_eq!(again.text("result"), "Bitwise");
}

#[test]
fn a_mission_draws_its_worlds_and_a_new_question_about_them_runs_nothing() {
    let dir = folder("");
    let ranges = r#""randomization":{"friction":{"range":["0.05","0.3"]}}"#;
    let drawn = with(&slope("0.2"), ranges);
    let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
    write("m.ftask", &drawn);
    let args = [
        ("design", text("slider.xml")),
        ("mission", text("m.ftask")),
        ("controller", text("none")),
        ("worlds", num(16)),
        ("run_seed", text("1")),
    ];
    let estimate = CommonArgs {
        estimate_only: true,
        ..Default::default()
    };
    let estimate = call(&dir, "eval.run", &args, estimate).unwrap();
    assert_eq!(estimate.count("estimate/to_run"), 16);
    assert!(!dir.join("ledger.db").exists());

    let first = call(&dir, "eval.run", &args, key("a")).unwrap();
    assert_eq!((first.exit, first.count("ran")), (0, 16));
    let mut ends = [0, 0];
    for row in first.at("rows").as_array().unwrap() {
        let drawn = row.get("drawn").and_then(|drawn| drawn.get("friction"));
        let friction: f64 = drawn.and_then(Tree::as_str).unwrap().parse().unwrap();
        assert!((0.05..=0.3).contains(&friction), "{friction}");
        // Half a second of sliding makes 20 mm at a friction of 0.16.
        let holds = row.get("status").and_then(Tree::as_str) == Some("completed");
        ends[usize::from(holds)] += 1;
        if (friction - 0.16).abs() > 0.02 {
            assert_eq!(holds, friction > 0.16, "{friction}");
        }
    }
    assert!(ends[0] > 0 && ends[1] > 0, "{ends:?}");
    assert_eq!(first.count("designs/0/counts/failed-task"), ends[0]);
    assert_eq!(first.count("designs/0/requirements/0/satisfied"), ends[1]);

    // What the author wants to know about these worlds is no part of a run.
    write("m.ftask", &with(&drawn, r#""study":{"target_rate":0.9}"#));
    let (code, ..) = refusal(call(&dir, "eval.run", &args, key("a")));
    assert_eq!(code, "FROB-REF-803");
    let asked = call(&dir, "eval.run", &args, key("b")).unwrap();
    assert_eq!((asked.count("found"), asked.count("ran")), (16, 0));
    assert_eq!(asked.ends(), first.ends());
    assert_ne!(asked.text("mission/task_id"), first.text("mission/task_id"));
    assert_eq!(asked.text("mission/run_id"), first.text("mission/run_id"));

    // The batch tier reaches the same cells.
    let batch = [
        ("designs", Tree::Arr(vec![text("slider.xml")])),
        ("tier", text("batch-cpu")),
        ("mission", text("m.ftask")),
        ("controller", text("none")),
        ("worlds_per_design", num(16)),
        ("seed", text("1")),
    ];
    let batch = call(&dir, "sim.run", &batch, key("c")).unwrap();
    assert_eq!((batch.count("found"), batch.count("ran")), (16, 0));
    assert_eq!(batch.ends(), first.ends());
}

#[test]
fn two_robots_are_compared_on_the_worlds_of_a_mission() {
    let dir = folder("");
    let heavy = SLIDER.replace(r#"mass="2""#, r#"mass="50""#);
    fs::write(dir.join("heavy.xml"), heavy).unwrap();
    let world = r#""family":"flat","friction":"0.5","push":{"impulse":"2N s","direction":"0deg","time":"0.1s"}"#;
    let it = r#""channel":"body.moved","comparator":"<=","threshold":"20mm","scale":"10mm""#;
    let ranges = r#""study":{"worlds":4},"randomization":{"friction":{"range":["0.3","0.6"]}}"#;
    fs::write(dir.join("push.ftask"), with(&mission(world, it), ranges)).unwrap();
    let designs = ["slider.xml", "heavy.xml"].map(text);
    let args = [
        ("design", Tree::Arr(designs.into())),
        ("mission", text("push.ftask")),
        ("controller", text("none")),
        ("run_seed", text("1")),
    ];
    let answer = call(&dir, "eval.compare", &args, key("a")).unwrap();
    // The push makes 1 m/s of the light box, which slides 85 mm or more, and 40 mm/s of the heavy one.
    assert_eq!((answer.count("worlds"), answer.count("ran")), (4, 8));
    assert_eq!(answer.text("ranking/leader"), "heavy.xml");
    assert_eq!(answer.count("ranking/order/0/completed"), 4);
    assert_eq!(answer.count("ranking/order/1/completed"), 0);
    assert_eq!(answer.count("ranking/duels/0/leader_only"), 4);
    assert_eq!(answer.text("rows/3/cells/0/decided/truth"), "violated");
    assert_eq!(answer.text("rows/3/cells/1/decided/truth"), "satisfied");
    assert_eq!(answer.text("contact_profile/name"), "round-newton");
}

#[test]
fn what_a_mission_states_is_refused_beside_it_and_so_is_what_it_cannot_ask() {
    let dir = folder("");
    fs::write(dir.join("m.ftask"), slope("0.8")).unwrap();
    let ask = |verb: &str, more: &[(&str, Tree)]| {
        let mut args = vec![("design", text("slider.xml")), ("mission", text("m.ftask"))];
        if verb == "sim.run" {
            args.push(("tier", text("referee")));
        }
        args.extend(more.iter().cloned());
        refusal(call(&dir, verb, &args, key("a")))
    };
    for (verb, argument, value) in [
        ("sim.run", "scene", text("flat")),
        ("sim.run", "seconds", text("1")),
        ("sim.run", "worlds", num(2)),
        ("eval.run", "task", text("two-latch")),
        ("eval.run", "controller", text("fixture:latch-in-law")),
        // It slides where it should hold, so it cannot judge a slope.
        ("eval.run", "contact_profile", text("round-newton")),
    ] {
        let (code, pointer, _) = ask(verb, &[(argument, value)]);
        assert_eq!(
            (code.as_str(), pointer),
            ("FROB-REF-802", format!("/{argument}"))
        );
    }
    let start = r#""start":{"segment":1}"#;
    for (from, to, why) in [
        (start, r#""start":{"segment":2}"#, "world.start.segment"),
        (start, r#""start":{"moving":true}"#, "world.start.moving"),
        ("0.8", "0.8kg", "world.friction: 0.8kg"),
        ("body.moved", "body.moves", "body.moved"),
    ] {
        fs::write(dir.join("m.ftask"), slope("0.8").replace(from, to)).unwrap();
        let (code, pointer, text) = ask("eval.run", &[]);
        assert_eq!(
            (code.as_str(), pointer.as_str()),
            ("FROB-REF-802", "/mission")
        );
        assert!(text.contains(why), "{text}");
    }
    assert!(!dir.join("ledger.db").exists());
}

/// Robots, mission and options of `eval run` on four worlds, some of which the box passes.
fn four_worlds(dir: &Path) -> Vec<(&'static str, Tree)> {
    let ranges = r#""randomization":{"friction":{"range":["0.05","0.3"]}}"#;
    fs::write(dir.join("m.ftask"), with(&slope("0.2"), ranges)).unwrap();
    vec![
        ("design", text("slider.xml")),
        ("mission", text("m.ftask")),
        ("controller", text("none")),
        ("worlds", num(4)),
        ("run_seed", text("1")),
    ]
}

/// RC2-06: the class says whether this request ran the episodes, not what the ledger holds.
#[test]
fn an_answer_is_tested_only_if_every_cell_gives_the_same_bits_again() {
    let dir = folder("");
    let plain = four_worlds(&dir);
    let mut twice = plain.clone();
    twice.push(("verify", Tree::Bool(true)));

    let once = call(&dir, "eval.run", &plain, key("a")).unwrap();
    assert_eq!((once.exit, once.count("ran")), (0, 4));
    assert_eq!((once.class.as_str(), once.synthetic), ("Estimated", true));
    assert!(once.result.get("verified").is_none());

    // The four results from the ledger are run again too.
    let found = call(&dir, "eval.run", &twice, key("b")).unwrap();
    assert_eq!((found.exit, found.class.as_str()), (0, "Tested"));
    assert!(!found.synthetic);
    assert_eq!(
        ["found", "ran", "verified/cells"].map(|n| found.count(n)),
        [4, 0, 4]
    );
    assert!(found.count("verified/steps") > 0);
    assert_eq!(found.at("result_id"), once.at("result_id"));
    assert_eq!(found.at("rows"), once.at("rows"));
    // The same key gives the same answer, but nothing ran for it.
    let kept = call(&dir, "eval.run", &twice, key("b")).unwrap();
    assert_eq!((kept.new, kept.class.as_str()), (false, "Estimated"));
    assert_eq!(kept.result, found.result);

    // Without a ledger both rounds run, and make the same.
    let dir = folder("");
    four_worlds(&dir);
    let anew = call(&dir, "eval.run", &twice, key("a")).unwrap();
    assert_eq!((anew.exit, anew.class.as_str()), (0, "Tested"));
    assert_eq!(
        ["found", "ran", "verified/cells"].map(|n| anew.count(n)),
        [0, 4, 4]
    );
    assert_eq!(anew.ends(), once.ends());
}

#[test]
fn a_result_that_nobody_ran_is_found_out_and_never_tested() {
    let dir = folder("");
    let mut args = four_worlds(&dir);
    let first = call(&dir, "eval.run", &args, key("a")).unwrap();
    let name = first.text("rows/2/cell").to_owned();
    let other = dir.join("invented");
    fs::create_dir_all(&other).unwrap();
    for file in ["slider.xml", "m.ftask"] {
        fs::copy(dir.join(file), other.join(file)).unwrap();
    }
    // Another ledger with the same four cells, one of which says that the box did the opposite.
    let cell_id: frob_arena::cells::CellId = name.parse().unwrap();
    let honest = ChronicleCells::open(&dir.join("ledger.db")).unwrap();
    let cell = honest.cell(&cell_id).unwrap().unwrap();
    let mut record = honest.record(&cell_id).unwrap().unwrap();
    record.status = match record.status {
        Status::Completed => Status::FailedTask,
        _ => Status::Completed,
    };
    drop(honest);
    let mut store = ChronicleCells::open(&other.join("ledger.db")).unwrap();
    let done = Done {
        id: cell_id,
        cell,
        record,
    };
    assert!(store.insert(&[done]).unwrap().is_empty());
    drop(store);

    // Whoever does not look again takes it for a result.
    let believed = call(&other, "eval.run", &args, key("a")).unwrap();
    assert_eq!((believed.count("found"), believed.count("ran")), (1, 3));
    assert_eq!(believed.class, "Estimated");
    assert_ne!(believed.at("rows/2/status"), first.at("rows/2/status"));

    args.push(("verify", Tree::Bool(true)));
    let (code, _, why) = refusal(call(&other, "eval.run", &args, key("b")));
    assert_eq!(code, "FROB-REF-902");
    assert!(why.starts_with(&name), "{why}");
}

#[test]
fn a_second_round_that_does_not_fit_leaves_the_answer_estimated() {
    let dir = folder("");
    let mut args = four_worlds(&dir);
    args.push(("verify", Tree::Bool(true)));
    let estimate = |cells: u64| CommonArgs {
        estimate_only: true,
        ..budget("e", "cells", cells)
    };
    for (cells, again) in [(7, 0), (8, 4)] {
        let answer = call(&dir, "eval.run", &args, estimate(cells)).unwrap();
        assert_eq!(answer.count("estimate/to_run"), 4);
        assert_eq!(answer.count("estimate/to_run_again"), again, "{cells}");
    }

    // Seven cells hold the first round and not the second.
    let short = call(&dir, "eval.run", &args, budget("a", "cells", 7)).unwrap();
    assert_eq!((short.exit, short.class.as_str()), (2, "Estimated"));
    assert_eq!(short.at("complete"), &Tree::Bool(true));
    assert_eq!((short.count("ran"), short.count("verified/cells")), (4, 0));
    let finish = short.text("finish");
    assert!(
        finish.contains(" --verify ") && finish.contains(" --key a-on "),
        "{finish}"
    );
    // The results are there, but the time is up before one of them has run again.
    let late = CommonArgs {
        budget: Some(object([("wall_s", num(1e-9))])),
        ..key("b")
    };
    let late = call(&dir, "eval.run", &args, late).unwrap();
    assert_eq!((late.exit, late.class.as_str()), (2, "Estimated"));
    assert_eq!((late.count("found"), late.count("ran")), (4, 0));
    assert_eq!(late.count("verified/cells"), 0);
    late.text("finish");

    let whole = call(&dir, "eval.run", &args, budget("a-on", "cells", 4)).unwrap();
    assert_eq!((whole.exit, whole.class.as_str()), (0, "Tested"));
    assert!(whole.result.get("finish").is_none());

    // Two cells do not even hold the first round.
    let dir = folder("");
    four_worlds(&dir);
    let cut = call(&dir, "eval.run", &args, budget("a", "cells", 2)).unwrap();
    assert_eq!((cut.exit, cut.class.as_str()), (2, "Estimated"));
    assert_eq!(cut.at("complete"), &Tree::Bool(false));
    assert_eq!((cut.count("ran"), cut.count("verified/cells")), (2, 0));
}

/// How warm its motors start decides a cell too, and is measured before the first one runs.
#[test]
fn a_second_round_warms_the_motors_up_again() {
    let dir = folder("");
    let cards = [("motor_card", "hub-motor"), ("battery", "li-ion-24v")];
    let robot = Design::new(Family::Cart).unwrap().edited(&cards).unwrap().0;
    let robot = robot.canonical_bytes().unwrap();
    fs::write(dir.join("cart.fbot"), robot.as_bytes()).unwrap();
    let world = r#""family":"slope","slope":"10deg","friction":"0.8","start":{"segment":1},"duration":"1h""#;
    let cool = r#""channel":"winding.temperature","comparator":"<=","threshold":"150degC","scale":"100degC""#;
    fs::write(dir.join("m.ftask"), mission(world, cool)).unwrap();
    let args = [
        ("design", text("cart.fbot")),
        ("mission", text("m.ftask")),
        ("controller", text("none")),
        ("worlds", num(1)),
        ("run_seed", text("1")),
        ("verify", Tree::Bool(true)),
    ];
    let answer = call(&dir, "eval.run", &args, key("a")).unwrap();
    assert_eq!((answer.exit, answer.class.as_str()), (0, "Tested"));
    let [first, second] = ["speed/steps", "verified/steps"].map(|name| answer.count(name));
    assert!(first > answer.count("rows/0/steps"), "{first}");
    assert_eq!(first, second);
}

/// Nothing says what success is for these, or this program made it up.
#[test]
fn only_a_mission_can_be_tested() {
    let dir = folder(FIVE);
    let args = [("cells", text("plan.jsonl")), ("verify", Tree::Bool(true))];
    let (code, pointer, why) = refusal(call(&dir, "eval.run", &args, key("a")));
    assert_eq!(
        (code.as_str(), pointer.as_str()),
        ("FROB-REF-802", "/verify")
    );
    assert!(why.starts_with("cell 1 of the plan"), "{why}");
    assert!(!dir.join("ledger.db").exists());

    four_worlds(&dir);
    let line = |world: u64| {
        format!(
            "{{\"design\":\"slider.xml\",\"mission\":\"m.ftask\",\"controller\":\"none\",\"run_seed\":1,\"world\":{world}}}\n"
        )
    };
    fs::write(
        dir.join("plan.jsonl"),
        format!("{}{}{}", line(0), line(3), line(0)),
    )
    .unwrap();
    let ran = call(&dir, "eval.run", &args, key("a")).unwrap();
    assert_eq!((ran.exit, ran.class.as_str()), (0, "Tested"));
    assert_eq!(
        ["cells", "ran", "verified/cells"].map(|n| ran.count(n)),
        [2, 2, 2]
    );
}
