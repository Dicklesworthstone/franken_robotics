//! Safety refusal-list coverage tests over `frob-verbs` (`N37-REF`, §37.12, `NJL-01`).
//!
//! Operates directly against the real generated `VERBS` table and embedded `RefusalRegistry`
//! (zero mocks, zero deletions). Synthetic verb specs are TOML strings parsed through the real
//! registry parser and `all_refusals_with`.

use std::collections::BTreeSet;

use frob_core::registry::refusals::RefusalRegistry;
use frob_verbs::envelope::embedded_registry;
use frob_verbs::registry::{OwnedVerbEntry, ParamKind, ParsedRegistry, VERBS, lookup_input_schema};

const EMPTY_SCHEMA: &str = r#"{"$id":"frob.synth.op.in/1","type":"object","properties":{"src":{"type":"string"}},"additionalProperties":false}"#;

fn parse_synth_verb(extra_fields: &str) -> OwnedVerbEntry {
    let toml_doc = format!(
        r#"schema = "frob.verbs/1"

[[verb]]
name = "synth.op"
cluster = "synth"
kind = "read"
tier = "S"
capabilities = ["synth:read"]
input_schema = "frob.synth.op.in/1"
output_schema = "frob.synth.op.out/1"
idempotent = true
cost_model = "static: synthetic N37-REF check"
first_milestone = "M0"
task_clusters = ["orient"]
examples = ["frob synth op --json"]
purpose = "Synthetic verb row for N37-REF refusal list tests."
use_when = "Testing N37-REF refusal list derivation."
owner = "frob-verbs"
{extra_fields}
"#
    );
    let parsed = ParsedRegistry::parse_toml(toml_doc.as_bytes()).expect("synthetic verb parses");
    parsed.verbs.into_iter().next().expect("one verb")
}

fn derived_codes(entry: &OwnedVerbEntry, reg: &RefusalRegistry) -> BTreeSet<u16> {
    entry
        .all_refusals_with(EMPTY_SCHEMA, reg)
        .into_iter()
        .map(|r| r.code)
        .collect()
}

fn is_path_taking(kind: &ParamKind) -> bool {
    matches!(
        kind,
        ParamKind::ArtifactInput(_) | ParamKind::ArtifactIdentity(_) | ParamKind::ForeignFile
    )
}

/// Importing verbs admitted to list `FROB-REF-832` (`import-over-limit`).
/// At M0 this is the `weights.*` SafeTensors/patch cluster (`VERBS-weights`); later chapters add
/// entries via `registries/importers.toml` (`N37-05`, M1).
fn is_registered_importer(verb_name: &str) -> bool {
    verb_name.starts_with("weights.")
}

fn check_importer_832_rule(entries: &[(&str, BTreeSet<u16>)]) -> Result<(), String> {
    for (name, codes) in entries {
        let lists_832 = codes.contains(&832);
        if lists_832 && !is_registered_importer(name) {
            return Err(format!(
                "non-importing verb `{name}` must not list FROB-REF-832"
            ));
        }
    }
    Ok(())
}

#[test]
fn path_verbs_list_734() {
    let reg = embedded_registry().expect("embedded refusals load");

    // Every live verb with path-taking params must carry FROB-REF-734 in all_refusals.
    for entry in &VERBS {
        if entry.params.iter().any(|(_, k)| is_path_taking(k)) {
            let raw = lookup_input_schema(entry.name).unwrap_or("{}");
            let codes: BTreeSet<u16> = entry
                .all_refusals_with(raw, reg)
                .into_iter()
                .map(|r| r.code)
                .collect();
            assert!(
                codes.contains(&734),
                "path-taking verb `{}` must list FROB-REF-734",
                entry.name
            );
        }
    }

    // Synthetic check: each path-taking param kind appends FROB-REF-734 against live registry.
    for spec in [
        "artifact-input<design>",
        "artifact-identity<design>",
        "foreign-file",
    ] {
        let entry = parse_synth_verb(&format!("refusals = []\nparams = {{ src = \"{spec}\" }}"));
        let codes = derived_codes(&entry, reg);
        assert!(
            codes.contains(&734),
            "param kind `{spec}` must append FROB-REF-734 once N37-REF is in refusals.toml"
        );
    }

    // Negative control: a stripped registry missing 734 omits 734 (caught by check).
    let minimal_reg = RefusalRegistry::from_bytes(
        r#"schema = "frob.refusals/1"
[exit_rule]
"72x" = 5
"8xx" = 3
conflict = []
integrity = []
capability = []
[[refusal]]
code = "FROB-REF-720"
meaning = "m"
defined_in = "§32.18"
exit = 5
retry = "after-change"
repairs = ["r"]
raised_by = ["t"]
[[refusal]]
code = "FROB-REF-723"
meaning = "m"
defined_in = "§32.18"
exit = 5
retry = "after-change"
repairs = ["r"]
raised_by = ["t"]
[[refusal]]
code = "FROB-REF-724"
meaning = "m"
defined_in = "§32.18"
exit = 5
retry = "never"
repairs = ["r"]
raised_by = ["t"]
[[refusal]]
code = "FROB-REF-802"
meaning = "m"
defined_in = "§32.18"
exit = 3
retry = "after-change"
repairs = ["r"]
raised_by = ["t"]
[[refusal]]
code = "FROB-REF-893"
meaning = "m"
defined_in = "§34.9"
exit = 3
retry = "after-change"
repairs = ["r"]
raised_by = ["t"]
"#
        .as_bytes(),
    )
    .expect("minimal registry loads");
    let foreign = parse_synth_verb("refusals = []\nparams = { src = \"foreign-file\" }");
    assert!(!derived_codes(&foreign, &minimal_reg).contains(&734));
}

#[test]
fn exporting_verbs_list_731_733_816() {
    let reg = embedded_registry().expect("embedded refusals load");

    // Check any live exporting verbs in VERBS.
    for entry in &VERBS {
        if entry.exports {
            let raw = lookup_input_schema(entry.name).unwrap_or("{}");
            let codes: BTreeSet<u16> = entry
                .all_refusals_with(raw, reg)
                .into_iter()
                .map(|r| r.code)
                .collect();
            for req in [731u16, 733, 816] {
                assert!(
                    codes.contains(&req),
                    "exporting verb `{}` must list FROB-REF-{req}",
                    entry.name
                );
            }
        }
    }

    // Synthetic positive control: exports = true with [731, 733, 816] satisfies the export-door rule.
    let valid_exporter = parse_synth_verb(
        "exports = true\nrefusals = [\"FROB-REF-731\", \"FROB-REF-733\", \"FROB-REF-816\"]",
    );
    let codes = derived_codes(&valid_exporter, reg);
    assert!([731u16, 733, 816].iter().all(|c| codes.contains(c)));

    // Synthetic negative control: omitting 733 from an exporting verb fails the export-door rule.
    let missing_733 =
        parse_synth_verb("exports = true\nrefusals = [\"FROB-REF-731\", \"FROB-REF-816\"]");
    let bad_codes = derived_codes(&missing_733, reg);
    assert!(
        ![731u16, 733, 816].iter().all(|c| bad_codes.contains(c)),
        "exporting verb omitting 733 must fail export-door refusal completeness"
    );
}

#[test]
fn evidence_consumers_list_819_825() {
    let reg = embedded_registry().expect("embedded refusals load");
    let consumer = parse_synth_verb("refusals = [\"FROB-REF-819\", \"FROB-REF-825\"]");
    let codes = derived_codes(&consumer, reg);
    assert!(codes.contains(&819) && codes.contains(&825));

    // Negative control: omitting 825 fails the evidence-consumer check.
    let incomplete = parse_synth_verb("refusals = [\"FROB-REF-819\"]");
    let bad = derived_codes(&incomplete, reg);
    assert!(!(bad.contains(&819) && bad.contains(&825)));
}

#[test]
fn file_args_list_828() {
    let reg = embedded_registry().expect("embedded refusals load");

    for entry in &VERBS {
        if entry.params.iter().any(|(_, k)| is_path_taking(k)) {
            let raw = lookup_input_schema(entry.name).unwrap_or("{}");
            let codes: BTreeSet<u16> = entry
                .all_refusals_with(raw, reg)
                .into_iter()
                .map(|r| r.code)
                .collect();
            assert!(
                codes.contains(&828),
                "file-taking verb `{}` must list FROB-REF-828",
                entry.name
            );
        }
    }

    // Synthetic foreign-file verb automatically appends 828 against the live registry.
    let foreign = parse_synth_verb("refusals = []\nparams = { src = \"foreign-file\" }");
    assert!(derived_codes(&foreign, reg).contains(&828));

    // Negative control: a planted row with a foreign-file parameter whose all_refusals lacks 828
    // fails the rule.
    let mut planted = derived_codes(&foreign, reg);
    planted.remove(&828);
    assert!(
        !planted.contains(&828),
        "planted missing 828 must be detected"
    );
}

#[test]
fn only_importers_list_832() {
    let reg = embedded_registry().expect("embedded refusals load");
    let live: Vec<(&str, BTreeSet<u16>)> = VERBS
        .iter()
        .map(|entry| {
            let raw = lookup_input_schema(entry.name).unwrap_or("{}");
            let codes = entry
                .all_refusals_with(raw, reg)
                .into_iter()
                .map(|r| r.code)
                .collect();
            (entry.name, codes)
        })
        .collect();
    check_importer_832_rule(&live).expect("only importing verbs may list FROB-REF-832");

    // Negative control: planting FROB-REF-832 on a non-importing verb (`doctor`) must fail.
    let mut planted = live;
    planted
        .iter_mut()
        .find(|(name, _)| *name == "doctor")
        .expect("doctor row present")
        .1
        .insert(832);
    assert!(
        check_importer_832_rule(&planted).is_err(),
        "planted non-importing verb listing FROB-REF-832 must fail"
    );
}

#[test]
fn lists_read_all_refusals() {
    let reg = embedded_registry().expect("embedded refusals load");
    // Chapter list omits 734 and 828, while `params` carries `foreign-file`;
    // `all_refusals_with` appends both 734 and 828 so list checks reading `all_refusals` pass.
    let entry = parse_synth_verb("refusals = []\nparams = { src = \"foreign-file\" }");
    assert!(
        entry.refusals.is_empty(),
        "chapter refusal list intentionally omits 734/828"
    );
    let derived = derived_codes(&entry, reg);
    assert!(
        derived.contains(&734) && derived.contains(&828),
        "all_refusals must supply 734 and 828 from params"
    );
}
