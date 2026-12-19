//! D₂ event transport and the false symmetry controls. All perturbations
//! are applied to the analytic bounce or to the simultaneous contact solve.
#![forbid(unsafe_code)]

use frob_contact::event::derivative::DerivativeConfig;
use frob_control::symmetry::event::{
    Ball, Landing, LandingMode, Laws, Side, Verdict, grazing, two_feet,
};
use frob_core::qty::{Length, Ratio, Velocity};
use std::io::{self, Write};

fn ball(r: f64, speed: f64) -> Ball {
    Ball {
        restitution: Ratio::new(r),
        incoming: Velocity::new(speed),
    }
}

fn feet() -> [Ball; 2] {
    [ball(0.8, -2.), ball(0.5, -2.)]
}

#[test]
fn saltation_bouncing_ball() {
    let a = feet()[0];
    let xi = a.matrix().unwrap().unwrap();
    assert!((xi.get(0, 0) + 0.8).abs() < 1e-15);
    assert_eq!(xi.get(0, 1), 0.);
    assert!((xi.get(1, 0) - 8.829).abs() < 2e-15);
    assert_eq!(xi.get(1, 1), -0.8);
    assert!((xi.get(0, 0) * xi.get(1, 1) - 0.64).abs() < 1e-15);
    // Re-locate the event on both sides of the clock. A bare reset
    // would give +1 instead of -0.8 and no speed change at all.
    for eps in [1e-8, -1e-8] {
        let (y, v) = a.relocated(Length::new(eps), Velocity::new(0.)).unwrap();
        assert!((y.value() / eps - xi.get(0, 0)).abs() < 1e-6);
        assert!((v.value() / eps - xi.get(1, 0)).abs() < 1e-6);
        assert!((y.value() / eps - 1.).abs() > 1.);
        assert!((v.value() / eps).abs() > 8.);
    }
}

#[test]
fn two_feet_exchange() {
    let [left, right] = two_feet(feet(), Laws::Exchange).unwrap();
    assert_eq!((left.source, left.image), ("left", "right"));
    assert_eq!((right.source, right.image), ("right", "left"));
    for row in [left, right] {
        let Verdict::Pass(m) = row.verdict else {
            panic!("{row:?}")
        };
        assert_eq!(m.residual.value(), 0.);
        assert_eq!(m.tolerance.value(), 1e-8);
    }
    let a = feet()[0].matrix().unwrap().unwrap();
    let b = feet()[1].matrix().unwrap().unwrap();
    assert!((b.get(1, 0) - 7.3575).abs() < 1e-14);
    for i in 0..2 {
        assert!((b.get(i, i) - a.get(i, i) - 0.3).abs() < 1e-14);
    }
    let [left, right] = two_feet(feet(), Laws::LeaveInPlace).unwrap();
    for (row, pivot, pivot_error) in [(left, (3, 0), 1.4715), (right, (1, 2), -1.4715)] {
        let Verdict::Fail(m) = row.verdict else {
            panic!("{row:?}")
        };
        assert_eq!((m.largest.row, m.largest.column), pivot);
        assert!((m.largest.value.value() - pivot_error).abs() < 1e-14);
        assert!(m.predicted.value() > m.tolerance.value());
        assert!(m.realized.value() > m.tolerance.value());
    }
}

#[test]
fn perturbation_routes_agree() {
    let a = feet()[0];
    let (dy, dv) = a.relocated(Length::new(0.), Velocity::new(0.01)).unwrap();
    assert_eq!(dy.value(), 0.);
    assert_eq!(dv.value(), -0.008);
    for p in two_feet(feet(), Laws::Exchange).unwrap() {
        let Verdict::Pass(m) = p.verdict else {
            panic!("{p:?}")
        };
        assert_eq!(m.predicted.value(), 0.);
        assert!(m.realized.value() <= 1e-15);
    }
    let plastic = ball(0., -2.);
    assert!(
        two_feet([plastic; 2], Laws::Exchange)
            .unwrap()
            .iter()
            .all(|p| matches!(p.verdict, Verdict::Pass(_)))
    );
}

#[test]
fn grazing_flagged() {
    let slow = ball(0.8, -1e-9);
    assert!(slow.matrix().unwrap().is_none());
    let [left, right] = two_feet([slow, ball(0.8, -0.02)], Laws::Exchange).unwrap();
    assert_eq!(
        left.verdict,
        Verdict::Flagged {
            side: Side::Original,
            transversality_norm: Ratio::new(1e-9),
        }
    );
    assert!(matches!(right.verdict, Verdict::Pass(_)));
    let a = feet()[0].crossing().unwrap();
    let image = DerivativeConfig::default()
        .crossing(0., &[1.], &[-2.], 1e9, 0.5)
        .unwrap();
    assert_eq!(image.transversality_norm(), 1e-9);
    assert_eq!(
        grazing(&a, &image),
        Some(Verdict::Flagged {
            side: Side::Image,
            transversality_norm: Ratio::new(image.transversality_norm()),
        })
    );
    let q = Landing::load("quad-odd-soles", "graze-landing").unwrap();
    let flags = q.check(Laws::Exchange, LandingMode::Physical).unwrap();
    assert_eq!(flags.len(), 8);
    for p in flags {
        assert_eq!(p.original_norm, Ratio::new(1e-9));
        assert_eq!(p.image_norm, p.original_norm);
        assert_eq!(p.verdict, left.verdict);
    }
}

#[test]
fn parity_error_caught() {
    let landing = Landing::load("quad-odd-soles", "drop-landing").unwrap();
    for (laws, mode) in [
        (Laws::Exchange, LandingMode::WrongRoll),
        (Laws::LeaveInPlace, LandingMode::Physical),
    ] {
        let rows = landing.check(laws, mode).unwrap();
        assert_eq!(rows.len(), 8);
        for row in rows {
            if row.generator == "m_lr" {
                let Verdict::Fail(m) = row.verdict else {
                    panic!("{row:?}")
                };
                assert!(m.residual.value() > 0.1);
                assert_eq!(row.source_law == row.image_law, laws == Laws::Exchange);
                assert!(m.realized.value() > m.tolerance.value());
            } else {
                assert_eq!(row.generator, "m_fa");
                assert!(matches!(row.verdict, Verdict::Pass(_)));
            }
        }
    }
}

#[test]
fn four_foot_landing() {
    for design in ["quad-sym", "quad-odd-soles"] {
        let landing = Landing::load(design, "drop-landing").unwrap();
        let context = landing.context().unwrap();
        assert_eq!(
            context
                .observed()
                .group()
                .mechanical()
                .elements()
                .elements(),
            &[0, 1, 2, 3]
        );
        assert_eq!(context.selected().contains(1), design == "quad-sym");
        assert!(context.selected().contains(2));
        let rows = landing
            .check(Laws::Exchange, LandingMode::Physical)
            .unwrap();
        assert_eq!(rows.len(), 8);
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(row.generator, ["m_lr", "m_fa"][index / 4]);
            assert_eq!(row.source, ["fl", "fr", "rl", "rr"][index % 4]);
            assert_eq!(
                row.image,
                ["fr", "fl", "rr", "rl", "rl", "rr", "fl", "fr"][index]
            );
            assert!((row.original_norm.value() - (2f64 * 9.81 * 0.05).sqrt()).abs() < 1e-14);
            assert_eq!(row.image_norm, row.original_norm);
            assert_eq!(row.source_law, row.image_law);
            let Verdict::Pass(m) = row.verdict else {
                panic!("{row:?}")
            };
            assert!((0.0..1e-8).contains(&m.tolerance.value()));
            assert!(m.residual.value() <= m.tolerance.value());
            assert!(m.predicted.value() <= m.tolerance.value());
            assert!(m.realized.value() <= m.tolerance.value());
            writeln!(io::stdout().lock(), "landing {design} {row:?}").unwrap();
        }
    }
}

#[test]
fn coupled_step_counter_stops_before_the_denied_step() {
    use std::cell::Cell;
    let calls = Cell::new(0);
    for (task, limit, success, count) in [
        ("graze-landing", 0, true, 0),
        ("drop-landing", 0, false, 0),
        ("drop-landing", 237, false, 237),
        ("drop-landing", Landing::MAX_STEPS, true, 256),
    ] {
        let model = Landing::load("quad-sym", task).unwrap();
        calls.set(0);
        let result = model.check_metered(Laws::Exchange, LandingMode::Physical, &|| {
            if calls.get() >= limit {
                return false;
            }
            calls.set(calls.get() + 1);
            true
        });
        assert_eq!(result.is_ok(), success);
        assert_eq!(calls.get(), count);
    }
}

#[test]
fn malformed_conditions_are_not_evidence() {
    assert!(Landing::load("quad-sym", "arbitrary").is_err());
    assert!(Landing::load("two-latch", "drop-landing").is_err());
    assert!(
        ball(0.5, -1e200)
            .relocated(Length::new(1.), Velocity::new(0.))
            .is_err()
    );
    for b in [
        ball(-1., -2.),
        ball(1.1, -2.),
        ball(f64::NAN, -2.),
        ball(0.5, 2.),
        ball(0.5, f64::NAN),
    ] {
        assert!(b.matrix().is_err());
    }
    assert!(
        feet()[0]
            .relocated(Length::new(-9.), Velocity::new(0.))
            .is_err()
    );
}
