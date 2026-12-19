//! N22b-37. Run with --nocapture to retain the per-stabilizer evidence.
#![forbid(unsafe_code)]

use std::io::{self, Write};

#[path = "support/symmetric.rs"]
mod symmetric;

use frob_algebra::FiniteGroup::{self, C2, D2, Dn};
use frob_algebra::group::context::{Anchor, Breaker, Channel, Direction, Placement, Subgroup};
use frob_control::symmetry::{
    Error,
    use_group::{Gravity, Instant, Pair, Stride, StrideGroup, UseGroup, UseGroupCache, Witness},
};
use frob_core::id::hash_blob;
use frob_core::qty::{Angle, Ratio};
use frob_core::refusal::{Refusal, RefusalCode, RetryPolicy};
use frob_core::registry::refusals::{EMBEDDED_REFUSALS_TOML, RefusalRegistry};
use frob_sense::symmetry::guard::Observed;
use symmetric::{live, robot, stand};

fn quad() -> Observed {
    robot(D2, 1, |_| {})
}

fn place(y: i64) -> Placement {
    Placement {
        at: Anchor::Grid([0, y, 0]),
        facing: None,
        card: hash_blob(b"asymmetry"),
    }
}

fn front() -> Observed {
    robot(D2, 1, |obs| {
        obs.sensors.push(Channel::Reading(0));
        obs.calibration = Some(vec![Placement {
            at: Anchor::Grid([300_000, 0, 100_000]),
            facing: Some(Direction { axis: 0, sign: 1 }),
            card: hash_blob(b"lidar FOV 110 degrees"),
        }]);
    })
}

fn slope(theta: f64) -> Gravity {
    let (s, c) = theta.to_radians().sin_cos();
    Gravity::measured([0., -s, -c].map(Ratio::new))
}

fn trot() -> Instant {
    let mut context = stand(4);
    context.mode[1].loaded = false;
    context.mode[2].loaded = false;
    context
}

fn check(obs: &Observed, context: &Instant, expected: &[usize]) -> UseGroup {
    let proof = UseGroup::compute(obs, live(obs), context).unwrap();
    assert_eq!(proof.selected().elements(), expected);
    assert_eq!(proof.stages().len(), 4);
    writeln!(
        io::stdout().lock(),
        "context={} retained={expected:?} stages={:?}",
        proof.context_id(),
        proof.stages()
    )
    .unwrap();
    proof
}

fn refusal(err: Error, expected: RefusalCode) -> Box<Refusal> {
    let Error::Refused(r) = err else {
        panic!("expected a structured refusal: {err:?}")
    };
    assert_eq!(r.code, expected);
    assert_eq!(r.retry, RetryPolicy::AfterChange);
    let table = RefusalRegistry::from_bytes(EMBEDDED_REFUSALS_TOML.as_bytes()).unwrap();
    assert_eq!(table.exit_for(r.code).unwrap(), 3);
    r
}

#[test]
fn flat_stand() {
    let p = check(&quad(), &stand(4), &[0, 1, 2, 3]);
    assert!(p.stages().iter().all(|s| s.removed.is_empty()));
    assert_eq!(p.gravity().tolerance, None);
    assert_eq!(p.gravity().input, p.gravity().applied);
}

#[test]
fn front_lidar() {
    let sensor = front();
    check(&sensor, &stand(4), &[0, 1]);
    for g in [2, 3] {
        assert_eq!(sensor.group().breaker(g), Some(Breaker::Calibration));
    }
}

#[test]
fn side_slope() {
    let mut scene = stand(4);
    scene.conditions.gravity = slope(10.0);
    let proof = check(&quad(), &scene, &[0, 2]);
    assert_eq!(
        proof.stages()[0].removed,
        vec![(1, Witness::Gravity(1)), (3, Witness::Gravity(1))]
    );
}

#[test]
fn side_slope_with_lidar() {
    let mut scene = stand(4);
    scene.conditions.gravity = slope(10.0);
    check(&front(), &scene, &[0]);
}

#[test]
fn forward_command() {
    let mut scene = stand(4);
    scene.conditions.twist.linear[0] = 500_000;
    let proof = check(&quad(), &scene, &[0, 1]);
    assert_eq!(proof.stages()[3].removed.len(), 2);
}

#[test]
fn yaw_command() {
    let mut scene = stand(4);
    scene.conditions.twist.angular[2] = 300_000;
    let proof = check(&quad(), &scene, &[0, 3]);
    assert_eq!(
        proof.stages()[3].removed[0],
        (
            1,
            Witness::Twist {
                axial: true,
                component: 2
            }
        )
    );
    assert_eq!(proof.stages()[3].generators, [3]);
}

#[test]
fn forward_and_yaw() {
    let mut scene = stand(4);
    scene.conditions.twist.linear[0] = 500_000;
    scene.conditions.twist.angular[2] = 300_000;
    check(&quad(), &scene, &[0]);
}

#[test]
fn trot_stance() {
    let p = check(&quad(), &trot(), &[0, 3]);
    assert_eq!(p.stages()[2].generators, [3]);
}

#[test]
fn trot_forward() {
    let mut scene = trot();
    scene.conditions.twist.linear[0] = 500_000;
    let p = check(&quad(), &scene, &[0]);
    assert_eq!(p.stages()[2].fixed.elements(), [0, 3]);
    assert_eq!(p.stages()[3].fixed.elements(), [0, 1]);
    assert_eq!(p.stages()[3].removed.len(), 1);
}

#[test]
fn one_sided_patch() {
    let mut scene = stand(4);
    for x in [-1, 1] {
        for y in [-1, 1] {
            let mut cell = place(y);
            cell.at = Anchor::Grid([x, y, 0]);
            cell.card = if y > 0 {
                hash_blob(b"wet")
            } else {
                hash_blob(b"dry")
            };
            scene.conditions.patch.push(cell);
        }
    }
    let p = check(&quad(), &scene, &[0, 2]);
    assert_eq!(p.stages()[1].removed[0], (1, Witness::PatchCell(0)));
}

#[test]
fn off_centre_payload() {
    let obs = robot(D2, 1, |key| key.payload = Some(vec![place(60_000)]));
    assert_eq!(obs.group().breaker(1), Some(Breaker::Payload));
    check(&obs, &stand(4), &[0, 2]);
}

#[test]
fn refusal_461() {
    let obs = quad();
    let mut scene = stand(4);
    scene.conditions.gravity = slope(10.0);
    let p = check(&obs, &scene, &[0, 2]);
    let h = obs.group().mechanical().elements();
    let r = refusal(
        p.restrict(live(&obs), h).unwrap_err(),
        RefusalCode::FrobRef461,
    );
    assert_eq!(r.pointer, "/group/1/Gravity");
    assert!(r.observed.contains("Gravity(1)"));
    assert_eq!(r.repairs.len(), 2);
    assert!(r.repairs[0].action.contains("Γ_use"));
    assert!(r.repairs[1].action.contains("A-03"));
}

#[test]
fn refusal_443_first() {
    let obs = front();
    let mut scene = stand(4);
    scene.conditions.gravity = slope(10.0);
    let p = check(&obs, &scene, &[0]);
    let h = obs.group().mechanical().elements();
    let r = refusal(
        p.restrict(live(&obs), h).unwrap_err(),
        RefusalCode::FrobRef443,
    );
    assert_eq!(r.pointer, "/group/2");
    assert!(r.observed.contains("Calibration"));
    assert_eq!(r.repairs.len(), 3);
    assert!(r.required.contains("[0, 1]"));
    let altered = quad();
    let mut stale = live(&altered);
    let r = refusal(p.restrict(stale, h).unwrap_err(), RefusalCode::FrobRef443);
    assert_eq!(r.observed, "stale-group");
    stale = live(&obs);
    stale.family = hash_blob(b"new world family");
    let r = refusal(
        UseGroup::compute(&obs, stale, &scene).unwrap_err(),
        RefusalCode::FrobRef443,
    );
    assert_eq!(r.pointer, "/observation");
}

#[test]
fn recompute_on_mode_switch() {
    let mut cache = UseGroupCache::default();
    let obs = quad();
    let standing = cache.update(&obs, live(&obs), &stand(4)).unwrap().clone();
    assert_eq!(
        cache.update(&obs, live(&obs), &stand(4)).unwrap(),
        &standing
    );
    let moving = cache.update(&obs, live(&obs), &trot()).unwrap();
    assert_eq!(moving.selected().elements(), [0, 3]);
    assert_ne!(standing.context_id(), moving.context_id());
    let mut shifted = trot();
    shifted.mode[3].phase = 1;
    let p = cache.update(&obs, live(&obs), &shifted).unwrap();
    assert_eq!(p.selected().elements(), [0]);
    assert!(cache.update(&obs, live(&front()), &shifted).is_err());
    assert_eq!(
        cache.update(&obs, live(&obs), &stand(4)).unwrap(),
        &standing
    );
}

#[test]
fn controller_id_changes() {
    let obs = quad();
    let p = check(&obs, &stand(4), &[0, 1, 2, 3]);
    let reduced = p
        .restrict(live(&obs), &Subgroup::new(D2, vec![0, 1]).unwrap())
        .unwrap();
    let recipe = hash_blob(b"stance gain");
    assert_ne!(p.id(), reduced.id());
    assert_ne!(p.controller_id(recipe), reduced.controller_id(recipe));
    assert_ne!(
        p.controller_id(recipe),
        p.controller_id(hash_blob(b"changed gain"))
    );
    let reordered = robot(D2, 1, |key| key.actuators.swap(1, 2));
    let order = check(&reordered, &stand(4), &[0, 1, 2, 3]);
    assert_ne!(order.context_id(), p.context_id());
    assert_ne!(order.controller_id(recipe), p.controller_id(recipe));
}

#[test]
fn gravity_tolerance() {
    let obs = quad();
    let mut scene = stand(4);
    scene.conditions.gravity = slope(0.01);
    let p = check(&obs, &scene, &[0, 1, 2, 3]);
    let r = p.gravity();
    assert_eq!(r.tolerance, Some(Angle::new(0.1_f64.to_radians())));
    assert_ne!(r.input[1].value(), 0.);
    assert_eq!(r.applied[1].value(), 0.);
    assert!((r.replacement.value().to_degrees() - 0.01).abs() < 1e-12);
    assert_eq!(
        r.evidence(),
        Some(frob_core::evidence::EvidenceClass::Tested)
    );
    scene.conditions.gravity = Gravity::Measured {
        direction: r.input,
        tolerance: Angle::new(0.0),
    };
    check(&obs, &scene, &[0, 2]);
    scene.conditions.gravity = slope(1.);
    check(&obs, &scene, &[0, 2]);
    // With sixfold rotations, the tolerance ball is not always a group.
    // An inadmissible product must never manufacture a new permission.
    scene = stand(6);
    scene.conditions.gravity = slope(0.08);
    let p = check(&robot(Dn(6), 1, |_| {}), &scene, &[0]);
    assert!(
        p.stages()[0]
            .removed
            .iter()
            .all(|(_, w)| *w == Witness::GravityAmbiguous)
    );
}

fn sequence() -> Stride {
    let mut first = trot();
    first.conditions.twist.linear[0] = 500_000;
    let mut second = first.mode.clone();
    for role in &mut second {
        role.loaded = !role.loaded;
    }
    Stride {
        conditions: first.conditions,
        sequence: vec![first.mode.clone(), first.mode, second.clone(), second],
        pair: Pair {
            h: Subgroup::new(D2, vec![0, 1]).unwrap(),
            k: Subgroup::new(D2, vec![0]).unwrap(),
            sigma: 1,
            m: 2,
        },
    }
}

#[test]
fn stride_context_trot() {
    let obs = quad();
    let stride = sequence();
    let p = StrideGroup::compute(&obs, live(&obs), &stride).unwrap();
    assert_eq!(p.selected().elements(), [0, 1]);
    let now = Instant {
        conditions: stride.conditions,
        mode: stride.sequence[0].clone(),
    };
    let q = check(&obs, &now, &[0]);
    assert_ne!(p.context_id(), q.context_id());
}

#[test]
fn stride_context_bound_pair_refused() {
    let obs = quad();
    let mut stride = sequence();
    stride.pair.k = stride.pair.h.clone();
    stride.pair.m = 1;
    stride.pair.sigma = 0;
    let r = refusal(
        StrideGroup::compute(&obs, live(&obs), &stride).unwrap_err(),
        RefusalCode::FrobRef461,
    );
    assert_eq!(r.pointer, "/group/1/ContactSequence");
    assert!(r.observed.contains("tick 0"));
    let mut corrupted = sequence();
    corrupted.sequence[3][2].slipping = true;
    let r = refusal(
        StrideGroup::compute(&obs, live(&obs), &corrupted).unwrap_err(),
        RefusalCode::FrobRef461,
    );
    assert_eq!(r.pointer, "/group/1/ContactSequence");
    let mut bad = sequence();
    bad.pair.sigma = 0;
    assert!(StrideGroup::compute(&obs, live(&obs), &bad).is_err());
    bad = sequence();
    bad.sequence.pop();
    assert!(StrideGroup::compute(&obs, live(&obs), &bad).is_err());
}

#[test]
fn near_zero_gravity_projection_never_normalizes_roundoff() {
    for (family, n, direction) in [
        (Dn(6), 6, [1., 0., 0.]),
        (Dn(6), 6, [1., 0., 1e-18]),
        (C2, 2, [0., 1., 0.]),
        (C2, 2, [0., 1., -1e-18]),
    ] {
        let obs = robot(family, 1, |_| {});
        let mut scene = stand(n);
        scene.conditions.gravity = Gravity::Measured {
            direction: direction.map(Ratio::new),
            tolerance: Angle::new(std::f64::consts::PI),
        };
        assert!(matches!(
            UseGroup::compute(&obs, live(&obs), &scene),
            Err(Error::Invalid("degenerate gravity projection"))
        ));
    }
    let obs = robot(Dn(6), 1, |_| {});
    let mut scene = stand(6);
    scene.conditions.gravity = Gravity::Measured {
        direction: [1., 0., -0.5].map(Ratio::new),
        tolerance: Angle::new(std::f64::consts::PI),
    };
    let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
    assert_eq!(proof.selected().elements().len(), 12);
    assert_eq!(proof.gravity().applied.map(Ratio::value), [0., 0., -1.]);
}

#[test]
fn invalid_context_cannot_mint_a_use_group() {
    let obs = quad();
    for bad in 0..6 {
        let mut context = stand(4);
        match bad {
            0 => context.conditions.gravity = Gravity::Exact([0; 3]),
            1 => context.conditions.gravity = slope(f64::NAN),
            2 => context.conditions.patch = vec![place(0); 2],
            4 => {
                context.mode[1].loaded = false;
                context.mode[1].slipping = true;
            }
            3 => {
                context.mode.pop();
            }
            _ => {
                context.conditions.gravity = Gravity::Measured {
                    direction: [0., 0., 1.].map(Ratio::new),
                    tolerance: Angle::new(-1.0),
                }
            }
        }
        assert!(UseGroup::compute(&obs, live(&obs), &context).is_err());
    }
}

#[test]
fn subgroup_property() {
    let mut seed = 0x5d22_b037_u64;
    let mut rand = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        seed >> 32
    };
    for family in [C2, D2, Dn(2), Dn(3), Dn(4), Dn(5), Dn(6)] {
        for cyclic in [false, true] {
            let obs = robot(family, 1, |key| {
                if let FiniteGroup::Dn(n) = family
                    && cyclic
                {
                    key.task = Some(
                        (0..n)
                            .map(|index| Placement {
                                at: Anchor::Spoke {
                                    index,
                                    radius_um: 400_000,
                                    z_um: 0,
                                },
                                facing: Some(Direction { axis: 1, sign: 1 }),
                                card: hash_blob(b"clockwise goal"),
                            })
                            .collect(),
                    );
                }
            });
            if cyclic && let Dn(n) = family {
                assert_eq!(
                    obs.group().elements().elements(),
                    (0..n).collect::<Vec<_>>()
                );
            }
            for _ in 0..64 {
                let mut scene = stand(obs.group().mechanical().layout().sites.len());
                if rand() % 2 == 1 {
                    scene.conditions.gravity = Gravity::Exact([0, -1, -30]);
                }
                if rand() % 2 == 1 {
                    scene.conditions.twist.angular[2] = 1200;
                }
                if rand() % 2 == 1 {
                    scene.conditions.twist.linear[0] = 500;
                }
                if rand() % 2 == 1 {
                    scene.conditions.patch.push(place(100));
                }
                if rand() % 2 == 1 {
                    for role in &mut scene.mode {
                        role.loaded = rand() % 2 == 1;
                    }
                }
                let proof = UseGroup::compute(&obs, live(&obs), &scene).unwrap();
                let mut expected = obs.group().elements().clone();
                for stage in proof.stages() {
                    expected = expected.intersection(&stage.fixed).unwrap();
                    assert_eq!(&expected, &stage.remaining);
                    for &g in stage.fixed.elements() {
                        assert!(stage.fixed.contains(stage.fixed.inverse(g).unwrap()));
                        for &h in stage.fixed.elements() {
                            assert!(stage.fixed.contains(stage.fixed.compose(g, h).unwrap()));
                        }
                    }
                }
                assert_eq!(&expected, proof.selected());
            }
        }
    }
}
