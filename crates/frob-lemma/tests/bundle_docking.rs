//! Producer checks and an explicit, separately built auditor gate. No auditor
//! parser, arithmetic, hashing, or crate dependency is used by these tests.

#[path = "../examples/support/docking_policy.rs"]
mod docking_policy;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use docking_policy::{ConstructionError, derive_two_gain_policy};
use frob_core::evidence::EvidenceClass;
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, admit};
use frob_core::proof::Ratio;
use frob_lemma::bundle::docking::{
    DockingBundleInput, DockingContext, DockingError, DockingGame, ThresholdPolicy,
    write_docking_bundle,
};
use frob_lemma::bundle::mission::WrittenBundle;

fn q(num: i128, den: i128) -> Ratio {
    Ratio::new(num, den).unwrap()
}

// Hand-written known answer, independent of the example's construction.
fn input() -> DockingBundleInput {
    DockingBundleInput {
        context: DockingContext {
            model: "docking:known-two-gain-game".into(),
            class: EvidenceClass::Certified,
        },
        game: DockingGame {
            gains: vec![Ratio::one(), Ratio::from_int(2)],
            command_bound: q(3, 4),
            reading_error: q(1, 4),
            packet_arrival_time: Ratio::one(),
        },
        policy: ThresholdPolicy {
            probe: q(5, 8),
            threshold: q(7, 8),
            without_packet: [Ratio::zero(); 2],
            reading_le: [q(-1, 4), q(-3, 8)],
            reading_gt: [q(-3, 4), q(1, 8)],
        },
    }
}

fn at<'a, 'raw>(mut value: &'a Json<'raw>, path: &[&str]) -> &'a Json<'raw> {
    for key in path {
        value = &value
            .get(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .value;
    }
    value
}

fn strings(value: &Json<'_>) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn complete_game_and_normative_profile_bind_to_the_canonical_query() {
    let written = write_docking_bundle(&input()).unwrap();
    assert_eq!(write_docking_bundle(&input()).unwrap(), written);
    let bundle = admit(&written.bundle_bytes, &Limits::default()).unwrap();
    let query = admit(&written.query_bytes, &Limits::default()).unwrap();
    assert_eq!(
        bundle.clone().into_canonical().unwrap().as_bytes(),
        written.bundle_bytes
    );
    assert_eq!(
        query.clone().into_canonical().unwrap().as_bytes(),
        written.query_bytes
    );
    assert_eq!(query.value().as_object().unwrap().len(), 7);
    assert_eq!(
        at(bundle.value(), &["proof", "payload"])
            .as_object()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(
        at(query.value(), &["statement"]).as_object().unwrap().len(),
        3
    );
    for field in ["schema", "profile", "game"] {
        let payload =
            frob_core::canon::write_json(at(bundle.value(), &["proof", "payload", field])).unwrap();
        let statement =
            frob_core::canon::write_json(at(query.value(), &["statement", field])).unwrap();
        assert_eq!(payload, statement, "unbound field {field}");
    }
    let game = at(query.value(), &["statement", "game"]);
    assert_eq!(game.as_object().unwrap().len(), 11);
    assert_eq!(strings(at(game, &["gain_support"])), ["1", "2"]);
    for (field, value) in [
        ("gain_persistence", "fixed-per-execution"),
        ("command_bound", "3/4"),
        ("reading_error", "1/4"),
        ("packet_sample_time", "1"),
        ("packet_arrival_time", "1"),
        ("initial_position", "0"),
        ("initial_velocity", "0"),
        ("terminal_position", "1"),
        ("terminal_velocity", "0"),
        ("terminal_comparator", "=="),
    ] {
        assert_eq!(at(game, &[field]).as_str(), Some(value));
    }
    assert_eq!(
        at(bundle.value(), &["claim", "horizon"]).as_str(),
        Some("three-unit-ticks")
    );
    assert_eq!(
        at(bundle.value(), &["domain", "chart"]).as_str(),
        Some("fixed three-tick docking design")
    );
    assert_eq!(
        strings(at(bundle.value(), &["domain", "cell", "lo"])),
        ["0", "1"]
    );
    assert_eq!(
        strings(at(bundle.value(), &["domain", "cell", "hi"])),
        ["0", "1"]
    );
    assert_eq!(
        strings(at(bundle.value(), &["definitions", "clocks"])),
        ["docking-clock"]
    );
    assert_eq!(
        strings(at(bundle.value(), &["definitions", "ports_ordered"])),
        ["actuator"]
    );
    assert_eq!(
        at(bundle.value(), &["definitions", "frame"]).as_str(),
        Some("docking rail 1D, +x toward dock")
    );
    assert!(
        at(bundle.value(), &["assumptions"])
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        at(query.value(), &["assumptions"])
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        strings(at(bundle.value(), &["proof", "primitive_equations"])),
        [
            "v[k+1] = v[k] + gain*u[k]",
            "x[k+1] = x[k] + v[k] + gain*u[k]/2",
            "reading = v[1] + error",
            "abs(u[k]) <= command_bound",
            "x[3] == 1",
            "v[3] == 0",
        ]
    );
    assert_eq!(
        at(bundle.value(), &["query", "bytes"])
            .as_str()
            .unwrap()
            .as_bytes(),
        written.query_bytes
    );
    assert_eq!(hash_blob(&written.bundle_bytes), written.bundle_digest);
    assert_eq!(hash_blob(&written.query_bytes), written.query_digest);
    let policy = frob_core::canon::write_json(at(query.value(), &["policy_class"])).unwrap();
    assert_eq!(
        at(bundle.value(), &["plant", "policy_class"]).as_str(),
        Some(hash_blob(policy.as_bytes()).to_hex().as_str())
    );
    let text = std::str::from_utf8(&written.bundle_bytes).unwrap();
    let root_field = format!("\"merkle_root\":\"{}\"", written.merkle_root);
    assert_eq!(text.matches(&root_field).count(), 1);
    assert_eq!(
        hash_blob(
            text.replacen(&root_field, "\"merkle_root\":\"\"", 1)
                .as_bytes()
        ),
        written.merkle_root
    );
}

#[test]
fn game_changes_change_the_query_and_policy_changes_preserve_false_witnesses() {
    let base = write_docking_bundle(&input()).unwrap();
    let mut variants = Vec::new();
    let mut changed = input();
    changed.game.gains.push(Ratio::from_int(3));
    variants.push(changed);
    let mut changed = input();
    changed.game.gains.reverse();
    variants.push(changed);
    let mut changed = input();
    changed.game.command_bound = q(1, 2);
    variants.push(changed);
    let mut changed = input();
    changed.game.reading_error = q(5, 16);
    variants.push(changed);
    let mut changed = input();
    changed.game.packet_arrival_time = q(3, 2);
    variants.push(changed);
    for candidate in variants {
        let written = write_docking_bundle(&candidate).unwrap();
        assert_ne!(written.query_digest, base.query_digest);
        assert_ne!(written.bundle_digest, base.bundle_digest);
        let query = admit(&written.query_bytes, &Limits::default()).unwrap();
        assert_eq!(
            strings(at(query.value(), &["statement", "game", "gain_support"])),
            candidate
                .game
                .gains
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        );
    }
    let mut changed = input();
    changed.policy.probe = Ratio::from_int(99);
    changed.policy.threshold = Ratio::from_int(-99);
    changed.policy.without_packet = [q(100, 3), q(-100, 3)];
    changed.policy.reading_le = [Ratio::zero(); 2];
    changed.policy.reading_gt = [Ratio::one(); 2];
    let written = write_docking_bundle(&changed).unwrap();
    assert_eq!(written.query_bytes, base.query_bytes);
    assert_ne!(written.bundle_digest, base.bundle_digest);
    let bundle = admit(&written.bundle_bytes, &Limits::default()).unwrap();
    let policy = at(bundle.value(), &["proof", "payload", "policy"]);
    assert_eq!(at(policy, &["probe"]).as_str(), Some("99"));
    assert_eq!(at(policy, &["threshold"]).as_str(), Some("-99"));
    assert_eq!(
        strings(at(policy, &["without_packet"])),
        ["100/3", "-100/3"]
    );
    assert_eq!(strings(at(policy, &["reading_le"])), ["0", "0"]);
    assert_eq!(strings(at(policy, &["reading_gt"])), ["1", "1"]);
}

#[test]
fn class_model_flags_and_full_width_numbers_are_preserved() {
    for class in [
        EvidenceClass::Estimated,
        EvidenceClass::Tested,
        EvidenceClass::Certified,
    ] {
        let mut candidate = input();
        candidate.context.class = class;
        candidate.context.model = "dock:\"β\"\\rail".into();
        candidate.policy.threshold = Ratio::from_int(i128::MIN);
        candidate.policy.without_packet[0] = q(1, i128::MIN);
        let written = write_docking_bundle(&candidate).unwrap();
        let bundle = admit(&written.bundle_bytes, &Limits::default()).unwrap();
        let query = admit(&written.query_bytes, &Limits::default()).unwrap();
        assert_eq!(
            at(bundle.value(), &["claim", "class"]).as_str(),
            Some(class.as_str())
        );
        assert_eq!(
            at(bundle.value(), &["plant", "model"]).as_str(),
            Some(candidate.context.model.as_str())
        );
        assert_eq!(
            at(query.value(), &["model"]).as_str(),
            Some(candidate.context.model.as_str())
        );
        assert_eq!(
            at(bundle.value(), &["review", "equations_reviewed"]).as_bool(),
            Some(false)
        );
        for flag in [
            "execution_authorized",
            "hardware_safety_signoff",
            "sim_to_real_certified",
        ] {
            assert_eq!(
                at(bundle.value(), &["authorization", flag]).as_bool(),
                Some(false)
            );
        }
        assert_eq!(
            at(bundle.value(), &["proof", "payload", "policy", "threshold"]).as_str(),
            Some("-170141183460469231731687303715884105728")
        );
        assert_eq!(
            strings(at(
                bundle.value(),
                &["proof", "payload", "policy", "without_packet"]
            ))[0],
            "-1/170141183460469231731687303715884105728"
        );
    }
}

#[test]
fn structural_scope_errors_do_not_masquerade_as_policy_verdicts() {
    let mut candidates = Vec::new();
    for gains in [
        vec![],
        vec![Ratio::zero()],
        vec![Ratio::from_int(-1)],
        vec![Ratio::one(); 2],
        (1..=65).map(Ratio::from_int).collect(),
    ] {
        let mut candidate = input();
        candidate.game.gains = gains;
        candidates.push(candidate);
    }
    for bound in [q(1, 3), q(4, 3)] {
        let mut candidate = input();
        candidate.game.command_bound = bound;
        candidates.push(candidate);
    }
    let mut candidate = input();
    candidate.game.reading_error = q(-1, 4);
    candidates.push(candidate);
    let mut candidate = input();
    candidate.game.packet_arrival_time = q(1, 2);
    candidates.push(candidate);
    let mut candidate = input();
    candidate.context.class = EvidenceClass::Proved;
    candidates.push(candidate);
    for model in [" ".to_owned(), "x".repeat(4097)] {
        let mut candidate = input();
        candidate.context.model = model;
        candidates.push(candidate);
    }
    for candidate in candidates {
        assert!(matches!(
            write_docking_bundle(&candidate),
            Err(DockingError::InvalidInput { .. })
        ));
    }
    let mut boundary = input();
    boundary.game.gains = (1..=64).map(Ratio::from_int).collect();
    boundary.context.model = "x".repeat(4096);
    boundary.game.reading_error = Ratio::zero();
    assert!(write_docking_bundle(&boundary).is_ok());
}

#[test]
fn example_derives_commands_for_changed_bounds_and_keeps_ambiguous_candidates() {
    assert_eq!(
        derive_two_gain_policy(q(3, 4), q(1, 4)).unwrap(),
        input().policy
    );
    for (bound, probe, le, gt) in [
        (
            q(1, 2),
            q(1, 2),
            [Ratio::zero(), q(-1, 2)],
            [q(-1, 2), Ratio::zero()],
        ),
        (
            Ratio::one(),
            q(3, 4),
            [q(-1, 2), q(-1, 4)],
            [Ratio::from_int(-1), q(1, 4)],
        ),
    ] {
        let policy = derive_two_gain_policy(bound, Ratio::zero()).unwrap();
        assert_eq!(policy.probe, probe);
        assert_eq!(policy.threshold, probe);
        assert_eq!(policy.reading_le, le);
        assert_eq!(policy.reading_gt, gt);
    }
    let boundary = derive_two_gain_policy(q(3, 4), q(5, 16)).unwrap();
    assert_eq!(boundary.threshold, q(15, 16));
    assert_eq!(boundary.reading_le, input().policy.reading_le);
    assert_eq!(boundary.reading_gt, input().policy.reading_gt);
    assert!(matches!(
        derive_two_gain_policy(q(3, 4), Ratio::from_int(i128::MAX)),
        Err(ConstructionError::ArithmeticOverflow(_))
    ));
    assert!(matches!(
        derive_two_gain_policy(q(1, 3), Ratio::zero()),
        Err(ConstructionError::InvalidInput(_))
    ));
}

fn audit(
    executable: &Path,
    bundle: &Path,
    query: Option<&Path>,
    roundtrip: Option<&Path>,
) -> Output {
    let mut command = Command::new(executable);
    command.env_clear().arg("--json");
    if let Some(query) = query {
        command.arg("--query").arg(query);
    }
    if let Some(roundtrip) = roundtrip {
        command.arg("--reserialize").arg(roundtrip);
    }
    command
        .arg(bundle)
        .output()
        .expect("run independent auditor")
}

fn assert_audit(output: &Output, failure: Option<(&str, &str)>) {
    assert_eq!(
        output.status.code(),
        Some(if failure.is_some() { 3 } else { 0 }),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report = admit(&output.stdout, &Limits::default()).expect("auditor JSON");
    let rows = at(report.value(), &["reports"]).as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0].value;
    assert_eq!(
        at(row, &["verdict"]).as_str(),
        Some(if failure.is_some() {
            "reject"
        } else {
            "accept"
        })
    );
    if let Some((rule, refusal)) = failure {
        assert_eq!(at(row, &["rule"]).as_str(), Some(rule));
        assert_eq!(at(row, &["refusal"]).as_str(), Some(refusal));
    }
}

fn save(directory: &Path, name: &str, written: &WrittenBundle) -> (PathBuf, PathBuf) {
    let bundle = directory.join(format!("{name}.frobcert"));
    let query = directory.join(format!("{name}.query.json"));
    fs::write(&bundle, &written.bundle_bytes).unwrap();
    fs::write(&query, &written.query_bytes).unwrap();
    (bundle, query)
}

fn replace_once(bytes: &[u8], before: &str, after: &str) -> Vec<u8> {
    let text = std::str::from_utf8(bytes).unwrap();
    assert_eq!(
        text.matches(before).count(),
        1,
        "ambiguous mutation: {before}"
    );
    text.replacen(before, after, 1).into_bytes()
}

fn reseal(bytes: &[u8]) -> Vec<u8> {
    let document = admit(bytes, &Limits::default()).unwrap();
    let root = at(document.value(), &["lineage", "merkle_root"])
        .as_str()
        .unwrap();
    let preimage = replace_once(
        bytes,
        &format!("\"merkle_root\":\"{root}\""),
        "\"merkle_root\":\"\"",
    );
    replace_once(
        &preimage,
        "\"merkle_root\":\"\"",
        &format!("\"merkle_root\":\"{}\"", hash_blob(&preimage)),
    )
}

#[test]
#[ignore = "requires FROB_VERIFY_BIN naming a separately built frob-verify; run explicitly with --ignored"]
fn docking_candidates_and_mutants_reach_the_independent_auditor() {
    let executable = std::env::var_os("FROB_VERIFY_BIN")
        .map(PathBuf::from)
        .expect("FROB_VERIFY_BIN is required for this explicit interoperability gate");
    assert!(executable.is_absolute() && executable.is_file());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "frob-lemma-docking-offline-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir(&directory).unwrap();
    let mut low = input();
    low.game.command_bound = q(1, 2);
    low.game.reading_error = q(1, 8);
    low.policy = derive_two_gain_policy(low.game.command_bound, low.game.reading_error).unwrap();
    let mut high = input();
    high.game.command_bound = Ratio::one();
    high.policy = derive_two_gain_policy(high.game.command_bound, high.game.reading_error).unwrap();
    let mut known_gain = input();
    known_gain.context.class = EvidenceClass::Tested;
    known_gain.game.gains = vec![Ratio::from_int(3)];
    known_gain.game.packet_arrival_time = Ratio::from_int(3);
    known_gain.policy.probe = q(1, 2);
    known_gain.policy.without_packet = [q(-2, 3), q(1, 6)];
    for (name, candidate) in [
        ("known", input()),
        ("lower-bound", low),
        ("upper-bound", high),
        ("known-gain-late", known_gain),
    ] {
        let written = write_docking_bundle(&candidate).unwrap();
        let (bundle, query) = save(&directory, name, &written);
        let roundtrip = directory.join(format!("{name}.roundtrip.frobcert"));
        let output = audit(&executable, &bundle, Some(&query), Some(&roundtrip));
        assert_audit(&output, None);
        assert_eq!(fs::read(roundtrip).unwrap(), written.bundle_bytes);
        let report = admit(&output.stdout, &Limits::default()).unwrap();
        let row = &at(report.value(), &["reports"]).as_array().unwrap()[0].value;
        assert_eq!(
            at(row, &["class"]).as_str(),
            Some(candidate.context.class.as_str())
        );
        assert_eq!(at(row, &["equations_reviewed"]).as_bool(), Some(false));
        assert_eq!(
            at(row, &["blake3"]).as_str(),
            Some(written.bundle_digest.to_hex().as_str())
        );
        let vertices = at(row, &["recomputed_values", "error_vertices"])
            .as_array()
            .unwrap();
        assert_eq!(vertices.len(), candidate.game.gains.len() * 2);
        for vertex in vertices {
            assert_eq!(vertex.get("position").unwrap().as_str(), Some("1"));
            assert_eq!(vertex.get("velocity").unwrap().as_str(), Some("0"));
        }
    }
    let mut equality = input();
    equality.game.reading_error = q(5, 16);
    equality.policy =
        derive_two_gain_policy(equality.game.command_bound, equality.game.reading_error).unwrap();
    let mut late = input();
    late.game.packet_arrival_time = q(3, 2);
    let mut terminal = input();
    terminal.policy.reading_le[1] = q(-1, 4);
    let mut commands = input();
    commands.game.command_bound = q(1, 2);
    let mut other_gain = input();
    other_gain.game.gains[1] = Ratio::from_int(3);
    let mut threshold = input();
    threshold.policy.threshold = Ratio::from_int(2);
    for (name, candidate) in [
        ("equality", equality),
        ("late", late),
        ("terminal", terminal),
        ("command", commands),
        ("other-gain", other_gain),
        ("threshold", threshold),
    ] {
        let written = write_docking_bundle(&candidate).unwrap();
        let (bundle, query) = save(&directory, name, &written);
        assert_audit(
            &audit(&executable, &bundle, Some(&query), None),
            Some(("finite-game.check-failed", "FROB-REF-829")),
        );
    }
    let written = write_docking_bundle(&input()).unwrap();
    for (name, before, after, rule, refusal) in [
        (
            "gain-query",
            "\"gain_support\":[\"1\",\"2\"]",
            "\"gain_support\":[\"1\",\"3\"]",
            "query.mismatch",
            "FROB-REF-826",
        ),
        (
            "bound-query",
            "\"command_bound\":\"3/4\"",
            "\"command_bound\":\"1/2\"",
            "query.mismatch",
            "FROB-REF-826",
        ),
        (
            "arrival-query",
            "\"packet_arrival_time\":\"1\"",
            "\"packet_arrival_time\":\"2\"",
            "query.mismatch",
            "FROB-REF-826",
        ),
        (
            "class",
            "\"class\":\"Certified\"",
            "\"class\":\"Proved\"",
            "class.above-kind-cap",
            "FROB-REF-834",
        ),
        (
            "authorization",
            "\"execution_authorized\":false",
            "\"execution_authorized\":true",
            "flags.true",
            "FROB-REF-833",
        ),
    ] {
        let mutated = reseal(&replace_once(&written.bundle_bytes, before, after));
        let bundle = directory.join(format!("mutant-{name}.frobcert"));
        fs::write(&bundle, mutated).unwrap();
        assert_audit(
            &audit(&executable, &bundle, None, None),
            Some((rule, refusal)),
        );
    }
    let mut changed = input();
    changed.game.reading_error = Ratio::zero();
    let changed = write_docking_bundle(&changed).unwrap();
    let (_, query) = save(&directory, "different-query", &changed);
    assert_audit(
        &audit(
            &executable,
            &directory.join("known.frobcert"),
            Some(&query),
            None,
        ),
        Some(("query.mismatch", "FROB-REF-826")),
    );
}

#[test]
fn alias_pair_writer_is_deterministic_canonical_and_binds_query() {
    use frob_lemma::bundle::docking::{
        AliasPairReason, AliasPairWitness, DockingExclusionInput, write_alias_pair_bundle,
    };

    let exc = DockingExclusionInput {
        context: DockingContext {
            model: "docking:three-tick-rail-1d".into(),
            class: EvidenceClass::Certified,
        },
        game: DockingGame {
            gains: vec![Ratio::one(), q(33, 32), Ratio::from_int(2)],
            command_bound: q(3, 4),
            reading_error: q(1, 64),
            packet_arrival_time: Ratio::one(),
        },
        merged_observations: false,
        witness: AliasPairWitness {
            gain_a: Ratio::one(),
            gain_b: q(33, 32),
            reason: AliasPairReason::ObservationOverlap,
            probe: q(5, 8),
            shared_reading: q(325, 512),
        },
    };
    let written = write_alias_pair_bundle(&exc).unwrap();
    assert_eq!(write_alias_pair_bundle(&exc).unwrap(), written);

    let bundle = admit(&written.bundle_bytes, &Limits::default()).unwrap();
    let query = admit(&written.query_bytes, &Limits::default()).unwrap();
    assert_eq!(
        bundle.clone().into_canonical().unwrap().as_bytes(),
        written.bundle_bytes
    );
    assert_eq!(
        query.clone().into_canonical().unwrap().as_bytes(),
        written.query_bytes
    );
    assert_eq!(
        at(bundle.value(), &["claim", "kind"]).as_str(),
        Some("family-exclusion")
    );
    assert_eq!(
        at(bundle.value(), &["proof", "kind"]).as_str(),
        Some("alias-pair")
    );
    assert_eq!(
        hash_blob(&written.query_bytes).to_hex(),
        at(bundle.value(), &["query", "blake3"]).as_str().unwrap()
    );
}

#[test]
fn interval_docking_and_alias_writers_bind_domain_and_preserve_false_candidates() {
    use frob_lemma::bundle::docking::{
        AliasPairReason, AliasPairWitness, DockingDomain, DockingExclusionInput, RationalInterval,
        write_alias_pair_bundle, write_alias_pair_interval_bundle, write_docking_interval_bundle,
    };

    // Fixed domain matches legacy single-point writer byte-for-byte.
    let base_in = input();
    assert_eq!(
        write_docking_interval_bundle(&base_in, &DockingDomain::Fixed).unwrap(),
        write_docking_bundle(&base_in).unwrap()
    );

    // Open-upper reading_error [0, 5/16) writes identical canonical domain in bundle and query,
    // and preserves a midpoint-only (probe = 1/2) policy for the separate auditor to reject.
    let eps_domain = DockingDomain::ReadingError(RationalInterval {
        lower: Ratio::zero(),
        upper: q(5, 16),
        lower_closed: true,
        upper_closed: false,
    });
    let mut mid_pol = base_in.clone();
    mid_pol.game.reading_error = q(5, 32);
    mid_pol.policy = ThresholdPolicy {
        probe: q(1, 2),
        threshold: q(3, 4),
        without_packet: [Ratio::zero(); 2],
        reading_le: [Ratio::zero(), q(-1, 2)],
        reading_gt: [q(-1, 2), Ratio::zero()],
    };
    let written_eps = write_docking_interval_bundle(&mid_pol, &eps_domain).unwrap();
    assert_eq!(
        write_docking_interval_bundle(&mid_pol, &eps_domain).unwrap(),
        written_eps
    );
    let b_eps = admit(&written_eps.bundle_bytes, &Limits::default()).unwrap();
    let q_eps = admit(&written_eps.query_bytes, &Limits::default()).unwrap();
    assert_eq!(
        hash_blob(&written_eps.query_bytes).to_hex(),
        at(b_eps.value(), &["query", "blake3"]).as_str().unwrap()
    );
    for doc in [b_eps.value(), q_eps.value()] {
        assert_eq!(
            at(doc, &["domain", "chart"]).as_str(),
            Some("three-tick docking reading_error interval")
        );
        assert_eq!(strings(at(doc, &["domain", "cell", "lo"])), vec!["0", "1"]);
        assert_eq!(strings(at(doc, &["domain", "cell", "hi"])), vec!["5", "16"]);
        assert_eq!(
            at(doc, &["domain", "cell", "closed"])
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_bool().unwrap())
                .collect::<Vec<_>>(),
            vec![true, false]
        );
    }

    // Open-upper command_bound [1/2, 2/3) for alias-pair writer + Fixed byte identity.
    let exc = DockingExclusionInput {
        context: DockingContext {
            model: "docking:three-tick-rail-1d".into(),
            class: EvidenceClass::Certified,
        },
        game: DockingGame {
            gains: vec![q(3, 4), Ratio::one()],
            command_bound: q(7, 12),
            reading_error: Ratio::zero(),
            packet_arrival_time: Ratio::one(),
        },
        merged_observations: false,
        witness: AliasPairWitness {
            gain_a: q(3, 4),
            gain_b: Ratio::one(),
            reason: AliasPairReason::EmptyProbeIntersection,
            probe: Ratio::zero(),
            shared_reading: Ratio::zero(),
        },
    };
    assert_eq!(
        write_alias_pair_interval_bundle(&exc, &DockingDomain::Fixed).unwrap(),
        write_alias_pair_bundle(&exc).unwrap()
    );
    let u_domain = DockingDomain::CommandBound(RationalInterval {
        lower: q(1, 2),
        upper: q(2, 3),
        lower_closed: true,
        upper_closed: false,
    });
    let written_u = write_alias_pair_interval_bundle(&exc, &u_domain).unwrap();
    let b_u = admit(&written_u.bundle_bytes, &Limits::default()).unwrap();
    let q_u = admit(&written_u.query_bytes, &Limits::default()).unwrap();
    assert_eq!(
        hash_blob(&written_u.query_bytes).to_hex(),
        at(b_u.value(), &["query", "blake3"]).as_str().unwrap()
    );
    for doc in [b_u.value(), q_u.value()] {
        assert_eq!(
            at(doc, &["domain", "chart"]).as_str(),
            Some("three-tick docking command_bound interval")
        );
        assert_eq!(strings(at(doc, &["domain", "cell", "lo"])), vec!["1", "2"]);
        assert_eq!(strings(at(doc, &["domain", "cell", "hi"])), vec!["2", "3"]);
        assert_eq!(
            at(doc, &["domain", "cell", "closed"])
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_bool().unwrap())
                .collect::<Vec<_>>(),
            vec![true, false]
        );
    }

    // Reversed and empty intervals fail representation validation in both writers.
    for bad in [
        DockingDomain::CommandBound(RationalInterval {
            lower: q(3, 4),
            upper: q(1, 2),
            lower_closed: true,
            upper_closed: true,
        }),
        DockingDomain::ReadingError(RationalInterval {
            lower: q(1, 4),
            upper: q(1, 4),
            lower_closed: true,
            upper_closed: false,
        }),
    ] {
        assert!(matches!(
            write_docking_interval_bundle(&base_in, &bad),
            Err(DockingError::InvalidInput {
                field: "domain",
                ..
            })
        ));
        assert!(matches!(
            write_alias_pair_interval_bundle(&exc, &bad),
            Err(DockingError::InvalidInput {
                field: "domain",
                ..
            })
        ));
    }

    // All four open/closed endpoint combinations serialize deterministically with distinct
    // canonical digests (so changing endpoint closure cannot alias another interval's bundle).
    let mut seen_digests = std::collections::BTreeSet::new();
    for (lo_closed, hi_closed) in [(true, true), (true, false), (false, true), (false, false)] {
        let dom = DockingDomain::CommandBound(RationalInterval {
            lower: q(1, 2),
            upper: q(2, 3),
            lower_closed: lo_closed,
            upper_closed: hi_closed,
        });
        let w = write_alias_pair_interval_bundle(&exc, &dom).unwrap();
        assert!(seen_digests.insert(w.bundle_digest.to_hex()));
        let b = admit(&w.bundle_bytes, &Limits::default()).unwrap();
        assert_eq!(
            at(b.value(), &["domain", "cell", "closed"])
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_bool().unwrap())
                .collect::<Vec<_>>(),
            vec![lo_closed, hi_closed]
        );
    }
}
