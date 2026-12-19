//! KA-069, KA-574 and the one-sided patch control of KA-575.
#![forbid(unsafe_code)]

use frob_algebra::SignedPermOp;
use frob_control::symmetry::{
    Error,
    equivariance::{EquivarianceMode, compare_law, fixed_observations, fixed_subspace},
    fixtures::{Fixture, latch_mirror, leg_design, tied_search},
    parity::Action,
    patch::{Observation, Stance},
};
use frob_core::addr::WorldAddr;
use frob_core::canon::to_canonical;
use frob_core::qty::{Acceleration, AngularAcceleration, FrictionCoefficient};
use frob_core::refusal::RefusalCode;
use frob_core::streams::ACTION_SAMPLING;

fn latch() -> Fixture {
    Fixture::load("fixture:latch-in-law").unwrap()
}

#[test]
fn indented_fixture_models_and_tasks_use_canonical_identity() {
    use frob_core::{
        canon::write_json, json::admit, m1_contracts::ModelId, proof::CanonicalEncoder,
    };
    fn canonical(bytes: &[u8]) -> Vec<u8> {
        let doc = admit(bytes, &Default::default()).unwrap();
        let rendered = write_json(doc.value()).unwrap();
        let checked = admit(rendered.as_bytes(), &Default::default())
            .unwrap()
            .into_canonical()
            .unwrap();
        checked.as_bytes().to_vec()
    }
    let mirrored = include_bytes!("../../../fixtures/symmetry/mirrored-leg.fbot").as_slice();
    let quad = include_bytes!("../../../fixtures/symmetry/quad-sym.fbot").as_slice();
    let rail = include_bytes!("../../../fixtures/symmetry/two-latch.fbot").as_slice();
    for (name, data) in [("mirrored-leg", mirrored), ("quad-sym", quad)] {
        let expected = ModelId::from_canonical_bytes(&canonical(data));
        assert_eq!(leg_design(name).unwrap().key().model, expected);
        assert_ne!(ModelId::from_canonical_bytes(data), expected);
    }
    let strip = include_bytes!("../../../fixtures/symmetry/slippery-strip.ftask").as_slice();
    let scene = include_bytes!("../../../fixtures/symmetry/slippery-strip.fscene").as_slice();
    let task = include_bytes!("../../../fixtures/symmetry/two-latch.ftask").as_slice();
    for (name, data, inputs) in [
        ("fixture:latch-in-law", rail, &[task][..]),
        ("fixture:patch-terrain", quad, &[strip, scene][..]),
    ] {
        let f = Fixture::load(name).unwrap();
        let expected = ModelId::from_canonical_bytes(&canonical(data));
        assert_eq!(f.model_id().digest().to_hex(), expected.as_str());
        let mut encoder = CanonicalEncoder::new();
        encoder.str("frob.fixture.task/1");
        for doc in inputs {
            encoder.tag(&canonical(doc));
        }
        assert_eq!(f.task_digest(), encoder.finish_digest());
    }
}

#[test]
fn fixture_controller_form_and_show() {
    let mut ids = Vec::new();
    for name in [
        "latch-tied",
        "latch-in-law",
        "patch-terrain",
        "patch-mech-tied",
    ] {
        let f = Fixture::load(&format!("fixture:{name}")).unwrap();
        assert_eq!(Fixture::lookup(&f.identity()).unwrap(), f);
        let show = to_canonical(&f).unwrap();
        assert!(show.as_str().contains(&f.identity()));
        if name == "latch-in-law" {
            let EquivarianceMode::InLaw { draw, shared_by } = f.mode() else {
                panic!("missing in-law mode");
            };
            assert_eq!(draw.stream, ACTION_SAMPLING);
            assert_eq!((draw.entity, draw.decision, draw.component), (0, 0, 0));
            assert_eq!(shared_by, &vec![vec!["latch_L", "latch_R"]]);
            assert!(
                show.as_str()
                    .contains(r#""shared_by":[["latch_L","latch_R"]]"#)
            );
            assert!(show.as_str().contains(r#""mode":"in-law""#));
        } else {
            assert_eq!(f.mode(), &EquivarianceMode::Pathwise);
            assert!(show.as_str().contains(r#""mode":"pathwise""#));
        }
        assert!(!ids.contains(&f.id()));
        ids.push(f.id());
    }
    for missing in [
        "fixture:no-such",
        "fixture:../latch-in-law",
        "fixture:latch-in-law.toml",
        "latch-in-law",
    ] {
        let Err(Error::Refused(r)) = Fixture::load(missing) else {
            panic!("accepted {missing}");
        };
        assert_eq!(r.code, RefusalCode::FrobRef802);
        assert_eq!(r.pointer, "/controller");
    }
    assert!(Fixture::lookup("c:bad").is_err());
}

#[test]
fn fixed_subspace_listing() {
    let m = latch_mirror().unwrap();
    let observations = [vec![0, 0], vec![1, 0], vec![0, 1], vec![1, 1]];
    assert_eq!(fixed_observations(&m, &observations).unwrap(), [0, 3]);
    assert_eq!(fixed_subspace(&m).unwrap(), [vec![(0, 1), (1, 1)]]);
    let signed = SignedPermOp::new(vec![1, 0, 3, 2, 4], vec![-1, -1, 1, -1, -1]).unwrap();
    assert_eq!(fixed_subspace(&signed).unwrap(), [vec![(0, 1), (1, -1)]]);
    assert!(
        fixed_subspace(&SignedPermOp {
            perm: vec![0, 0],
            signs: vec![1, 1]
        })
        .is_err()
    );
}

#[test]
fn latch_pathwise_fails() {
    let tied = Fixture::load("fixture:latch-tied").unwrap();
    for world in 0..256 {
        let x = tied.latch(WorldAddr::recorded(1, world, 0)).unwrap();
        assert_eq!(x.command, [true, true]);
        assert!(!x.success() && x.draws.is_empty());
    }
    let report = tied_search().unwrap();
    assert_eq!(report.tested, 2);
    assert_eq!(
        report.conclusion,
        "the tied deterministic controller class is excluded on this task"
    );
    assert!(
        !to_canonical(&report)
            .unwrap()
            .as_str()
            .contains("infeasible")
    );
    assert!(report.suggestion.contains("in-law"));
}

#[test]
fn latch_in_law_succeeds() {
    let f = latch();
    let law = f.exact_latch_law().unwrap();
    assert_eq!((law.count, law.moved, law.first_difference), (2, 0, None));
    let mut left = 0;
    for i in 0..10_000 {
        let event = f.latch(WorldAddr::recorded(1, i, 0)).unwrap();
        assert!(event.success(), "world {i}");
        assert_eq!(event.draws.len(), 1);
        left += u32::from(event.command[0]);
    }
    assert!((4850..=5150).contains(&left));
    assert_eq!(left, 5015);
}

#[test]
fn latch_shared_draw() {
    let independent = latch().independent_latches().unwrap();
    assert_ne!(independent.id(), latch().id());
    let law = independent.exact_latch_law().unwrap();
    assert_eq!((law.count, law.moved), (4, 0));
    let mut success = 0;
    for i in 0..10_000 {
        let event = independent.latch(WorldAddr::recorded(1, i, 0)).unwrap();
        assert_eq!(event.draws.len(), 2);
        assert_ne!(event.draws[0].0, event.draws[1].0);
        success += u32::from(event.success());
    }
    assert!((4850..=5150).contains(&success));
    assert_eq!(success, 4982);
}

#[test]
fn replay_reproduces_draws() {
    let f = latch();
    let replay = Fixture::lookup(&f.identity()).unwrap();
    let original = (0..256)
        .map(|i| f.latch(WorldAddr::recorded(1, i, 0)).unwrap())
        .collect::<Vec<_>>();
    for event in original.iter().rev() {
        assert_eq!(&replay.latch(event.world).unwrap(), event);
        assert_eq!(event.draws[0].0.world(), event.world);
    }
    let changed = replay.latch(WorldAddr::recorded(1, 0, 1)).unwrap();
    assert_ne!(original[0].draws[0].1, changed.draws[0].1);
}

#[test]
fn conditional_laws_cannot_hide_behind_marginal_counts() {
    let m = latch_mirror().unwrap();
    let observations = [vec![0, 0], vec![1, 1]];
    let bad = compare_law(&observations, &m, &m, 2, |x, _| Ok(vec![x[0], 1 - x[0]])).unwrap();
    assert_eq!((bad.moved, bad.first_difference), (2, Some(0)));
    let f = latch();
    let estimate = compare_law(&observations, &m, &m, 10_000, |_, i| {
        Ok(f.latch(WorldAddr::recorded(1, i, 0))?
            .command
            .map(i64::from)
            .to_vec())
    })
    .unwrap();
    assert_eq!(estimate.moved, 30);
    assert!(compare_law(&observations, &m, &m, 0, |_, _| Ok(vec![])).is_err());
}

#[test]
fn terrain_conditioned_equivariance() {
    let f = Fixture::load("fixture:patch-terrain").unwrap();
    let law = Stance::new(&f).unwrap();
    let design = leg_design("quad-sym").unwrap();
    let input = Observation {
        linear: [1.3, -0.2].map(Acceleration::new),
        angular: AngularAcceleration::new(0.7),
        friction: [0.07, 0.78, 0.09, 0.65].map(FrictionCoefficient::new),
    };
    let u = law.command(input).unwrap();
    assert!((u[0][0] - u[1][0]).value().abs() > 0.1);
    for &g in design.elements().elements() {
        let m = Action::new(&design, g).unwrap();
        let p = m.cartesian().unwrap();
        let [sx, sy, _] = p.polar_exact([1, 1, 0]).unwrap().map(|s| s as f64);
        let mut transformed = Observation {
            linear: [input.linear[0] * sx, input.linear[1] * sy],
            angular: input.angular * f64::from(p.parity().sign()),
            friction: [FrictionCoefficient::new(0.); 4],
        };
        for (i, &j) in m.sites().iter().enumerate() {
            transformed.friction[j] = input.friction[i];
        }
        let v = law.command(transformed).unwrap();
        for (i, &j) in m.sites().iter().enumerate() {
            assert!((v[j][0] - u[i][0] * sx).value().abs() < 1e-12);
            assert!((v[j][1] - u[i][1] * sy).value().abs() < 1e-12);
        }
    }
    let mut invalid = input;
    invalid.friction[2] = FrictionCoefficient::new(f64::NAN);
    assert!(law.command(invalid).is_err());
}

#[test]
fn patch_uses_common_worlds_and_actual_contact() {
    let terrain = Stance::new(&Fixture::load("fixture:patch-terrain").unwrap()).unwrap();
    let tied = Stance::new(&Fixture::load("fixture:patch-mech-tied").unwrap()).unwrap();
    let mut difference = 0.;
    for i in 0..64 {
        let world = WorldAddr::recorded(1, i, 0);
        let a = terrain.run(world).unwrap();
        let b = tied.run(world).unwrap();
        assert_eq!(a.world, b.world);
        assert_eq!(a.friction, b.friction);
        assert!(a.asymmetric && !b.asymmetric);
        assert!(a.forward.value() > 0.5, "world {world:?} {a:?}");
        assert_ne!(a.trajectory, b.trajectory);
        for episode in [a, b] {
            assert!(episode.mirror_error.value() <= 1e-10, "{episode:?}");
            assert_eq!(episode.contacts, 400);
            assert!(episode.contact_residual.value() <= 1e-13);
        }
        difference += (a.score - b.score).value();
    }
    assert!(difference > 0., "paired difference {}", difference / 64.);
}
