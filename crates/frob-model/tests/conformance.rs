#![forbid(unsafe_code)]

//! Contract conformance & C-03 inertia cone + symmetry detector tests for `frob-model` (`RCB-07A`).

use std::fs;
use std::path::PathBuf;

use frob_core::m1_contracts::SymmetryGroupTag;
use frob_core::qty::{Length, Mass};
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_model::{
    InertiaError, JointKind, JointSpec, LinkSpec, ModelError, PrincipalInertia, RobotModel,
    threshold_cart_model,
};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn contract_sections_and_l6_pass() {
    let md = fs::read_to_string(crate_dir().join("CONTRACT.md")).expect("read CONTRACT.md");
    let h2: Vec<&str> = md
        .lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(str::trim)
        .collect();
    assert_eq!(
        h2,
        vec![
            "Purpose",
            "Inputs",
            "Outputs",
            "Invariants",
            "Refusals",
            "Determinism class",
            "Evidence class of outputs",
            "Validity domain",
            "Oracles",
            "Known gaps",
        ]
    );
    let sigs = public_signatures(crate_dir());
    let contract_toml =
        fs::read_to_string(crate_dir().join("contract.toml")).expect("read contract.toml");
    assert_no_bare_float(&sigs, &contract_toml);
}

#[test]
fn inertia_cone_c03_and_symmetry_detection_work_for_cart_quadruped_and_g1() {
    // 1. Threshold Cart -> C_2
    let cart =
        threshold_cart_model("cart-60mm", Length::new(0.060), Mass::new(8.5)).expect("valid cart");
    assert_eq!(cart.symmetry, SymmetryGroupTag::C2);

    // 2. Quadruped-12dof -> D_2
    let leg_inertia = PrincipalInertia {
        ixx: 0.02,
        iyy: 0.02,
        izz: 0.02,
    };
    let mut quad_links = vec![LinkSpec {
        name: "trunk".to_owned(),
        mass: Mass::new(6.0),
        inertia: PrincipalInertia {
            ixx: 0.08,
            iyy: 0.12,
            izz: 0.14,
        },
        com_xyz_m: [0.0, 0.0, 0.3],
    }];
    let mut quad_joints = Vec::new();
    for pref in ["fl", "fr", "rl", "rr"] {
        let name = format!("{pref}_thigh");
        quad_links.push(LinkSpec {
            name: name.clone(),
            mass: Mass::new(0.8),
            inertia: leg_inertia,
            com_xyz_m: [0.0, 0.0, 0.2],
        });
        quad_joints.push(JointSpec {
            name: format!("{pref}_hip"),
            parent: "trunk".to_owned(),
            child: name,
            kind: JointKind::Revolute,
        });
    }
    let quad = RobotModel::build("quad-12", "quadruped-12dof", quad_links, quad_joints)
        .expect("valid quad");
    assert_eq!(quad.symmetry, SymmetryGroupTag::D2);

    // 3. g1-29dof -> C_2
    let g1 = RobotModel::build(
        "g1",
        "g1-29dof",
        vec![
            LinkSpec {
                name: "pelvis".to_owned(),
                mass: Mass::new(5.0),
                inertia: PrincipalInertia {
                    ixx: 0.05,
                    iyy: 0.05,
                    izz: 0.05,
                },
                com_xyz_m: [0.0, 0.0, 0.8],
            },
            LinkSpec {
                name: "left_arm".to_owned(),
                mass: Mass::new(2.0),
                inertia: leg_inertia,
                com_xyz_m: [0.0, 0.2, 1.0],
            },
            LinkSpec {
                name: "right_arm".to_owned(),
                mass: Mass::new(2.0),
                inertia: leg_inertia,
                com_xyz_m: [0.0, -0.2, 1.0],
            },
        ],
        vec![],
    )
    .expect("valid g1");
    assert_eq!(g1.symmetry, SymmetryGroupTag::C2);

    // 4. Negative controls: C-03 rejects negative mass, non-SPD inertia, and triangle violation
    assert!(matches!(
        (PrincipalInertia {
            ixx: 0.1,
            iyy: 0.1,
            izz: 0.1
        })
        .validate(Mass::new(-1.0)),
        Err(InertiaError::NonPositiveMass { .. })
    ));
    assert!(matches!(
        (PrincipalInertia {
            ixx: 0.1,
            iyy: 0.0,
            izz: 0.1
        })
        .validate(Mass::new(1.0)),
        Err(InertiaError::NonPositiveMoment { .. })
    ));
    let tri_err = RobotModel::build(
        "bad",
        "custom",
        vec![LinkSpec {
            name: "bad_body".to_owned(),
            mass: Mass::new(1.0),
            inertia: PrincipalInertia {
                ixx: 0.1,
                iyy: 0.1,
                izz: 0.25,
            },
            com_xyz_m: [0.0; 3],
        }],
        vec![],
    )
    .expect_err("must reject Ixx + Iyy <= Izz");
    assert!(matches!(
        tri_err,
        ModelError::Inertia {
            err: InertiaError::TriangleInequalityViolation { .. },
            ..
        }
    ));

    // 5. ModelId commits to com_xyz_m (and canonicalizes -0.0 == +0.0)
    let base_link = LinkSpec {
        name: "body".to_owned(),
        mass: Mass::new(2.0),
        inertia: leg_inertia,
        com_xyz_m: [0.0, 0.0, 0.1],
    };
    let shifted_link = LinkSpec {
        com_xyz_m: [0.05, 0.0, 0.1],
        ..base_link.clone()
    };
    let neg_zero_link = LinkSpec {
        com_xyz_m: [-0.0, 0.0, 0.1],
        ..base_link.clone()
    };
    let m_base = RobotModel::build("m", "custom", vec![base_link], vec![]).expect("base");
    let m_shift = RobotModel::build("m", "custom", vec![shifted_link], vec![]).expect("shifted");
    let m_negz = RobotModel::build("m", "custom", vec![neg_zero_link], vec![]).expect("neg-zero");
    assert_ne!(m_base.model_id, m_shift.model_id);
    assert_eq!(m_base.model_id, m_negz.model_id);

    // 6. One-sided fr_/right_ asymmetric links fail closed to SymmetryGroupTag::None
    let asym_quad = RobotModel::build(
        "asym-quad",
        "quadruped-12dof",
        vec![LinkSpec {
            name: "fr_thigh".to_owned(),
            mass: Mass::new(0.8),
            inertia: leg_inertia,
            com_xyz_m: [0.0, 0.0, 0.2],
        }],
        vec![],
    )
    .expect("asym quad");
    assert_eq!(asym_quad.symmetry, SymmetryGroupTag::None);

    let asym_g1 = RobotModel::build(
        "asym-g1",
        "g1-29dof",
        vec![LinkSpec {
            name: "right_arm".to_owned(),
            mass: Mass::new(2.0),
            inertia: leg_inertia,
            com_xyz_m: [0.0, -0.2, 1.0],
        }],
        vec![],
    )
    .expect("asym g1");
    assert_eq!(asym_g1.symmetry, SymmetryGroupTag::None);

    // 7. threshold_cart_model rejects non-positive and NaN wheel radius
    assert!(threshold_cart_model("bad-r", Length::new(-0.06), Mass::new(8.5)).is_err());
    assert!(threshold_cart_model("nan-r", Length::new(f64::NAN), Mass::new(8.5)).is_err());

    // 8. RobotModel::build rejects non-finite link CoM coordinates before hashing ModelId
    let nan_com_link = LinkSpec {
        name: "body".to_owned(),
        mass: Mass::new(2.0),
        inertia: leg_inertia,
        com_xyz_m: [0.0, f64::NAN, 0.1],
    };
    assert!(RobotModel::build("nan-com", "custom", vec![nan_com_link], vec![]).is_err());
}
