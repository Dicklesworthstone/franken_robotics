#![forbid(unsafe_code)]

//! C-09. Check the reference and production actions against independent
//! geometric and dynamical answers. All designs in this target are synthetic.

#[path = "support/c09.rs"]
mod c09;

use c09::*;
use frob_algebra::FiniteGroup::{C2, D2};
use frob_algebra::group::{
    context::{Anchor, BodyLayout, Breaker, Direction, Joint, Module, Placement},
    quad::{self, Cohort::*},
};
use frob_core::{id::hash_blob, m1_contracts::ModelId};
use std::array::from_fn;
use std::io::Write;

#[test]
fn s3_parity_axes() {
    fn check<S: Subject>() {
        assert_eq!(
            S::image(1, [1, 0, 0], true),
            [-1, 0, 0],
            "KA-068 observed roll under the sagittal mirror"
        );
        assert_eq!(
            S::image(1, [0, 1, 0], true),
            [0, 1, 0],
            "KA-068 observed pitch under the sagittal mirror"
        );
        assert_eq!(
            S::image(1, [0, 0, 1], true),
            [0, 0, -1],
            "KA-068 observed yaw under the sagittal mirror"
        );
        assert_eq!(S::image(1, [2, -3, 7], true), [-2, -3, -7]);
        assert_eq!(S::image(1, [11, 13, 17], false), [11, -13, 17]);
    }
    check::<Reference>();
    check::<Native>();
}

#[test]
fn s1_step_equivariance() {
    fn check<S: Subject>(q: State, g: usize, case: usize) -> [f64; 2] {
        let image = transport::<S>(g, q);
        let [x, v, w, clearance] = exact(q);
        let expected = [
            S::image(g, x, false),
            S::image(g, v, false),
            S::image(g, w, true),
            clearance,
        ];
        let actual = exact(image);
        for (i, row) in actual.into_iter().enumerate() {
            for (j, value) in row.into_iter().enumerate() {
                assert_eq!(
                    value, expected[i][j],
                    "KA-066 observed transformed step generator {g}, state {case}, component {i}:{j}: {q:?}"
                );
            }
        }
        fn residual<T: Float>(expected: [Vector; 4], step: [[T; 3]; 4]) -> f64 {
            let mut peak = 0f64;
            for i in 0..4 {
                for j in 0..3 {
                    let truth = expected[i][j] as f64 / [1024., 32., 32., 1024.][i];
                    let actual: f64 = step[i][j].into();
                    assert!(actual.is_finite(), "component {i}:{j}");
                    peak = peak.max((actual - truth).abs() / truth.abs().max(1.));
                }
            }
            peak
        }
        [
            residual(expected, step(image, 1.0f64 / 32.)),
            residual(expected, step(image, 1.0f32 / 32.)),
        ]
    }
    let mut next = random();
    for g in [1, 2] {
        let mut peak = [0f64; 2];
        for case in 0..1000 {
            let mut q: State = from_fn(|_| next());
            q[7][2] = 16;
            let raw = check::<Reference>(q, g, case);
            let measures = check::<Native>(q, g, case);
            for i in 0..2 {
                peak[i] = peak[i].max(raw[i]).max(measures[i]);
                assert!(
                    peak[i] <= [1e-12, 1e-5][i],
                    "generator {g}, state {case}: {q:?}"
                );
            }
        }
        writeln!(
            std::io::stdout().lock(),
            "c09_step generator={g} states=1000 f64={} f32={}",
            peak[0],
            peak[1]
        )
        .unwrap();
    }
}

#[test]
fn s2_mass_matrix_equivariance() {
    let mut next = random();
    for _ in 0..1000 {
        let r = next();
        let m = mass(r);
        for g in 0..4 {
            let s: [i64; 6] = from_fn(|i| Native::image(g, [1; 3], i < 3)[i % 3]);
            let transported: [[i64; 6]; 6] = from_fn(|i| from_fn(|j| s[i] * m[i][j] * s[j]));
            assert_eq!(
                mass(Native::image(g, r, false)),
                transported,
                "r={r:?} g={g}"
            );
        }
    }
}

#[test]
fn horizontal_frame_change_moves_the_observed_plane_too() {
    use frob_algebra::FiniteGroup::Dn;
    use frob_algebra::group::context::Frame;

    let mut next = random();
    let translation = [5, -7, 0];
    let mut without_plane_update = 0;
    for g in 1..=3 {
        let yaw = Frame::new(Dn(4), g).unwrap();
        let inverse = Frame::new(Dn(4), 4 - g).unwrap();
        for _ in 0..1000 {
            let q: State = from_fn(|_| next());
            let mut moved: State = from_fn(|j| yaw.grid_vector(q[j], matches!(j, 2 | 5)).unwrap());
            moved[0] = from_fn(|j| moved[0][j] + translation[j]);
            let [position, velocity, spin, clearance] = exact(moved);
            let dx: Vector = from_fn(|j| position[j] - 1024 * translation[j]);
            let offset_change: i64 = moved[7].iter().zip(translation).map(|(n, t)| n * t).sum();
            let restored = [
                inverse.grid_vector(dx, false).unwrap(),
                inverse.grid_vector(velocity, false).unwrap(),
                inverse.grid_vector(spin, true).unwrap(),
                clearance.map(|h| h - 1024 * offset_change),
            ];
            assert_eq!(restored, exact(q), "world yaw {g} quarters: {q:?}");
            without_plane_update += usize::from(clearance != restored[3]);
        }
    }
    assert!(
        without_plane_update > 0,
        "terrain-sensitive observation required"
    );
}

#[test]
fn s4_nested_groups() {
    for design in [Symmetric, FrontLidar, PayloadLeft] {
        let group = actual(design);
        let mech = group.mechanical();
        let observed = Native::observed(design);
        assert_eq!(observed, Reference::observed(design));
        for &g in &observed {
            assert!(mech.elements().contains(g));
            assert!(observed.contains(&mech.elements().inverse(g).unwrap()));
            assert!(group.channels(g).is_ok());
            for &h in &observed {
                assert!(observed.contains(&mech.elements().compose(g, h).unwrap()));
            }
        }
        // Strip mounts, payloads and task terms without dropping the
        // body-state observations, which contain no mounted channels.
        let mut key = group.key().clone();
        key.sensors = (0..8)
            .map(frob_algebra::group::context::Channel::Position)
            .collect();
        key.calibration = Some(vec![]);
        key.payload = Some(vec![]);
        key.task = Some(vec![]);
        assert_eq!(
            mech.clone().observe(key).unwrap().elements(),
            mech.elements()
        );
    }
}

#[test]
fn s5_front_lidar() {
    let g = actual(FrontLidar);
    assert_eq!(g.mechanical().elements().elements(), [0, 1, 2, 3]);
    assert_eq!(
        Native::observed(FrontLidar),
        [0, 1],
        "KA-070 observed front-lidar group"
    );
    for e in [2, 3] {
        assert_eq!(g.breaker(e), Some(Breaker::Calibration));
    }
    assert_eq!(Native::observed(Symmetric), [0, 1, 2, 3]);
    writeln!(
        std::io::stdout().lock(),
        "c09_groups model={} mech=4 obs=2 breaker=lidar_mount",
        FrontLidar.name()
    )
    .unwrap();
}

#[test]
fn s6_two_latches() {
    let commands = [[0, 0], [1, 0], [0, 1], [1, 1]];
    let succeeds = |[a, b]: [i32; 2]| a + b == 1;
    let tied = commands.into_iter().filter(|[a, b]| a == b).any(succeeds);
    assert!(!tied);
    assert_eq!(commands.map(succeeds), [false, true, true, false]);
    // Probabilities in units of one half. The inverse action swaps the
    // two off-diagonal commands, and all mass stays on successes.
    let weights = [0, 1, 1, 0];
    let mut wins = 0;
    for (i, [a, b]) in commands.into_iter().enumerate() {
        let j = commands.iter().position(|c| *c == [b, a]).unwrap();
        assert_eq!(weights[i], weights[j]);
        if succeeds([a, b]) {
            wins += weights[i];
        }
    }
    assert_eq!(wins, 2);
    assert_eq!(
        latch_report(tied),
        "excluded tied deterministic class only",
        "KA-069 observed verdict for the deterministic class"
    );
}

#[test]
fn s7_one_sided_payload() {
    let group = actual(PayloadLeft);
    assert_eq!(
        Native::observed(PayloadLeft),
        [0],
        "KA-071 observed group after applying one-sided payload"
    );
    assert_eq!(group.breaker(1), Some(Breaker::Payload));
    let context = live(&group);
    let mut bound = group.compile(context.clone()).unwrap();
    let x: Vec<_> = (1..=15).map(f64::from).collect();
    let tick = bound
        .tick(0, 1, Some((0, &context)), &x, |obs| obs[..8].to_vec())
        .unwrap();
    assert_eq!(tick.applied, 0);
    assert_eq!(tick.commands, x[..8]);
    assert_eq!(tick.breaker, Some(Breaker::Payload));
    let mut key = context.observation;
    key.payload = Some(vec![]);
    assert_eq!(
        quad::mechanical()
            .unwrap()
            .observe(key)
            .unwrap()
            .elements()
            .elements(),
        [0, 1]
    );
}

#[test]
fn s8_breakers_replay() {
    for design in [Symmetric, FrontLidar, PayloadLeft] {
        let group = actual(design);
        let retained = Native::observed(design);
        for g in 0..4 {
            let reason = Native::breaker(design, g);
            assert_eq!(reason, Reference::breaker(design, g));
            assert_eq!(reason.is_none(), retained.contains(&g));
            let f = frob_algebra::group::context::Frame::new(D2, g).unwrap();
            let key = group.key();
            let sensors = f.fixes(key.calibration.as_ref().unwrap());
            let payload = f.fixes(key.payload.as_ref().unwrap());
            match reason {
                None => {
                    assert!(sensors && payload && f.fixes(key.task.as_ref().unwrap()));
                    assert!(f.fixes_direction([0, 0, -1]));
                }
                Some(Breaker::Calibration) => assert!(!sensors),
                Some(Breaker::Payload) => assert!(!payload),
                other => panic!("unexpected breaker {other:?}"),
            }
        }
    }
}

#[test]
fn one_sided_patch_does_not_license_reduction() {
    let g = actual(FrontLidar);
    let mut context = live(&g);
    context.terrain = Some(vec![Placement {
        at: Anchor::Grid([0, 81_000, 0]),
        facing: None,
        card: hash_blob(b"slippery"),
    }]);
    let mut bound = g.compile(context.clone()).unwrap();
    assert_eq!(bound.report().observed.elements(), [0, 1]);
    assert_eq!(bound.report().retained.elements(), [0]);
    let a = bound
        .tick(0, 1, Some((0, &context)), &[0.; 15], |_| {
            vec![1., 0., 2., 0., 3., 0., 4., 0.]
        })
        .unwrap();
    assert_eq!(a.breaker, Some(Breaker::Terrain));
    assert_eq!(a.commands, [1., 0., 2., 0., 3., 0., 4., 0.]);
}

#[test]
fn signed_permutation_derivation() {
    for (group, hips) in [
        (C2, vec![[0, 2, 0], [0, -2, 0]]),
        (D2, vec![[3, 2, 0], [3, -2, 0], [-3, 2, 0], [-3, -2, 0]]),
    ] {
        let sites = hips
            .iter()
            .map(|&p| Module {
                at: Anchor::Grid(p),
                card: hash_blob(b"leg"),
                joints: (0..3)
                    .map(|axis| Joint {
                        axis: Direction { axis, sign: 1 },
                        limits: [-1, 1],
                        gear: 3,
                        motor_direction: 1,
                        actuator_card: hash_blob(b"motor"),
                    })
                    .collect(),
            })
            .collect();
        let body = BodyLayout {
            model: ModelId::from_canonical_bytes(b"C-09 signed axes"),
            candidates: group,
            chassis_moments: [5, 6, 7],
            sites,
        }
        .discover()
        .unwrap();
        assert_eq!(body.elements().elements().len(), group.order().unwrap());
        for &g in body.elements().elements() {
            let (joints, motors) = body.coordinate_images(g).unwrap();
            let s = Native::image(g, [1, 1, 1], true);
            assert_eq!(s, [[1, 1, 1], [-1, 1, -1], [1, -1, -1], [-1, -1, 1]][g]);
            for i in 0..hips.len() {
                for (axis, &sign) in s.iter().enumerate() {
                    let k = 3 * i + axis;
                    assert_eq!(joints.perm[k], 3 * (i ^ g) + axis);
                    assert_eq!(i64::from(joints.signs[k]), sign);
                }
            }
            assert_eq!(motors, joints);
        }
        let mut polar = body.layout().clone();
        for site in polar.sites.iter_mut().skip(1).step_by(2) {
            site.joints[1].axis.sign = -1;
        }
        assert_eq!(
            &polar
                .discover()
                .unwrap()
                .coordinate_images(1)
                .unwrap()
                .0
                .signs[..3],
            &[-1, -1, -1]
        );
    }
}
