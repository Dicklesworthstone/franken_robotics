//! RC2-02: the threshold carts of `fixtures/flagship/` on the sill task, against closed forms.
//!
//! From rest against the sill, a front-drive cart whose rear wheels roll freely climbs exactly to
//! its static limit: the lower of the friction limit and the torque limit (see [`static_limit`]).
//! These tests hold FrankenSim to that limit on both carts, in both regimes, under the contact
//! profile every run uses. They also check the controls that must break it.
#![forbid(unsafe_code)]
#![allow(clippy::print_stderr)] // the tests print their measured table to the test log

use std::path::PathBuf;

use frob_fsim::referee::Rational;
use frob_fsim::referee::profile::ContactProfile;
use frob_fsim::referee::sill::{Cart, SillOutcome, SillWorld};

/// The most a quasi-static climb may differ from its static limit (RC2-02, approach step 6).
const ALLOWANCE_M: f64 = 3e-3;
const G: f64 = 9.81;

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/flagship")
        .join(format!("{name}.xml"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The first number of attribute `attr` in the first tag that starts with `tag`.
fn attr(xml: &str, tag: &str, attr: &str) -> f64 {
    let at = xml.find(tag).unwrap_or_else(|| panic!("no {tag}"));
    let rest = &xml[at..];
    let key = format!(r#"{attr}=""#);
    let v = &rest[rest.find(&key).unwrap() + key.len()..];
    let v = &v[..v.find('"').unwrap()];
    v.split_whitespace().next().unwrap().parse().unwrap()
}

/// Which limit decides the highest sill a cart climbs from rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Limit {
    Friction,
    Torque,
}

/// The highest sill the front axle climbs from rest against it, with the drive at its torque limit.
///
/// The rear wheels roll freely, so in a quasi-static climb the sill's reaction on each front wheel
/// is vertical. It lies inside the friction cone while the edge normal is within atan(mu) of
/// vertical. Its moment about the wheel centre, R r sin(alpha), is the torque the drive must give.
/// R is the front axle's share of the weight with the contact r sin(alpha) ahead of the axle.
/// Both conditions are hardest at first contact, so the climb succeeds there or not at all. The
/// sill height for a contact angle alpha is (r + rho)(1 - cos(alpha)).
///
/// The part masses and positions come from the fixture file; the scene reports only the total.
fn static_limit(xml: &str, w: &SillWorld) -> (f64, Limit) {
    let r = attr(xml, r#"<geom name="front_left""#, "size");
    let r_rear = attr(xml, r#"<geom name="rear_left""#, "size");
    let half_base = attr(xml, r#"<body name="front_left""#, "pos");
    let torque_limit = attr(xml, r#"<velocity name="front_left""#, "forcerange").abs();
    let chassis_kg = attr(xml, r#"<geom name="chassis""#, "mass");
    let front_kg = attr(xml, r#"<geom name="front_left""#, "mass");
    let rear_kg = attr(xml, r#"<geom name="rear_left""#, "mass");
    let total_kg = chassis_kg + 2.0 * front_kg + 2.0 * rear_kg + w.payload_kg;
    let pitch = ((r - r_rear) / (2.0 * half_base)).atan();
    let (sin, cos) = pitch.sin_cos();
    // World x of a chassis-frame point (x, z), relative to the chassis origin.
    let at = |x: f64, z: f64| x * cos - z * sin;
    let parts = [
        (chassis_kg, at(0.0, 0.05)),
        (w.payload_kg, at(w.payload_x_m, 0.13)),
        (2.0 * front_kg, at(half_base, 0.0)),
        (2.0 * rear_kg, at(-half_base, 0.0)),
    ];
    let x_cg = parts.iter().map(|p| p.0 * p.1).sum::<f64>() / total_kg;
    let (x_front, x_rear) = (at(half_base, 0.0), at(-half_base, 0.0));
    let torque = |alpha: f64| {
        let lever = r * alpha.sin();
        let per_wheel = total_kg * G * (x_cg - x_rear) / (x_front + lever - x_rear) / 2.0;
        per_wheel * lever
    };
    let friction = w.mu.atan();
    let (alpha, limit) = if torque(friction) <= torque_limit {
        (friction, Limit::Friction)
    } else {
        let (mut lo, mut hi) = (0.0, friction);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if torque(mid) <= torque_limit {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo, Limit::Torque)
    };
    ((r + w.edge_m) * (1.0 - alpha.cos()), limit)
}

/// Whether the front axle gets on top of the sill within 2 s from rest against it. The drive
/// commands the nominal wheel rate, which a stalled wheel cannot reach, so it gives its limit.
fn climbs_from_rest(cart: &Cart, w: &SillWorld, profile: &ContactProfile) -> bool {
    use frob_fsim::referee::scene::{RefereeScene, SceneOptions};
    let options = SceneOptions {
        profile: profile.clone(),
        ..SceneOptions::default()
    };
    let xml = cart.compose(w).expect("compose");
    let mut scene = RefereeScene::from_mjcf(&xml, &options).expect("load");
    let control = vec![cart.target_rate_rad_s(); scene.facts().controls.len()];
    let top = cart.front_radius_m + 0.75 * w.lip_m;
    for _ in 0..(2.0 / profile.step_s()).round() as usize {
        if scene.step(&control, profile.step).is_err() {
            return false;
        }
        if scene.link_motion("front_left").expect("wheel").position_m[2] > top {
            return true;
        }
    }
    false
}

/// The highest sill on `grid` (ascending) that `climbs` says yes to, by bisection; the grid's
/// first value minus its step when it says no everywhere.
fn highest(grid: &[f64], climbs: impl Fn(f64) -> bool) -> f64 {
    let (mut lo, mut hi) = (0usize, grid.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if climbs(grid[mid]) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo == 0 {
        grid[0] - (grid[1] - grid[0])
    } else {
        grid[lo - 1]
    }
}

fn world(mu: f64, payload_kg: f64, edge_m: f64) -> SillWorld {
    SillWorld {
        lip_m: 0.01,
        edge_m,
        mu,
        payload_kg,
        payload_x_m: 0.0,
        gap_m: 0.0002,
    }
}

/// Measured and static climb of one cart in one world, in metres.
fn climb(xml: &str, cart: &Cart, base: SillWorld, profile: &ContactProfile) -> (f64, f64, Limit) {
    let (expected, limit) = static_limit(xml, &base);
    let lowest = (base.edge_m + 0.5e-3).max(1e-3);
    let grid: Vec<f64> = (0..120)
        .map(|k| lowest + f64::from(k) * 0.25e-3)
        .filter(|&h| h < 0.03)
        .collect();
    let measured = highest(&grid, |h| {
        climbs_from_rest(cart, &SillWorld { lip_m: h, ..base }, profile)
    });
    (measured, expected, limit)
}

/// Friction and payload: friction-limited with 6 kg aboard (about 12 kg in all), torque-limited
/// with 18 kg (about 24 kg). At friction 1.0 with 6 kg the limits part: the 75 mm wheel is held
/// by its torque (17.0 mm) and the 60 mm one by friction (18.2 mm), so there the smaller wheel
/// climbs higher. The sill has the 2 mm edge radius every world gives it.
const CASES: [(f64, f64); 5] = [(0.4, 6.0), (0.7, 6.0), (0.7, 18.0), (1.0, 18.0), (1.0, 6.0)];

fn quasi_static_law(name: &str) {
    let xml = fixture(name);
    let cart = Cart::from_mjcf(&xml).expect("cart");
    let mut wrong = String::new();
    let mut limits = Vec::new();
    let profile = ContactProfile::default_profile();
    for (mu, kg) in CASES {
        let (measured, expected, limit) = climb(&xml, &cart, world(mu, kg, 0.002), &profile);
        limits.push(limit);
        let line = format!(
            "{name} mu {mu} payload {kg} kg: climbs {:.2} mm, static {:.2} mm ({limit:?}), {:+.2} mm",
            measured * 1e3,
            expected * 1e3,
            (measured - expected) * 1e3
        );
        eprintln!("{line}");
        if (measured - expected).abs() > ALLOWANCE_M {
            wrong += &format!("{line}\n");
        }
    }
    assert!(
        limits.contains(&Limit::Friction) && limits.contains(&Limit::Torque),
        "the cases must exercise both limits: {limits:?}"
    );
    assert!(
        wrong.is_empty(),
        "more than 3 mm from the static limit:\n{wrong}"
    );
}

#[test]
fn cart_60_climbs_to_its_static_limit() {
    quasi_static_law("cart-60");
}

#[test]
fn cart_75_climbs_to_its_static_limit() {
    quasi_static_law("cart-75");
}

/// Control: a drive limited to 0.4 N m gets neither cart over a 12 mm sill that both cross with
/// their own drive, at friction 0.7 with 6 kg aboard.
#[test]
fn a_weak_drive_crosses_nothing() {
    let profile = ContactProfile::default_profile();
    let w = SillWorld {
        lip_m: 0.012,
        gap_m: 0.001,
        ..world(0.7, 6.0, 0.002)
    };
    for name in ["cart-60", "cart-75"] {
        let xml = fixture(name);
        let strong = Cart::from_mjcf(&xml).expect("cart");
        let weak =
            Cart::from_mjcf(&xml.replace(r#"forcerange="-1.2 1.2""#, r#"forcerange="-0.4 0.4""#))
                .expect("weak cart");
        let run = |cart: &Cart| {
            cart.run(&w, &profile, profile.step)
                .expect("run")
                .outcome
                .expect("no refusal")
        };
        assert!(
            matches!(run(&strong), SillOutcome::Crossed { .. }),
            "{name} with its own drive must cross, or the control shows nothing"
        );
        assert_eq!(run(&weak), SillOutcome::Stuck, "{name} at 0.4 N m");
    }
}

/// Control: a sharp sill edge at friction 0.4 must take the 75 mm cart's climb more than 3 mm past
/// its static limit, so the law above would catch a world built without the edge radius.
///
/// On 2026-12-22 it climbed 19.00 mm against 5.36 mm: the wheel takes the box's top-face normal,
/// the artefact RC2-02's first prototype fell for. The 60 mm cart does not show it at this
/// friction (5.00 mm against 4.29 mm), which is why the control uses the 75 mm one.
#[test]
fn a_sharp_edge_breaks_the_law() {
    let xml = fixture("cart-75");
    let cart = Cart::from_mjcf(&xml).expect("cart");
    let profile = ContactProfile::default_profile();
    let (measured, expected, _) = climb(&xml, &cart, world(0.4, 6.0, 0.0), &profile);
    eprintln!(
        "cart-75 sharp edge mu 0.4: climbs {:.2} mm, static {:.2} mm",
        measured * 1e3,
        expected * 1e3
    );
    assert!(
        measured - expected > ALLOWANCE_M,
        "a sharp edge climbed {:.2} mm against a static {:.2} mm: the law cannot see it",
        measured * 1e3,
        expected * 1e3
    );
}

/// The static model at a sharp 12 mm lip against the plan's known answers (KA-605, KA-606): lever
/// arms sqrt(2rh - h^2) of 36.0 mm and 40.694 mm, so the critical friction is 36/48 = 0.75 for
/// the 60 mm wheel and 40.694/63 = 0.6459 for the 75 mm one. Light load, so friction decides.
#[test]
fn the_static_model_gives_the_plan_numbers() {
    for (name, mu) in [("cart-60", 0.75), ("cart-75", 40.694_e-3 / 63e-3)] {
        let xml = fixture(name);
        let (h, limit) = static_limit(&xml, &world(mu, 2.0, 0.0));
        assert_eq!(limit, Limit::Friction, "{name}");
        assert!((h - 0.012).abs() < 2e-6, "{name}: {h} m at friction {mu}");
    }
}

/// Acceptance 3 of RC2-02: from rest at a 12 mm sill with friction 1.0, where the drive's torque
/// decides, the heaviest payload each cart climbs with is within 10 % of the static model's.
#[test]
fn the_critical_payload_at_12_mm_is_within_10_percent() {
    let profile = ContactProfile::default_profile();
    let mut wrong = String::new();
    for name in ["cart-60", "cart-75"] {
        let xml = fixture(name);
        let cart = Cart::from_mjcf(&xml).expect("cart");
        let base = SillWorld {
            lip_m: 0.012,
            ..world(1.0, 1.0, 0.002)
        };
        // The analytic critical payload, by bisection on the static model.
        let climbs_static = |kg: f64| {
            static_limit(
                &xml,
                &SillWorld {
                    payload_kg: kg,
                    ..base
                },
            )
            .0 >= base.lip_m
        };
        let (mut lo, mut hi) = (0.1, 60.0);
        for _ in 0..50 {
            let mid = 0.5 * (lo + hi);
            if climbs_static(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let expected = lo;
        let grid: Vec<f64> = (1..=160).map(|k| f64::from(k) * 0.25).collect();
        let measured = highest(&grid, |kg| {
            climbs_from_rest(
                &cart,
                &SillWorld {
                    payload_kg: kg,
                    ..base
                },
                &profile,
            )
        });
        let line = format!(
            "{name} at 12 mm, friction 1.0: climbs with up to {measured:.2} kg aboard, static {expected:.2} kg, {:+.1} %",
            100.0 * (measured - expected) / expected
        );
        eprintln!("{line}");
        if ((measured - expected) / expected).abs() > 0.10 {
            wrong += &format!("{line}\n");
        }
    }
    assert!(
        wrong.is_empty(),
        "more than 10 % from the critical payload:\n{wrong}"
    );
}

#[test]
fn outcomes_from_stored_trajectories() {
    let past = 0.5;
    // Crossed: the step at which the second rear wheel passes.
    let rows = [(0.1, 2.0, [0.49, 0.51]), (0.2, 3.0, [0.52, 0.53])];
    let first = rows
        .iter()
        .find_map(|&(t, tilt, rear)| SillOutcome::after_step(t, tilt, rear, past));
    assert_eq!(first, Some(SillOutcome::Crossed { at_s: 0.2 }));
    // Tipped wins over crossed at the same step.
    assert_eq!(
        SillOutcome::after_step(0.3, 36.0, [0.6, 0.6], past),
        Some(SillOutcome::Tipped { at_s: 0.3 })
    );
    // Nothing decided below both limits; the run then ends stuck at the horizon.
    assert_eq!(SillOutcome::after_step(0.4, 34.9, [0.6, 0.4], past), None);
    assert_eq!(SillOutcome::Stuck.as_str(), "stuck");
}

#[test]
fn a_cart_without_a_payload_site_is_refused() {
    let xml = fixture("cart-60").replace(r#"<site name="payload""#, r#"<site name="other""#);
    let refusal = Cart::from_mjcf(&xml).expect_err("no payload site");
    assert!(refusal.reason.contains("payload"), "{}", refusal.reason);
    let xml = fixture("cart-60").replace(
        "<freejoint/>",
        r#"<freejoint/><geom type="sphere" size="0.01" priority="2"/>"#,
    );
    assert!(
        Cart::from_mjcf(&xml).is_err(),
        "a design that sets priority"
    );
}

/// The fixture's two carts at the 12 mm sill, both step lengths, as the verb runs them.
#[test]
#[ignore = "probe for RC2-02: prints run times"]
fn probe_run_times() {
    let profile = ContactProfile::default_profile();
    let half = Rational::new(profile.step.num(), 2 * profile.step.den()).expect("half step");
    for name in ["cart-60", "cart-75"] {
        let cart = Cart::from_mjcf(&fixture(name)).expect("cart");
        for mu in [0.4, 0.7] {
            let w = SillWorld {
                lip_m: 0.012,
                gap_m: 0.001,
                ..world(mu, 6.0, 0.002)
            };
            for h in [profile.step, half] {
                let clock = std::time::Instant::now();
                let run = cart.run(&w, &profile, h).expect("run");
                eprintln!(
                    "{name} mu {mu} h {}/{}: {:?} after {} steps, {:.2} s",
                    h.num(),
                    h.den(),
                    run.outcome,
                    run.steps,
                    clock.elapsed().as_secs_f64()
                );
            }
        }
    }
}
