#![deny(unsafe_code)]
//! D-2 Reading Rule 4 accepts `kind = "kill"` rows of `registries/gates.toml` (`N10a-01`).
//!
//! A construction may name a kill gate in `gates` or `payoff.gate` (C-12 names `KILL-SKEL-SUBST`).
//! `GateRegistry::get` returns claim rows only, so the rule must also consult `is_kill_gate`.
//! An id that is neither a claim row nor a kill row still fails as `unknown-gate`.
//!
//! Run as: `cargo test -p frob-conformance --test d2_kill_gates`.

use frob_conformance::constructions::{
    CheckOptions, D2Context, D2Finding, D2Reason, check_register, parse_constructions_bytes,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_core::testkit::registry::{self, Controls, KnownAnswers};
use std::collections::BTreeSet;

fn gates_with_kill_row() -> GateRegistry {
    let raw = r#"# synthetic
schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "every pass gate has a caught negative control"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }

[[gate]]
id = "KILL-SAMPLE-01"
kind = "kill"
section = "38.15"
consumers = []
"#;
    GateRegistry::parse_str(raw, GATES_PATH).expect("parse synthetic gates")
}

fn controls() -> Controls {
    let raw = "# synthetic\n\
               schema = \"frob.gauntlet.controls/1\"\n\n\
               [[control]]\n\
               id = \"NC-0001\"\n\
               seed = \"GATE-GAUNT-01\"\n\
               gate = [\"GATE-GAUNT-01\"]\n\
               kind = \"planted-input\"\n\
               target = \"frob-conformance::constructions::check_register\"\n\
               defect = \"synthetic defect\"\n\
               expect = \"fails with expected reason\"\n\
               last_seen = { caught = true, session = \"sess-2026-12-15\", date = \"2026-12-15\" }\n\
               fixture = \"fixtures/gauntlet/v0_empty_controls.toml\"\n\
               due = \"M0\"\n\
               state = \"runnable\"\n";
    Controls::parse_str(raw, "controls.toml").expect("parse synthetic controls")
}

fn row_toml(gates: &str, payoff_gate: &str) -> String {
    format!(
        r#"# synthetic
schema = "frob.constructions/1"

[[construction]]
id = "C-01"
title = "Configuration is a Lie group, and joints are subgroups"
tier = ["S", "F"]
chapters = ["13", "14"]
crates = ["frob-lie", "frob-model"]
contract = "docs/math/TEMPLATE.md"
status = "active"
rust_type = "frob_core::id::Blake3"
verb = "doctor"
failing_test = {{ test = "frob-conformance::g0_doctrine::d2_register_identity", control = "NC-0001" }}
payoff = {{ gate = "{payoff_gate}", measured = "ok", by = "M0" }}
statements = ["C-00.S1"]
known_answers = []
cards = []
gates = [{gates}]
pilot = []
generic_comparator = "rank of constraint Jacobian"
retired_when = ""
"#
    )
}

fn unknown_gate_findings(gates_list: &str, payoff_gate: &str) -> Vec<D2Finding> {
    let root = registry::root().expect("locate workspace root via franken-stack.lock");
    let gates = gates_with_kill_row();
    let controls = controls();
    let known_answers = KnownAnswers::default();
    let verbs: BTreeSet<String> = ["doctor".to_owned()].into_iter().collect();
    let ctx = D2Context {
        gates: &gates,
        controls: &controls,
        known_answers: &known_answers,
        verbs: &verbs,
        theorems: None,
    };
    let toml = row_toml(gates_list, payoff_gate);
    let reg = parse_constructions_bytes(toml.as_bytes(), "kill_gates.toml").expect("parse row");
    check_register(&root, &reg, &ctx, &CheckOptions::synthetic(0))
        .findings
        .into_iter()
        .filter(|f| f.reason == D2Reason::UnknownGate)
        .collect()
}

#[test]
fn registered_kill_row_is_a_known_gate() {
    assert!(gates_with_kill_row().is_kill_gate("KILL-SAMPLE-01"));
    let found = unknown_gate_findings(r#""GATE-GAUNT-01", "KILL-SAMPLE-01""#, "KILL-SAMPLE-01");
    assert!(
        found.is_empty(),
        "a registered kill row must satisfy Reading Rule 4: {found:?}"
    );
}

#[test]
fn absent_kill_id_is_still_unknown() {
    let found = unknown_gate_findings(r#""GATE-GAUNT-01", "KILL-ABSENT-99""#, "KILL-ABSENT-99");
    let fields: Vec<&str> = found.iter().map(|f| f.field.as_str()).collect();
    assert_eq!(
        fields,
        ["gates", "payoff.gate"],
        "an id absent from gates.toml fails in both places: {found:?}"
    );
}
