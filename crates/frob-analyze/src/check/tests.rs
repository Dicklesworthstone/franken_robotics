//! What the check says about whole robots. The numbers behind it are tested beside each analysis.
use super::statics::tests::{G, balancer, block, cart, foot, legs, link, toed};
use super::*;
use frob_core::mechanism::Turn;
use frob_core::model::Point;

const LOOP: Option<Loop> = Some(Loop {
    delay_s: 0.005,
    period_s: 0.01,
});

/// A robot whose links have names of their own and a stated speed.
fn named(mut m: Mechanism) -> Mechanism {
    for (i, l) in m.links.iter_mut().enumerate() {
        l.name = format!("{}{i}", l.name);
        l.speed = Some(20.);
    }
    m
}

/// The balancer with a body and wheels that have a size: a point mass on massless wheels falls at once.
fn solid_balancer() -> Mechanism {
    let mut m = named(balancer());
    m.links[0].inertia = [0.2, 0.3, 0.2, 0., 0., 0.];
    for l in &mut m.links[1..] {
        l.mass_kg = 0.5;
        l.inertia = [0.001, 0.0025, 0.001, 0., 0., 0.];
    }
    m
}

fn found(m: &Mechanism) -> Vec<Finding> {
    check(m, &Site::default(), LOOP)
}

fn codes(found: &[Finding]) -> Vec<(Severity, &'static str)> {
    found.iter().map(|f| (f.severity, f.code)).collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * a.abs().max(b.abs())
}

#[test]
fn a_sound_cart_has_one_warning_about_the_sill() {
    let found = found(&named(cart(0.06, 1.2, 0.1)));
    assert_eq!(
        codes(&found),
        [(Severity::Warns, "lip-too-high")],
        "{found:#?}"
    );
    let f = &found[0];
    // One of the two rear wheels, which nothing drives.
    assert!(
        f.links == ["wheel3"] || f.links == ["wheel4"],
        "{:?}",
        f.links
    );
    assert_eq!(f.margin.unwrap().needs, 10.);
    assert!(f.used.iter().all(|u| u.2 == From::Default));
}

#[test]
fn sound_legs_and_a_sound_balancer_have_no_findings() {
    assert_eq!(found(&named(legs(Some(12.), 0., false))), []);
    assert_eq!(found(&solid_balancer()), []);
}

#[test]
fn numbers_the_design_does_not_state_make_a_stage_unknown_and_never_a_pass() {
    let mut m = named(legs(None, 0., false));
    for l in &mut m.links {
        l.speed = None;
    }
    let all = found(&m);
    assert_eq!(
        codes(&all),
        [
            (Severity::Unknown, "torque-not-stated"),
            (Severity::Unknown, "torque-not-stated"),
            (Severity::Unknown, "speed-not-stated"),
        ],
        "{all:#?}"
    );
    assert!(
        all.iter()
            .all(|f| f.missing.is_some() && !f.links.is_empty())
    );
    let late = check(&solid_balancer(), &Site::default(), None);
    assert_eq!(codes(&late), [(Severity::Unknown, "delay-not-stated")]);
}

#[test]
fn a_weak_motor_is_the_first_finding_with_its_torque() {
    // Parked on 1:12: 10 kg * g * sin * 0.06 m / 2 wheels.
    let site = Site::default();
    let needs = 10. * G * site.slope_rad.value.sin() * 0.06 / 2.;
    let found = found(&named(cart(0.06, 0.1, 0.1)));
    let f = &found[0];
    assert_eq!(
        (f.severity, f.code),
        (Severity::Fails, "too-weak-to-stand"),
        "{found:#?}"
    );
    let margin = f.margin.unwrap();
    assert!(
        close(margin.needs, needs) && margin.has == 0.1,
        "{margin:?} {needs}"
    );
    assert!(close(margin.short_by(), needs / 0.1 - 1.));
    assert!(f.links == ["wheel1"] || f.links == ["wheel2"]);
    // Speeding up adds m a r / 2.
    let climbs = needs + 10. * 0.5 * 0.06 / 2.;
    assert_eq!(found[1].code, "too-weak-to-climb");
    assert!(
        close(found[1].margin.unwrap().needs, climbs),
        "{:?} {climbs}",
        found[1].margin
    );
    // Between the two it stands and cannot speed up.
    let between = self::found(&named(cart(0.06, (needs + climbs) / 2., 0.1)));
    assert_eq!(between[0].code, "too-weak-to-climb");
    assert!(between.iter().all(|f| f.code != "too-weak-to-stand"));
}

#[test]
fn a_narrow_stance_tips_and_the_margin_is_its_angle() {
    let found = found(&block(0.05, 0.3, 0.4));
    assert_eq!(
        codes(&found),
        [
            (Severity::Fails, "tips-over"),
            (Severity::Fails, "no-drive")
        ],
        "{found:#?}"
    );
    let margin = found[0].margin.unwrap();
    assert!(
        close(margin.has, (0.025f64 / 0.4).atan().to_degrees()),
        "{margin:?}"
    );
    assert!(
        close(margin.needs, (1f64 / 12.).atan().to_degrees()),
        "{margin:?}"
    );
}

#[test]
fn a_weight_beside_the_feet_is_short_of_everything_and_never_has_room() {
    // The centre of mass lies 50 mm beyond the edge of the support, at a height of 0.4 m.
    let mut m = block(0.05, 0.3, 0.4);
    m.links[0].center[0] += 0.075;
    for slope in [0., 0.1] {
        let site = Site {
            slope_rad: Given::mission(slope),
            ..Site::default()
        };
        let found = check(&m, &site, LOOP);
        assert_eq!(found[0].code, "tips-over", "{found:#?}");
        let margin = found[0].margin.unwrap();
        assert!(
            close(margin.has, -(0.05f64 / 0.4).atan().to_degrees()),
            "{margin:?}"
        );
        assert_eq!(margin.short_by(), f64::INFINITY);
        assert!(margin.slack() < 0. && margin.slack().is_finite());
    }
}

#[test]
fn a_robot_that_tips_under_way_is_not_said_to_lack_grip() {
    // Half a wheelbase of 0.2 m at a height of 1.6 m holds up to 7.1 degrees. Half a m/s² more on 1:12 is
    // atan(1/12 + 0.5 / (9.80665 cos 4.8°)) = 7.7 degrees.
    let m = named(cart(0.06, 50., 1.6));
    let found = found(&m);
    assert!(found.iter().all(|f| f.code != "tips-over"), "{found:#?}");
    let f = found.iter().find(|f| f.code == "tips-to-climb").unwrap();
    assert!(f.what.contains("facing uphill it tips over"), "{}", f.what);
    assert!(found.iter().all(|f| f.code != "no-grip-to-climb"));
}

#[test]
fn friction_in_the_wheels_parks_a_weak_cart_and_does_not_drive_it() {
    // 1:12 asks for 0.24 Nm of each of the two drives at rest, and for 0.39 Nm with 0.5 m/s² on top.
    let with = |friction: f64| -> Vec<Finding> {
        let mut m = named(cart(0.06, 0.2, 0.1));
        for l in &mut m.links[1..] {
            l.friction = friction;
        }
        found(&m)
    };
    let find = |all: &[Finding], code: &str| all.iter().find(|f| f.code == code).cloned();
    let climb = 10. * (G * Site::default().slope_rad.value.sin() + 0.5) * 0.06;
    let smooth = with(0.);
    assert!(find(&smooth, "too-weak-to-stand").is_some(), "{smooth:?}");
    let needs = |all: &[Finding]| {
        find(all, "too-weak-to-climb")
            .unwrap()
            .margin
            .unwrap()
            .needs
    };
    assert!(close(needs(&smooth), climb / 2.), "{smooth:#?}");
    // Under way the two drives turn all four wheels against 0.5 Nm each: 1.39 Nm of each drive.
    let rough = with(0.5);
    assert_eq!(find(&rough, "too-weak-to-stand"), None);
    assert!(close(needs(&rough), (climb + 4. * 0.5) / 2.), "{rough:#?}");
}

/// Indoors on a level floor without a sill.
fn level() -> Site {
    Site {
        slope_rad: Given::mission(0.),
        lip_height_m: Given::mission(0.),
        ..Site::default()
    }
}

#[test]
fn heavy_wheels_take_torque_to_spin_up() {
    // 45 kg at 0.5 m/s² on wheels of 0.06 m: 1.35 Nm. Four wheels of 10 kg with m r²/2 = 0.018 kg m² at 8.33 rad/s²:
    // 0.15 Nm each. Together 1.95 Nm for two drives.
    let mut m = named(cart(0.06, 0.8, 0.1));
    m.links[0].mass_kg = 5.;
    for l in &mut m.links[1..] {
        l.mass_kg = 10.;
        l.inertia = [0.01, 0.018, 0.01, 0., 0., 0.];
    }
    let found = check(&m, &level(), LOOP);
    assert_eq!(codes(&found), [(Severity::Fails, "too-weak-to-climb")]);
    assert!(close(found[0].margin.unwrap().needs, 0.975), "{found:#?}");
}

#[test]
fn a_robot_that_nothing_drives_fails_if_it_is_to_move() {
    let mut m = named(cart(0.06, 1.2, 0.1));
    for l in &mut m.links {
        l.effort = Effort::Passive;
    }
    let all = check(&m, &level(), LOOP);
    assert_eq!(codes(&all), [(Severity::Fails, "no-drive")], "{all:#?}");
    assert_eq!(all[0].links, ["wheel1", "wheel2", "wheel3", "wheel4"]);
    // A drive on an arm moves nothing that touches the floor.
    let (axis, at) = ([0., 1., 0.], [0., 0., 0.15]);
    let mut arm = link(
        "arm",
        Some(0),
        0.1,
        [0.1, 0., 0.15],
        Motion::Turn { axis, at },
    );
    arm.effort = Effort::Limit(5.);
    m.links.push(arm);
    let armed = check(&m, &level(), LOOP);
    assert_eq!(codes(&armed), [(Severity::Fails, "no-drive")], "{armed:#?}");
    // It may stay where it is.
    let parked = Site {
        speed_m_s: Given::mission(0.),
        acceleration_m_s2: Given::mission(0.),
        ..level()
    };
    assert_eq!(check(&m, &parked, LOOP), []);
    assert_eq!(check(&named(cart(0.06, 1.2, 0.1)), &parked, LOOP), []);
    // What would drag does not while it stands, and a sill somewhere else is none of its business.
    let parked = Site {
        speed_m_s: Given::mission(0.),
        acceleration_m_s2: Given::mission(0.),
        ..Site::default()
    };
    assert_eq!(check(&with_a_skid(0.3), &parked, LOOP), []);
}

/// Two driven wheels in front and a skid behind them.
fn with_a_skid(limit: f64) -> Mechanism {
    let mut m = named(cart(0.06, limit, 0.1));
    m.links.truncate(3);
    m.supports.truncate(2);
    m.links[0].center[0] = 0.1;
    m.supports.push(foot(0, [-0.2, 0., 0.]));
    m
}

#[test]
fn a_skid_costs_torque_hides_no_slow_wheel_and_leaves_the_lip_open() {
    // On the flat at 0.5 m/s² the skid carries (10 g 0.1 + 10 a 0.1) / 0.4 = 25.77 N and drags with 0.7 of it.
    let skid = 10. * (G * 0.1 + 0.5 * 0.1) / 0.4;
    let needs = (10. * 0.5 + 0.7 * skid) * 0.06 / 2.;
    let level = Site {
        slope_rad: Given::mission(0.),
        ..Site::default()
    };
    let weak = check(&with_a_skid(needs * 0.9), &level, LOOP);
    assert_eq!(
        codes(&weak),
        [
            (Severity::Fails, "too-weak-to-climb"),
            (Severity::Warns, "drags"),
            (Severity::Unknown, "lip-not-decided"),
        ],
        "{weak:#?}"
    );
    assert!(close(weak[0].margin.unwrap().needs, needs), "{weak:#?}");
    assert_eq!(
        (&weak[1].links, &weak[2].links),
        (&vec!["chassis0".to_owned()], &vec!["chassis0".to_owned()])
    );
    let mut slow = with_a_skid(needs * 1.1);
    for l in &mut slow.links {
        l.speed = Some(1.);
    }
    let slow = check(&slow, &level, LOOP);
    assert_eq!(slow[0].code, "too-slow", "{slow:#?}");
    assert!(close(slow[0].margin.unwrap().needs, 0.5 / 0.06));
}

/// The cart with each rear wheel on a link that hangs from the chassis by a hinge along `axis`, right above it.
fn with_hung_wheels(axis: Point) -> Mechanism {
    let mut m = named(cart(0.06, 1.2, 0.1));
    for i in [3, 4] {
        let at = m.links[i].center;
        let at = [at[0], at[1], 0.12];
        m.links
            .push(link("hanger", Some(0), 0., at, Motion::Turn { axis, at }));
    }
    // A parent comes before its child, so the hangers and the rear wheels change places.
    for (wheel, hanger) in [(3, 5), (4, 6)] {
        m.links.swap(wheel, hanger);
        m.links[hanger].parent = Some(wheel);
        m.supports[wheel - 1].link = hanger;
    }
    m
}

#[test]
fn a_rocker_leaves_the_lip_open_and_a_caster_does_not() {
    let lips = |axis| {
        let found = found(&with_hung_wheels(axis));
        let of = found.into_iter().filter(|f| f.stage == Stage::Obstacles);
        of.map(|f| (f.code, f.links)).collect::<Vec<_>>()
    };
    let hangers = vec!["hanger".to_owned(); 2];
    assert_eq!(lips([0., 1., 0.]), [("lip-not-decided", hangers)]);
    let caster = lips([0., 0., 1.]);
    assert!(
        matches!(caster.as_slice(), [("lip-too-high", _)]),
        "{caster:?}"
    );
}

#[test]
fn sliding_casters_are_not_legs() {
    // Two driven wheels in front and two balls that slide, each on an upright hinge without a drive.
    let mut m = named(cart(0.06, 5., 0.1));
    m.links.truncate(3);
    m.supports.truncate(2);
    for y in [0.15, -0.15] {
        let at = [-0.2, y, 0.03];
        let axis = [0., 0., 1.];
        m.links
            .push(link("ball", Some(0), 0., at, Motion::Turn { axis, at }));
        m.supports.push(foot(m.links.len() - 1, [-0.2, y, 0.]));
    }
    let found = found(&m);
    assert!(
        found.iter().any(|f| f.code == "lip-not-decided")
            && !found
                .iter()
                .any(|f| f.code == "step-out-of-reach" || f.code == "half-the-feet-not-decided"),
        "{found:#?}"
    );
}

#[test]
fn a_skid_is_judged_at_the_rough_end_of_the_floor_too() {
    // At 0.3 each of the two drives needs 0.38 Nm, at 0.9 it is 0.85 Nm.
    let skid = 10. * (G * 0.1 + 0.5 * 0.1) / 0.4;
    let m = with_a_skid(0.6);
    let mut site = Site {
        friction: Given::mission(0.3),
        ..level()
    };
    let smooth = check(&m, &site, LOOP);
    assert_eq!(codes(&smooth), [(Severity::Warns, "drags")], "{smooth:#?}");
    site.highest_friction = Some(Given::mission(0.9));
    let rough = check(&m, &site, LOOP);
    assert_eq!(
        codes(&rough),
        [
            (Severity::Fails, "too-weak-to-climb"),
            (Severity::Warns, "drags")
        ],
        "{rough:#?}"
    );
    let needs = (10. * 0.5 + 0.9 * skid) * 0.06 / 2.;
    assert!(close(rough[0].margin.unwrap().needs, needs), "{rough:#?}");
    assert_eq!(rough[0].used[1], ("friction", 0.9, From::Mission));
    // Where nothing drags, the smooth end stays the hard one.
    let cart = named(cart(0.06, 1.2, 0.1));
    assert_eq!(check(&cart, &site, LOOP), []);
}

#[test]
fn an_arm_that_stands_still_may_lean_on_its_friction_while_the_robot_drives() {
    // 0.3 kg at 0.25 m: 0.7355 Nm, of which the joint's friction holds 0.3 Nm and the drive the rest.
    let with = |friction: f64| {
        let mut m = cart(0.06, 1.2, 0.1);
        let (axis, at) = ([0., 1., 0.], [0., 0., 0.15]);
        let hinge = Motion::Turn { axis, at };
        let mut arm = link("arm", Some(0), 0.3, [0.25, 0., 0.15], hinge);
        (arm.effort, arm.friction) = (Effort::Limit(0.6), friction);
        m.links.push(arm);
        check(&named(m), &level(), LOOP)
    };
    assert_eq!(with(0.3), []);
    let weak = with(0.);
    assert_eq!(
        codes(&weak),
        [
            (Severity::Fails, "too-weak-to-stand"),
            (Severity::Fails, "too-weak-to-climb")
        ],
        "{weak:#?}"
    );
    assert!(close(weak[0].margin.unwrap().needs, 0.3 * G * 0.25));
}

#[test]
fn wheels_askew_leave_the_strength_and_the_speed_open() {
    // Whether four driven wheels turned in by two degrees brake as much as they push is not for a balance of forces.
    let mut m = toed(1.2, &[1, 2, 3, 4], 2f64.to_radians());
    for l in &mut m.links[1..] {
        l.effort = Effort::Limit(1.2);
    }
    let all = check(&named(m), &level(), LOOP);
    assert_eq!(
        codes(&all),
        [
            (Severity::Warns, "drags"),
            (Severity::Unknown, "climb-not-decided"),
            (Severity::Unknown, "speed-not-decided"),
        ],
        "{all:#?}"
    );
    assert!(all.iter().all(|f| f.links.len() == 4));
    assert!(all[1..].iter().all(|f| f.missing.is_some()));
    // One wheel in front that is turned by two degrees makes the robot drive a wide arc, which costs next to nothing.
    // The speeds of the two straight drives behind it are known.
    let mut m = cart(0.06, 0.5, 0.1);
    m.links.truncate(4);
    m.supports.truncate(3);
    for (i, x, y) in [(1, -0.2, 0.15), (2, -0.2, -0.15), (3, 0.2, 0.)] {
        let turned = if i == 3 { 2f64.to_radians() } else { 0. };
        let (axis, at) = ([-turned.sin(), turned.cos(), 0.], [x, y, 0.06]);
        m.links[i].center = at;
        m.links[i].motion = Motion::Turn { axis, at };
        m.supports[i - 1].at = [x, y, 0.];
    }
    m.links[0].center[0] = -0.1;
    let steered = check(&named(m), &level(), LOOP);
    let of = |stage| steered.iter().filter(move |f| f.stage == stage);
    assert_eq!(
        of(Stage::Strength).map(|f| f.code).collect::<Vec<_>>(),
        ["climb-not-decided"],
        "{steered:#?}"
    );
    assert_eq!(
        of(Stage::Speed).map(|f| f.code).collect::<Vec<_>>(),
        ["drags"],
        "{steered:#?}"
    );
}

#[test]
fn a_robot_that_slips_at_the_smooth_end_can_still_be_too_weak_at_the_rough_one() {
    let site = Site {
        friction: Given::mission(0.1),
        highest_friction: Some(Given::mission(0.9)),
        lip_height_m: Given::mission(0.),
        ..Site::default()
    };
    let all = check(&with_a_skid(0.6), &site, LOOP);
    let weak = all.iter().find(|f| f.code == "too-weak-to-climb").unwrap();
    assert_eq!(weak.severity, Severity::Fails);
    assert_eq!(weak.used[1], ("friction", 0.9, From::Mission));
    let slips = all.iter().filter(|f| f.code == "no-grip-to-climb").count();
    assert!(
        (1..=2).contains(&slips),
        "one for each way at most: {all:#?}"
    );
}

#[test]
fn friction_in_a_knee_that_stands_still_carries_its_share() {
    // The knees ask for up to 3.30 Nm on the slope and for 3.52 Nm when the robot speeds up. 0.6 Nm of friction in them
    // leaves 2.70 and 2.92 Nm to their drives, for a knee may stand still while the body moves on.
    let with = |friction: f64| {
        let mut m = named(legs(Some(3.1), 0., false));
        for l in m.links.iter_mut().filter(|l| l.name.starts_with("shank")) {
            l.friction = friction;
        }
        let all = found(&m);
        all.iter().any(|f| f.severity == Severity::Fails)
    };
    assert!(with(0.) && !with(0.6));
}

#[test]
fn a_pole_that_nothing_holds_leaves_open_all_that_depends_on_the_weight() {
    // It stands up straight, and nobody knows where it comes to rest.
    let mut m = cart(0.06, 1.2, 0.1);
    let (axis, at) = ([0., 1., 0.], [0., 0., 0.2]);
    let pole = Motion::Turn { axis, at };
    m.links.push(link("pole", Some(0), 1., [0., 0., 0.7], pole));
    let all = found(&named(m));
    assert_eq!(
        codes(&all),
        [(Severity::Unknown, "limb-swings"); 4],
        "{all:#?}"
    );
    let open = stages(&all).map(|(_, status)| status == Status::Undecided);
    assert_eq!(open, [false, true, true, false, true, true, false, false]);
    assert!(
        all.iter()
            .all(|f| f.links == ["pole5"] && f.missing.is_some())
    );
}

#[test]
fn one_slow_wheel_is_a_warning_while_another_can_push() {
    let slow = |wheels: &[usize]| {
        let mut m = named(cart(0.06, 1.2, 0.1));
        for &i in wheels {
            m.links[i].speed = Some(5.);
        }
        let all = check(&m, &level(), LOOP);
        codes(&all)
    };
    let one = ["too-slow", "not-mirrored"].map(|code| (Severity::Warns, code));
    assert_eq!(slow(&[1]), one);
    assert_eq!(slow(&[1, 2]), [(Severity::Fails, "too-slow")]);
}

#[test]
fn a_fall_that_only_another_drive_can_catch_is_an_open_question() {
    let mut m = solid_balancer();
    for l in &mut m.links {
        l.effort = Effort::Passive;
    }
    let (axis, at) = ([0., 1., 0.], [0., 0., 0.5]);
    let mut disc = link("reaction-wheel", Some(0), 1., at, Motion::Turn { axis, at });
    disc.effort = Effort::Limit(1.);
    m.links.push(disc);
    let all = found(&m);
    let f = all.iter().find(|f| f.stage == Stage::Control).unwrap();
    assert_eq!(
        (f.severity, f.code),
        (Severity::Unknown, "balance-not-decided")
    );
    assert_eq!(f.links, ["reaction-wheel"]);
    assert!(f.missing.is_some());
}

#[test]
fn a_lower_lip_with_a_sharper_edge_can_be_the_harder_one() {
    // This cart climbs 8.4 mm with a sharp edge, and 71/60 as much with one of 11 mm radius on its wheels of 60 mm.
    let cart = named(cart(0.06, 50., 0.06));
    let mut site = Site {
        slope_rad: Given::mission(0.),
        lip_height_m: Given::mission(0.0095),
        lip_edge_radius_m: Given::mission(0.011),
        ..Site::default()
    };
    assert_eq!(check(&cart, &site, LOOP), []);
    site.sharper_lips = vec![[Given::mission(0.009), Given::mission(0.002)]];
    let all = check(&cart, &site, LOOP);
    assert_eq!(codes(&all), [(Severity::Warns, "lip-too-high")], "{all:#?}");
    assert_eq!(all[0].margin.unwrap().needs, 9.);
    assert_eq!(all[0].used[1], ("lip_edge_radius_m", 0.002, From::Mission));
}

#[test]
fn a_fast_joint_without_a_stated_speed_does_not_hide_a_slow_one() {
    // Hip at 0.3 m, knee 0.1 m ahead and foot 0.05 m behind the hip at 0.5 m/s: the knee needs 0.667 rad/s and states
    // 0.4, the hip states nothing.
    let mut m = named(legs(Some(50.), -0.05, false));
    for l in &mut m.links {
        l.speed = l.name.starts_with("shank").then_some(0.4);
    }
    let all = check(&m, &level(), LOOP);
    let slow = all.iter().find(|f| f.code == "too-slow").unwrap();
    let needs = slow.margin.unwrap().needs;
    assert!(
        (needs - 2. / 3.).abs() < 1e-6 && slow.links[0].starts_with("shank"),
        "{all:#?}"
    );
    let open = all.iter().find(|f| f.code == "speed-not-stated").unwrap();
    assert!(open.links.iter().all(|l| l.starts_with("thigh")) && open.links.len() == 4);
}

#[test]
fn legs_that_can_stand_but_not_trot_are_warned() {
    // On four feet a knee needs at most a quarter of the weight at 0.1 m, on two feet half of it.
    let quarter = 12. * G / 4. * 0.1;
    let found = found(&named(legs(Some(quarter * 1.6), 0., false)));
    assert_eq!(
        codes(&found),
        [(Severity::Warns, "too-weak-on-half-the-feet")],
        "{found:#?}"
    );
    assert!(found[0].links[0].starts_with("shank"));
    assert!(found[0].margin.unwrap().needs <= 2. * quarter + 1e-9);
}

#[test]
fn a_slow_motor_is_found_with_the_speed_it_needs() {
    let mut m = named(cart(0.06, 1.2, 0.1));
    for l in &mut m.links {
        l.speed = Some(5.);
    }
    let found = found(&m);
    assert_eq!(
        (found[0].severity, found[0].code),
        (Severity::Fails, "too-slow")
    );
    let margin = found[0].margin.unwrap();
    assert!(
        close(margin.needs, 0.5 / 0.06) && close(margin.has, 5.),
        "{margin:?}"
    );
}

#[test]
fn a_wheel_across_the_way_drags_and_a_reversed_one_is_named_with_its_partner() {
    let mut m = named(cart(0.06, 1.2, 0.1));
    if let Motion::Turn { axis, .. } = &mut m.links[3].motion {
        *axis = [1., 0., 0.];
    }
    let drags = found(&m);
    let f = drags.iter().find(|f| f.code == "drags").unwrap();
    assert_eq!(f.links, ["wheel3"]);
    let mut m = named(cart(0.06, 1.2, 0.1));
    if let Motion::Turn { axis, .. } = &mut m.links[1].motion {
        axis[1] = -1.;
    }
    let reversed = found(&m);
    let f = reversed.iter().find(|f| f.code == "axis-reversed").unwrap();
    assert_eq!(f.links, ["wheel1", "wheel2"]);
}

#[test]
fn a_balancer_that_hears_too_late_is_warned_and_then_fails() {
    let m = solid_balancer();
    let tau = modes::falls(&m, Site::default().gravity_m_s2).unwrap()[0].time_constant_s;
    for (late, want) in [
        (0.3, None),
        (0.5, Some(Severity::Warns)),
        (1.4, Some(Severity::Warns)),
        (1.43, Some(Severity::Fails)),
    ] {
        let control = Loop {
            delay_s: late * tau * 0.8,
            period_s: late * tau * 0.4,
        };
        let found = check(&m, &Site::default(), Some(control));
        let got = found.iter().find(|f| f.code == "too-late-to-balance");
        assert_eq!(got.map(|f| f.severity), want, "{late}: {found:#?}");
        if let Some(f) = got {
            let margin = f.margin.unwrap();
            assert!(close(margin.needs, late * tau * 1000.));
            assert!(margin.short_by() > 0., "{margin:?}");
        }
    }
    // Without a drive no control can help.
    let mut loose = m.clone();
    for l in &mut loose.links {
        l.effort = Effort::Passive;
    }
    assert!(
        found(&loose)
            .iter()
            .any(|f| f.code == "cannot-balance" && f.severity == Severity::Fails)
    );
}

#[test]
fn a_payload_beside_the_middle_breaks_no_law_and_a_heavier_wheel_breaks_the_mirror() {
    let mut m = named(cart(0.06, 1.2, 0.1));
    m.links[2].mass_kg = 0.4;
    let found = found(&m);
    let f = found.iter().find(|f| f.code == "not-mirrored").unwrap();
    assert_eq!(f.links, ["wheel1", "wheel2"], "{found:#?}");
    let mut m = named(cart(0.06, 1.2, 0.1));
    m.links[0].center[0] = 0.05;
    assert!(self::found(&m).iter().all(|f| f.stage != Stage::Symmetry));
}

#[test]
fn a_model_that_cannot_be_computed_with_names_the_link_and_stops_there() {
    type Spoil = fn(&mut Mechanism);
    let cases: [(Spoil, &str, &str); 8] = [
        (|m| m.links[2].mass_kg = f64::NAN, "bad-mass", "wheel2"),
        (|m| m.links[2].mass_kg = -1., "bad-mass", "wheel2"),
        (
            |m| m.links[2].center[1] = f64::INFINITY,
            "bad-mass",
            "wheel2",
        ),
        (|m| m.links[2].parent = None, "unconnected", "wheel2"),
        (|m| m.links[2].parent = Some(2), "unconnected", "wheel2"),
        (
            |m| m.links[2].effort = Effort::Limit(0.),
            "no-torque",
            "wheel2",
        ),
        (
            |m| m.links[2].effort = Effort::Sides([-1., 2.]),
            "no-torque",
            "wheel2",
        ),
        (
            |m| {
                if let Motion::Turn { axis, .. } = &mut m.links[2].motion {
                    *axis = [0., 0.5, 0.];
                }
            },
            "bad-axis",
            "wheel2",
        ),
    ];
    for (spoil, code, name) in cases {
        let mut m = named(cart(0.06, 1.2, 0.1));
        spoil(&mut m);
        let found = found(&m);
        assert_eq!(codes(&found), [(Severity::Fails, code)], "{found:#?}");
        assert_eq!(found[0].links, [name]);
    }
    let mut m = cart(0.06, 1.2, 0.1);
    m.supports.clear();
    assert_eq!(codes(&found(&m)), [(Severity::Fails, "no-support")]);
    let weightless = Mechanism {
        links: vec![link("dot", None, 0., [0.; 3], Motion::Free)],
        ..block(0.1, 0.1, 0.1)
    };
    assert_eq!(codes(&found(&weightless)), [(Severity::Fails, "bad-mass")]);
    // Parts in the same place are named, and the rest is still checked.
    let mut m = named(cart(0.06, 0.01, 0.1));
    m.overlaps = vec![(1, 3)];
    let all = found(&m);
    assert_eq!(all[0].links, ["wheel1", "wheel3"]);
    assert_eq!(
        codes(&all[..2]),
        [
            (Severity::Fails, "overlap"),
            (Severity::Fails, "too-weak-to-stand")
        ]
    );
    // A point mass on massless wheels has no finite time to fall in.
    let all = found(&named(balancer()));
    assert_eq!(codes(&all), [(Severity::Unknown, "not-computed")]);
}

/// The same robot `s` times as large and of the same material.
fn grown(m: &Mechanism, s: f64) -> Mechanism {
    let mut m = m.clone();
    let grow = |p: [f64; 3]| p.map(|x| x * s);
    for l in &mut m.links {
        l.mass_kg *= s.powi(3);
        l.center = grow(l.center);
        l.inertia = l.inertia.map(|x| x * s.powi(5));
        if let Motion::Turn { at, .. } = &mut l.motion {
            *at = grow(*at);
        }
    }
    for p in &mut m.supports {
        p.at = grow(p.at);
        p.wheel_radius_m = p.wheel_radius_m.map(|r| r * s);
    }
    m
}

#[test]
fn a_larger_robot_of_the_same_material_needs_torque_by_the_fourth_power() {
    for m in [
        cart(0.06, 0.01, 0.1),
        legs(Some(0.01), 0.02, false),
        balancer(),
    ] {
        let needs = |m: &Mechanism| {
            let mut m = m.clone();
            for l in &mut m.links {
                if l.effort != Effort::Passive {
                    l.effort = Effort::Limit(0.01);
                }
            }
            let all = found(&named(m));
            all.iter()
                .find(|f| f.code == "too-weak-to-stand")
                .unwrap()
                .margin
                .unwrap()
                .needs
        };
        let ratio = needs(&grown(&m, 1.5)) / needs(&m);
        assert!((ratio / 1.5f64.powi(4) - 1.).abs() < 1e-5, "{ratio}");
    }
}

#[test]
fn a_mirrored_robot_gets_the_same_findings_about_the_mirrored_parts() {
    const MIRROR: Turn = [[1., 0., 0.], [0., -1., 0.], [0., 0., 1.]];
    let mut m = named(cart(0.06, 0.2, 0.1));
    m.links[0].center = [0.03, 0.05, 0.1];
    m.links[4].mass_kg = 0.5;
    let twin = m.turned(&MIRROR);
    let (a, b) = (found(&m), found(&twin));
    assert_eq!(codes(&a), codes(&b));
    assert!(
        a.iter().any(|f| f.severity == Severity::Fails),
        "the case must have something to compare"
    );
    for (x, y) in a.iter().zip(&b) {
        match (x.margin, y.margin) {
            (Some(p), Some(q)) => assert!(
                (p.needs - q.needs).abs() < 1e-4 * p.needs.abs(),
                "{x:?} {y:?}"
            ),
            (p, q) => assert_eq!(p, q),
        }
    }
}

#[test]
fn a_threshold_of_the_mission_is_shown_as_one() {
    let site = Site {
        slope_rad: Given::mission(0.4),
        ..Site::default()
    };
    let found = check(&named(cart(0.06, 1.2, 0.1)), &site, LOOP);
    // Front drive uphill holds up to atan(0.35 / 1.175) = 0.29 rad.
    let f = found.iter().find(|f| f.code == "slips").unwrap();
    assert_eq!(f.used[0], ("slope_rad", 0.4, From::Mission));
    assert_eq!(f.used[1].2, From::Default);
}

#[test]
fn a_stage_with_an_open_question_is_not_passed_and_nothing_runs_on_a_broken_robot() {
    let finding = |stage, severity, code| Finding {
        stage,
        severity,
        code,
        what: String::new(),
        margin: None,
        links: Vec::new(),
        missing: None,
        used: Vec::new(),
    };
    let state = |found: &[Finding], stage| stages(found).iter().find(|s| s.0 == stage).unwrap().1;
    assert!(stages(&[]).iter().all(|s| s.1 == Status::Passed));
    let open = [
        finding(Stage::Strength, Severity::Unknown, "heat-not-stated"),
        finding(Stage::Obstacles, Severity::Warns, "lip-too-high"),
        finding(Stage::Standing, Severity::Unknown, "not-computed"),
        finding(Stage::Standing, Severity::Fails, "tips-over"),
    ];
    assert_eq!(state(&open, Stage::Strength), Status::Undecided);
    assert_eq!(state(&open, Stage::Obstacles), Status::Passed);
    assert_eq!(state(&open, Stage::Standing), Status::Refused);
    let overlap = [finding(Stage::WellFormed, Severity::Fails, "overlap")];
    assert_eq!(state(&overlap, Stage::Speed), Status::Passed);
    let mut broken = solid_balancer();
    broken.links[0].mass_kg = f64::NAN;
    let found = check(&broken, &Site::default(), None);
    assert_eq!(state(&found, Stage::WellFormed), Status::Refused);
    assert!(stages(&found)[1..].iter().all(|s| s.1 == Status::NotRun));
}
