//! Producer/reader agreement using a separately built, independent auditor.
//!
//! The witnesses below are hand-written known answers, not outputs of a solver
//! imported from the writer. Run the explicit gate with:
//! FROB_VERIFY_BIN=/absolute/path/frob-verify cargo test -p frob-lemma \
//!     --test stance_interop -- --ignored

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::evidence::EvidenceClass;
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, admit};
use frob_core::proof::{OrderedPorts, PortId, Ratio};
use frob_lemma::bundle::mission::ForceAuthority;
use frob_lemma::bundle::stance::{
    LoadBox, StanceBundleInput, StanceContext, StanceVertex, write_stance_bundle,
};

fn ratios(values: &[i128]) -> Vec<Ratio> {
    values.iter().copied().map(Ratio::from_int).collect()
}

fn ports(names: &[&str]) -> OrderedPorts {
    OrderedPorts::new(
        names
            .iter()
            .map(|name| PortId::new(*name).unwrap())
            .collect(),
    )
    .unwrap()
}

fn vertex(px: i128, py: i128, forces: Vec<Ratio>) -> StanceVertex {
    StanceVertex {
        first_moment: [Ratio::from_int(px), Ratio::from_int(py)],
        support_torque: [
            Ratio::from_int(py),
            Ratio::from_int(px).neg_exact().unwrap(),
            Ratio::zero(),
        ],
        forces_newton: forces,
    }
}

fn threshold() -> StanceBundleInput {
    StanceBundleInput {
        context: StanceContext {
            model: "stance:rect4-threshold-known-answer".to_owned(),
            ports: ports(&["++", "+-", "-+", "--"]),
            authority: ForceAuthority::IndependentNormalForce,
            class: EvidenceClass::Certified,
        },
        coordinates_m: vec![
            [Ratio::new(1, 3).unwrap(), Ratio::new(3, 14).unwrap()],
            [Ratio::new(1, 3).unwrap(), Ratio::new(-3, 14).unwrap()],
            [Ratio::new(-1, 3).unwrap(), Ratio::new(3, 14).unwrap()],
            [Ratio::new(-1, 3).unwrap(), Ratio::new(-3, 14).unwrap()],
        ],
        capacities_newton: ratios(&[160; 4]),
        force_floors_newton: ratios(&[0; 4]),
        weight_newton: Ratio::from_int(400),
        load_box: LoadBox {
            px: [Ratio::from_int(-60), Ratio::from_int(60)],
            py: [Ratio::from_int(-30), Ratio::from_int(30)],
        },
        vertices: [
            vertex(60, 30, ratios(&[160, 130, 110, 0])),
            vertex(60, -30, ratios(&[130, 160, 0, 110])),
            vertex(-60, 30, ratios(&[110, 0, 160, 130])),
            vertex(-60, -30, ratios(&[0, 110, 130, 160])),
        ],
    }
}

fn asymmetric_floors() -> StanceBundleInput {
    let mut input = threshold();
    input.context.model = "stance:asymmetric-capacities-and-positive-floors".to_owned();
    input.context.class = EvidenceClass::Estimated;
    input.coordinates_m = vec![
        [Ratio::one(), Ratio::one()],
        [Ratio::one(), Ratio::from_int(-1)],
        [Ratio::from_int(-1), Ratio::one()],
        [Ratio::from_int(-1), Ratio::from_int(-1)],
    ];
    input.capacities_newton = ratios(&[4, 5, 6, 7]);
    input.force_floors_newton = vec![
        Ratio::new(1, 2).unwrap(),
        Ratio::one(),
        Ratio::new(3, 2).unwrap(),
        Ratio::from_int(2),
    ];
    input.weight_newton = Ratio::from_int(8);
    input.load_box = LoadBox {
        px: [Ratio::from_int(-1), Ratio::one()],
        py: [Ratio::from_int(-1), Ratio::one()],
    };
    let halves = |row: [i128; 4]| {
        row.into_iter()
            .map(|value| Ratio::new(value, 2).unwrap())
            .collect()
    };
    input.vertices = [
        vertex(1, 1, halves([6, 3, 3, 4])),
        vertex(1, -1, halves([4, 5, 3, 4])),
        vertex(-1, 1, halves([4, 3, 5, 4])),
        vertex(-1, -1, halves([2, 5, 5, 4])),
    ];
    input
}

fn at<'a, 'raw>(mut value: &'a Json<'raw>, path: &[&str]) -> &'a Json<'raw> {
    for key in path {
        value = &value
            .get(key)
            .unwrap_or_else(|| panic!("missing field {key}"))
            .value;
    }
    value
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
        .expect("run the offline auditor")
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
    assert_eq!(
        rows[0].get("verdict").unwrap().as_str(),
        Some(if failure.is_some() {
            "reject"
        } else {
            "accept"
        })
    );
    if let Some((rule, refusal)) = failure {
        assert_eq!(rows[0].get("rule").unwrap().as_str(), Some(rule));
        assert_eq!(rows[0].get("refusal").unwrap().as_str(), Some(refusal));
    }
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
    let digest = hash_blob(&preimage).to_hex();
    replace_once(
        &preimage,
        "\"merkle_root\":\"\"",
        &format!("\"merkle_root\":\"{digest}\""),
    )
}

#[test]
#[ignore = "requires FROB_VERIFY_BIN naming a separately built frob-verify; run explicitly with --ignored"]
fn emitted_stance_witnesses_and_false_candidates_reach_the_independent_auditor() {
    let executable = std::env::var_os("FROB_VERIFY_BIN")
        .map(PathBuf::from)
        .expect("FROB_VERIFY_BIN is required for this explicit interoperability gate");
    assert!(executable.is_absolute() && executable.is_file());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "frob-lemma-stance-offline-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir(&directory).unwrap();

    for (name, input) in [("threshold", threshold()), ("floors", asymmetric_floors())] {
        let written = write_stance_bundle(&input).unwrap();
        let bundle = directory.join(format!("{name}.frobcert"));
        let query = directory.join(format!("{name}.query.json"));
        let roundtrip = directory.join(format!("{name}.roundtrip.frobcert"));
        fs::write(&bundle, &written.bundle_bytes).unwrap();
        fs::write(&query, &written.query_bytes).unwrap();
        let output = audit(&executable, &bundle, Some(&query), Some(&roundtrip));
        assert_audit(&output, None);
        assert_eq!(fs::read(&roundtrip).unwrap(), written.bundle_bytes);
        let report = admit(&output.stdout, &Limits::default()).unwrap();
        let row = &at(report.value(), &["reports"]).as_array().unwrap()[0].value;
        assert_eq!(
            at(row, &["class"]).as_str(),
            Some(input.context.class.as_str())
        );
        assert_eq!(at(row, &["equations_reviewed"]).as_bool(), Some(false));
        assert_eq!(
            at(row, &["blake3"]).as_str(),
            Some(written.bundle_digest.to_hex().as_str())
        );
        let vertices = at(row, &["recomputed_values", "vertices"])
            .as_array()
            .unwrap();
        assert_eq!(vertices.len(), 4);
        for (actual, expected) in vertices.iter().zip(&input.vertices) {
            for (field, value) in [
                ("sum_force_newton", input.weight_newton),
                ("first_moment_x_newton_meter", expected.first_moment[0]),
                ("first_moment_y_newton_meter", expected.first_moment[1]),
            ] {
                assert_eq!(
                    actual.get(field).unwrap().as_str(),
                    Some(value.to_string().as_str())
                );
            }
            let torque: Vec<_> = actual
                .get("support_torque_newton_meter")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_str().unwrap().to_owned())
                .collect();
            assert_eq!(
                torque,
                expected
                    .support_torque
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            );
        }
    }

    let mut dropped_y = threshold();
    // This keeps total force and the x moment exactly right, and every force is
    // within its rating. The omitted y equation alone invalidates the witness.
    dropped_y.vertices[0].forces_newton = ratios(&[160, 130, 100, 10]);
    let mut swapped_coordinates = threshold();
    swapped_coordinates.coordinates_m.swap(1, 2);
    let mut torque_is_moment = threshold();
    torque_is_moment.vertices[0].support_torque =
        [Ratio::from_int(60), Ratio::from_int(30), Ratio::zero()];
    let mut positive_floor = threshold();
    positive_floor.force_floors_newton[3] = Ratio::one();
    let mut lower_rating = threshold();
    lower_rating.capacities_newton[0] = Ratio::from_int(159);
    let mut wrong_weight = threshold();
    wrong_weight.vertices[0].forces_newton[0] = Ratio::from_int(159);
    for (name, input, rule) in [
        ("dropped-y", dropped_y, "lp-primal.moment-y"),
        (
            "swapped-coordinates",
            swapped_coordinates,
            "lp-primal.moment-x",
        ),
        ("torque-is-moment", torque_is_moment, "field.type"),
        ("positive-floor", positive_floor, "lp-primal.force-bounds"),
        ("lower-rating", lower_rating, "lp-primal.force-bounds"),
        ("wrong-weight", wrong_weight, "lp-primal.balance"),
    ] {
        // A writer may serialize these candidates; only the independent auditor
        // decides whether their mathematical assertions hold.
        let written = write_stance_bundle(&input).unwrap();
        let bundle = directory.join(format!("{name}.frobcert"));
        let query = directory.join(format!("{name}.query.json"));
        fs::write(&bundle, &written.bundle_bytes).unwrap();
        fs::write(&query, &written.query_bytes).unwrap();
        assert_audit(
            &audit(&executable, &bundle, Some(&query), None),
            Some((rule, "FROB-REF-829")),
        );
    }

    let written = write_stance_bundle(&threshold()).unwrap();
    for (name, before, after, rule, refusal) in [
        (
            "capacity-query",
            "\"capacities_newton\":[\"160\",\"160\",\"160\",\"160\"]",
            "\"capacities_newton\":[\"161\",\"161\",\"161\",\"161\"]",
            "lp-primal.bounds-query",
            "FROB-REF-829",
        ),
        (
            "port-query",
            "\"ports_ordered\":[\"++\",\"+-\",\"-+\",\"--\"],\"schema\":\"frob.cert.payload.lp-primal/1\"",
            "\"ports_ordered\":[\"++\",\"-+\",\"+-\",\"--\"],\"schema\":\"frob.cert.payload.lp-primal/1\"",
            "field.port-order",
            "FROB-REF-829",
        ),
        (
            "affine-law",
            "\"law_class\":\"adjustable\"",
            "\"law_class\":\"affine\"",
            "law.class-kind",
            "FROB-REF-829",
        ),
        (
            "unobserved-y",
            "\"observed_before_decision\":[\"P_x\",\"P_y\"]",
            "\"observed_before_decision\":[\"P_x\"]",
            "law.arguments-arrive",
            "FROB-REF-829",
        ),
        (
            "passive-authority",
            "\"authority\":\"independent-normal-force\"",
            "\"authority\":\"passive-equal-spring\"",
            "lp-primal.authority",
            "FROB-REF-829",
        ),
        (
            "authorization",
            "\"execution_authorized\":false",
            "\"execution_authorized\":true",
            "flags.true",
            "FROB-REF-833",
        ),
        (
            "class",
            "\"class\":\"Certified\"",
            "\"class\":\"Proved\"",
            "class.above-kind-cap",
            "FROB-REF-834",
        ),
    ] {
        let bytes = reseal(&replace_once(&written.bundle_bytes, before, after));
        let bundle = directory.join(format!("mutant-{name}.frobcert"));
        fs::write(&bundle, bytes).unwrap();
        assert_audit(
            &audit(&executable, &bundle, None, None),
            Some((rule, refusal)),
        );
    }

    let mut other = threshold();
    other.context.ports = ports(&["++", "-+", "+-", "--"]);
    let other = write_stance_bundle(&other).unwrap();
    let query = directory.join("different-port-order.query.json");
    fs::write(&query, other.query_bytes).unwrap();
    assert_audit(
        &audit(
            &executable,
            &directory.join("threshold.frobcert"),
            Some(&query),
            None,
        ),
        Some(("query.mismatch", "FROB-REF-826")),
    );
}
