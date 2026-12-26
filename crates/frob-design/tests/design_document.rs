#![forbid(unsafe_code)]

use frob_design::{
    Design, Family,
    document::{Import, Mapping, Measures, svg},
};
use frob_fsim::model::{Contact, Drive, Joint};
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn radius_metres_cannot_be_millimetres() {
    let cart = Design::new(Family::Cart).unwrap();
    let fixed = cart.edited(&[("wheel_radius", "75mm")]).unwrap().0;
    let result = cart.edited(&[("wheel_radius", "75m")]);
    assert!(
        !result
            .as_ref()
            .is_ok_and(|(d, _)| d.fields() == fixed.fields()),
        "The 75m wheel escapes its range check"
    );
    let err = result.unwrap_err();
    assert_eq!(err.code, "FROB-REF-111");
    assert_eq!(err.field, "wheel_radius");
}

#[test]
fn unloaded_cart_chassis_principal_moments() {
    // The stock unloaded cart has a single 400 x 200 x 80 mm, 5 kg deck.
    let model = Design::new(Family::Cart).unwrap().compile(false).unwrap();
    let chassis = &model.bodies[0];
    assert_eq!(chassis.name, "chassis");
    assert_eq!(chassis.parts.len(), 1);
    assert_eq!(chassis.mass(), 5.0);
    let ix = 5.0 * (0.2 * 0.2 + 0.08 * 0.08) / 12.0;
    let iy = 5.0 * (0.4 * 0.4 + 0.08 * 0.08) / 12.0;
    let iz = 5.0 * (0.4 * 0.4 + 0.2 * 0.2) / 12.0;
    let [x, y, z, xy, xz, yz] = chassis.inertia;
    assert!(
        (x - iy).abs() > 1e-12 || (y - ix).abs() > 1e-12,
        "The first moment of the unloaded cart reads {x:.4} kg m2 where the hand calculation gives {ix:.4}"
    );
    assert!((x - ix).abs() < 1e-12 && (y - iy).abs() < 1e-12 && (z - iz).abs() < 1e-12);
    assert_eq!([xy, xz, yz], [0.0; 3]);
}

#[test]
fn chassis_edge_survives_compilation() {
    let result = Design::new(Family::Cart).unwrap().compile(false);
    assert!(
        !result.as_ref().is_err_and(|err| err.code == "FROB-REF-111"
            && err.field == "chassis"
            && err.observed == "sharp edge"),
        "The contact edge check refuses the chassis"
    );
    let model = result.unwrap();
    assert!(model.bodies[0].parts[0].shape.rounded());
}

#[test]
fn exact_units_canonical_bytes_named_refusals_and_edit_inverse() {
    let cart = Design::new(Family::Cart).unwrap();
    let (d, edits) = cart.edited(&[("wheel_radius", "75mm")]).unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].before.as_deref(), Some("0.06 m"));
    assert_eq!(edits[0].after.as_deref(), Some("0.075 m"));
    let same = cart
        .edited(&[("/use/params/wheel_radius", "0.075 m")])
        .unwrap()
        .0;
    assert_eq!(d.id().unwrap(), same.id().unwrap());
    let extra = cart.edited(&[("wheel_radius", "75001um")]).unwrap().0;
    assert_ne!(d.id().unwrap(), extra.id().unwrap());
    let back = d
        .edited(&[("wheel_radius", edits[0].before.as_deref().unwrap())])
        .unwrap()
        .0;
    assert_eq!(back.id().unwrap(), cart.id().unwrap());
    let bytes = d.canonical_bytes().unwrap();
    let text = bytes.as_str();
    assert!(text.contains(r#""wheel_radius":"0.075 m""#));
    let reordered = text.replace(
        r#""execution_authorized":false,"hardware_safety_signoff":false"#,
        r#""hardware_safety_signoff": false, "execution_authorized": false"#,
    );
    assert_ne!(text, reordered);
    assert_eq!(
        Design::from_bytes(reordered.as_bytes())
            .unwrap()
            .canonical_bytes()
            .unwrap(),
        bytes
    );
    for (key, value, code, repair) in [
        ("wheel_radus", "75mm", "FROB-REF-103", "wheel_radius"),
        ("wheel_radius", "75kg", "FROB-REF-102", "convertible"),
        ("wheel_radius", "75m", "FROB-REF-111", "0.5"),
        ("wheel_radius", "1.4e-30m", "FROB-REF-102", "18"),
        ("wheelbase", "80mm", "FROB-REF-111", "overlapping"),
        ("wheel_count", "7", "FROB-REF-111", "6"),
    ] {
        let error = cart.edited(&[(key, value)]).unwrap_err();
        assert_eq!(error.code, code);
        assert_eq!(error.field, key);
        assert!(error.required.contains(repair), "{error}");
    }
    let leg = Design::new(Family::Legged).unwrap();
    let err = leg.edited(&[("thigh", "590mm")]).unwrap_err();
    assert!(err.observed.contains("standing_height") && err.observed.contains("thigh"));
    for (old, new) in [
        (r#""name":"cart""#, r#""name":"cart","na\u006de":"a""#),
        (r#""wheel_radius":"0.075 m""#, r#""wheel_radius":0.075"#),
        ("frob.design/1", "frob.design/99"),
        (r#""hardware_safety_signoff":false,"#, ""),
        (
            r#""execution_authorized":false"#,
            r#""execution_authorized":true"#,
        ),
        (r#""wheel_radius""#, r#""wheel_radiuz""#),
    ] {
        let bad = text.replace(old, new);
        assert_ne!(bad, text);
        assert!(Design::from_bytes(bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn all_counts_compile_with_complete_provenance_and_contact_edges() {
    for (family, key, counts) in [
        (Family::Cart, "wheel_count", &[3, 4, 5, 6][..]),
        (Family::Legged, "legs", &[4, 6, 8][..]),
        (Family::Balancer, "", &[2][..]),
    ] {
        for &n in counts {
            let mut d = Design::new(family).unwrap();
            if !key.is_empty() {
                d = d.edited(&[(key, &n.to_string())]).unwrap().0;
            }
            let robot = d.compile(true).unwrap();
            let fields = d.fields();
            let leg = family == Family::Legged;
            assert_eq!(robot.bodies.len(), 1 + if leg { 3 * n } else { n });
            assert_eq!(robot.contacts.len(), if leg { n } else { 2 });
            let xml = robot.mjcf().unwrap();
            assert!(!xml.contains("priority="));
            assert!(xml.contains(r#"<site name="payload""#));
            assert!(xml.contains("_edge0_0"));
            for body in &robot.bodies {
                assert!(body.physical());
                let mut required = vec![
                    "mass".to_owned(),
                    "center".into(),
                    "inertia".into(),
                    "joint".into(),
                    "position".into(),
                ];
                if let Joint::Hinge {
                    drive: Some(drive), ..
                } = &body.joint
                {
                    let source = match drive {
                        Drive::Position => {
                            assert!(leg);
                            assert!(xml.contains(&format!(
                                r#"<position name="{0}" joint="{0}" kp="240" kv="6"/>"#,
                                body.name
                            )));
                            "legs"
                        }
                        Drive::Velocity { .. } => "axle_torque",
                    };
                    assert_eq!(robot.fields[&format!("{}/actuator", body.name)], [source]);
                    required.push("actuator".into());
                }
                for (i, part) in body.parts.iter().enumerate() {
                    assert!(part.shape.rounded());
                    required.push(format!("geom/{i}"));
                }
                for field in required {
                    let dependencies = &robot.fields[&format!("{}/{field}", body.name)];
                    assert!(
                        !dependencies.is_empty()
                            && dependencies.iter().all(|s| fields.contains_key(s))
                    );
                }
            }
            let g = robot.geometry();
            assert!(
                g.bounds
                    .iter()
                    .map(|(_, lo, _)| lo[2])
                    .fold(f64::INFINITY, f64::min)
                    .abs()
                    < 1e-12
            );
            assert!(g.mass_kg > 0. && g.com[2] > 0.);
            let drawing = svg(&g);
            assert!(
                drawing.contains("SIDE") && drawing.contains("TOP") && !drawing.contains("NaN")
            );
        }
    }
}

#[test]
fn mirror_and_load_are_properties_of_the_compiled_model() {
    let cart = Design::new(Family::Cart).unwrap();
    let a = cart
        .edited(&[
            ("payload_y", "30mm"),
            ("rated_payload", "4kg"),
            ("rear_left", "caster"),
        ])
        .unwrap()
        .0;
    let b = cart
        .edited(&[
            ("payload_y", "-30mm"),
            ("rated_payload", "4kg"),
            ("rear_right", "caster"),
        ])
        .unwrap()
        .0;
    let (lhs, rhs) = (a.compile(true).unwrap(), b.compile(true).unwrap());
    let underside = lhs.bodies[0].position[2] + lhs.bodies[0].parts[0].center[2]
        - lhs.bodies[0].parts[0].shape.extent()[2];
    assert!(
        underside >= 2. * 0.04 + 0.005 - 1e-12,
        "caster must clear the deck throughout its swivel"
    );
    for original in &lhs.bodies {
        let name = original
            .name
            .replace("left", "@")
            .replace("right", "left")
            .replace('@', "right");
        let mirrored = rhs.bodies.iter().find(|b| b.name == name).unwrap();
        let [x, y, z] = original.position;
        assert_eq!(mirrored.position, [x, -y, z]);
        let [a, b, c, d, e, f] = original.inertia;
        assert_eq!(mirrored.inertia, [a, b, c, -d, e, -f]);
        assert_eq!(original.mass(), mirrored.mass());
    }
    let ga = lhs.geometry();
    let gb = rhs.geometry();
    assert!((ga.com[1] + gb.com[1]).abs() < 1e-12);
    assert!((ga.mass_kg - a.compile(false).unwrap().geometry().mass_kg - 4.).abs() < 1e-12);
    assert!(
        (Measures::from(&cart.compile(false).unwrap().geometry())
            .stance
            .value()
            - 0.32 * 0.24)
            .abs()
            < 1e-12
    );
    assert_eq!(a.diff(&b).len(), 3);
    let electronics = cart
        .edited(&[
            ("control_period", "12500us"),
            ("control_delay", "3ms"),
            ("gear", "stage-2"),
            ("motor_card", "brushless"),
            ("battery", "lipo"),
            ("sensors", "imu,encoder"),
        ])
        .unwrap()
        .0
        .compile(false)
        .unwrap();
    assert_eq!(electronics.components.control_period_s, 0.0125);
    assert_eq!(electronics.components.control_delay_s, 0.003);
    assert_eq!(electronics.components.gear, "stage-2");
    assert_eq!(electronics.components.motor_card, "brushless");
    assert_eq!(electronics.components.battery, "lipo");
    assert_eq!(electronics.components.sensors, ["imu", "encoder"]);
    for field in [
        "control_period",
        "control_delay",
        "gear",
        "motor_card",
        "battery",
        "sensors",
    ] {
        assert_eq!(electronics.fields[&format!("components/{field}")], [field]);
    }
}

#[test]
fn migration_and_import_keep_the_source_and_only_changed_values() {
    let legacy = "name = \"old\"\nfamily = \"cart-2wd\"\nwheel_radius = 75 mm\nchassis_mass = 8.5 kg\naxle_torque = 2.4 N*m\n";
    let (d, notes) = Design::migrate(legacy).unwrap();
    assert_eq!(d.fields()["wheel_radius"], "0.075 m");
    assert_eq!(d.fields()["body_mass"], "8.5 kg");
    assert!(notes.iter().any(|s| s.contains("assumed track")));
    let mapping = Mapping {
        links: BTreeSet::from(["front".into()]),
        contacts: BTreeMap::from([("front".into(), Contact::Wheel)]),
    };
    let import = Import {
        source: include_str!("../../../fixtures/flagship/cart-60.xml").into(),
        format: "mjcf".into(),
        loss: vec!["test of source encoding".into()],
        meshes: BTreeMap::new(),
    };
    let original = Design::import(import.clone(), &mapping).unwrap();
    let (different, changes) = original.edited(&[("contact.front", "foot")]).unwrap();
    assert_eq!(changes[0].before.as_deref(), Some("wheel"));
    let bytes = different.canonical_bytes().unwrap();
    let reloaded = Design::read_with(bytes.as_bytes(), |file| {
        assert_eq!(file, &import);
        Ok(mapping.clone())
    })
    .unwrap();
    assert_eq!(reloaded.contacts().unwrap()["front"], Contact::Foot);
    let restored = reloaded.edited(&[("contact.front", "wheel")]).unwrap().0;
    assert_eq!(restored.id().unwrap(), original.id().unwrap());
    assert!(
        restored
            .canonical_bytes()
            .unwrap()
            .as_str()
            .contains(r#""edits":{}"#)
    );
    assert!(restored.edited(&[("contact.invented", "foot")]).is_err());
    let corrupt = bytes
        .as_str()
        .replace("threshold-cart-60", "threshold-cart-65");
    assert!(
        Design::read_with(corrupt.as_bytes(), |_| panic!(
            "digest must precede inspection"
        ))
        .is_err()
    );
}
