//! Real producer-to-offline-auditor interoperability for mission Farkas bundles.
//!
//! This crate never links the auditor. Run the explicit external gate with a
//! separately built binary:
//! FROB_VERIFY_BIN=/absolute/path/frob-verify cargo test -p frob-lemma \
//!     --test bundle_mission -- --ignored

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::evidence::EvidenceClass;
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, admit};
use frob_core::proof::{OrderedPorts, PortId, Ratio};
use frob_lemma::bundle::mission::{
    AffineParameter, FarkasBundleInput, FarkasContext, FarkasRhs, ForceAuthority, ParameterUnit,
    RationalInterval, WrittenBundle, write_farkas_bundle,
};

fn ports(names: &[&str]) -> OrderedPorts {
    OrderedPorts::new(
        names
            .iter()
            .map(|name| PortId::new(*name).unwrap())
            .collect(),
    )
    .unwrap()
}

fn ratios(values: &[i128]) -> Vec<Ratio> {
    values.iter().copied().map(Ratio::from_int).collect()
}

fn fixed() -> FarkasBundleInput {
    FarkasBundleInput {
        context: FarkasContext {
            model: "stance:ka208".to_owned(),
            ports: ports(&["++", "+-", "-+", "--"]),
            authority: ForceAuthority::IndependentNormalForce,
            class: EvidenceClass::Certified,
        },
        matrix: vec![
            ratios(&[1, 1, 1, 1]),
            ratios(&[1, 1, -1, -1]),
            ratios(&[1, -1, 1, -1]),
        ],
        capacities_newton: ratios(&[160; 4]),
        force_floors_newton: ratios(&[0; 4]),
        multipliers: vec![
            Ratio::zero(),
            Ratio::new(1, 2).unwrap(),
            Ratio::new(1, 2).unwrap(),
        ],
        rhs: FarkasRhs::Fixed {
            rhs_newton: ratios(&[400, 180, 150]),
        },
    }
}

fn affine() -> FarkasBundleInput {
    let mut value = fixed();
    value.context.model = "stance:inverse-width-cell".to_owned();
    value.rhs = FarkasRhs::Affine {
        parameter: AffineParameter {
            name: "v".to_owned(),
            unit: ParameterUnit::InverseMetre,
        },
        offset: ratios(&[400, 180, 0]),
        slope: ratios(&[0, 0, 30]),
        domain: RationalInterval {
            lower: Ratio::new(14, 3).unwrap(),
            upper: Ratio::from_int(6),
            lower_closed: false,
            upper_closed: true,
        },
    };
    value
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

fn assert_strings(value: &Json<'_>, expected: &[&str]) {
    let actual: Vec<_> = value
        .as_array()
        .expect("array")
        .iter()
        .map(|item| item.as_str().expect("string"))
        .collect();
    assert_eq!(actual, expected);
}

fn replace_once(bytes: &[u8], before: &str, after: &str) -> Vec<u8> {
    let text = std::str::from_utf8(bytes).unwrap();
    assert_eq!(
        text.matches(before).count(),
        1,
        "mutation must identify exactly one raw field: {before}"
    );
    text.replacen(before, after, 1).into_bytes()
}

// Independent single-leaf preimage construction: the producer's returned hash
// is not used to decide which field is emptied or to compute the expected root.
fn preimage(bytes: &[u8]) -> Vec<u8> {
    let doc = admit(bytes, &Limits::default()).expect("producer JSON");
    let root = at(doc.value(), &["lineage", "merkle_root"])
        .as_str()
        .unwrap();
    replace_once(
        bytes,
        &format!("\"merkle_root\":\"{root}\""),
        "\"merkle_root\":\"\"",
    )
}

fn reseal(bytes: &[u8]) -> Vec<u8> {
    let unsealed = preimage(bytes);
    let digest = hash_blob(&unsealed).to_hex();
    replace_once(
        &unsealed,
        "\"merkle_root\":\"\"",
        &format!("\"merkle_root\":\"{digest}\""),
    )
}

fn assert_independent_digests(written: &WrittenBundle) {
    let bundle = admit(&written.bundle_bytes, &Limits::default()).unwrap();
    let query = admit(&written.query_bytes, &Limits::default()).unwrap();
    assert_eq!(
        bundle.clone().into_canonical().unwrap().as_bytes(),
        written.bundle_bytes
    );
    assert_eq!(
        query.into_canonical().unwrap().as_bytes(),
        written.query_bytes
    );
    assert_eq!(hash_blob(&written.bundle_bytes), written.bundle_digest);
    assert_eq!(hash_blob(&written.query_bytes), written.query_digest);
    assert_eq!(
        hash_blob(&preimage(&written.bundle_bytes)),
        written.merkle_root
    );
    assert_eq!(
        at(bundle.value(), &["query", "bytes"])
            .as_str()
            .unwrap()
            .as_bytes(),
        written.query_bytes
    );
    assert_eq!(
        at(bundle.value(), &["query", "blake3"]).as_str(),
        Some(written.query_digest.to_hex().as_str())
    );
    assert_eq!(
        at(bundle.value(), &["lineage", "merkle_root"]).as_str(),
        Some(written.merkle_root.to_hex().as_str())
    );
    let query = admit(&written.query_bytes, &Limits::default()).unwrap();
    let policy = at(query.value(), &["policy_class"]);
    let policy_bytes = frob_core::canon::write_json(policy).unwrap();
    assert_eq!(
        at(bundle.value(), &["plant", "policy_class"]).as_str(),
        Some(hash_blob(policy_bytes.as_bytes()).to_hex().as_str())
    );
}

#[test]
fn writer_is_deterministic_and_all_hashes_match_independent_producer_primitives() {
    for input in [fixed(), affine()] {
        let first = write_farkas_bundle(&input).unwrap();
        let second = write_farkas_bundle(&input).unwrap();
        assert_eq!(first.bundle_bytes, second.bundle_bytes);
        assert_eq!(first.query_bytes, second.query_bytes);
        assert_eq!(first.bundle_digest, second.bundle_digest);
        assert_eq!(first.merkle_root, second.merkle_root);
        assert_independent_digests(&first);
    }
}

#[test]
fn explicit_context_class_and_bounds_survive_without_authorization_or_review_claims() {
    for class in [
        EvidenceClass::Estimated,
        EvidenceClass::Tested,
        EvidenceClass::Certified,
    ] {
        let mut input = affine();
        input.context.class = class;
        input.context.model = "stance:\"β\"\\frame".to_owned();
        let names = ["foot.α", "foot.\"quoted\"", "foot.\\slash", "foot.δ"];
        input.context.ports = ports(&names);
        input.capacities_newton = ratios(&[160, 161, 162, 163]);
        input.force_floors_newton = ratios(&[0, 1, 2, 3]);
        let written = write_farkas_bundle(&input).unwrap();
        assert_independent_digests(&written);
        let bundle = admit(&written.bundle_bytes, &Limits::default()).unwrap();
        let query = admit(&written.query_bytes, &Limits::default()).unwrap();
        assert_eq!(
            at(bundle.value(), &["claim", "class"]).as_str(),
            Some(class.as_str())
        );
        assert_eq!(
            at(bundle.value(), &["plant", "model"]).as_str(),
            Some(input.context.model.as_str())
        );
        assert_eq!(
            at(query.value(), &["model"]).as_str(),
            Some(input.context.model.as_str())
        );
        assert_strings(
            at(bundle.value(), &["definitions", "ports_ordered"]),
            &names,
        );
        assert_strings(at(query.value(), &["statement", "ports_ordered"]), &names);
        assert_strings(
            at(query.value(), &["statement", "capacities_newton"]),
            &["160", "161", "162", "163"],
        );
        assert_strings(
            at(query.value(), &["statement", "force_floors_newton"]),
            &["0", "1", "2", "3"],
        );
        assert_strings(at(query.value(), &["domain", "cell", "lo"]), &["14", "3"]);
        assert_strings(at(query.value(), &["domain", "cell", "hi"]), &["6", "1"]);
        assert_eq!(
            at(query.value(), &["statement", "parameter", "name"]).as_str(),
            Some("v")
        );
        assert_eq!(
            at(query.value(), &["statement", "parameter", "unit"]).as_str(),
            Some("1/m")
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
        let assumptions = at(bundle.value(), &["assumptions"]).as_array().unwrap();
        assert_eq!(assumptions.len(), 1);
        assert_eq!(
            assumptions[0].get("id").unwrap().as_str(),
            Some("authority")
        );
        assert_eq!(
            assumptions[0].get("value").unwrap().as_str(),
            Some("independent-normal-force")
        );
        assert_eq!(
            assumptions[0].get("survives").unwrap().as_str(),
            Some("grow")
        );
    }
}

#[test]
fn rational_extremes_keep_full_precision_and_domain_pairs_remain_pairs() {
    let mut input = affine();
    let FarkasRhs::Affine {
        offset,
        slope,
        domain,
        ..
    } = &mut input.rhs
    else {
        unreachable!()
    };
    offset[0] = Ratio::from_int(i128::MIN);
    slope[0] = Ratio::new(1, i128::MIN).unwrap();
    domain.lower = Ratio::new(1, i128::MIN).unwrap();
    domain.upper = Ratio::zero();
    domain.lower_closed = true;
    let written = write_farkas_bundle(&input).unwrap();
    assert_independent_digests(&written);
    let query = admit(&written.query_bytes, &Limits::default()).unwrap();
    assert_strings(
        at(query.value(), &["statement", "rhs_affine", "offset"]),
        &["-170141183460469231731687303715884105728", "180", "0"],
    );
    assert_strings(
        at(query.value(), &["statement", "rhs_affine", "slope"]),
        &["-1/170141183460469231731687303715884105728", "0", "30"],
    );
    assert_strings(
        at(query.value(), &["domain", "cell", "lo"]),
        &["-1", "170141183460469231731687303715884105728"],
    );
    assert_strings(at(query.value(), &["domain", "cell", "hi"]), &["0", "1"]);
}

#[test]
fn writer_rejects_incomplete_or_overstated_inputs_without_solving_the_dual() {
    let mut missing_floor = fixed();
    missing_floor.force_floors_newton.pop();
    assert!(write_farkas_bundle(&missing_floor).is_err());
    let mut missing_row = fixed();
    missing_row.matrix[0].pop();
    assert!(write_farkas_bundle(&missing_row).is_err());
    let mut invalid_bound = fixed();
    invalid_bound.force_floors_newton[0] = Ratio::from_int(161);
    assert!(write_farkas_bundle(&invalid_bound).is_err());
    let mut overstated = fixed();
    overstated.context.class = EvidenceClass::Proved;
    assert!(write_farkas_bundle(&overstated).is_err());
    let mut empty = affine();
    let FarkasRhs::Affine { domain, .. } = &mut empty.rhs else {
        unreachable!()
    };
    domain.upper = domain.lower;
    assert!(write_farkas_bundle(&empty).is_err());

    // These are structurally valid candidates, but their dual argument is false.
    // Independent checking is a separate, mandatory consumer responsibility.
    let mut invalid_dual = fixed();
    invalid_dual.multipliers = ratios(&[0, 0, 0]);
    assert!(write_farkas_bundle(&invalid_dual).is_ok());
    let mut closed_boundary = affine();
    let FarkasRhs::Affine { domain, .. } = &mut closed_boundary.rhs else {
        unreachable!()
    };
    domain.lower_closed = true;
    assert!(write_farkas_bundle(&closed_boundary).is_ok());
}

fn temp_directory() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("frob-lemma-offline-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

fn audit(
    executable: &Path,
    bundle: &Path,
    query: Option<&Path>,
    reserialized: Option<&Path>,
) -> Output {
    let mut command = Command::new(executable);
    command.env_clear().arg("--json");
    if let Some(query) = query {
        command.arg("--query").arg(query);
    }
    if let Some(path) = reserialized {
        command.arg("--reserialize").arg(path);
    }
    command
        .arg(bundle)
        .output()
        .expect("run the separately built offline auditor")
}

fn assert_audit(output: &Output, verdict: &str, rule: Option<&str>) {
    let expected_exit = if verdict == "accept" { 0 } else { 3 };
    assert_eq!(
        output.status.code(),
        Some(expected_exit),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report = admit(&output.stdout, &Limits::default()).expect("auditor JSON");
    let rows = at(report.value(), &["reports"]).as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("verdict").unwrap().as_str(), Some(verdict));
    if let Some(rule) = rule {
        assert_eq!(rows[0].get("rule").unwrap().as_str(), Some(rule));
    }
}

#[test]
#[ignore = "requires FROB_VERIFY_BIN naming a separately built frob-verify; run explicitly with --ignored"]
fn emitted_bundles_and_resealed_mutants_pass_through_the_real_offline_auditor() {
    let executable = std::env::var_os("FROB_VERIFY_BIN")
        .map(PathBuf::from)
        .expect("FROB_VERIFY_BIN is required for this explicit interoperability gate");
    assert!(
        executable.is_absolute() && executable.is_file(),
        "FROB_VERIFY_BIN must name an existing absolute binary path"
    );
    let directory = temp_directory();
    for (name, input, expected_gap) in [("fixed", fixed(), Some("5")), ("affine", affine(), None)] {
        let written = write_farkas_bundle(&input).unwrap();
        let bundle_path = directory.join(format!("{name}.frobcert"));
        let query_path = directory.join(format!("{name}.query.json"));
        let reserialized_path = directory.join(format!("{name}.roundtrip.frobcert"));
        fs::write(&bundle_path, &written.bundle_bytes).unwrap();
        fs::write(&query_path, &written.query_bytes).unwrap();
        let result = audit(
            &executable,
            &bundle_path,
            Some(&query_path),
            Some(&reserialized_path),
        );
        assert_audit(&result, "accept", None);
        assert_eq!(fs::read(&reserialized_path).unwrap(), written.bundle_bytes);
        let report = admit(&result.stdout, &Limits::default()).unwrap();
        let first = &at(report.value(), &["reports"]).as_array().unwrap()[0].value;
        assert_eq!(
            at(first, &["blake3"]).as_str(),
            Some(written.bundle_digest.to_hex().as_str())
        );
        assert_eq!(at(first, &["class"]).as_str(), Some("Certified"));
        assert_eq!(at(first, &["equations_reviewed"]).as_bool(), Some(false));
        if let Some(gap) = expected_gap {
            assert_eq!(at(first, &["recomputed_values", "gap"]).as_str(), Some(gap));
        } else {
            let ends = at(first, &["recomputed_values", "endpoints"])
                .as_array()
                .unwrap();
            assert_eq!(ends[0].get("gap").unwrap().as_str(), Some("0"));
            assert_eq!(ends[1].get("gap").unwrap().as_str(), Some("20"));
        }
    }

    let mut closed = affine();
    let FarkasRhs::Affine { domain, .. } = &mut closed.rhs else {
        unreachable!()
    };
    domain.lower_closed = true;
    let mut bad_dual = fixed();
    bad_dual.multipliers[2] = Ratio::new(1, 3).unwrap();
    for (name, input) in [("closed-boundary", closed), ("bad-dual", bad_dual)] {
        let written = write_farkas_bundle(&input).unwrap();
        assert_independent_digests(&written);
        let bundle_path = directory.join(format!("{name}.frobcert"));
        let query_path = directory.join(format!("{name}.query.json"));
        fs::write(&bundle_path, &written.bundle_bytes).unwrap();
        fs::write(&query_path, &written.query_bytes).unwrap();
        let result = audit(&executable, &bundle_path, Some(&query_path), None);
        assert_audit(&result, "reject", Some("lp-farkas.separation"));
        let report = admit(&result.stdout, &Limits::default()).unwrap();
        let first = &at(report.value(), &["reports"]).as_array().unwrap()[0];
        assert_eq!(first.get("refusal").unwrap().as_str(), Some("FROB-REF-829"));
    }

    let written = write_farkas_bundle(&affine()).unwrap();
    for (name, before, after, rule) in [
        (
            "capacity",
            "\"capacities_newton\":[\"160\",\"160\",\"160\",\"160\"]",
            "\"capacities_newton\":[\"165\",\"165\",\"165\",\"165\"]",
            "lp-farkas.bounds-query",
        ),
        (
            "slope",
            "\"slope\":[\"0\",\"0\",\"30\"]",
            "\"slope\":[\"0\",\"0\",\"31\"]",
            "lp-farkas.bounds-query",
        ),
        (
            "parameter",
            "\"name\":\"v\",\"unit\":\"1/m\"",
            "\"name\":\"other\",\"unit\":\"1/m\"",
            "lp-farkas.bounds-query",
        ),
        (
            "flags",
            "\"execution_authorized\":false",
            "\"execution_authorized\":true",
            "flags.true",
        ),
        (
            "class",
            "\"class\":\"Certified\"",
            "\"class\":\"Proved\"",
            "class.above-kind-cap",
        ),
    ] {
        let mutant = reseal(&replace_once(&written.bundle_bytes, before, after));
        let path = directory.join(format!("mutant-{name}.frobcert"));
        fs::write(&path, mutant).unwrap();
        assert_audit(&audit(&executable, &path, None, None), "reject", Some(rule));
    }

    let mut another_query = affine();
    let FarkasRhs::Affine { parameter, .. } = &mut another_query.rhs else {
        unreachable!()
    };
    parameter.unit = ParameterUnit::Dimensionless;
    let other = write_farkas_bundle(&another_query).unwrap();
    let query_path = directory.join("another.query.json");
    fs::write(&query_path, other.query_bytes).unwrap();
    assert_audit(
        &audit(
            &executable,
            &directory.join("affine.frobcert"),
            Some(&query_path),
            None,
        ),
        "reject",
        Some("query.mismatch"),
    );
}
