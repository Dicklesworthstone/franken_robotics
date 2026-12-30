//! Cards that a run reads, and the names in a design that stand for them (RC2-16).

use frob_actuate::card::run::{Bound, CATALOGUE, Card, CardFault, Cards, IDEAL, Names, Part};
use frob_core::motor::{Battery, Drivetrain, step_parts};

fn catalogue(name: &str) -> &'static str {
    CATALOGUE.iter().find(|c| c.0 == name).expect("in it").1
}

/// Bytes from the start of a field's object to its end.
fn object(card: &str, field: &str) -> std::ops::Range<usize> {
    let start = card.find(&format!("\"{field}\":{{")).expect("the field") + field.len() + 3;
    let mut depth = 0;
    for (i, c) in card[start..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return start..start + i + 1;
        }
    }
    panic!("no end")
}

/// The card with another object in the place of a field.
fn with(card: &str, field: &str, object_text: &str) -> String {
    let at = object(card, field);
    format!("{}{object_text}{}", &card[..at.start], &card[at.end..])
}

/// The card with another value in a field, its uncertainty and origin unchanged.
fn valued(card: &str, field: &str, value: &str) -> String {
    let old = &card[object(card, field)];
    let start = old.find("\"value\":\"").expect("a value") + 9;
    let end = start + old[start..].find('"').expect("its end");
    with(
        card,
        field,
        &format!("{}{value}{}", &old[..start], &old[end..]),
    )
}

/// The card without a field.
fn without(card: &str, field: &str) -> String {
    let at = object(card, field);
    let start = at.start - field.len() - 3;
    let (before, after) = (&card[..start], &card[at.end..]);
    match after.strip_prefix(',') {
        Some(after) => format!("{before}{after}"),
        None => format!("{}{after}", before.trim_end_matches(',')),
    }
}

fn read(card: &str) -> Result<Card, CardFault> {
    Card::read("test", card.as_bytes())
}

fn motor(card: &str) -> Drivetrain {
    match read(card).expect("a card").part {
        Part::Motor(motor, _) => *motor,
        other => panic!("{other:?}"),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs())
}

#[test]
fn every_card_of_the_catalogue_is_written_in_the_one_way_and_can_be_read() {
    for (name, text) in CATALOGUE {
        let card = read(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(card.name, name);
        assert_eq!(card.bytes, text.as_bytes(), "{name} is not canonical");
        assert_eq!(card.unused, Vec::<String>::new(), "{name}");
    }
}

#[test]
fn a_motor_becomes_the_direct_current_motor_that_draws_the_same_power() {
    let m = motor(catalogue("qdd-m"));
    // 0.105 N m/A and 0.2 ohm for the q axis, which gets at most 48 V over the square root of 2.
    let root = 2_f64.sqrt();
    let q_axis = 10.;
    let bus = q_axis / root;
    assert!(close(m.torque_constant_nm_a * bus, 0.105 * q_axis));
    assert!(close(m.resistance_ohm * bus * bus, 0.2 * q_axis * q_axis));
    assert!(close(m.peak_current_a, 40. / root));
    assert!(close(m.continuous_current_a, 14. / root));
    assert!(close(m.peak_nm(), 40. * 0.105 * 9.));
    // The speed at which the back-EMF uses up the voltage.
    assert!(close(m.supply_v / m.back_emf_v_s, 48. / root / 0.105));
    assert!(close(m.inductance_q_h, 2. * 0.2e-3));
    assert!(
        close(m.thermal_k_w, 1.25),
        "4 and 1 W/K in series are 0.8 W/K"
    );
    assert_eq!(m.heat_capacity_j_k, 120.);
    assert_eq!(m.hottest_k, 155. + 273.15);
    assert_eq!(m.half_backlash_rad, 0.001);
}

#[test]
fn one_motor_has_the_same_constants_in_every_convention() {
    let card = catalogue("qdd-m");
    let here = motor(card);
    // A current of the q axis is `size` times the one of the convention.
    for (convention, size) in [("phase-peak", 1.5_f64.sqrt()), ("phase-rms", 3_f64.sqrt())] {
        let text = |x: f64, unit: &str| format!("{x} {unit}");
        let card = valued(card, "current_convention", convention);
        let card = valued(&card, "kt", &text(0.105 * size, "N·m/A"));
        let card = valued(&card, "ke", &text(0.105 / size, "V·s/rad"));
        let card = valued(&card, "i_peak", &text(40. / size, "A"));
        let card = valued(&card, "i_continuous", &text(14. / size, "A"));
        let there = motor(&card);
        for (a, b) in [
            (here.torque_constant_nm_a, there.torque_constant_nm_a),
            (here.back_emf_v_s, there.back_emf_v_s),
            (here.resistance_ohm, there.resistance_ohm),
            (here.peak_current_a, there.peak_current_a),
            (here.continuous_current_a, there.continuous_current_a),
        ] {
            assert!(close(a, b), "{convention}: {a} {b}");
        }
    }
    // Constants without any uncertainty, 1.5 to 1 between amplitude and power, agree although the conversion is rounded.
    let exact = |card: &str, field: &str, value: &str| {
        let card = valued(card, field, value);
        let own = &card[object(&card, field)];
        let start = own.find("\"unc\":").expect("an uncertainty") + 6;
        let end = start + object(own, "unc").len();
        let none = r#"{"kind":"exact"}"#;
        with(
            &card,
            field,
            &format!("{}{none}{}", &own[..start], &own[end..]),
        )
    };
    let peak = valued(card, "current_convention", "phase-peak");
    for (kt, ke) in [
        ("0.15", "0.1"),
        ("0.3", "0.2"),
        ("0.9", "0.6"),
        ("0.21", "0.14"),
    ] {
        let card = exact(&peak, "kt", &format!("{kt} N·m/A"));
        let card = exact(&card, "ke", &format!("{ke} V·s/rad"));
        read(&card).unwrap_or_else(|e| panic!("{kt} and {ke}: {e}"));
        let off = exact(&card, "ke", &format!("{ke}0001 V·s/rad"));
        assert_eq!(read(&off).expect_err("another constant").field, "qdd-m.ke");
    }
    // The constants of one convention under the name of another do not agree with each other.
    let wrong = valued(card, "current_convention", "phase-rms");
    let fault = read(&wrong).expect_err("a wrong convention");
    assert_eq!(fault.field, "qdd-m.ke", "{fault}");

    // A direct-current motor already has the voltage of the bus.
    let brushed = valued(
        &valued(card, "current_convention", "dc"),
        "modulation",
        "dc",
    );
    let brushed = motor(&brushed);
    assert_eq!(
        (brushed.torque_constant_nm_a, brushed.resistance_ohm),
        (0.105, 0.2)
    );
    let fault = read(&valued(card, "modulation", "dc")).expect_err("both at once");
    assert_eq!(fault.field, "qdd-m.modulation");
}

#[test]
fn friction_of_the_output_side_reaches_the_rotor_through_the_gear() {
    let card = catalogue("qdd-m");
    let inside = motor(card);
    let outside = motor(&valued(card, "side", "output"));
    assert!(close(outside.coulomb_nm * 9., inside.coulomb_nm));
    assert!(close(outside.breakaway_nm * 9., inside.breakaway_nm));
    assert!(close(outside.stribeck_rad_s / 9., inside.stribeck_rad_s));
    assert!(close(outside.viscous_nm_s * 81., inside.viscous_nm_s));
}

#[test]
fn a_card_that_leaves_something_out_is_refused_by_name() {
    for (name, text) in CATALOGUE {
        let (_, fields) = text.split_once("\"fields\":").expect("fields");
        let mut seen = 0;
        for field in [
            "alpha_flux",
            "alpha_r",
            "backlash",
            "breakaway",
            "c_winding",
            "capacity",
            "coulomb",
            "current_convention",
            "current_loop",
            "efficiency_back",
            "efficiency_forward",
            "g_housing_ambient",
            "g_winding_housing",
            "gear_heat_share",
            "gear_ratio",
            "i_charge",
            "i_continuous",
            "i_discharge",
            "i_peak",
            "iron_drag",
            "iron_eddy",
            "j_rotor",
            "ke",
            "kt",
            "l_d",
            "l_q",
            "modulation",
            "ocv_empty",
            "ocv_full",
            "pole_pairs",
            "r0",
            "r_phase",
            "side",
            "stribeck_velocity",
            "t_derate",
            "t_max_winding",
            "tooth_damping",
            "tooth_stiffness",
            "v_clamp",
            "v_cutoff",
            "v_max",
            "v_nominal",
            "viscous",
        ] {
            if !fields.contains(&format!("\"{field}\":{{")) {
                continue;
            }
            seen += 1;
            let fault = read(&without(text, field)).expect_err(field);
            assert_eq!(fault.field, format!("{name}.{field}"));
            assert_eq!(fault.observed, "missing", "{fault}");
        }
        assert_eq!(seen, if name.starts_with("li-ion") { 8 } else { 35 });
    }
}

#[test]
fn what_a_card_states_has_to_be_well_formed_and_possible() {
    let card = catalogue("qdd-m");
    let field = |value: &str, unc: &str, prov: &str| {
        format!(r#"{{"value":"{value}","unc":{unc},"prov":{prov}}}"#)
    };
    let (exact, generic) = (r#"{"kind":"exact"}"#, r#"{"class":"generic"}"#);
    for (broken, place) in [
        (valued(card, "kt", "0.105"), "kt"),
        (valued(card, "kt", "0.105 V·s/rad"), "kt"),
        (valued(card, "kt", "-0.105 N·m/A"), "kt"),
        (valued(card, "kt", "1e-1 N·m/A"), "kt"),
        (valued(card, "efficiency_back", "1.25"), "efficiency_back"),
        (
            valued(card, "efficiency_forward", "0"),
            "efficiency_forward",
        ),
        (valued(card, "gear_ratio", "0.5"), "gear_ratio"),
        (valued(card, "pole_pairs", "3.5"), "pole_pairs"),
        (valued(card, "modulation", "six-step"), "modulation"),
        (valued(card, "breakaway", "0.001 N·m"), "breakaway"),
        (valued(card, "t_derate", "160 degC"), "t_derate"),
        (valued(card, "v_max", "40 V"), "v_max"),
        // 0.2 ohm would need 60 V.
        (valued(card, "i_peak", "300 A"), "i_peak"),
        (valued(card, "i_continuous", "50 A"), "i_continuous"),
        // The plan's worked card: 18.6 A is the most that stays below 155 degrees.
        (valued(card, "i_continuous", "18.8 A"), "i_continuous"),
        (
            with(card, "l_q", &field("0.2 mH", "{}", generic)),
            "l_q.unc",
        ),
        (with(card, "l_q", &field("0.2 mH", exact, "{}")), "l_q.prov"),
        (
            with(
                card,
                "l_q",
                &field("0.2 mH", exact, r#"{"class":"assumed"}"#),
            ),
            "l_q.prov.note",
        ),
        (
            with(
                card,
                "l_q",
                &field("0.2 mH", exact, r#"{"class":"datasheet"}"#),
            ),
            "l_q.prov.title",
        ),
        (
            with(
                card,
                "l_q",
                &field(
                    "0.2 mH",
                    r#"{"kind":"interval","lo":"0.3 mH","hi":"0.4 mH"}"#,
                    generic,
                ),
            ),
            "l_q.unc",
        ),
        (
            with(card, "r_phase", &field("0.2 Ω", exact, generic)),
            "r_phase.at.t_ref",
        ),
        (card.replacen("\"l_q\":", "\"l_x\":", 1), "l_q"),
        (
            card.replacen(
                "\"l_q\":",
                &format!("\"l_x\":{},\"l_q\":", field("1", exact, generic)),
                1,
            ),
            "l_x",
        ),
    ] {
        let fault = read(&broken).expect_err(place);
        assert_eq!(fault.field, format!("qdd-m.{place}"), "{fault}");
    }
    read(&valued(card, "i_continuous", "18.5 A")).expect("the plan's worked card");

    for (broken, place) in [
        (card.replacen("frob.card/1", "frob.card/2", 1), "schema"),
        (card.replacen("actuator", "engine", 1), "kind"),
        (
            card.replacen(
                "\"execution_authorized\":false",
                "\"execution_authorized\":true",
                1,
            ),
            "execution_authorized",
        ),
        (
            card.replacen("\"execution_authorized\":false,", "", 1),
            "execution_authorized",
        ),
        (
            card.replacen("\"revision\":1", "\"revision\":0", 1),
            "revision",
        ),
    ] {
        let fault = read(&broken).expect_err(place);
        assert_eq!(fault.field, format!("test.{place}"), "{fault}");
    }

    // A field that the definition knows and a run does not use is accepted and named.
    let more = format!(
        "\"c_housing\":{},\"c_winding\":",
        field("400 J/K", exact, generic)
    );
    let more = read(&card.replacen("\"c_winding\":", &more, 1)).expect("a longer card");
    assert_eq!(more.unused, ["c_housing"]);
}

fn joints() -> Vec<String> {
    [
        "leg0_left_hip",
        "leg0_left_knee",
        "leg0_right_hip",
        "leg0_right_knee",
    ]
    .map(str::to_owned)
    .to_vec()
}

fn cards(motor: &str, gear: &str, battery: &str) -> Result<Option<Cards>, CardFault> {
    let names = Names {
        motor,
        gear,
        battery,
    };
    Cards::read(names, &mut |name| match name {
        "mine.fcard" => Ok(valued(catalogue("qdd-m"), "gear_ratio", "6").into_bytes()),
        "gear.fcard" => {
            let motor = catalogue("qdd-m").replacen("actuator", "transmission", 1);
            let names = [
                "backlash",
                "efficiency_back",
                "efficiency_forward",
                "gear_ratio",
                "tooth_damping",
                "tooth_stiffness",
            ];
            let fields: Vec<_> = names
                .iter()
                .map(|n| format!("\"{n}\":{}", &motor[object(&motor, n)]))
                .collect();
            let fields = format!("{{{}}}", fields.join(","));
            Ok(valued(&with(&motor, "fields", &fields), "gear_ratio", "20").into_bytes())
        }
        other => Err(CardFault {
            field: "file".into(),
            observed: other.into(),
            required: "a file".into(),
        }),
    })
}

fn bound(motor: &str, gear: &str, battery: &str) -> Result<Option<Bound>, CardFault> {
    let cards = cards(motor, gear, battery)?;
    cards.map(|cards| cards.on(&joints())).transpose()
}

fn chosen(b: &Bound) -> Vec<(&str, &str)> {
    let named = b.joints.iter();
    named
        .map(|(joint, card, _)| (joint.as_str(), card.as_str()))
        .collect()
}

#[test]
fn the_names_in_a_design_find_their_joints() {
    assert_eq!(bound(IDEAL, IDEAL, IDEAL), Ok(None));
    assert_eq!(bound("hip:ideal", IDEAL, IDEAL), Ok(None));

    let all = bound("qdd-m", IDEAL, "li-ion-48v")
        .expect("cards")
        .expect("motors");
    assert_eq!(all.set.joints.len(), 4);
    let named = cards("qdd-m", IDEAL, "li-ion-48v");
    let named = named.expect("cards").expect("motors");
    assert_eq!(named.all().len(), 2, "one motor card and the battery");
    assert_eq!(named.battery().map(|c| c.name.as_str()), Some("li-ion-48v"));
    let Some(Battery {
        empty_v, full_v, ..
    }) = all.set.battery
    else {
        panic!("no battery")
    };
    assert_eq!((empty_v, full_v), (39., 54.6));

    let some = bound("hip:qdd-s,leg0_left_knee:qdd-l", IDEAL, IDEAL);
    let some = some.expect("cards").expect("motors");
    assert_eq!(
        chosen(&some),
        [
            ("leg0_left_hip", "qdd-s"),
            ("leg0_left_knee", "qdd-l"),
            ("leg0_right_hip", "qdd-s"),
        ],
        "the right knee keeps its ideal drive"
    );

    let file = bound("mine.fcard", IDEAL, IDEAL)
        .expect("a file")
        .expect("motors");
    assert_eq!(file.set.joints[0].1.ratio, 6.);
    let geared = bound("qdd-m", "gear.fcard", IDEAL)
        .expect("a gear")
        .expect("motors");
    assert_eq!(geared.set.joints[0].1.ratio, 20.);
    assert_eq!(
        geared.set.joints[0].1.coulomb_nm,
        all.set.joints[0].1.coulomb_nm
    );
    assert_eq!(
        geared.joints[0].2.as_deref(),
        Some("qdd-m"),
        "the gear card has this name"
    );
}

#[test]
fn the_motors_and_their_gears_say_how_short_a_step_has_to_be() {
    let parts = |motor: &str, gear: &str, battery: &str| {
        let cards = cards(motor, gear, battery).expect("cards");
        let cards = cards.expect("a card");
        step_parts(0.002, cards.longest_step().expect("a gear").value())
    };
    for motor in [
        "qdd-s",
        "qdd-m",
        "qdd-l",
        "hub-motor",
        "hip:qdd-s,knee:qdd-l",
    ] {
        assert_eq!(parts(motor, IDEAL, "li-ion-24v"), 4, "{motor}");
    }
    // Behind a gear of 6 instead of 9 the same teeth are 1.5 times as stiff to the rotor: 1768 rad/s, 0.45 ms.
    assert_eq!(parts("mine.fcard", IDEAL, IDEAL), 8);
    assert_eq!(parts("hip:qdd-m,knee:mine.fcard", IDEAL, IDEAL), 8);
    // A gear card replaces the gear of the motor, and behind this one the rotor is slow.
    assert_eq!(parts("mine.fcard", "gear.fcard", IDEAL), 4);
}

#[test]
fn names_that_fit_no_joint_or_no_card_are_refused() {
    for (motor, gear, battery, field) in [
        ("qdd-x", IDEAL, IDEAL, "motor_card"),
        ("li-ion-48v", IDEAL, IDEAL, "motor_card"),
        ("ankle:qdd-m", IDEAL, IDEAL, "motor_card"),
        ("ip:qdd-m", IDEAL, IDEAL, "motor_card"),
        ("hip:qdd-m,left_hip:qdd-l", IDEAL, IDEAL, "motor_card"),
        ("hip:qdd-m,qdd-l", IDEAL, IDEAL, "motor_card"),
        ("other.fcard", IDEAL, IDEAL, "file"),
        ("qdd-m", "qdd-m", IDEAL, "gear"),
        ("qdd-m", IDEAL, "qdd-m", "battery"),
        (IDEAL, IDEAL, "li-ion-48v", "battery"),
        ("knee:ideal", "gear.fcard", IDEAL, "gear"),
    ] {
        let fault = bound(motor, gear, battery).expect_err(motor);
        assert_eq!(fault.field, field, "{motor} {gear} {battery}: {fault}");
    }
    // The driver has to stand the highest voltage of the battery.
    let names = Names {
        motor: "mine.fcard",
        gear: IDEAL,
        battery: "li-ion-48v",
    };
    let weak = valued(catalogue("qdd-m"), "v_max", "50 V");
    let fault = Cards::read(names, &mut |_| Ok(weak.clone().into_bytes()));
    assert_eq!(fault.expect_err("58 V on 50 V").field, "battery");
}

#[test]
fn another_card_or_joint_is_another_identity() {
    let digest = |motor: &str, gear: &str, battery: &str| {
        let cards = cards(motor, gear, battery).expect("cards");
        cards.expect("motors").digest()
    };
    let all = [
        digest("qdd-m", IDEAL, IDEAL),
        digest("qdd-l", IDEAL, IDEAL),
        digest("hip:qdd-m", IDEAL, IDEAL),
        digest("knee:qdd-m", IDEAL, IDEAL),
        digest("mine.fcard", IDEAL, IDEAL),
        digest("qdd-m", "gear.fcard", IDEAL),
        digest("qdd-m", IDEAL, "li-ion-48v"),
        digest("qdd-m", IDEAL, "li-ion-24v"),
    ];
    for (i, a) in all.iter().enumerate() {
        assert!(!all[..i].contains(a), "{i}");
    }
    assert_eq!(all[0], digest("qdd-m", IDEAL, IDEAL));
}
