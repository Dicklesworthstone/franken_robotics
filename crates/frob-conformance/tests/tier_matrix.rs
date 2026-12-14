//! N38a-03. Synthetic registrations below exercise the join only. The live check
//! always uses the same tables and registries as the runner.
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::workspace_root;
use frob_conformance::tier_matrix::{self, Cell, Evidence, Report, Status, evaluate, parse};
use frob_conformance::tiers::{Entry, Milestone, Tier, builtins};
use frob_core::testkit::registry::{CONTROLS_PATH, RELATIONS_PATH};

const SEED: &str = include_str!("../registry/tier_matrix.toml");
const PHYLUM: &str = "families-of-bodies/G5";

fn gates() -> &'static GateRegistry {
    static GATES: OnceLock<GateRegistry> = OnceLock::new();
    GATES.get_or_init(|| GateRegistry::load(&workspace_root()).unwrap())
}

fn cell(key: &str) -> Cell {
    parse(SEED.as_bytes(), gates())
        .unwrap()
        .into_iter()
        .find(|c| c.key() == key)
        .unwrap()
}

fn entry(id: &'static str, tier: Tier) -> Entry {
    Entry {
        id,
        tier,
        gates: &["GATE-PHYLUM-02"],
        milestone: Milestone::M2,
        ..builtins::g5_table().unwrap().entries()[0]
    }
}

fn probe(mut c: Cell, e: Entry, evidence: &Evidence) -> Report {
    c.entry = e.id.to_owned();
    evaluate(vec![c], Milestone::M2, gates(), &[e], evidence)
}

#[test]
#[allow(clippy::print_stdout)]
fn current_milestone_bindings() -> Result<(), String> {
    let report = tier_matrix::current(&workspace_root())?;
    println!("{report}");
    report.require_bound()
}

#[test]
fn matrix_has_54_cells() {
    let rows = parse(SEED.as_bytes(), gates()).unwrap();
    assert_eq!(rows.len(), 54);
    assert_eq!(rows.iter().filter(|c| c.entry != "—").count(), 52);
    let absences: Vec<_> = rows
        .iter()
        .filter(|c| c.entry == "—")
        .map(Cell::key)
        .collect();
    assert_eq!(absences, ["blinded-qualification/G2", "clock-contract/G2"]);
    for (key, text) in [
        ("families-of-bodies/G1", "86,185, 500,500 and 92"),
        ("clock-contract/G1", "1,200"),
        ("transactional-step/G4", "10⁵"),
        ("calibration-against-reality/G0", "19/21"),
        ("counterfactual-debugging/G2", "1,024"),
    ] {
        assert!(
            rows.iter()
                .any(|r| r.key() == key && r.statement.contains(text)),
            "{key}"
        );
    }
}

#[test]
fn deleted_or_duplicated_cell_fails() {
    let (short, tail) = SEED.rsplit_once("[[cell]]").unwrap();
    let err = parse(short.as_bytes(), gates()).unwrap_err();
    assert!(
        err.contains("53 cells") && err.contains("transactional-step/G5"),
        "{err}"
    );
    let duplicate = format!("{SEED}\n[[cell]]{tail}");
    assert!(
        parse(duplicate.as_bytes(), gates())
            .unwrap_err()
            .contains("duplicate cell")
    );
}

#[test]
fn due_unbound_fails() {
    let registered = entry("det:families-of-bodies@host", Tier::G5Determinism);
    let run = |at, entries: &[Entry]| {
        evaluate(
            vec![cell(PHYLUM)],
            at,
            gates(),
            entries,
            &Evidence::default(),
        )
    };
    assert_eq!(run(Milestone::M1, &[]).0[0].1, Status::NotYetDue);
    let good = run(Milestone::M2, &[registered]);
    assert_eq!(good.0[0].1, Status::Bound);
    good.require_bound().unwrap();
    let gap = run(Milestone::M2, &[]).require_bound().unwrap_err();
    assert!(
        gap.contains("reason=due-unbound") && gap.contains("due-unbound: families-of-bodies/G5"),
        "{gap}"
    );
}

#[test]
fn wrong_tier_binding_reported() {
    let wrong = builtins::g1_table().unwrap().entries()[0];
    let report = probe(cell("families-of-bodies/G4"), wrong, &Evidence::default());
    let err = report.require_bound().unwrap_err();
    assert!(
        err.contains("families-of-bodies/G4") && err.contains("wrong tier"),
        "{err}"
    );
}

#[test]
fn absence_needs_reason() {
    let blank = SEED.replace("no external oracle exists for the lane", " ");
    let err = parse(blank.as_bytes(), gates()).unwrap_err();
    assert!(
        err.contains("blinded-qualification/G2") && err.contains("absence reason"),
        "{err}"
    );
    let extra = SEED.replace("det:families-of-bodies@host", "—");
    assert!(
        parse(extra.as_bytes(), gates())
            .unwrap_err()
            .contains(PHYLUM)
    );
}

#[test]
fn narrowed_gate_must_exist_in_family() {
    for gate in [
        "GATE-AUGUR-01",
        "GATE-PHYLUM-999",
        "GATE-PHYLUM-01",
        "GATE-PHYLUM-0…",
    ] {
        let bad = SEED.replacen("GATE-PHYLUM-…", gate, 1);
        assert!(
            parse(bad.as_bytes(), gates())
                .unwrap_err()
                .contains("families-of-bodies/G0"),
            "{gate}"
        );
    }
    let mut narrow = cell(PHYLUM);
    narrow.gate = "GATE-PHYLUM-03".into();
    assert_eq!(narrow.gate_milestone(gates()).unwrap(), Milestone::M2);
    let same_family = entry("det:families-of-bodies@host", Tier::G5Determinism);
    let report = probe(narrow, same_family, &Evidence::default());
    assert!(
        report
            .require_bound()
            .unwrap_err()
            .contains("gate mismatch")
    );
}

#[test]
fn seed_milestone_is_family_minimum() {
    let mut data = String::from("schema = \"frob.gates/1\"\n");
    for (id, at) in [("01", "M2"), ("02", "M1")] {
        data.push_str(&format!(
            r#"
[[gate]]
id = "GATE-PHYLUM-{id}"
claim = "known-answer"
claim_id = "GATE-PHYLUM-{id}"
section = "17"
threshold = "exact"
milestone = "{at}"
tier = ["G5:host"]
controls = []
"#
        ));
    }
    let synthetic = GateRegistry::parse_str(&data, "gates.toml").unwrap();
    let mut c = cell(PHYLUM);
    assert_eq!(c.gate_milestone(&synthetic).unwrap(), Milestone::M1);
    c.gate = "GATE-PHYLUM-01".into();
    assert_eq!(c.gate_milestone(&synthetic).unwrap(), Milestone::M2);
}

#[test]
fn printout_regenerates() {
    let render = || tier_matrix::current(&workspace_root()).unwrap().to_string();
    let first = render();
    assert_eq!(first.lines().count(), 55);
    assert!(first.contains("clock-contract/G2\t—\t"));
    assert!(first.contains("the contract is exact arithmetic"));
    assert_eq!(first.as_bytes(), render().as_bytes());
}

#[test]
fn g3_cell_before_relations_not_evaluated() {
    for (key, tier, id) in [
        (
            "families-of-bodies/G3",
            Tier::G3Metamorphic,
            "mr:MR-02@host",
        ),
        (
            "families-of-bodies/G4",
            Tier::G4Chaos,
            "ch:capacity:overflow@host",
        ),
    ] {
        let report = probe(cell(key), entry(id, tier), &Evidence::default());
        assert_eq!(report.0[0].1, Status::NotEvaluated);
        assert!(
            report
                .to_string()
                .contains(&format!("{key}\tnot-evaluated\t"))
        );
        assert!(report.require_bound().is_err());
    }
}

#[test]
fn g1_requires_a_known_answer_at_the_entry_site() {
    let e = entry("ka:KA-001@host", Tier::G1KnownAnswers);
    let check = |ev: &Evidence| probe(cell("families-of-bodies/G1"), e, ev);
    assert!(
        check(&Evidence::default())
            .require_bound()
            .unwrap_err()
            .contains("G1 known answer")
    );
    let live = Evidence::load(&workspace_root()).unwrap();
    check(&live).require_bound().unwrap();
    let wrong = Entry {
        id: "ka:KA-001@cuda",
        site: frob_conformance::tiers::Site::Cuda,
        ..e
    };
    assert!(
        probe(cell("families-of-bodies/G1"), wrong, &live)
            .require_bound()
            .is_err()
    );
}

#[test]
fn registered_mutation_and_chaos_family_are_required_when_present() {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::var_os("BIG_SCRATCH")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join(format!("tier-matrix-{}-{timestamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::create_dir_all(root.join(RELATIONS_PATH).parent().unwrap()).unwrap();
    fs::write(
        root.join(RELATIONS_PATH),
        r#"
[[relation]]
id = "MR-02"
source = ["INV-PHYLUM-02"]
statement = "same world alone"
sites = ["host"]
compare = "bits"
entry = "mr:MR-02"
owner = "N38a-16"
due = "M2"
mutation = { name="index", text="wrong index", control="NC-9997", feature="nc-9997" }
"#,
    )
    .unwrap();
    assert!(
        Evidence::load(&root)
            .err()
            .unwrap()
            .contains("relation-without-control")
    );
    fs::write(
        root.join(CONTROLS_PATH),
        r#"
[[control]]
id = "NC-9997"
seed = "MR-02"
gate = ["GATE-GAUNT-03"]
kind = "mutation"
target = "frob-conformance::tier_matrix"
defect = "wrong index"
expect = "MR-02 fails"
feature = "nc-9997"
due = "M2"
"#,
    )
    .unwrap();
    let points = root.join("crates/frob-conformance/chaos/points.toml");
    fs::create_dir_all(points.parent().unwrap()).unwrap();
    fs::write(points, "[[point]]\nfamily = \"capacity\"\n").unwrap();
    let evidence = Evidence::load(&root).unwrap();
    for (key, tier, valid, missing) in [
        (
            "families-of-bodies/G3",
            Tier::G3Metamorphic,
            "mr:MR-02@host",
            "mr:MR-03@host",
        ),
        (
            "families-of-bodies/G4",
            Tier::G4Chaos,
            "ch:capacity:overflow@host",
            "ch:device:lost@host",
        ),
    ] {
        probe(cell(key), entry(valid, tier), &evidence)
            .require_bound()
            .unwrap();
        assert!(matches!(
            probe(cell(key), entry(missing, tier), &evidence).0[0].1,
            Status::DueUnbound(_)
        ));
    }
}
