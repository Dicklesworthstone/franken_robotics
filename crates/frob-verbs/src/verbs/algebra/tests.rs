use super::*;
use crate::{
    dispatch::{InputSchema, Pipeline, Request, RunTier},
    envelope::{Outcome, RefusalFields, Schema, embedded_registry},
    registry::{lookup, lookup_schema, parse_arguments},
};

const VERB: &str = "algebra.irreps";
const Q8: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/irreps/q8_regular.json"
));
const OVERSIZE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/irreps/oversize.json"
));

fn prepare(args: Tree) -> Tree {
    let entry = lookup(VERB).unwrap();
    let registry = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let input = InputSchema::compile_for(entry, &schema, registry).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [(VERB.to_owned(), input)].into(),
        registry.clone(),
    );
    let req = pipeline
        .prepare(&Request::new(VERB, args))
        .unwrap()
        .unwrap();
    assert_eq!(req.run_tier, RunTier::Cpu);
    req.args
}

fn response(args: Tree) -> Tree {
    let args = prepare(args);
    let env = inspect(&args).unwrap();
    assert!(matches!(env.outcome(), Outcome::Completed { .. }));
    assert_eq!(env.verb(), VERB);
    let bytes = env.to_canonical().unwrap();
    assert_eq!(
        bytes.as_bytes(),
        inspect(&args).unwrap().to_canonical().unwrap().as_bytes()
    );
    let reply = Tree::parse(bytes.as_bytes()).unwrap();
    assert_eq!(
        reply.get("evidence").unwrap().get("reality"),
        Some(&text("no-claim"))
    );
    let raw = lookup_schema("frob.algebra.irreps.out/1").unwrap();
    let schema = Schema::compile(Tree::parse(raw.as_bytes()).unwrap()).unwrap();
    schema.validate(reply.get("result").unwrap()).unwrap();
    reply
}

fn result(args: Tree) -> Tree {
    response(args).get("result").unwrap().clone()
}

fn cli(tokens: &[&str]) -> Tree {
    let raw = lookup_schema("frob.algebra.irreps.in/1").unwrap();
    let schema = Tree::parse(raw.as_bytes()).unwrap();
    let args = tokens.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    parse_arguments(&schema, &[], &args).unwrap()
}

#[test]
fn output_example_is_the_actual_trivial_representation() {
    let doc = Tree::parse(
        lookup_schema("frob.algebra.irreps.out/1")
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    let example = &doc.get("examples").unwrap().as_array().unwrap()[0];
    let actual = result(cli(&["C1"]));
    assert_eq!(
        actual.to_canonical().unwrap().as_bytes(),
        example.to_canonical().unwrap().as_bytes(),
        "{actual:?}"
    );
}

#[test]
fn family_forms_agree() {
    let a = cli(&["C2xC2", "--rep", "permutation:4"]);
    let b = cli(&["--family", "C2xC2", "--rep", "permutation:4"]);
    assert_eq!(
        a.to_canonical().unwrap().as_bytes(),
        b.to_canonical().unwrap().as_bytes()
    );
    let reply = result(a);
    assert_eq!(
        reply.to_canonical().unwrap().as_bytes(),
        result(b).to_canonical().unwrap().as_bytes()
    );
    assert_eq!(reply.get("free_parameters"), Some(&num(4)));
    let rows = reply
        .get("input")
        .unwrap()
        .get("constituents")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|v| v.get("type")==Some(&text("real")) && v.get("multiplicity")==Some(&num(1))));
}

fn count(
    family: &str,
    rep: &str,
    free: usize,
    dense: usize,
    real: usize,
    pairs: usize,
    copies: usize,
) -> Tree {
    let r = result(cli(&[family, "--rep", rep]));
    assert_eq!(r.get("free_parameters"), Some(&num(free)));
    assert_eq!(r.get("reynolds_rank"), Some(&num(free)));
    assert_eq!(r.get("unconstrained_parameters"), Some(&num(dense)));
    assert_eq!(
        r.get("parameter_ratio"),
        Some(&text(format!("{free}/{dense}")))
    );
    assert_eq!(r.get("bias_parameters"), Some(&num(copies)));
    assert_eq!(r.get("input"), r.get("output"));
    let parts = r
        .get("input")
        .unwrap()
        .get("constituents")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(parts.len(), real + pairs);
    assert_eq!(
        parts
            .iter()
            .filter(|p| p.get("type") == Some(&text("complex")))
            .count(),
        pairs
    );
    assert!(
        parts
            .iter()
            .all(|p| p.get("multiplicity") == Some(&num(copies)))
    );
    r
}

#[test]
fn c3_commutant_is_three() {
    let r = count("C3", "permutation:3", 3, 9, 1, 1, 1);
    assert_eq!(r.get("indicators"), Some(&numbers([1, 0, 0])));
}

#[test]
fn c2xc2_regular_64_is_16384() {
    count("C2xC2", "regular*64", 16_384, 65_536, 4, 0, 64);
}

#[test]
fn labelled_projector_traces_disambiguate_conjugates() {
    let r = result(cli(&["C3", "--in", "natural", "--out", "regular*2"]));
    let rows = r.get("character_table").unwrap().as_array().unwrap();
    let index = |value: &Tree| usize::try_from(value.as_int53().unwrap()).unwrap();
    let cycle = index(&r.get("generator_indices").unwrap().as_array().unwrap()[0]);
    let c = index(&r.get("class_map").unwrap().as_array().unwrap()[cycle]);
    let row = rows
        .iter()
        .position(|x| x.as_array().unwrap()[c] == text("z"))
        .unwrap();
    for (key, n) in [("input", 3), ("output", 6)] {
        let space = r.get(key).unwrap();
        let traces = space
            .get("projector_trace_numerators")
            .unwrap()
            .as_array()
            .unwrap();
        let actual = &traces[row].as_array().unwrap()[c];
        assert_eq!(
            space.get("projector_ranks").unwrap().as_array().unwrap()[row],
            num(n / 3)
        );
        if frob_core::planted!(crate::planted::CATALOG, "nc-algebra-irreps") {
            assert_eq!(actual, &text(format!("-{n}-{n}*z")));
        } else {
            assert_eq!(actual, &text(format!("{n}*z")));
        }
    }
}

#[test]
fn d6_slots_is_four() {
    count("D6", "permutation:6", 4, 36, 4, 0, 1);
}

#[test]
fn c6_slots_is_six() {
    count("C6", "permutation:6", 6, 36, 2, 2, 1);
}

#[test]
fn envelope_schema_roundtrip() {
    let r = count("C5", "permutation:5", 5, 25, 1, 2, 1);
    let rows = r.get("character_table").unwrap().as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert!(
        rows.iter()
            .flat_map(|row| row.as_array().unwrap())
            .all(|v| v.as_str().is_some())
    );
    assert!(
        rows.iter()
            .flat_map(|row| row.as_array().unwrap())
            .any(|v| v == &text("-1-z-z^2-z^3"))
    );
    let c1 = result(cli(&["C1", "--rep", "natural"]));
    assert_eq!(c1.get("free_parameters"), Some(&num(1)));
}

#[test]
fn cache_distinguishes_observation_layouts_and_mechanical_actions() {
    for (name, order) in [
        ("velocity-quad-sym", 4),
        ("velocity-quad-front-lidar", 2),
        ("velocity-quad-loaded", 1),
        ("quad-a", 4),
    ] {
        let mech = response(cli(&["--design", name]));
        let group = mech.get("result").unwrap();
        assert_eq!(group.get("group_kind"), Some(&text("mech")));
        assert_eq!(group.get("order"), Some(&num(4)));
        assert!(
            mech.get("warnings")
                .unwrap()
                .to_canonical()
                .unwrap()
                .as_str()
                .contains("does not license weight tying")
        );
        assert!(
            mech.get("next_actions")
                .unwrap()
                .to_canonical()
                .unwrap()
                .as_str()
                .contains("analyze symmetry")
        );
        let obs = response(cli(&["--design", name, "--task", "flat-velocity"]));
        let r = obs.get("result").unwrap();
        assert_eq!(r.get("group_kind"), Some(&text("obs")));
        assert_eq!(r.get("order"), Some(&num(order)));
        assert_eq!(r.get("free_parameters"), Some(&num(120 / order)));
        assert_eq!(r.get("bias_parameters"), Some(&num(8 / order)));
        assert_eq!(obs.get("warnings").unwrap().as_array().unwrap().len(), 0);
        let actions = result(cli(&[
            "--design",
            name,
            "--task",
            "flat-velocity",
            "--in",
            "command",
            "--out",
            "actions",
        ]));
        assert_eq!(actions.get("unconstrained_parameters"), Some(&num(24)));
    }
    let forced = result(cli(&[
        "--design",
        "quad-a",
        "--task",
        "flat-velocity",
        "--group",
        "mech",
        "--in",
        "joint-velocities",
        "--out",
        "actions",
    ]));
    assert_eq!(forced.get("group_kind"), Some(&text("mech")));
    assert_eq!(forced.get("unconstrained_parameters"), Some(&num(64)));
}

fn refusal(args: Tree, expected: &str, terms: [&str; 4]) -> (RefusalFields, Tree) {
    let (code, fields) = match inspect(&prepare(args)) {
        Err(HandlerFault::Refused { code, fields }) => Some((code, fields)),
        _ => None,
    }
    .expect("request must produce a typed refusal");
    assert_eq!(code, expected);
    assert_eq!(fields.repairs.len(), 4);
    for (repair, token) in fields.repairs.iter().zip(terms) {
        assert!(
            repair.action.contains(token),
            "{} is missing {token}",
            repair.action
        );
    }
    let payload = Tree::parse(fields.observed.as_bytes()).unwrap();
    (fields, payload)
}

#[test]
fn q8_refused_214() {
    let args = Tree::parse(Q8).unwrap();
    let (fields, p) = refusal(
        args.clone(),
        "FROB-REF-214",
        ["analyze.symmetry", "subgroup", "radial", "augmentation"],
    );
    assert_eq!(fields.retry, frob_core::refusal::RetryPolicy::Never);
    assert_eq!(p.get("order"), Some(&num(8)));
    assert_eq!(p.get("degree"), Some(&num(2)));
    assert_eq!(p.get("indicator"), Some(&num(-1)));
    assert_eq!(p.get("generators"), args.get("generators"));
    let chars = p.get("character").unwrap().as_array().unwrap();
    assert_eq!(chars.len(), 5);
    assert!(chars.contains(&text("-2")) && chars.contains(&text("2")));
}

#[test]
fn over_cap_refused_214() {
    let op = |images| object([("images", numbers(images)), ("signs", numbers([1; 6]))]);
    let ops = Tree::Arr(vec![op([1, 0, 2, 3, 4, 5]), op([1, 2, 3, 4, 5, 0])]);
    let (fields, p) = refusal(
        object([("generators", ops.clone())]),
        "FROB-REF-214",
        ["mirror", "Tested", "subgroup", "augmentation"],
    );
    assert!(
        fields
            .repairs
            .iter()
            .all(|r| !r.action.contains("defective"))
    );
    assert_eq!(p.get("order"), Some(&num(257)));
    assert_eq!(p.get("generators"), Some(&ops));
}

#[test]
fn oversize_refused_215() {
    let (_, p) = refusal(
        Tree::parse(OVERSIZE).unwrap(),
        "FROB-REF-215",
        ["Rescale", "copies", "degree", "contract"],
    );
    assert_eq!(p.get("cap_bits"), Some(&num(10)));
    assert_eq!(p.get("budget_bits"), Some(&num(11)));
    let ranges = p.get("ranges").unwrap();
    assert_eq!(ranges.get("order"), Some(&num(4)));
    assert_eq!(
        ranges.get("out").unwrap().get("channels"),
        Some(&text("1028"))
    );
}

#[test]
fn separate_generators_include_an_exact_zero_weight_space() {
    let a = r#"[{"images":[0],"signs":[-1]}]"#;
    let b = r#"[{"images":[0],"signs":[1]}]"#;
    let tokens = cli(&["--generators", a, "--in", a, "--out", b]);
    let signed = Tree::parse(a.as_bytes()).unwrap();
    let args = object([
        ("generators", signed.clone()),
        ("in", signed),
        ("out", Tree::parse(b.as_bytes()).unwrap()),
    ]);
    let r = result(args);
    assert_eq!(r.get("group_kind"), Some(&text("declared")));
    assert_eq!(r.get("free_parameters"), Some(&num(0)));
    assert_eq!(r.get("bias_parameters"), Some(&num(1)));
    assert_eq!(r, result(tokens));
}

#[test]
fn bad_sources_and_non_actions_do_not_enter_the_cache() {
    for args in [
        cli(&["C3", "--design", "quad-a"]),
        cli(&[
            "C3", "--rep", "natural", "--in", "natural", "--out", "regular",
        ]),
        cli(&["C3", "--rep", r#"[{"images":[0],"signs":[-1]}]"#]),
        cli(&["C3", "--in", "regular"]),
        cli(&["--design", "quad-a", "--group", "obs"]),
        cli(&["--design", "quad-a", "--rep", "observations"]),
        cli(&["--generators", r#"[{"images":[0,0],"signs":[1,1]}]"#]),
        cli(&["--generators", r#"[{"images":[0],"signs":[0]}]"#]),
    ] {
        assert!(
            matches!(inspect(&args),Err(HandlerFault::Refused{code,..}) if code=="FROB-REF-802"),
            "{args:?}"
        );
    }
}
