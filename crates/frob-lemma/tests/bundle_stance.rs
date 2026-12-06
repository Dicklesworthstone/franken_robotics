//! Producer-side checks for fixed-stance serialization and the example's real
//! exact witness construction. Independent auditor integration is a separate test.

#[path = "../examples/support/rectangular_stance.rs"]
mod rectangular_stance;

use frob_core::evidence::EvidenceClass;
use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, admit};
use frob_core::proof::{OrderedPorts, PortId, Ratio};
use frob_lemma::bundle::mission::ForceAuthority;
use frob_lemma::bundle::stance::{LoadBox, StanceContext, StanceError, write_stance_bundle};
use rectangular_stance::{ConstructionError, RectangularStanceInput, construct_rectangular_stance};

fn ports(names: &[&str]) -> OrderedPorts {
    OrderedPorts::new(
        names
            .iter()
            .map(|name| PortId::new(*name).unwrap())
            .collect(),
    )
    .unwrap()
}

fn input() -> RectangularStanceInput {
    RectangularStanceInput {
        context: StanceContext {
            model: "stance:rect4-known-answer".to_owned(),
            ports: ports(&["++", "+-", "-+", "--"]),
            authority: ForceAuthority::IndependentNormalForce,
            class: EvidenceClass::Certified,
        },
        half_length_m: Ratio::new(1, 3).unwrap(),
        half_width_m: Ratio::new(3, 14).unwrap(),
        capacities_newton: [Ratio::from_int(160); 4],
        force_floors_newton: [Ratio::zero(); 4],
        weight_newton: Ratio::from_int(400),
        load_box: LoadBox {
            px: [Ratio::from_int(-60), Ratio::from_int(60)],
            py: [Ratio::from_int(-30), Ratio::from_int(30)],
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

fn numbers<const N: usize>(values: [i128; N]) -> Vec<Ratio> {
    values.into_iter().map(Ratio::from_int).collect()
}

#[test]
fn rectangle_constructor_derives_the_four_threshold_witnesses() {
    let candidate = construct_rectangular_stance(&input()).unwrap();
    let expected = [
        [160, 130, 110, 0],
        [130, 160, 0, 110],
        [110, 0, 160, 130],
        [0, 110, 130, 160],
    ];
    for (vertex, expected) in candidate.vertices.iter().zip(expected) {
        assert_eq!(vertex.forces_newton, numbers(expected));
    }
    assert_eq!(
        candidate.vertices[0].first_moment,
        [Ratio::from_int(60), Ratio::from_int(30)]
    );
    assert_eq!(
        candidate.vertices[0].support_torque,
        [Ratio::from_int(30), Ratio::from_int(-60), Ratio::zero()]
    );
    assert_eq!(construct_rectangular_stance(&input()).unwrap(), candidate);
}

#[test]
fn every_asymmetric_force_floor_and_capacity_enters_the_construction() {
    let mut request = input();
    request.half_length_m = Ratio::one();
    request.half_width_m = Ratio::one();
    request.weight_newton = Ratio::from_int(8);
    request.load_box = LoadBox {
        px: [Ratio::from_int(-1), Ratio::one()],
        py: [Ratio::from_int(-1), Ratio::one()],
    };
    request.capacities_newton = [4, 5, 6, 7].map(Ratio::from_int);
    request.force_floors_newton = [
        Ratio::new(1, 2).unwrap(),
        Ratio::one(),
        Ratio::new(3, 2).unwrap(),
        Ratio::from_int(2),
    ];
    let result = construct_rectangular_stance(&request).unwrap();
    let twice_expected = [[6, 3, 3, 4], [4, 5, 3, 4], [4, 3, 5, 4], [2, 5, 5, 4]];
    for (vertex, expected) in result.vertices.iter().zip(twice_expected) {
        assert_eq!(
            vertex.forces_newton,
            expected.map(|n| Ratio::new(n, 2).unwrap())
        );
        for ((force, floor), cap) in vertex
            .forces_newton
            .iter()
            .zip(request.force_floors_newton)
            .zip(request.capacities_newton)
        {
            assert!(*force >= floor && *force <= cap);
        }
    }
}

#[test]
fn load_rectangle_need_not_be_symmetric_about_zero() {
    let mut request = input();
    request.half_length_m = Ratio::one();
    request.half_width_m = Ratio::one();
    request.weight_newton = Ratio::from_int(8);
    request.capacities_newton = [Ratio::from_int(8); 4];
    request.load_box = LoadBox {
        px: [Ratio::from_int(-1), Ratio::from_int(2)],
        py: [Ratio::from_int(-2), Ratio::one()],
    };
    let result = construct_rectangular_stance(&request).unwrap();
    let twice_expected = [[3, 7, 6, 0], [0, 10, 6, 0], [0, 7, 9, 0], [0, 7, 6, 3]];
    for (vertex, expected) in result.vertices.iter().zip(twice_expected) {
        assert_eq!(
            vertex.forces_newton,
            expected.map(|n| Ratio::new(n, 2).unwrap())
        );
    }
}

fn integer_corner_feasible(
    weight: i128,
    px: i128,
    py: i128,
    floors: [i128; 4],
    caps: [i128; 4],
) -> bool {
    for a in floors[0]..=caps[0] {
        for b in floors[1]..=caps[1] {
            for c in floors[2]..=caps[2] {
                for d in floors[3]..=caps[3] {
                    if a + b + c + d == weight && a + b - c - d == px && a - b + c - d == py {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[test]
fn constructor_agrees_with_independent_exhaustive_force_enumeration() {
    let mut feasible = 0;
    let mut infeasible = 0;
    // Even W, Px and Py make all lower/upper t bounds integral. Integer
    // enumeration is therefore complete for these rational-feasibility cases.
    for weight in [2, 4, 6, 8] {
        for caps in [[2; 4], [3; 4], [2, 3, 4, 5]] {
            for floors in [[0; 4], [0, 1, 0, 1], [1; 4]] {
                let mut request = input();
                request.half_length_m = Ratio::one();
                request.half_width_m = Ratio::one();
                request.weight_newton = Ratio::from_int(weight);
                request.capacities_newton = caps.map(Ratio::from_int);
                request.force_floors_newton = floors.map(Ratio::from_int);
                request.load_box = LoadBox {
                    px: [Ratio::from_int(-2), Ratio::from_int(2)],
                    py: [Ratio::from_int(-2), Ratio::from_int(2)],
                };
                let expected = [[2, 2], [2, -2], [-2, 2], [-2, -2]]
                    .into_iter()
                    .all(|[px, py]| integer_corner_feasible(weight, px, py, floors, caps));
                let result = construct_rectangular_stance(&request);
                assert_eq!(
                    result.is_ok(),
                    expected,
                    "W={weight}, floors={floors:?}, caps={caps:?}"
                );
                match result {
                    Ok(candidate) => {
                        feasible += 1;
                        for vertex in candidate.vertices {
                            let forces: Vec<i128> = vertex
                                .forces_newton
                                .iter()
                                .map(|f| {
                                    assert_eq!(f.denom(), 1);
                                    f.numer()
                                })
                                .collect();
                            assert_eq!(forces.iter().sum::<i128>(), weight);
                            assert_eq!(
                                forces[0] + forces[1] - forces[2] - forces[3],
                                vertex.first_moment[0].numer()
                            );
                            assert_eq!(
                                forces[0] - forces[1] + forces[2] - forces[3],
                                vertex.first_moment[1].numer()
                            );
                        }
                    }
                    Err(ConstructionError::InfeasibleCorner { .. }) => infeasible += 1,
                    Err(other) => panic!("small exact case must not exhaust arithmetic: {other}"),
                }
            }
        }
    }
    assert!(feasible > 0 && infeasible > 0);
}

#[test]
fn infeasibility_and_arithmetic_exhaustion_return_distinct_errors() {
    let mut request = input();
    request.half_width_m = Ratio::new(1, 5).unwrap();
    assert_eq!(
        construct_rectangular_stance(&request).unwrap_err(),
        ConstructionError::InfeasibleCorner {
            moment: Box::new([Ratio::from_int(60), Ratio::from_int(30)]),
            minimum_t: Ratio::from_int(165),
            maximum_t: Ratio::from_int(160),
        }
    );
    request = input();
    request.half_length_m = Ratio::new(1, i128::MAX).unwrap();
    assert!(matches!(
        construct_rectangular_stance(&request),
        Err(ConstructionError::ArithmeticOverflow { .. })
    ));
    request = input();
    request.half_width_m = Ratio::zero();
    assert!(matches!(
        construct_rectangular_stance(&request),
        Err(ConstructionError::InvalidInput { .. })
    ));
}

#[test]
fn deterministic_writer_binds_the_complete_system_and_hashes() {
    let candidate = construct_rectangular_stance(&input()).unwrap();
    let written = write_stance_bundle(&candidate).unwrap();
    assert_eq!(written, write_stance_bundle(&candidate).unwrap());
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
    assert_eq!(hash_blob(&written.bundle_bytes), written.bundle_digest);
    assert_eq!(hash_blob(&written.query_bytes), written.query_digest);
    assert_eq!(
        at(bundle.value(), &["query", "bytes"])
            .as_str()
            .unwrap()
            .as_bytes(),
        written.query_bytes
    );
    for field in [
        "schema",
        "ports_ordered",
        "coordinates_m",
        "capacities_newton",
        "force_floors_newton",
        "weight_newton",
        "load_box",
    ] {
        let left =
            frob_core::canon::write_json(at(bundle.value(), &["proof", "payload", field])).unwrap();
        let right = frob_core::canon::write_json(at(query.value(), &["statement", field])).unwrap();
        assert_eq!(left, right, "unbound system field {field}");
    }
    let policy = frob_core::canon::write_json(at(query.value(), &["policy_class"])).unwrap();
    assert_eq!(
        at(bundle.value(), &["plant", "policy_class"]).as_str(),
        Some(hash_blob(policy.as_bytes()).to_hex().as_str())
    );
    let text = std::str::from_utf8(&written.bundle_bytes).unwrap();
    let root_field = format!("\"merkle_root\":\"{}\"", written.merkle_root);
    assert_eq!(text.matches(&root_field).count(), 1);
    let preimage = text.replacen(&root_field, "\"merkle_root\":\"\"", 1);
    assert_eq!(hash_blob(preimage.as_bytes()), written.merkle_root);
}

#[test]
fn classes_ports_and_fixed_observation_authority_survive_serialization() {
    for class in [
        EvidenceClass::Estimated,
        EvidenceClass::Tested,
        EvidenceClass::Certified,
    ] {
        let mut request = input();
        request.context.class = class;
        request.context.model = "rect:\"β\"\\origin".to_owned();
        request.context.ports = ports(&["foot.α", "foot.\"pm\"", "foot.\\mp", "foot.δ"]);
        let written =
            write_stance_bundle(&construct_rectangular_stance(&request).unwrap()).unwrap();
        let bundle = admit(&written.bundle_bytes, &Limits::default()).unwrap();
        let query = admit(&written.query_bytes, &Limits::default()).unwrap();
        assert_eq!(
            at(bundle.value(), &["claim", "class"]).as_str(),
            Some(class.as_str())
        );
        assert_eq!(
            at(bundle.value(), &["plant", "model"]).as_str(),
            Some(request.context.model.as_str())
        );
        assert_eq!(
            at(query.value(), &["model"]).as_str(),
            Some(request.context.model.as_str())
        );
        let actual_ports = at(bundle.value(), &["definitions", "ports_ordered"])
            .as_array()
            .unwrap();
        for (actual, expected) in actual_ports.iter().zip(request.context.ports.as_slice()) {
            assert_eq!(actual.as_str(), Some(expected.as_str()));
        }
        assert_eq!(
            at(query.value(), &["observation_contract", "clock"]).as_str(),
            Some("static")
        );
        assert_eq!(
            at(query.value(), &["policy_class", "law"]).as_str(),
            Some("adjustable")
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
    }
}

#[test]
fn writer_checks_structure_without_repairing_false_witnesses() {
    let base = construct_rectangular_stance(&input()).unwrap();
    let mut bad = base.clone();
    bad.vertices[0].forces_newton[0] = Ratio::zero();
    assert!(write_stance_bundle(&bad).is_ok());
    bad = base.clone();
    bad.vertices[0].support_torque = [Ratio::from_int(60), Ratio::from_int(30), Ratio::zero()];
    assert!(write_stance_bundle(&bad).is_ok());
    bad = base.clone();
    bad.context.class = EvidenceClass::Proved;
    assert!(matches!(
        write_stance_bundle(&bad),
        Err(StanceError::InvalidInput { .. })
    ));
    bad = base.clone();
    bad.force_floors_newton.pop();
    assert!(write_stance_bundle(&bad).is_err());
    bad = base.clone();
    bad.coordinates_m.pop();
    assert!(write_stance_bundle(&bad).is_err());
    bad = base.clone();
    bad.vertices[0].forces_newton.pop();
    assert!(write_stance_bundle(&bad).is_err());
    bad = base.clone();
    bad.load_box.px[1] = bad.load_box.px[0];
    assert!(write_stance_bundle(&bad).is_err());
    bad = base.clone();
    bad.context.ports = ports(&[&"x".repeat(257), "+-", "-+", "--"]);
    assert!(write_stance_bundle(&bad).is_err());
    bad.context.ports = ports(&[&"x".repeat(256), "+-", "-+", "--"]);
    assert!(write_stance_bundle(&bad).is_ok());
}

#[test]
fn manual_writer_preserves_full_width_core_rationals() {
    let mut candidate = construct_rectangular_stance(&input()).unwrap();
    candidate.coordinates_m[0][0] = Ratio::from_int(i128::MIN);
    candidate.coordinates_m[0][1] = Ratio::new(1, i128::MIN).unwrap();
    let written = write_stance_bundle(&candidate).unwrap();
    let query = admit(&written.query_bytes, &Limits::default()).unwrap();
    let coordinates = at(query.value(), &["statement", "coordinates_m"])
        .as_array()
        .unwrap();
    let first = coordinates[0].as_array().unwrap();
    assert_eq!(
        first[0].as_str(),
        Some("-170141183460469231731687303715884105728")
    );
    assert_eq!(
        first[1].as_str(),
        Some("-1/170141183460469231731687303715884105728")
    );
}
