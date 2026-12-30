//! RC2-03: the solo oracle uses RefereeScene::step, never the batch loop.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use frob_core::addr::WorldAddr;
use frob_fsim::referee::batch::{
    BatchError, BatchInput, BatchRow, BatchStatus, Randomization, RefereeBatch, run_alone,
};
use frob_fsim::referee::profile::ContactProfile;
use frob_fsim::referee::scene::document::Source;
use frob_fsim::referee::scene::{FLOOR_PRIORITY, RefereeScene, SceneOptions, SceneRobot};
use frob_fsim::referee::{Rational, RefereeRefusal, RefereeRefusalKind};

const H: Rational = Rational::from_raw(1, 500);
const N: u64 = 120;

fn box_scene(n: u32, world: u32) -> BatchInput {
    let k = n + 1;
    let xml = format!(
        r#"<mujoco><option timestep="0.002" cone="elliptic"/>
      <worldbody>
        <geom name="floor" type="plane" size="0 0 1" friction="0.4 0.005 0.0001"/>
        <body name="box" pos="0 0 0.1{n}">
          <joint name="z" type="slide" axis="0 0 1" damping="0.{k}"/>
          <geom type="box" size="0.1 0.1 0.05" mass="{k}" friction="0.{k} 0.005 0.0001"/>
        </body>
      </worldbody>
      <actuator><motor joint="z" gear="1"/></actuator>
    </mujoco>"#
    );
    let address = WorldAddr::recorded(543, world, 2);
    let draw = Randomization::default().draw(address).unwrap();
    let mut scene = draw.load(&xml, true, &SceneOptions::default()).unwrap();
    assert!((scene.facts().mass_kg - f64::from(k) * draw.mass_scale()).abs() < 1e-12);
    draw.apply_velocity(&mut scene).unwrap();
    BatchInput {
        design_id: format!("box-{n}"),
        scene,
        address,
        control: vec![f64::from(k) / 3.0],
    }
}

fn box_at(index: usize) -> BatchInput {
    let i = u32::try_from(index).unwrap();
    box_scene(i / 3, i % 3)
}

fn solo(mut input: BatchInput) -> (String, String, u64) {
    let start = input.scene.state_digest();
    let mut contacts = 0;
    for _ in 0..N {
        contacts += input.scene.step(&input.control, H).unwrap().contacts as u64;
    }
    (start, input.scene.state_digest(), contacts)
}

fn run(worlds: usize, workers: usize, load: impl Fn(usize) -> BatchInput + Sync) -> Vec<BatchRow> {
    RefereeBatch::new(worlds, workers)
        .unwrap()
        .run(H, N, |i| Ok::<_, RefereeRefusal>(load(i)), || false)
        .unwrap()
        .rows
}

#[test]
fn each_of_24_worlds_matches_independent_solo_at_one_four_eight_workers_and_after_permutation() {
    let mut expected = BTreeMap::new();
    for input in (0..24).map(box_at) {
        expected.insert((input.design_id.clone(), input.address), solo(input));
    }
    assert_eq!(expected.len(), 24);
    assert_eq!(
        expected
            .values()
            .map(|(_, end, _)| end)
            .collect::<BTreeSet<_>>()
            .len(),
        24
    );
    for (workers, permuted) in [(1, false), (4, false), (8, false), (4, true)] {
        let mut worlds = (0..24).collect::<Vec<_>>();
        if permuted {
            worlds.reverse();
            worlds.swap(2, 6);
        }
        let rows = run(worlds.len(), workers, |i| box_at(worlds[i]));
        assert_eq!(rows.len(), expected.len());
        let mut seen = BTreeSet::new();
        for (row, index) in rows.into_iter().zip(worlds) {
            assert_eq!(row.address.world as usize, index % 3);
            assert_eq!(row.design_id, format!("box-{}", index / 3));
            assert_eq!(row.status, BatchStatus::Completed);
            assert_eq!(row.steps, N);
            let key = (row.design_id, row.address);
            assert!(seen.insert(key.clone()));
            assert!(row.contacts > 0);
            assert_eq!(
                (row.initial_digest, row.terminal_digest, row.contacts),
                expected[&key]
            );
        }
    }
}

/// RC2-11: a cell runs alone and is watched, and its row is that of the batch.
#[test]
fn a_watched_run_is_the_same_run_and_can_end_early() {
    let rows = run(6, 4, box_at);
    for (i, row) in rows.into_iter().enumerate() {
        let (mut input, mut steps) = (box_at(i), Vec::new());
        let alone = run_alone(&mut input, H, N, &|| false, |tick, scene, step| {
            steps.push((tick, step.contacts as u64, scene.state_digest()));
            ControlFlow::Continue(())
        });
        assert_eq!(alone, row);
        assert!(steps.iter().map(|s| s.0).eq(1..=N));
        assert_eq!(steps.iter().map(|s| s.1).sum::<u64>(), row.contacts);
        assert_eq!(steps.last().unwrap().2, row.terminal_digest);

        let ended = run_alone(&mut box_at(i), H, N, &|| false, |tick, _, _| {
            if tick == 50 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        assert_eq!((ended.status, ended.steps), (BatchStatus::Completed, 50));
        assert_eq!(ended.terminal_digest, steps[49].2);
    }
    let stopped = run_alone(&mut box_at(0), H, N, &|| true, |_, _, _| unreachable!());
    assert_eq!((stopped.status, stopped.steps), (BatchStatus::Cancelled, 0));
}

#[test]
fn a_failed_load_reports_the_first_input_error_across_worker_counts() {
    for width in [1, 4, 8] {
        let failed = RefereeBatch::new(256, width).unwrap().run(
            H,
            1,
            |index| match index {
                0 | 1 => Ok(box_at(index)),
                _ => Err(index),
            },
            || false,
        );
        assert!(matches!(failed, Err(BatchError::Load(2))));
    }
}

#[test]
fn non_finite_control_quarantines_exactly_one_and_keeps_the_denominator() {
    let expected = run(24, 4, box_at);
    let actual = run(24, 4, |index| {
        let mut input = box_at(index);
        if index == 7 {
            input.control[0] = f64::NAN;
        }
        input
    });
    assert_eq!(actual.len(), 24);
    for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
        if i == 7 {
            assert_eq!(a.address, b.address);
            assert_eq!(a.design_id, b.design_id);
            assert_eq!(a.terminal_digest, a.initial_digest);
            assert_eq!(a.steps, 0);
            assert_eq!(
                a.status,
                BatchStatus::Quarantined {
                    tick: 1,
                    error: RefereeRefusal::non_finite("control", 0),
                }
            );
        } else {
            assert_eq!(a, b);
            assert_eq!(a.status, BatchStatus::Completed);
        }
    }
}

fn with_extra(extra: fn() -> BatchInput) -> Vec<BatchRow> {
    run(25, 4, |index| match index.cmp(&6) {
        std::cmp::Ordering::Less => box_at(index),
        std::cmp::Ordering::Equal => extra(),
        std::cmp::Ordering::Greater => box_at(index - 1),
    })
}

#[test]
fn instability_after_successful_steps_matches_solo_tick_error_and_digest() {
    // A finite spring too stiff for this timestep grows unstable over
    // multiple steps. No control input, injected error or special branch.
    fn oscillator() -> BatchInput {
        let xml = include_str!("fixtures/batch_instability.xml");
        BatchInput {
            design_id: "stiff-spring".into(),
            address: WorldAddr::recorded(543, 0, 2),
            scene: RefereeScene::from_mjcf(xml, &SceneOptions::default()).unwrap(),
            control: vec![],
        }
    }
    let mut single = oscillator();
    let start = single.scene.state_digest();
    let (tick, error) = (1..=N)
        .find_map(|tick| single.scene.step(&[], H).err().map(|e| (tick, e)))
        .expect("stiff spring must diverge");
    assert!(tick > 2, "the test must exercise an advancing world");
    assert!(matches!(
        error.kind,
        RefereeRefusalKind::NonFinite { .. } | RefereeRefusalKind::Upstream
    ));
    let mut actual = with_extra(oscillator);
    let failed = actual.remove(6);
    assert_eq!(failed.steps, tick - 1);
    assert_eq!(failed.status, BatchStatus::Quarantined { tick, error });
    assert_eq!(failed.initial_digest, start);
    assert_ne!(failed.terminal_digest, start);
    assert_eq!(failed.terminal_digest, single.scene.state_digest());
    assert_eq!(actual, run(24, 4, box_at));
}

fn bad_pair() -> BatchInput {
    let xml = r#"<mujoco><option timestep="0.002" cone="elliptic"/>
     <asset><hfield name="a" nrow="3" ncol="3" size="1 1 0.1 0.1" elevation="0 0 0 0 1 0 0 0 0"/></asset>
     <worldbody>
       <geom name="ground" type="hfield" hfield="a"/>
       <body name="lid" pos="0 0 0.3"><freejoint/>
         <inertial pos="0 0 0" mass="1" diaginertia="0.1 0.1 0.1"/>
         <geom type="hfield" hfield="a"/>
       </body>
     </worldbody></mujoco>"#;
    BatchInput {
        design_id: "height-fields".into(),
        address: WorldAddr::recorded(543, 0, 2),
        scene: RefereeScene::from_mjcf(xml, &SceneOptions::default()).unwrap(),
        control: vec![],
    }
}

#[test]
fn missed_pair_is_the_same_refusal_and_tick_as_solo_and_peers_keep_stepping() {
    let mut single = bad_pair();
    let (tick, error) = (1..=N)
        .find_map(|tick| single.scene.step(&[], H).err().map(|e| (tick, e)))
        .expect("expected the two height fields to collide");
    assert!(matches!(error.kind, RefereeRefusalKind::ContactPair { refused } if refused > 0));
    let expected = run(24, 4, box_at);
    let mut actual = with_extra(bad_pair);
    let rejected = actual.remove(6);
    assert_eq!(actual, expected);
    assert!(
        rejected.status != BatchStatus::Completed,
        "RC2-03 height fields completed despite a solo contact pair refusal"
    );
    assert_eq!(rejected.status, BatchStatus::Refused { tick, error });
    assert_eq!(rejected.terminal_digest, single.scene.state_digest());
    assert_eq!(rejected.steps, tick - 1);
}

fn home(robot: SceneRobot, factor: f64, world: u32) -> BatchInput {
    let address = WorldAddr::recorded(42, world, 0);
    let draw = Randomization {
        friction_scale: [factor; 2],
        ..Randomization::NOMINAL
    }
    .draw(address)
    .unwrap();
    let (xml, mjcf) = robot.file();
    let mut scene = draw.load(xml, mjcf, &SceneOptions::default()).unwrap();
    let control = match robot {
        SceneRobot::G1 => {
            let hold = scene.add_effort_servos().unwrap();
            assert_eq!(hold.len(), 29);
            let feet = scene.lowest_point_m().unwrap().unwrap();
            scene
                .add_ground_with_priority(feet, 0.8 * draw.friction_scale(), FLOOR_PRIORITY)
                .unwrap();
            hold
        }
        SceneRobot::Quadruped12 => {
            scene.apply_keyframe("home").unwrap();
            scene.keyframe_control("home").unwrap().to_vec()
        }
    };
    BatchInput {
        design_id: robot.as_str().into(),
        address,
        scene,
        control,
    }
}

#[test]
fn g1_home_and_quadruped_match_solo_and_the_solved_contact_moves_with_friction() {
    let mut expected = Vec::new();
    for robot in SceneRobot::ALL {
        for (world, factor) in [(0, 1.0), (1, 0.5)] {
            expected.push(solo(home(robot, factor, world)));
        }
    }
    let rows = run(4, 4, |index| {
        let world = (index % 2) as u32;
        let factor = if world == 0 { 1.0 } else { 0.5 };
        home(SceneRobot::ALL[index / 2], factor, world)
    });
    assert_eq!(rows.len(), 4);
    for (row, (start, end, count)) in rows.iter().zip(expected) {
        assert_eq!(row.status, BatchStatus::Completed);
        assert_eq!(row.initial_digest, start);
        assert_eq!(row.terminal_digest, end);
        assert_eq!(row.contacts, count);
        assert!(count > 0);
    }
    for pair in rows.as_chunks::<2>().0 {
        let nominal = pair[0].first_floor_friction.unwrap();
        let scaled = pair[1].first_floor_friction.unwrap();
        assert!(nominal > 0.0);
        assert!((scaled - nominal * 0.5).abs() <= 1e-12, "{pair:?}");
    }
}

/// Doubling is exact in `f64`, so a draw that doubles every mass must move like the file that states them doubled. The
/// knees of this robot cannot reach zero, the engine's own reference pose.
#[test]
fn a_drawn_mass_moves_like_the_same_mass_in_the_file() {
    let (xml, _) = SceneRobot::Quadruped12.file();
    let mut name = "";
    let doubled: Vec<String> = xml
        .split('"')
        .map(|part| {
            let scaled = name.ends_with(" mass=") || name.ends_with(" diaginertia=");
            name = part;
            if !scaled {
                return part.to_owned();
            }
            let twice = part.split(' ').map(|x| 2. * x.parse::<f64>().unwrap());
            twice.map(|x| x.to_string()).collect::<Vec<_>>().join(" ")
        })
        .collect();
    let opts = SceneOptions::default();
    let address = WorldAddr::recorded(42, 0, 0);
    let draw = Randomization {
        mass_scale: [2.; 2],
        ..Randomization::NOMINAL
    }
    .draw(address)
    .unwrap();
    let walk = |mut scene: RefereeScene| {
        scene.apply_keyframe("home").unwrap();
        let mass = scene.facts().mass_kg;
        let control = scene.keyframe_control("home").unwrap().to_vec();
        let ran = solo(BatchInput {
            design_id: "quadruped-12".into(),
            scene,
            address,
            control,
        });
        (mass, ran)
    };
    let nominal = walk(RefereeScene::from_mjcf(xml, &opts).unwrap());
    let stated = walk(RefereeScene::from_mjcf(&doubled.join("\""), &opts).unwrap());
    let drawn = walk(draw.load(xml, true, &opts).unwrap());
    assert!((nominal.0 - 14.).abs() < 1e-9);
    assert!((stated.0 - 28.).abs() < 1e-9);
    assert_eq!(drawn, stated);
    assert_ne!(drawn.1.1, nominal.1.1);
    assert!(drawn.1.2 > 0);
}

#[test]
fn loading_a_draw_keeps_the_urdf_mesh_and_declared_effort() {
    let xml = r#"<robot name="mesh-cart">
      <mujoco><compiler meshdir="parts"/></mujoco>
      <link name="chassis">
        <inertial><mass value="2"/><inertia ixx="1" iyy="1" izz="1" ixy="0" ixz="0" iyz="0"/></inertial>
        <collision><geometry><mesh filename="corner.obj" scale="2 3 4"/></geometry></collision>
      </link>
      <link name="wheel">
        <inertial><mass value=".1"/><inertia ixx=".0001" iyy=".0001" izz=".0001" ixy="0" ixz="0" iyz="0"/></inertial>
        <collision><geometry><sphere radius=".05"/></geometry></collision>
      </link>
      <joint name="axle" type="continuous">
        <parent link="chassis"/><child link="wheel"/>
        <origin xyz="0 .15 -.1"/><axis xyz="0 1 0"/>
        <limit velocity="30" effort="2.5"/>
      </joint>
    </robot>"#;
    let source = Source::resolve(xml, |_| panic!("unexpected include")).unwrap();
    let opts = SceneOptions::default();
    let draw = Randomization {
        friction_scale: [0.8; 2],
        mass_scale: [1.25; 2],
        velocity_delta: [0.; 2],
    }
    .draw(WorldAddr::recorded(11, 42, 0))
    .unwrap();
    let name = "parts/corner.obj";
    assert!(
        source
            .load_draw(false, &BTreeMap::new(), &opts, draw)
            .is_err_and(|e| e.reason.contains(name))
    );
    let obj = b"v 0 0 0\nv .1 0 0\nv 0 .2 0\nv 0 0 .3\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n";
    let assets = BTreeMap::from([(name.to_owned(), obj.to_vec())]);
    let mut solo = source.load(false, &assets, &opts).unwrap();
    let mut loaded = source.load_draw(false, &assets, &opts, draw).unwrap();
    let original = source.inspect(&mut solo).unwrap().geometry;
    let changed = source.inspect(&mut loaded).unwrap().geometry;
    assert!(original.bounds.iter().any(|(link, _, _)| link == "chassis"));
    assert_eq!(changed.bounds, original.bounds);
    assert!((original.mass_kg - 2.1).abs() < 1e-12);
    assert!((changed.mass_kg - 2.1 * draw.mass_scale()).abs() < 1e-12);
    assert_eq!(loaded.add_effort_servos().unwrap(), [0.]);
    assert_eq!(loaded.facts().controls, ["axle"]);
}

#[test]
fn reload_rebuilds_the_floor_and_a_cancelled_batch_keeps_every_address() {
    let robot = SceneRobot::G1;
    let baseline = run(1, 1, |_| home(robot, 1.0, 0));
    let rows = run(1, 1, |_| home(robot, 0.75, 0));
    assert_eq!(baseline[0].address, rows[0].address);
    assert_ne!(
        baseline[0].first_floor_friction,
        rows[0].first_floor_friction
    );
    assert!((rows[0].first_floor_friction.unwrap() - 0.6).abs() < 1e-12);
    let stopped = RefereeBatch::new(25, 4)
        .unwrap()
        .run(
            H,
            N,
            |index| {
                Ok::<_, RefereeRefusal>(if index == 24 {
                    home(robot, 1.0, 0)
                } else {
                    box_at(index)
                })
            },
            || true,
        )
        .unwrap()
        .rows;
    assert_eq!(stopped.len(), 25);
    for row in stopped {
        assert_eq!(row.status, BatchStatus::Cancelled);
        assert_eq!(row.steps, 0);
        assert_eq!(row.initial_digest, row.terminal_digest);
    }
}

#[test]
fn address_owns_each_draw_and_bad_ranges_duplicate_rows_and_excess_workers_refuse() {
    let ranges = Randomization::default();
    let a = WorldAddr::recorded(10, 20, 30);
    let draw = ranges.draw(a).unwrap();
    assert_eq!(draw, ranges.draw(a).unwrap());
    for other in [
        WorldAddr::recorded(11, 20, 30),
        WorldAddr::recorded(10, 21, 30),
        WorldAddr::recorded(10, 20, 31),
    ] {
        let changed = ranges.draw(other).unwrap();
        assert_ne!(changed.mass_scale(), draw.mass_scale());
        assert_ne!(changed.friction_scale(), draw.friction_scale());
    }
    for bad in [[1.0, 0.1], [0.0, 0.5], [f64::NAN, 1.0]] {
        assert!(
            Randomization {
                mass_scale: bad,
                ..ranges
            }
            .validate()
            .is_err()
        );
    }
    assert!(
        Randomization {
            velocity_delta: [-f64::MAX, f64::MAX],
            ..ranges
        }
        .validate()
        .is_err()
    );
    assert!(RefereeBatch::new(0, 1).is_err());
    let duplicate =
        RefereeBatch::new(2, 1)
            .unwrap()
            .run(H, 1, |_| Ok::<_, ()>(box_scene(0, 0)), || false);
    assert!(matches!(
        duplicate,
        Err(BatchError::Referee(RefereeRefusal {
            kind: RefereeRefusalKind::InvalidParameter { field: "design_id" },
            ..
        }))
    ));
    for workers in [0, 9] {
        assert!(RefereeBatch::new(1, workers).is_err());
    }
}

#[test]
fn drawn_worlds_ignore_dormant_contact_overrides_and_scale_active_o_friction_once() {
    let xml = |attrs: &str, flag: Option<&str>, pair: &str| {
        let attrs = if attrs.is_empty() {
            String::new()
        } else {
            format!(" {attrs}")
        };
        let option = match flag {
            Some(value) => format!(
                r#"<option timestep="0.002" gravity="0 0 -9.81"{attrs}><flag override="{value}"/></option>"#
            ),
            None => format!(r#"<option timestep="0.002" gravity="0 0 -9.81"{attrs}/>"#),
        };
        format!(
            r#"<mujoco>{option}
              <worldbody>
                <geom name="floor" type="plane" size="0 0 1" friction="0.6 0.005 0.0001" solref="0.1 1"/>
                <body name="box" pos="0 0 0.05"><freejoint/>
                  <geom name="box_geom" type="box" size="0.1 0.1 0.05" mass="2" friction="0.6 0.005 0.0001" solref="0.1 1"/>
                </body>
              </worldbody>{pair}
            </mujoco>"#
        )
    };

    let soft = SceneOptions {
        profile: ContactProfile::named("round-newton-impratio100").expect("a registry profile"),
        ..SceneOptions::default()
    };
    let stiff = SceneOptions {
        profile: ContactProfile::named("round-newton-impratio100-stiff")
            .expect("a registry profile"),
        ..SceneOptions::default()
    };
    let address = WorldAddr::recorded(99, 0, 0);
    let draw_half = Randomization {
        friction_scale: [0.5; 2],
        ..Randomization::NOMINAL
    }
    .draw(address)
    .unwrap();
    let draw_one = Randomization::NOMINAL.draw(address).unwrap();

    let dormant = r#"o_friction="0.4 0.4 0.005 0.0001 0.0001" o_margin="0.03" o_solimp="0.2 0.25 0.001 0.5 2""#;
    let pair = r#"<contact><pair geom1="floor" geom2="box_geom" friction="0.5 0.5 0.005 0.0001 0.0001"/></contact>"#;

    let cases: [(&str, String); 9] = [
        ("plain", xml("", None, "")),
        ("absent-dormant", xml(dormant, None, "")),
        ("disabled-dormant", xml(dormant, Some("disable"), "")),
        (
            "enabled-friction",
            xml(
                r#"o_friction="0.4 0.4 0.005 0.0001 0.0001" o_solref="0.1 1""#,
                Some("enable"),
                "",
            ),
        ),
        (
            "enabled-margin-solimp",
            xml(
                r#"o_margin="0.03" o_solimp="0.2 0.25 0.001 0.5 2""#,
                Some("enable"),
                "",
            ),
        ),
        ("pair-plain", xml("", None, pair)),
        ("pair-absent-dormant", xml(dormant, None, pair)),
        ("pair-disabled-dormant", xml(dormant, Some("disable"), pair)),
        (
            "pair-enabled-friction",
            xml(
                r#"o_friction="0.4 0.4 0.005 0.0001 0.0001""#,
                Some("enable"),
                pair,
            ),
        ),
    ];

    let rows = run(cases.len(), 4, |i| {
        let (label, text) = &cases[i];
        BatchInput {
            design_id: (*label).into(),
            address,
            scene: draw_half.load(text, true, &soft).unwrap(),
            control: vec![],
        }
    });
    for row in &rows {
        assert_eq!(row.status, BatchStatus::Completed, "{}", row.design_id);
        assert!(row.contacts > 0, "{}", row.design_id);
    }

    // Plain geom 0.6 scaled by 0.5 -> 0.3; absent and disabled dormant overrides match bit-for-bit.
    let plain_mu = rows[0].first_floor_friction.unwrap();
    assert!((plain_mu - 0.3).abs() <= 1e-12, "plain mu={plain_mu}");
    for idx in [1, 2] {
        assert_eq!(
            rows[idx].initial_digest, rows[0].initial_digest,
            "{}",
            rows[idx].design_id
        );
        assert_eq!(
            rows[idx].terminal_digest, rows[0].terminal_digest,
            "{}",
            rows[idx].design_id
        );
        assert_eq!(
            rows[idx].contacts, rows[0].contacts,
            "{}",
            rows[idx].design_id
        );
        assert_eq!(
            rows[idx].first_floor_friction, rows[0].first_floor_friction,
            "{}",
            rows[idx].design_id
        );
    }

    // Active o_friction=0.4 scaled by 0.5 -> 0.2 (exactly once), matching solo o_friction=0.2
    // without file o_solref (proving profile solref still replaced file o_solref).
    let active_mu = rows[3].first_floor_friction.unwrap();
    assert!((active_mu - 0.2).abs() <= 1e-12, "active mu={active_mu}");
    let halved_solo_xml = xml(
        r#"o_friction="0.2 0.2 0.0025 0.00005 0.00005""#,
        Some("enable"),
        "",
    );
    let (start, end, contacts) = solo(BatchInput {
        design_id: "halved-solo".into(),
        address,
        scene: RefereeScene::from_mjcf(&halved_solo_xml, &soft).unwrap(),
        control: vec![],
    });
    assert_eq!(rows[3].initial_digest, start);
    assert_eq!(rows[3].terminal_digest, end);
    assert_eq!(rows[3].contacts, contacts);

    // Nominal draw (1.0x) preserves active o_friction=0.4 and plain geom=0.6.
    let nominal = run(2, 2, |i| {
        let idx = if i == 0 { 0 } else { 3 };
        let (label, text) = &cases[idx];
        BatchInput {
            design_id: (*label).into(),
            address,
            scene: draw_one.load(text, true, &soft).unwrap(),
            control: vec![],
        }
    });
    assert!((nominal[0].first_floor_friction.unwrap() - 0.6).abs() <= 1e-12);
    assert!((nominal[1].first_floor_friction.unwrap() - 0.4).abs() <= 1e-12);

    // Active override without o_friction still scales geom friction once (0.6 * 0.5 = 0.3)
    // while keeping active o_margin and o_solimp.
    assert!((rows[4].first_floor_friction.unwrap() - 0.3).abs() <= 1e-12);
    assert_ne!(rows[4].terminal_digest, rows[0].terminal_digest);

    // Explicit <contact><pair> friction=0.5 scaled by 0.5 -> 0.25; absent and disabled dormant
    // overrides match plain pair bit-for-bit, while enabled o_friction=0.4 overrides pair to 0.2.
    assert!((rows[5].first_floor_friction.unwrap() - 0.25).abs() <= 1e-12);
    for idx in [6, 7] {
        assert_eq!(
            rows[idx].initial_digest, rows[5].initial_digest,
            "{}",
            rows[idx].design_id
        );
        assert_eq!(
            rows[idx].terminal_digest, rows[5].terminal_digest,
            "{}",
            rows[idx].design_id
        );
        assert_eq!(
            rows[idx].contacts, rows[5].contacts,
            "{}",
            rows[idx].design_id
        );
        assert_eq!(
            rows[idx].first_floor_friction, rows[5].first_floor_friction,
            "{}",
            rows[idx].design_id
        );
    }
    assert!((rows[8].first_floor_friction.unwrap() - 0.2).abs() <= 1e-12);

    // Drawn worlds still apply the contact profile's solref even with active o_solref="0.1 1".
    let mut drawn_soft = draw_half.load(&cases[3].1, true, &soft).unwrap();
    let mut drawn_stiff = draw_half.load(&cases[3].1, true, &stiff).unwrap();
    for _ in 0..N {
        drawn_soft.step(&[], H).unwrap();
        drawn_stiff.step(&[], H).unwrap();
    }
    let soft_sink = 0.05 - drawn_soft.link_motion("box").unwrap().position_m[2];
    let stiff_sink = 0.05 - drawn_stiff.link_motion("box").unwrap().position_m[2];
    assert_ne!(drawn_stiff.state_digest(), drawn_soft.state_digest());
    assert!(
        soft_sink > 0.0 && stiff_sink > 0.0 && stiff_sink < soft_sink * 0.5,
        "drawn soft sink {soft_sink} m vs stiff sink {stiff_sink} m"
    );
}
