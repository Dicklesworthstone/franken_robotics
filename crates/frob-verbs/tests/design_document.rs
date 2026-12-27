//! RC2-10. Only the referee-enabled consumer links the engine. The design
//! crate's own tests cover the typed, engine-independent representation.
#![cfg(feature = "referee")]
#![forbid(unsafe_code)]
#![allow(clippy::print_stderr)] // each family reports how many random edits load and how many are refused

use frob_design::{
    Design, Family,
    document::{Import, Mapping},
};
use frob_fsim::{
    model::{Contact, Robot},
    referee::{
        profile::ContactProfile,
        scene::{FLOOR_PRIORITY, RefereeScene, SceneOptions, document::Source},
        sill::Cart,
    },
};

struct Samples(u64);

impl Samples {
    fn draw(&mut self, lo: u32, hi: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        lo + ((self.0 >> 32) as u32) % (hi - lo + 1)
    }
    fn mm(&mut self, lo: u32, hi: u32) -> String {
        format!("{}mm", self.draw(lo, hi))
    }
    fn edits(&mut self, f: Family, index: usize) -> Vec<(&'static str, String)> {
        let mut fields = vec![
            ("control_period", format!("{}ms", self.draw(1, 100))),
            ("control_delay", format!("{}ms", self.draw(0, 40))),
            ("body_mass", format!("{}g", self.draw(800, 30000))),
            ("rated_payload", format!("{}g", self.draw(0, 4000))),
            ("payload_x", self.mm(0, 25)),
            ("payload_y", self.mm(0, 25)),
        ];
        if f == Family::Legged {
            fields.extend([
                ("legs", (2 * self.draw(2, 4)).to_string()),
                ("thigh", self.mm(170, 230)),
                ("shank", self.mm(170, 230)),
                ("hip_spacing", self.mm(275, 480)),
                ("hip_width", self.mm(165, 350)),
                ("standing_height", self.mm(300, 410)),
                ("foot_radius", self.mm(20, 42)),
                ("hip_mass", format!("{}g", self.draw(60, 190))),
                ("shank_mass", format!("{}g", self.draw(120, 400))),
            ]);
        } else {
            fields.extend([
                ("track", self.mm(170, 470)),
                ("wheel_radius", self.mm(30, 105)),
                ("wheel_width", self.mm(15, 60)),
                ("wheel_mass", format!("{}g", self.draw(80, 600))),
            ]);
            if f == Family::Cart {
                let count = self.draw(3, 6);
                let roles = ["passive", "driven", "caster"];
                fields.extend([
                    ("wheel_count", count.to_string()),
                    ("wheelbase", self.mm(290, 540)),
                    ("rear_left", roles[self.draw(0, 2) as usize].to_owned()),
                    ("caster_radius", self.mm(24, 60)),
                    ("caster_trail", self.mm(12, 40)),
                ]);
            } else {
                fields.push(("com_height", self.mm(60, 450)));
            }
        }
        // Reach outside the admitted domain too. A clamped success here
        // would otherwise count toward the acceptance fraction.
        if index.is_multiple_of(10) {
            fields[0].1 = format!("{}ms", self.draw(1001, 3000));
        }
        fields
    }
}

fn check_mass(model: &Robot, scene: &RefereeScene) {
    let sum = model
        .bodies
        .iter()
        .flat_map(|b| &b.parts)
        .map(|p| p.mass_kg)
        .sum::<f64>();
    let engine = scene.facts().mass_kg;
    let eps = sum.abs() * f64::EPSILON * 2. * (1 + model.bodies.len()) as f64;
    assert!(
        (sum - engine).abs() <= eps,
        "declared={sum}, engine={engine}, tolerance={eps}"
    );
}

#[test]
fn thousand_bounded_samples_per_family_compile_and_load_or_refuse_by_rule() {
    let mut random = Samples(0x5243_322d_3130);
    for family in Family::ALL {
        let base = Design::new(family).unwrap();
        let mut accepted = 0;
        let mut refused = 0;
        for i in 0..1000 {
            let input = random.edits(family, i);
            let updates: Vec<_> = input.iter().map(|(k, v)| (*k, v.as_str())).collect();
            match base.edited(&updates) {
                Err(e) => {
                    assert_eq!(e.code, "FROB-REF-111", "case {family:?}/{i}: {e}");
                    assert!(
                        !e.observed.is_empty()
                            && !e.required.is_empty()
                            && base.fields().contains_key(&e.field),
                        "{e}"
                    );
                    if i % 10 == 0 {
                        assert_eq!(e.field, "control_period");
                    }
                    refused += 1;
                }
                Ok((d, _)) => {
                    assert_ne!(i % 10, 0, "out-of-range control period accepted");
                    let values = d.fields();
                    for &(key, raw) in &updates {
                        let (suffix, unit) = if raw.ends_with("mm") {
                            ("mm", "m")
                        } else if raw.ends_with("ms") {
                            ("ms", "s")
                        } else if raw.ends_with('g') {
                            ("g", "kg")
                        } else {
                            assert_eq!(values[key], raw);
                            continue;
                        };
                        let n = raw.trim_end_matches(suffix).parse::<u32>().unwrap();
                        let decimal = format!("{}.{:03}", n / 1000, n % 1000);
                        let expected = format!(
                            "{} {unit}",
                            decimal.trim_end_matches('0').trim_end_matches('.')
                        );
                        assert_eq!(values[key], expected, "{family:?}/{i}: {key}");
                    }
                    let bytes = d.canonical_bytes().unwrap();
                    let decoded = Design::from_bytes(bytes.as_bytes()).unwrap();
                    assert_eq!(decoded.id().unwrap(), d.id().unwrap());
                    assert_eq!(decoded.fields(), values);
                    let model = decoded.compile(true).unwrap();
                    let scene = RefereeScene::from_model(&model, &SceneOptions::default())
                        .unwrap_or_else(|e| panic!("{family:?}/{i} {updates:?}: {e}"));
                    check_mass(&model, &scene);
                    accepted += 1;
                }
            }
        }
        eprintln!("{family:?}: {accepted} loaded, {refused} named refusals");
        assert_eq!(accepted + refused, 1000);
        assert!(
            accepted >= 500 && refused >= 100,
            "{family:?}: {accepted} loaded, {refused} refused"
        );
    }
}

fn grounded(model: &Robot) -> RefereeScene {
    let mut scene = RefereeScene::from_model(model, &SceneOptions::default()).unwrap();
    check_mass(model, &scene);
    let z = scene.lowest_point_m().unwrap().unwrap();
    assert!(z.abs() < 1e-10, "lowest point {z}");
    scene
        .add_ground_with_priority(z, 0.8, FLOOR_PRIORITY)
        .unwrap();
    scene
}

fn casters() -> Robot {
    Design::new(Family::Cart)
        .unwrap()
        .edited(&[
            ("rear_left", "caster"),
            ("rear_right", "caster"),
            ("caster_trail", "60mm"),
        ])
        .unwrap()
        .0
        .compile(true)
        .unwrap()
}

#[test]
fn template_models_and_mjcf_exports_follow_identical_trajectories() {
    let models = Family::ALL
        .into_iter()
        .map(|f| Design::new(f).unwrap().compile(true).unwrap())
        .chain([casters()]);
    for model in models {
        let xml = model.mjcf().unwrap();
        assert!(!xml.contains("priority="));
        let mut direct = grounded(&model);
        let mut exported = RefereeScene::from_mjcf(&xml, &SceneOptions::default()).unwrap();
        let height = exported.lowest_point_m().unwrap().unwrap();
        exported
            .add_ground_with_priority(height, 0.8, FLOOR_PRIORITY)
            .unwrap();
        let h = direct.profile().step;
        assert_eq!(direct.facts(), exported.facts());
        assert_eq!(direct.state_digest(), exported.state_digest());
        let control = vec![0.; direct.facts().controls.len()];
        for _ in 0..25 {
            direct.step(&control, h).unwrap();
            exported.step(&control, h).unwrap();
            assert_eq!(direct.state_digest(), exported.state_digest());
        }
    }
}

#[test]
fn sill_world_uses_the_mission_load_and_four_named_wheels() {
    let base = Design::new(Family::Cart).unwrap();
    for (r, height) in [("60mm", 0.06), ("75mm", 0.075)] {
        let d = base
            .edited(&[
                ("wheel_radius", r),
                ("rated_payload", "4kg"),
                ("payload_x", "15mm"),
            ])
            .unwrap()
            .0;
        let xml = d.compile(false).unwrap().mjcf().unwrap();
        let cart = Cart::from_mjcf(&xml).unwrap();
        assert!((cart.front_radius_m - height).abs() < 1e-9);
        assert!((cart.mass_kg - 5.8).abs() < 1e-12);
        assert!((cart.payload_site_m[0] - 0.015).abs() < 1e-12);
        assert!((d.compile(true).unwrap().geometry().mass_kg - cart.mass_kg - 4.).abs() < 1e-12);
    }
}

#[test]
fn four_loads_stand_for_two_seconds_at_the_adopted_contact_profile() {
    let models = Family::ALL
        .into_iter()
        .map(|f| (Some(f), Design::new(f).unwrap().compile(true).unwrap()))
        .chain([(None, casters())]);
    for (family, model) in models {
        let mut scene = grounded(&model);
        let start = scene.link_motion("chassis").unwrap();
        let mass = scene.facts().mass_kg;
        let h = scene.profile().step;
        assert_eq!(2 * h.den() % h.num(), 0);
        let count = 2 * h.den() / h.num();
        let mut control = vec![0.; scene.facts().controls.len()];
        let mut support = 0.;
        let mut samples = 0;
        for i in 0..count {
            if family == Some(Family::Balancer) {
                // Positive pitch is forward. Roll the two wheels towards
                // the falling mass. No world weld or external support.
                let state = scene.link_motion("chassis").unwrap();
                let [w, x, y, z] = state.quat_wxyz;
                let sine = 2. * (w * y - x * z);
                control.fill((32. * sine + 4. * state.angular_rad_s[1]).clamp(-8., 8.));
            }
            scene.step(&control, h).unwrap();
            let body = scene.link_motion("chassis").unwrap();
            let [_, x, y, _] = body.quat_wxyz;
            assert!(
                1. - 2. * (x * x + y * y) > 0.99,
                "{family:?} tipped on step {i}"
            );
            assert!(
                (body.position_m[2] - start.position_m[2]).abs() < 0.02,
                "{family:?} sank on step {i}"
            );
            if i >= count * 3 / 4 {
                support += scene.support_force_n()[2];
                samples += 1;
            }
        }
        let ratio = support / (mass * 9.81 * f64::from(samples));
        assert!(
            (ratio - 1.).abs() < 0.01,
            "{family:?}: force / weight = {ratio}"
        );
        assert!(scene.lowest_point_m().unwrap().unwrap().abs() < 0.005);
    }
}

#[test]
fn differential_drive_turns_about_the_axle_and_both_casters_trail() {
    for direction in [-1., 1.] {
        let mut scene = grounded(&casters());
        let h = scene.profile().step;
        let controls: Vec<_> = scene
            .facts()
            .controls
            .iter()
            .map(|s| match s.as_str() {
                "front_left" => -2. * direction,
                "front_right" => 2. * direction,
                other => panic!("unexpected drive {other}"),
            })
            .collect();
        assert_eq!(controls.len(), 2);
        let axle = |scene: &mut RefereeScene| {
            let a = scene.link_motion("front_left").unwrap().position_m;
            let b = scene.link_motion("front_right").unwrap().position_m;
            [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]
        };
        let start = axle(&mut scene);
        let mut yaw = 0.;
        for _ in 0..2 * h.den() / h.num() {
            scene.step(&controls, h).unwrap();
            yaw += scene.link_motion("chassis").unwrap().angular_rad_s[2] * h.to_f64().unwrap();
        }
        let end = axle(&mut scene);
        let drift = (end[0] - start[0]).hypot(end[1] - start[1]);
        assert!(
            direction * yaw > 1. && drift < 0.12,
            "yaw={yaw}, drive axle drift={drift}"
        );
        for wheel in ["rear_left", "rear_right"] {
            let s = scene.link_motion(&format!("{wheel}_swivel")).unwrap();
            let w = scene.link_motion(wheel).unwrap();
            let dx = s.position_m[0] - w.position_m[0];
            let dy = s.position_m[1] - w.position_m[1];
            let [vx, vy, _] = s.linear_m_s;
            let speed = vx.hypot(vy);
            let cosine = (vx * dx + vy * dy) / (speed * dx.hypot(dy));
            assert!((dx.hypot(dy) - 0.060).abs() < 0.001);
            assert!(
                speed > 0.05 && cosine > 0.8,
                "{wheel} speed={speed} m/s, trailing cosine={cosine}"
            );
        }
    }
}

fn raw(xml: &str) -> Source {
    Source::resolve(xml, |s| Err(format!("unexpected dependency {s}"))).unwrap()
}

#[test]
fn urdf_wheel_drives_and_servos_use_stated_effort_without_position_stops() {
    for (kind, bounds, effort, driven) in [
        ("continuous", "", r#"effort="2.5""#, true),
        ("continuous", "", r#"effort="0""#, false),
        ("continuous", "", "", false),
        (
            "revolute",
            r#"lower="-1" upper="1""#,
            r#"effort="2.5""#,
            true,
        ),
        ("revolute", r#"lower="-1" upper="1""#, "", false),
        // This is the engine's fallback for missing effort. An explicit
        // value of the same size still comes from the document.
        ("continuous", "", r#"effort="1000000""#, true),
    ] {
        let xml = format!(
            r#"<robot name="wheel-test">
              <link name="base">
                <inertial><mass value="3"/><inertia ixx="1" iyy="1" izz="1" ixy="0" ixz="0" iyz="0"/></inertial>
              </link>
              <link name="wheel">
                <inertial><mass value=".1"/><inertia ixx=".0001" iyy=".0001" izz=".0001" ixy="0" ixz="0" iyz="0"/></inertial>
                <collision><geometry><sphere radius=".05"/></geometry></collision>
              </link>
              <joint name="axle" type="{kind}">
                <parent link="base"/><child link="wheel"/>
                <origin xyz="0 .15 -.1"/><axis xyz="0 1 0"/>
                <limit velocity="30" {bounds} {effort}/>
              </joint>
            </robot>"#
        );
        let doc = raw(&xml);
        let mut scene = doc
            .load(false, &Default::default(), &SceneOptions::default())
            .unwrap();
        let report = doc.inspect(&mut scene).unwrap();
        assert_eq!(
            report.contacts.get("wheel"),
            driven.then_some(&Contact::Wheel),
            "{kind} {effort}"
        );
        let hold = scene.add_effort_servos();
        if driven {
            assert_eq!(hold.unwrap(), [0.]);
            assert_eq!(scene.facts().controls, ["axle"]);
        } else {
            assert!(hold.unwrap_err().to_string().contains("axle"));
            assert!(scene.facts().controls.is_empty());
        }
    }
}

#[test]
fn urdf_collisions_use_the_mesh_bytes_scale_and_file_frame() {
    let doc = raw(r#"<robot name="asymmetric">
          <mujoco><compiler meshdir="parts"/></mujoco>
          <link name="hull">
            <inertial><mass value="2"/><inertia ixx="1" iyy="1" izz="1" ixy="0" ixz="0" iyz="0"/></inertial>
            <collision><origin xyz="0 0 -.25"/><geometry>
              <mesh filename="corner.obj" scale="-2 3 4"/>
            </geometry></collision>
          </link>
        </robot>"#);
    let name = "parts/corner.obj";
    assert_eq!(doc.meshes.len(), 1);
    assert!(doc.meshes.contains(name));
    let options = SceneOptions::default();
    let missing = doc
        .load(false, &Default::default(), &options)
        .err()
        .unwrap();
    assert!(missing.reason.contains(name));
    let mut blobs = std::collections::BTreeMap::from([(name.to_owned(), b"not an OBJ".to_vec())]);
    assert!(
        doc.load(false, &blobs, &options)
            .err()
            .unwrap()
            .reason
            .contains(name)
    );
    let obj = b"v 0 0 0\nv .1 0 0\nv 0 .2 0\nv 0 0 .3\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n";
    blobs.insert(name.to_owned(), obj.to_vec());
    let mut scene = doc.load(false, &blobs, &options).unwrap();
    let report = doc.inspect(&mut scene).unwrap();
    assert_eq!(report.geometry.mass_kg, 2.);
    let [(link, lo, hi)] = &report.geometry.bounds[..] else {
        panic!("expected the single mesh collider");
    };
    assert_eq!(link, "hull");
    for i in 0..3 {
        assert!((lo[i] - [-0.2, 0., -0.25][i]).abs() < 1e-9, "{lo:?}");
        assert!((hi[i] - [0., 0.6, 0.95][i]).abs() < 1e-9, "{hi:?}");
    }
    assert!(
        report
            .loss
            .iter()
            .any(|note| note.contains(name) && note.contains("convex hull"))
    );
    let z = scene.lowest_point_m().unwrap().unwrap();
    assert!((z + 0.25).abs() < 1e-9);
    scene
        .add_ground_with_priority(z, 0.8, FLOOR_PRIORITY)
        .unwrap();
    let h = scene.profile().step;
    scene.step(&[], h).unwrap();
    assert!(scene.lowest_point_m().unwrap().unwrap().is_finite());
}

#[test]
fn contact_profile_changes_the_run_but_preserves_the_import_identity() {
    for xml in [
        include_str!("../../frob-fsim/assets/quadruped12.xml"),
        include_str!("../../frob-fsim/assets/quadruped12.urdf"),
    ] {
        let source = raw(xml);
        let under = |name: &str| {
            let options = SceneOptions {
                profile: ContactProfile::named(name).unwrap(),
                ..SceneOptions::default()
            };
            let mut scene = source.load(false, &Default::default(), &options).unwrap();
            assert_eq!(scene.profile(), &options.profile);
            let inspected = source.inspect(&mut scene).unwrap();
            assert!(inspected.loss.iter().all(|s| !s.contains("-override ")));
            let imported = Design::import(
                Import {
                    source: source.text.clone(),
                    format: source.format.into(),
                    meshes: Default::default(),
                    loss: inspected.loss,
                },
                &Mapping {
                    contacts: inspected.contacts,
                    links: inspected.links,
                },
            )
            .unwrap();
            let overrides = scene
                .import_notes()
                .iter()
                .filter(|note| matches!(note.kind, "cone-override" | "profile-override"))
                .count();
            (imported.id().unwrap(), scene.profile().digest(), overrides)
        };
        let first = under("round-newton");
        let second = under("round-pgs-noslip-stiff");
        assert_eq!(first.0, second.0, "changing the solver changed the robot");
        assert_ne!(first.1, second.1);
        if source.format == "mjcf" {
            assert!(first.2 + second.2 > 0, "missing runtime overrides");
        }
    }
}

#[test]
fn fixed_shapes_are_reported_and_only_a_supplied_world_replaces_them() {
    let xml = include_str!("../../frob-fsim/assets/quadruped12.xml");
    let doc = raw(xml);
    assert_eq!(doc.xml(false), xml);
    assert!(!doc.xml(true).contains(r#"name="floor""#));
    let options = SceneOptions::default();
    let mut standalone = doc.load(false, &Default::default(), &options).unwrap();
    let mut external = doc.load(true, &Default::default(), &options).unwrap();
    assert!(standalone.has_fixed_shapes());
    assert!(!external.has_fixed_shapes());
    standalone.apply_keyframe("home").unwrap();
    external.apply_keyframe("home").unwrap();
    let report = doc.inspect(&mut standalone).unwrap();
    assert!(
        report
            .loss
            .iter()
            .any(|s| s.contains("floor") && s.contains("excluded"))
    );
    assert_eq!(report.contacts.len(), 4);
    assert!(report.contacts.values().all(|c| *c == Contact::Foot));
    assert_eq!(
        report.contacts,
        doc.inspect(&mut external).unwrap().contacts
    );
    let urdf = raw(include_str!("../../frob-fsim/assets/quadruped12.urdf"));
    let mut scene = urdf.load(false, &Default::default(), &options).unwrap();
    let guessed = urdf.inspect(&mut scene).unwrap();
    assert_eq!(
        guessed.contacts, report.contacts,
        "URDF effort drives the four feet"
    );
}

#[test]
fn includes_are_portable_bounded_and_cannot_supply_a_second_world() {
    let xml = r#"<mujoco><include file="parts/a.xml"/></mujoco>"#;
    let a = r#"<mujocoinclude><worldbody><include file="b.xml"/></worldbody></mujocoinclude>"#;
    let b = r#"<mujocoinclude><body name="room"><geom type="box" name="wall" size="1 1 1"/></body><body name="test"><freejoint/><geom type="sphere" size=".1" mass="1"/></body></mujocoinclude>"#;
    let expanded = Source::resolve(xml, |name| match name {
        "parts/a.xml" => Ok(Some(a.into())),
        "parts/b.xml" => Ok(Some(b.into())),
        _ => Err(format!("unexpected {name}")),
    })
    .unwrap();
    let fallback = Source::resolve(xml, |name| match name {
        "parts/a.xml" => Ok(Some(a.into())),
        "parts/b.xml" => Ok(None),
        "b.xml" => Ok(Some(b.into())),
        _ => Err(format!("unexpected {name}")),
    })
    .unwrap();
    assert_eq!(fallback.text, expanded.text);
    let refused = Source::resolve(xml, |name| match name {
        "parts/a.xml" => Ok(Some(a.into())),
        "parts/b.xml" => Err("unsafe include".into()),
        _ => panic!("unsafe relative include fell through to {name}"),
    });
    assert_eq!(refused.unwrap_err(), "unsafe include");
    assert!(!expanded.text.contains("include"));
    assert!(expanded.text.contains("wall"));
    let portable = raw(&expanded.text);
    assert_eq!(portable.xml(true), expanded.xml(true));
    assert!(!portable.xml(true).contains("wall"));
    let options = SceneOptions::default();
    assert!(portable.load(true, &Default::default(), &options).is_ok());
    let cycle = r#"<mujoco><include file="a.xml"/></mujoco>"#;
    assert!(Source::resolve(cycle, |_| Ok(Some(cycle.into()))).is_err());
    assert!(Source::resolve(&xml.replace("parts/", "../"), |_| panic!("escaped root")).is_err());
    let mesh = raw(r#"<mujoco><asset><mesh name="leg" file="leg.obj"/></asset></mujoco>"#);
    assert!(
        mesh.load(false, &Default::default(), &options)
            .err()
            .unwrap()
            .reason
            .contains("leg.obj")
    );
}

#[test]
fn mjcf_asset_names_follow_each_compiler_attribute_in_order() {
    let doc = raw(r#"<mujoco>
          <compiler meshdir="first" strippath="true"/>
          <compiler meshdir="last"/>
          <compiler assetdir="other"/>
          <asset><mesh name="foot" file="nested/foot.obj"/></asset>
        </mujoco>"#);
    assert_eq!(doc.meshes, ["last/foot.obj".to_owned()].into());
}

#[test]
fn bottom_band_distinguishes_belts_steered_passive_driven_and_single_chain_feet() {
    let xml = r#"<mujoco><worldbody>
      <body name="base" pos="0 0 0.05">
        <freejoint/><inertial mass="3" pos="0 0 0" diaginertia="1 1 1"/>
        <body name="driven" pos="0 0.3 0"><joint name="axis" axis="0 1 0"/><geom type="sphere" size="0.05" mass=".1"/></body>
        <body name="passive" pos="0 -0.3 0"><joint name="idle" axis="0 1 0"/><geom type="sphere" size="0.05" mass=".1"/></body>
        <body name="caster" pos="0.3 0 0"><joint name="turn" axis="0 0 1"/><inertial mass=".1" pos="0 0 0" diaginertia=".1 .1 .1"/>
          <body name="roller"><joint name="free" axis="0 1 0"/><geom type="sphere" size=".05" mass=".1"/></body>
        </body>
        <body name="belt" pos="-.3 0 .004"><joint name="track" type="slide" axis="1 0 0"/><geom type="box" size=".05 .05 .05" surfacevel=".1 0 0" mass=".1"/></body>
        <body name="sole" pos=".3 -.3 0"><joint name="ankle" axis="0 1 0"/><geom type="box" size=".05 .05 .05" mass=".2"/>
          <body name="toe" pos=".1 0 0"><joint name="toe_axis" axis="0 1 0"/><geom type="box" size=".02 .02 .05" mass=".1"/></body>
        </body>
        <body name="too_high" pos="-.3 .3 .006"><joint name="spare" axis="0 1 0"/><geom type="sphere" size=".05" mass=".1"/></body>
      </body></worldbody><actuator>
        <motor name="drive" joint="axis"/><motor name="steer" joint="turn"/>
        <motor name="step" joint="ankle"/><motor name="spare_drive" joint="spare"/>
      </actuator></mujoco>"#;
    let doc = raw(xml);
    let mut scene = doc
        .load(false, &Default::default(), &SceneOptions::default())
        .unwrap();
    let report = doc.inspect(&mut scene).unwrap();
    assert_eq!(
        report.contacts,
        std::collections::BTreeMap::from([
            ("driven".into(), Contact::Wheel),
            ("roller".into(), Contact::NotCovered),
            ("belt".into(), Contact::Belt),
            ("sole".into(), Contact::Foot),
        ])
    );
    assert!(
        report.links.contains("passive")
            && report.links.contains("toe")
            && report.links.contains("too_high")
    );
}
