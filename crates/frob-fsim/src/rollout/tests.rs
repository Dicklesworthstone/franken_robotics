#![allow(clippy::print_stdout)] // the end-to-end script reads the `measured` lines

use std::num::NonZeroU64;

use super::*;
use crate::job::content::{Ground, numbers, states};
use crate::job::{Cadence, DEFAULT_CHUNK_STEPS};
use crate::referee::scene::SceneRobot;
use crate::referee::{CatalogRobot, STANDARD_GRAVITY_M_S2};

const PROFILE: &str = "round-pgs-noslip-stiff";

/// A 2 kg ball of radius 0.1 m that starts 5 mm above the floor of its file's origin.
const BALL: &str = r#"<mujoco model="ball">
  <option timestep="0.001"/>
  <worldbody>
    <body name="ball" pos="0 0 0.105">
      <freejoint/>
      <geom name="ball" type="sphere" size="0.1" mass="2" friction="0.5 0.005 0.0001"/>
    </body>
  </worldbody>
</mujoco>"#;

fn nonzero(n: u64) -> NonZeroU64 {
    NonZeroU64::new(n).unwrap()
}

fn cadence(chunk_steps: u64, sample_every: u64) -> Cadence {
    Cadence::new(
        [nonzero(1), nonzero(1000)],
        nonzero(chunk_steps),
        nonzero(sample_every),
    )
    .unwrap()
}

fn job(setup: &Setup, worlds: &[RefereeState], schedule: &[f64], horizon: u64) -> Job {
    let [model, scene] = setup.blocks().unwrap();
    Job {
        stack_receipt: frob_core::stack::BUILT_UNDER.receipt.digest(),
        model,
        scene,
        initial_states: states(worlds),
        control: Control::Schedule(numbers(schedule)),
        horizon,
        cadence: cadence(DEFAULT_CHUNK_STEPS.get(), 1),
        seeds: vec![38],
        outputs: vec![Output::State("q".into()), Output::State("v".into())],
    }
}

fn g1() -> (RefereeModel, RefereeState) {
    let model = DYNAMICS.catalog_model(CatalogRobot::G1).unwrap();
    let state = DYNAMICS.reference_state(&model);
    (model, state)
}

fn efforts(rows: usize) -> Vec<f64> {
    (0..rows * 29)
        .map(|i| ((i * 7919 % 101) as f64 - 50.0) * 1e-3)
        .collect()
}

fn ball() -> Setup {
    Setup::Scene {
        robot: RobotFile::Mjcf(BALL.into()),
        ground: Some(Ground {
            z_m: 0.0,
            friction: 0.5,
        }),
        profile: PROFILE.into(),
        effort_servos: false,
    }
}

fn at_rest() -> RefereeState {
    RefereeState {
        q: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        v: vec![0.0; 6],
    }
}

fn read(bytes: &[u8]) -> Vec<f64> {
    read_numbers("columns", &Block(bytes.to_vec())).unwrap()
}

/// All columns of a job with one numeric output.
fn column(job: &Job) -> Vec<f64> {
    run(job)
        .unwrap()
        .iter()
        .flat_map(|c| read(c.columns()))
        .collect()
}

fn why(job: &Job) -> String {
    match Rollout::start(job) {
        Ok(_) => panic!("the job was accepted"),
        Err(refusal) => refusal.reason,
    }
}

#[test]
fn a_free_rollout_is_the_step_of_the_trait_repeated() {
    let (model, start) = g1();
    let controls = efforts(12);
    let mut moving = start.clone();
    moving.v[5] = 0.25;
    let job = job(
        &Setup::Catalog(CatalogRobot::G1),
        &[start.clone(), moving.clone()],
        &controls,
        12,
    );
    let chunks = run(&Job {
        cadence: cadence(5, 1),
        ..job
    })
    .unwrap();
    let extents: Vec<_> = chunks
        .iter()
        .map(|c| (c.extent().first_step, c.extent().steps))
        .collect();
    assert_eq!(extents, [(0, 5), (5, 5), (10, 2)]);
    assert!(chunks.iter().all(|c| c.events() == b"[]"));

    let mut expected = [start, moving];
    let h = Rational::new(1, 1000).unwrap();
    let mut rows = controls.as_chunks::<29>().0.iter();
    for chunk in &chunks {
        let (mut q, mut v) = (Vec::<f64>::new(), Vec::<f64>::new());
        for _ in 0..chunk.extent().steps {
            let tau = rows.next().unwrap();
            for state in &mut expected {
                *state = DYNAMICS.step_free(&model, state, tau, h).unwrap();
                q.extend(&state.q);
                v.extend(&state.v);
            }
        }
        q.extend(v);
        let bits = |x: &[f64]| x.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&read(chunk.columns())), bits(&q));
    }
    assert_ne!(expected[0], expected[1]);
}

#[test]
fn samples_do_not_depend_on_the_chunks() {
    let (_, start) = g1();
    let job = job(
        &Setup::Catalog(CatalogRobot::G1),
        &[start],
        &efforts(20),
        20,
    );
    let mut every = job.clone();
    every.outputs = vec![Output::State("q".into())];
    let all = column(&every);
    for chunk_steps in [1, 3, 7, 20, 90] {
        let mut some = every.clone();
        some.cadence = cadence(chunk_steps, 6);
        let sampled: Vec<f64> = [5, 11, 17]
            .iter()
            .flat_map(|&step| all[step * 36..(step + 1) * 36].to_vec())
            .collect();
        assert_eq!(column(&some), sampled, "{chunk_steps} steps per chunk");
    }
}

#[test]
fn a_zero_step_job_evaluates_the_forward_dynamics() {
    let (model, start) = g1();
    let mut turned = start.clone();
    turned.q[9] = 0.3;
    let tau = efforts(1);
    let mut job = job(
        &Setup::Catalog(CatalogRobot::G1),
        &[start.clone(), turned.clone()],
        &tau,
        0,
    );
    job.outputs = vec![
        Output::State("qdd".into()),
        Output::EnergyLedger,
        Output::Digests,
    ];
    let chunks = run(&job).unwrap();
    let [chunk] = chunks.as_slice() else {
        panic!("{} chunks", chunks.len())
    };
    let mut expected = Vec::new();
    for s in [&start, &turned] {
        write_numbers(
            &mut expected,
            &DYNAMICS.forward_dynamics(&model, s, &tau).unwrap(),
        );
    }
    for s in [&start, &turned] {
        expected.extend(digest::state_digest_bytes(30, &s.q, &s.v));
    }
    assert_eq!(chunk.columns(), expected);
    assert!(chunk.extent().is_final);
}

#[test]
fn a_falling_robot_gains_the_energy_gravity_gives_it() {
    let (model, start) = g1();
    let mut job = job(
        &Setup::Catalog(CatalogRobot::G1),
        &[start],
        &vec![0.0; 400 * 29],
        400,
    );
    job.cadence = cadence(250, 100);
    job.outputs = vec![Output::EnergyLedger];
    let rows = column(&job);
    assert_eq!(rows.len(), 4 * 7);
    let mass = DYNAMICS.describe(&model).mass_kg;
    let mut before = 0.0;
    for (index, row) in rows.as_chunks::<7>().0.iter().enumerate() {
        let speed = STANDARD_GRAVITY_M_S2 * 0.1 * (index + 1) as f64;
        let kinetic = 0.5 * mass * speed * speed;
        let off = (row[0] - kinetic).abs() / kinetic;
        println!("measured free_fall_energy {off:e}");
        assert!(off < 1e-9, "{} J, expected {kinetic} J", row[0]);
        // The terms cover all hundred steps since the last row, not only the sampled one.
        assert!((row[1] - (kinetic - before)).abs() / kinetic < 1e-9);
        assert!((row[1] - row[2] - row[6]).abs() / kinetic < 1e-9);
        assert_eq!(row[3..6], [0.0; 3]);
        before = kinetic;
    }
}

#[test]
fn a_ball_that_lands_reports_the_contact_and_its_energy() {
    let mut job = job(&ball(), &[at_rest()], &[], 1500);
    job.outputs = vec![
        Output::Events,
        Output::State("q".into()),
        Output::State("v".into()),
        Output::EnergyLedger,
    ];
    let chunks = run(&job).unwrap();
    assert_eq!(chunks.len(), 6);
    let text: String = chunks
        .iter()
        .map(|c| std::str::from_utf8(c.events()).unwrap())
        .collect();
    let landing = text
        .find(r#"{"kind":"contact-begin","links":["#)
        .expect("a landing");
    let landing = &text[landing..landing + text[landing..].find('}').unwrap() + 1];
    println!("measured landing {landing}");
    // 5 mm of free fall take 31.9 ms. Contact begins in the step that passes or predicts it.
    let step: u64 = landing
        .split(r#""step":"#)
        .nth(1)
        .and_then(|s| s.split(',').next())
        .and_then(|s| s.parse().ok())
        .unwrap();
    assert!((25..=33).contains(&step), "lands in step {step}");
    assert!(landing.contains(r#""ball""#) && landing.contains("null"));
    assert!(landing.ends_with(r#""world":0}"#));

    let columns: Vec<_> = chunks.iter().map(|c| read(c.columns())).collect();
    let last = columns.last().unwrap();
    let (q, v) = (&last[249 * 7..250 * 7], &last[250 * 7 + 249 * 6..250 * 13]);
    assert!(v.iter().all(|v| v.abs() < 1e-3), "still moving: {v:?}");
    let fallen = -q[2];
    assert!((fallen - 0.005).abs() < 2e-4, "fell {fallen} m");

    let sum = |term: usize| -> f64 {
        let rows = columns
            .iter()
            .flat_map(|c| c[250 * 13..].as_chunks::<7>().0);
        rows.map(|row| row[term]).sum()
    };
    let [stored, external, contact, dissipated, numerical, residual] = [1, 2, 3, 4, 5, 6].map(sum);
    println!(
        "measured landing_energy fallen_m={fallen} contact_j={contact} numerical_j={numerical}"
    );
    // The contact's work is a part of the external work, and gravity did the rest.
    assert!((external - contact - 2.0 * 9.81 * fallen).abs() < 1e-9);
    assert!((stored - external + dissipated + numerical - residual).abs() < 1e-9);
    // The ball lies still, so the energy it gained in the fall is gone again.
    assert!(stored.abs() < 1e-5, "{stored} J are left");
}

#[test]
fn a_file_job_reports_what_the_import_changed() {
    let (text, _) = SceneRobot::Quadruped12.file();
    let setup = Setup::Scene {
        robot: RobotFile::Mjcf(text.into()),
        ground: None,
        profile: PROFILE.into(),
        effort_servos: false,
    };
    let engine = Engine::load(&setup).unwrap();
    let (nq, nv, inputs) = engine.sizes();
    let Engine::Scene(scene) = &engine else {
        panic!("not a scene")
    };
    let notes = scene.import_notes().len();
    assert!(notes > 0);
    let start = scene.state();
    assert_eq!((start.q.len(), start.v.len()), (nq, nv));
    let mut job = job(&setup, &[start], &vec![0.0; 2 * inputs], 2);
    job.cadence = cadence(1, 1);
    job.outputs.push(Output::Events);
    let chunks = run(&job).unwrap();
    let count = |c: &Chunk| {
        std::str::from_utf8(c.events())
            .unwrap()
            .matches(r#""kind":"import-note""#)
            .count()
    };
    assert_eq!((count(&chunks[0]), count(&chunks[1])), (notes, 0));
}

#[test]
fn a_scene_starts_from_the_state_it_is_given() {
    let mut moving = at_rest();
    moving.q[0] = 0.4;
    moving.v[1] = -0.2;
    let mut job = job(&ball(), &[at_rest(), moving.clone()], &[], 0);
    job.outputs = vec![Output::State("q".into()), Output::State("v".into())];
    let values = column(&job);
    let mut expected = at_rest().q;
    expected.extend(&moving.q);
    expected.extend(at_rest().v);
    expected.extend(&moving.v);
    assert_eq!(values, expected);
}

#[test]
fn setups_survive_their_blocks_and_nothing_else_is_read() {
    let urdf = Setup::Scene {
        robot: RobotFile::Urdf {
            text: "<robot name=\"\u{e9}\"/>\n".into(),
            floating_base: true,
        },
        ground: None,
        profile: PROFILE.into(),
        effort_servos: true,
    };
    for setup in [Setup::Catalog(CatalogRobot::G1), ball(), urdf] {
        let [model, scene] = setup.blocks().unwrap();
        assert_eq!(Setup::from_blocks(&model, &scene).unwrap(), setup);
        for (field, edited) in [("model", &model), ("scene", &scene)] {
            // One more member than the setup has.
            let mut more = edited.to_vec();
            let end = more.pop();
            more.extend(if more.len() > 1 { &b","[..] } else { b"" });
            more.extend(br#""zzz":1"#);
            more.extend(end);
            let more = Block(more);
            let pair = if field == "model" {
                (&more, &scene)
            } else {
                (&model, &more)
            };
            let refusal = Setup::from_blocks(pair.0, pair.1).unwrap_err();
            assert!(refusal.reason.contains("canonical form"), "{refusal}");
        }
    }
    let nan = Setup::Scene {
        robot: RobotFile::Mjcf(BALL.into()),
        ground: Some(Ground {
            z_m: f64::NAN,
            friction: 0.5,
        }),
        profile: PROFILE.into(),
        effort_servos: false,
    };
    assert!(nan.blocks().is_err());
}

#[test]
fn a_job_that_does_not_fit_its_robot_is_refused_before_a_step() {
    let (_, start) = g1();
    let good = job(
        &Setup::Catalog(CatalogRobot::G1),
        std::slice::from_ref(&start),
        &efforts(3),
        3,
    );
    assert!(Rollout::start(&good).is_ok());
    let edited = |edit: &dyn Fn(&mut Job)| {
        let mut job = good.clone();
        edit(&mut job);
        why(&job)
    };

    let short = edited(&|j| j.control = Control::Schedule(numbers(&efforts(2))));
    assert!(short.contains("58 numbers; 3 rows of 29"), "{short}");
    let ragged = edited(&|j| j.initial_states.0.push(0));
    assert!(ragged.contains("569 bytes"), "{ragged}");
    let narrow = edited(&|j| j.initial_states.0.truncate(560));
    assert!(
        narrow.contains("70 numbers; each world of this robot has 36 positions and 35"),
        "{narrow}"
    );
    let none = edited(&|j| j.initial_states.0.clear());
    assert!(
        none.starts_with("`initial_states` of the job: 0 numbers"),
        "{none}"
    );
    let program = edited(&|j| j.control = Control::Program(Block(vec![1])));
    assert!(program.contains("no controller programs"), "{program}");
    let column = edited(&|j| j.outputs.push(Output::State("heat".into())));
    assert!(column.contains("no state column `heat`"), "{column}");
    let huge = edited(&|j| {
        j.horizon = 1 << 21;
        j.cadence = cadence(1 << 21, 1);
        j.control = Control::Schedule(Block(vec![0; (29 * 8) << 21]));
    });
    assert!(huge.contains("does not fit a frame"), "{huge}");
    let nan = edited(&|j| {
        let mut state = start.clone();
        state.v[2] = f64::NAN;
        j.initial_states = states(&[state]);
    });
    assert_eq!(nan, "non-finite value in `v` at index 2");

    let mut scene = job(&ball(), &[at_rest()], &[], 1);
    scene.outputs = vec![Output::State("qdd".into())];
    assert!(why(&scene).contains("no state column `qdd`"));
}
