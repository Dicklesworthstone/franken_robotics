//! What a mission file says, and how a run is judged by it (RC2-22).

use frob_scene::terrain::Family;
use frob_spec::ast::{CompareOp, ReqExpr};
use frob_spec::eval::online::Monitor;
use frob_spec::eval::{EvalOutcome, Sample, SignalTrace, ThreeValued, eval_expr};
use frob_spec::judge::{BACKED_UP_M, Basis, End, Judge, Judged, Supply};
use frob_spec::signal::{Reading, SIGNALS, find};
use frob_spec::task::template::{self, TEMPLATES};
use frob_spec::task::world::{Place, Source, Span, Winding};
use frob_spec::task::{Ends, Operator, TaskSpec, read_world};
use std::collections::BTreeMap;

const STEP: (u64, u64) = (1, 500);

/// Random numbers that are the same in every run (SplitMix64).
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// Few different values, so that ties and bounds that are met exactly are common.
    fn value(&mut self) -> f64 {
        self.below(9) as f64 / 2. - 2.
    }
}

const NAMES: [&str; 3] = ["a", "b", "c"];

fn formula(dice: &mut Dice, depth: usize) -> ReqExpr {
    let window = |dice: &mut Dice| {
        let start = dice.below(4);
        (start, start + dice.below(6))
    };
    match if depth == 0 { 0 } else { dice.below(6) } {
        0 => ReqExpr::Atom {
            signal: NAMES[dice.below(3)].into(),
            op: [CompareOp::Le, CompareOp::Lt, CompareOp::Ge, CompareOp::Gt][dice.below(4)],
            bound: dice.value(),
            scale: [0.5, 1., 4.][dice.below(3)],
        },
        1 => ReqExpr::Not(Box::new(formula(dice, depth - 1))),
        which @ (2 | 3) => {
            let children = (0..=dice.below(3))
                .map(|_| formula(dice, depth - 1))
                .collect();
            if which == 2 {
                ReqExpr::And(children)
            } else {
                ReqExpr::Or(children)
            }
        }
        which => {
            let (start_tick, end_tick) = window(dice);
            let inner = Box::new(formula(dice, depth - 1));
            if which == 4 {
                ReqExpr::Always {
                    start_tick,
                    end_tick,
                    inner,
                }
            } else {
                ReqExpr::Eventually {
                    start_tick,
                    end_tick,
                    inner,
                }
            }
        }
    }
}

fn trace(dice: &mut Dice, ticks: usize) -> SignalTrace {
    let mut trace = SignalTrace::new(ticks);
    // Now and then a signal is missing.
    for name in &NAMES[..3 - usize::from(dice.below(8) == 0)] {
        let samples = (0..ticks)
            .map(|_| Sample {
                value: if dice.below(40) == 0 {
                    f64::NAN
                } else {
                    dice.value()
                },
                change: [0., 0., 0.5, 1.][dice.below(4)],
            })
            .collect();
        assert!(trace.insert_samples(*name, samples));
    }
    trace
}

#[test]
fn judging_during_a_run_gives_the_answer_of_the_definitions() {
    let mut dice = Dice(22);
    let mut seen = BTreeMap::new();
    let (mut early, mut decided) = (0, 0);
    for case in 0..10_000 {
        let formula = formula(&mut dice, 3);
        let ticks = 1 + dice.below(24);
        let trace = trace(&mut dice, ticks);
        let defined = eval_expr(&formula, &trace, 0);
        let mut monitor = Monitor::new(&formula).unwrap();
        let names = monitor.signals().to_vec();
        let mut settled = None;
        for tick in 0..ticks {
            let samples: Vec<_> = names.iter().map(|n| trace.sample(n, tick)).collect();
            monitor.step(&samples);
            if settled.is_none() && monitor.settled().is_some() {
                settled = monitor.settled();
                early += usize::from(tick + 1 < ticks);
            }
        }
        let online: EvalOutcome = monitor.finish();
        assert_eq!(online, defined, "case {case}: {formula:?}\n{trace:?}");
        if let Some(truth) = settled {
            assert_eq!(truth, defined.truth, "case {case}, early: {formula:?}");
            decided += 1;
        }
        *seen.entry(format!("{:?}", defined.truth)).or_insert(0) += 1;
    }
    // The cases are worth something only if every answer is common, and the early stop as well.
    assert!(
        seen.len() == 3 && seen.values().all(|n| *n > 1000),
        "{seen:?}"
    );
    assert!(early > 1000 && decided > 3000, "{early} {decided}");
}

/// Everything that a run reports, at rest at the start, with some values changed.
fn reading(values: &[(&str, f64)]) -> Reading {
    let mut all: Reading = [None; SIGNALS.len()];
    for (i, signal) in SIGNALS.iter().enumerate() {
        if signal.needs.is_none() && signal.from.is_none() {
            all[i] = Some(Sample {
                value: 0.,
                change: 0.,
            });
        }
    }
    for (name, value) in values {
        all[find(name).unwrap()] = Some(Sample {
            value: *value,
            change: 0.,
        });
    }
    all
}

/// Judges a trace that a function of the step gives, up to the end that the judge sees.
fn judge(spec: &TaskSpec, at: impl Fn(u64) -> Reading) -> Judged {
    powered(spec, Supply::Unknown("cards"), at)
}

/// The same for a robot of which this is known.
fn powered(spec: &TaskSpec, supply: Supply, at: impl Fn(u64) -> Reading) -> Judged {
    let mut judge = Judge::new(spec, STEP).unwrap();
    for step in 0..=judge.horizon() {
        if judge.see(&at(step)).is_some() {
            break;
        }
    }
    judge.supplied(supply).judged()
}

fn row<'a>(judged: &'a Judged, name: &str) -> &'a frob_spec::judge::Row {
    judged.rows.iter().find(|r| r.name == name).unwrap()
}

/// Half a metre a second to a goal, a millimetre a step.
fn drive(goal_m: f64, step: u64, more: &[(&str, f64)]) -> Reading {
    let gone = step as f64 / 1000.;
    let mut values = vec![
        ("time", step as f64 / 500.),
        ("way.gone", gone),
        ("goal.distance", goal_m - gone),
        ("body.speed", 0.5),
    ];
    values.extend_from_slice(more);
    reading(&values)
}

#[test]
fn every_template_tells_a_good_run_from_a_bad_one() {
    let deg = |a: f64| a.to_radians();
    let template = |name: &str| template::find(name).unwrap().with(&[]).unwrap();
    use ThreeValued::{Satisfied, Unknown, Violated};

    // Over the lip at step 2,000, tilted most at step 1,200.
    let lip = template("cross-lip");
    let tilt = |most: f64| move |s: u64| if s == 1200 { deg(most) } else { deg(1.) };
    let good = judge(&lip, |s| drive(2., s, &[("body.tilt", tilt(20.)(s))]));
    assert_eq!(
        (good.truth, good.end, good.steps),
        (Satisfied, Some(End::Goal), 2000)
    );
    let upright = row(&good, "upright");
    let (step, distance) = upright.decided.unwrap();
    assert_eq!(step, 1200);
    assert!((distance - deg(10.)).abs() < 1e-12);
    assert!((upright.margin.unwrap() - 1.).abs() < 1e-12);
    assert_eq!(row(&good, "over").decided, Some((2000, 0.)));
    let bad = judge(&lip, |s| drive(2., s, &[("body.tilt", tilt(31.)(s))]));
    assert_eq!((bad.truth, bad.end), (Violated, Some(End::Failed)));
    assert_eq!(bad.steps, 1200);
    assert_eq!(row(&bad, "upright").decided.unwrap().0, 1200);
    assert_eq!(row(&bad, "over").truth, Unknown);
    // A robot that stops before the lip fails at the horizon, by the place where it came nearest.
    let stuck = judge(&lip, |s| drive(2., s.min(700), &[]));
    assert_eq!((stuck.truth, stuck.end), (Violated, Some(End::Failed)));
    assert_eq!(stuck.steps, 5000);
    let over = row(&stuck, "over");
    assert_eq!(over.decided.unwrap().0, 700);
    assert!((over.margin.unwrap() + 13.).abs() < 1e-9);

    let path = template("follow-path");
    let goal = path.way(3.).unwrap().length_m();
    let beside = |most: f64| {
        move |s: u64| {
            let error = if s == 900 { most } else { 0.01 };
            drive(goal, s, &[("way.error", error)])
        }
    };
    let good = judge(&path, beside(0.08));
    assert_eq!((good.truth, good.end), (Satisfied, Some(End::Goal)));
    // 50 mm before the end of 1.5 m and then 1.5 m by 0.75 m.
    assert_eq!(good.steps, 3128);
    assert_eq!(row(&good, "near").decided.unwrap().0, 900);
    let bad = judge(&path, beside(0.11));
    assert_eq!((bad.truth, bad.steps), (Violated, 900));

    let stairs = template("climb-stairs");
    let good = judge(&stairs, |s| drive(4., s, &[("body.tilt", deg(31.))]));
    assert_eq!((good.truth, good.steps), (Satisfied, 4000));
    let bad = judge(&stairs, |s| {
        let tilt = if s >= 2500 { deg(80.) } else { deg(31.) };
        drive(4., s, &[("body.tilt", tilt)])
    });
    assert_eq!((bad.truth, bad.steps), (Violated, 2500));

    let payload = template("carry-payload");
    assert_eq!(payload.world.si("payload"), Some(2.));
    let good = judge(&payload, |s| drive(4., s, &[("body.tilt", tilt(4.)(s))]));
    assert_eq!((good.truth, good.steps), (Satisfied, 4000));
    let bad = judge(&payload, |s| drive(4., s, &[("body.tilt", tilt(6.)(s))]));
    assert_eq!((bad.truth, bad.steps), (Violated, 1200));

    // It creeps: 1 mm in 1,000 steps is not much, 5 mm is too much after 4,001.
    let slope = template("stand-on-slope");
    assert_eq!(slope.world.start.place, Place::Segment(0));
    let creep = |mm: f64| move |s: u64| reading(&[("body.moved", s as f64 * mm / 1e6)]);
    let good = judge(&slope, creep(1.));
    assert_eq!(
        (good.truth, good.end, good.steps),
        (Satisfied, Some(End::Horizon), 5000)
    );
    assert_eq!(row(&good, "still").decided.unwrap().0, 5000);
    let bad = judge(&slope, creep(5.));
    assert_eq!((bad.truth, bad.steps), (Violated, 4001));

    // This robot has no cards: the answer says so, and is not "true".
    let charge = template("return-with-charge");
    let there_and_back = |s: u64| drive(6., s, &[]);
    let good = judge(&charge, there_and_back);
    assert_eq!((good.truth, good.end), (Unknown, Some(End::Goal)));
    assert!(matches!(row(&good, "charge").basis, Basis::NotJudged(_)));
    assert!(matches!(
        row(&good, "job.energy").basis,
        Basis::NotJudged(_)
    ));
    // 0.5 m/s for an hour are 1,800 m, 0.8 more than the kilometre again.
    let time = row(&good, "job.time");
    assert_eq!((time.basis, time.truth), (Basis::Extrapolated, Satisfied));
    assert!((time.margin.unwrap() - 0.8).abs() < 1e-9);
    // At half of that speed the hour is too short.
    let slow = judge(&charge, |s| drive(6., s / 2, &[("time", s as f64 / 500.)]));
    assert_eq!(row(&slow, "job.time").truth, Violated);
    assert_eq!(slow.truth, Violated);
}

/// 5.9 m in 11.8 s, for home is a circle of 100 mm. A kilometre in an hour: 2,000 s on the way and 1,600 s of rest.
#[test]
fn a_battery_has_to_last_for_the_whole_job() {
    use ThreeValued::{Satisfied, Unknown, Violated};
    let errand = template::find("return-with-charge")
        .unwrap()
        .with(&[])
        .unwrap();
    let left = |end: f64| {
        move |s: u64| {
            let share = 1. - (1. - end) * s as f64 / 12_000.;
            drive(6., s, &[("battery.charge", share)])
        }
    };
    let idle_j = errand.world.si("idle_power").unwrap_or(0.) * 3600.;
    let weight_n = 100.;
    let rolled_j = errand.world.si("rolling_loss").unwrap_or(0.) * weight_n * 1000.;
    let supply = |usable_j: f64, standing_w| Supply::Known {
        drawn_j: 590.,
        usable_j,
        weight_n,
        standing_w,
    };
    // 100 J per metre, and 5 W while it stands.
    let need_j = 100. * 1000. + 5. * 1600. + idle_j + rolled_j;
    let enough = powered(&errand, supply(1.25 * need_j, Some(5.)), left(0.9));
    let energy = row(&enough, "job.energy");
    assert_eq!(
        (energy.basis, energy.truth),
        (Basis::Extrapolated, Satisfied)
    );
    assert!((energy.margin.unwrap() - 0.2).abs() < 1e-6, "{energy:?}");
    assert_eq!(row(&enough, "charge").basis, Basis::Run);
    assert_eq!((enough.truth, enough.steps), (Satisfied, 5900));

    let short = powered(&errand, supply(0.99 * need_j, Some(5.)), left(0.9));
    assert_eq!(row(&short, "job.energy").truth, Violated);
    assert_eq!(short.truth, Violated);
    // The rest costs something, and nobody knows what.
    let open = powered(&errand, supply(1.25 * need_j, None), left(0.9));
    assert_eq!(row(&open, "job.energy").truth, Unknown);
    assert_eq!(open.truth, Unknown);

    // An account that does not add up takes the word of everything that rests on it, and of nothing else.
    let why = "an account that adds up";
    let doubtful = powered(&errand, Supply::Doubtful(why), left(0.9));
    for name in ["charge", "job.energy"] {
        let row = row(&doubtful, name);
        assert_eq!(
            (row.basis, row.truth),
            (Basis::NotJudged(why), Unknown),
            "{name}"
        );
    }
    assert_eq!(row(&doubtful, "job.time").truth, Satisfied);
    assert_eq!(doubtful.truth, Unknown);
}

/// It is at the end of 6 m after 12 s and stands there for as long again: 600 J on the way, and the hour is judged by that.
#[test]
fn a_robot_that_waits_at_its_goal_is_no_slower_for_it() {
    let errand = template::find("return-with-charge").unwrap();
    let errand = errand.with(&[]).unwrap();
    let staying = TaskSpec {
        ends: Ends::AtTheHorizon,
        ..errand.clone()
    };
    let run = |spec: &TaskSpec| {
        let mut judge = Judge::new(spec, STEP).unwrap();
        for step in 0..=judge.horizon() {
            let more = [("battery.charge", 0.9)];
            if judge.see(&drive(6., step.min(6000), &more)).is_some() {
                break;
            }
        }
        let arrived = judge.arrived();
        let supply = Supply::Known {
            drawn_j: 600.,
            usable_j: 1e6,
            weight_n: 100.,
            standing_w: Some(5.),
        };
        (arrived, judge.supplied(supply).judged())
    };
    let (arrived, judged) = run(&staying);
    assert_eq!((arrived, judged.end), (Some(6000), Some(End::Horizon)));
    assert!(judged.steps >= 12_000, "{}", judged.steps);
    // Half a metre a second for an hour are 0.8 more than the kilometre again.
    let time = row(&judged, "job.time").margin.unwrap();
    assert!((time - 0.8).abs() < 1e-9, "{time}");
    // 100 J per metre, and 1,600 s of rest.
    let idle = errand.world.si("idle_power").unwrap_or(0.) * 3600.;
    let rolled = errand.world.si("rolling_loss").unwrap_or(0.) * 100. * 1000.;
    let need = 100. * 1000. + 5. * 1600. + idle + rolled;
    let energy = row(&judged, "job.energy").margin.unwrap();
    assert!((energy - (1. - need / 1e6)).abs() < 1e-9, "{energy}");

    // The mission itself is over 100 mm before the end of the path, and a job without a distance has no arrival.
    assert_eq!(run(&errand).0, None);
    let shift = Judge::new(
        &read("\"family\": \"flat\", \"duration\": \"1h\"", "").unwrap(),
        STEP,
    );
    let mut shift = shift.unwrap();
    shift.see(&drive(0., 0, &[]));
    assert_eq!(shift.arrived(), None);
}

#[test]
fn a_mission_says_how_warm_and_how_full_its_robot_starts() {
    let read = |start: &str, duration: &str| {
        let text = format!(
            r#"{{"schema":"frob.task/1","execution_authorized":false,"hardware_safety_signoff":false,
            "sim_to_real_certified":false,"name":"m","clock_num_hz":50,"horizon_ticks":50,
            "world":{{"family":"flat"{duration},"start":{{{start}}}}},
            "requirements":[{{"name":"soon","channel":"time","operator":"always","comparator":"<=",
            "threshold":"2s","scale":"1s"}}]}}"#
        );
        TaskSpec::read(text.as_bytes())
    };
    let long = r#","duration":"2h""#;
    let usual = |duration| read("", duration).unwrap().world.winding();
    assert_eq!((usual(""), usual(long)), (Winding::Cold, Winding::Steady));
    for (text, winding) in [
        ("cold", Winding::Cold),
        ("steady", Winding::Steady),
        ("80degC", Winding::Soaked(80.)),
    ] {
        let start = format!(r#""charge":"40%","winding":"{text}""#);
        let spec = read(&start, long).unwrap();
        assert_eq!(
            (spec.world.start.charge, spec.world.winding()),
            (0.4, winding)
        );
        let again = TaskSpec::read(&spec.canonical_bytes().unwrap()).unwrap();
        assert_eq!(again.world.start, spec.world.start, "{text}");
        assert_ne!(again.run_id(), read("", long).unwrap().run_id());
    }
    for (start, field, says) in [
        (r#""charge":"140%""#, "world.start.charge", "from 0 to 1"),
        (
            r#""winding":"warm""#,
            "world.start.winding",
            "cold, steady, or",
        ),
        (r#""winding":"80""#, "world.start.winding", "degC"),
        (r#""charg":"40%""#, "world.start.charg", "charge"),
    ] {
        let fault = read(start, "").expect_err(start);
        assert_eq!(fault.field, field);
        assert!(fault.required.contains(says), "{start}: {}", fault.required);
    }
}

#[test]
fn an_unknown_is_not_a_pass() {
    // Between two ticks the tilt may have gone over the bound that it kept by a tenth of a degree.
    let lip = template::find("cross-lip").unwrap().with(&[]).unwrap();
    let tilt = find("body.tilt").unwrap();
    let at = |change: f64| {
        move |s: u64| {
            let mut all = drive(2., s, &[]);
            all[tilt] = Some(Sample {
                value: 29.9_f64.to_radians(),
                change: change.to_radians(),
            });
            all
        }
    };
    let sure = judge(&lip, at(0.05));
    assert_eq!(sure.truth, ThreeValued::Satisfied);
    let open = judge(&lip, at(0.2));
    assert_eq!(row(&open, "upright").truth, ThreeValued::Unknown);
    // One tick behind the lip is proof, however little it is.
    assert_eq!(row(&open, "over").truth, ThreeValued::Satisfied);
    assert!(
        open.truth == ThreeValued::Unknown,
        "RC2-22 an unknown requirement counts as met"
    );
}

#[test]
fn the_doubt_between_two_ticks_is_on_the_side_that_proves_nothing() {
    let atom = |bound: f64| {
        Box::new(ReqExpr::Atom {
            signal: "a".into(),
            op: CompareOp::Le,
            bound,
            scale: 2.,
        })
    };
    let judged = |formula: &ReqExpr| {
        let mut trace = SignalTrace::new(2);
        let sample = |value| Sample { value, change: 0.5 };
        assert!(trace.insert_samples("a", vec![sample(1.), sample(1.25)]));
        eval_expr(formula, &trace, 0).truth
    };
    let (start_tick, end_tick) = (0, 1);
    for (bound, always, eventually) in [
        // It holds by 0.5 at least, which is as much as it may change.
        (1.75, ThreeValued::Satisfied, ThreeValued::Satisfied),
        (1.5, ThreeValued::Unknown, ThreeValued::Satisfied),
        (1.25, ThreeValued::Unknown, ThreeValued::Satisfied),
        (1., ThreeValued::Violated, ThreeValued::Satisfied),
        (0.75, ThreeValued::Violated, ThreeValued::Unknown),
        (0.5, ThreeValued::Violated, ThreeValued::Violated),
    ] {
        let inner = atom(bound);
        let all = ReqExpr::Always {
            start_tick,
            end_tick,
            inner: inner.clone(),
        };
        let once = ReqExpr::Eventually {
            start_tick,
            end_tick,
            inner,
        };
        assert_eq!(
            (judged(&all), judged(&once)),
            (always, eventually),
            "{bound}"
        );
    }
}

#[test]
fn the_scale_picks_the_atom_that_decides() {
    // 20 mm of 50 mm are left of the clearance, and 3 of 10 degrees of the temperature.
    let formula = ReqExpr::And(vec![
        ReqExpr::Atom {
            signal: "clearance".into(),
            op: CompareOp::Ge,
            bound: 0.1,
            scale: 0.05,
        },
        ReqExpr::Atom {
            signal: "temperature".into(),
            op: CompareOp::Le,
            bound: 120.,
            scale: 10.,
        },
    ]);
    let mut trace = SignalTrace::new(1);
    assert!(trace.insert_signal("clearance", vec![0.12]));
    assert!(trace.insert_signal("temperature", vec![117.]));
    let outcome = eval_expr(&formula, &trace, 0);
    let decider = outcome.decider.unwrap();
    assert!(
        decider.atom == 1,
        "RC2-22 the wrong requirement decides without the scales"
    );
    assert_eq!((decider.distance, outcome.margin), (3., Some(0.3)));
}

#[test]
fn a_requirement_means_what_its_operator_says() {
    let lip = template::find("cross-lip").unwrap().with(&[]).unwrap();
    let mut dice = Dice(7);
    for _ in 0..200 {
        let values: Vec<f64> = (0..=5000).map(|_| dice.value()).collect();
        for r in &lip.requirements {
            let shifted: Vec<f64> = values.iter().map(|v| v * r.scale + r.bound).collect();
            let holds = |v: &f64| *v <= r.bound;
            let truth = match r.operator {
                Operator::Always => shifted.iter().all(holds),
                Operator::Eventually => shifted.iter().any(holds),
            };
            let mut trace = SignalTrace::new(shifted.len());
            assert!(trace.insert_signal(r.signal().name, shifted));
            let outcome = eval_expr(&r.formula(10), &trace, 0);
            assert!(
                (outcome.truth == ThreeValued::Satisfied) == truth,
                "RC2-22 always and eventually are swapped"
            );
        }
    }
}

#[test]
fn a_stricter_bound_never_raises_a_margin_and_a_later_fault_is_found_later() {
    let at = |shift: u64| {
        move |s: u64| {
            drive(
                4.,
                s,
                &[("body.tilt", f64::from(u8::from(s >= 300 + shift)))],
            )
        }
    };
    let mission = |bound: &str| {
        let lip = template::find("cross-lip").unwrap().with(&[]).unwrap();
        let text = String::from_utf8(lip.canonical_bytes().unwrap()).unwrap();
        let old = format!("\"threshold\":\"{}rad\"", 30_f64.to_radians());
        assert!(text.contains(&old), "{text}");
        let text = text.replace(&old, &format!("\"threshold\":\"{bound}\""));
        TaskSpec::read(text.as_bytes()).unwrap()
    };
    let mut last = f64::INFINITY;
    for bound in ["70deg", "60deg", "50deg", "40deg", "10deg"] {
        let margin = row(&judge(&mission(bound), at(0)), "upright")
            .margin
            .unwrap();
        assert!(margin < last, "{bound}: {margin} {last}");
        last = margin;
    }
    for shift in [0, 1, 250] {
        let judged = judge(&mission("30deg"), at(shift));
        assert_eq!(row(&judged, "upright").decided.unwrap().0, 300 + shift);
    }
}

#[test]
fn a_long_run_is_judged_in_the_memory_of_a_short_one() {
    let mut most = Vec::new();
    for horizon in ["500", "50000"] {
        let lip = template::find("cross-lip").unwrap().with(&[]).unwrap();
        let text = String::from_utf8(lip.canonical_bytes().unwrap()).unwrap();
        let text = text
            .replace(
                "\"horizon_ticks\":500",
                &format!("\"horizon_ticks\":{horizon}"),
            )
            .replace(
                "\"window_ticks\":500",
                &format!("\"window_ticks\":{horizon}"),
            );
        let mut judge = Judge::new(&TaskSpec::read(text.as_bytes()).unwrap(), STEP).unwrap();
        let (mut dice, mut held) = (Dice(1), 0);
        while judge
            .see(&reading(&[
                ("goal.distance", 3. + dice.value()),
                ("body.tilt", 0.05 * dice.value() + 0.1),
            ]))
            .is_none()
        {
            held = held.max(judge.held());
        }
        assert_eq!(
            judge.clone().judged().steps,
            horizon.parse::<u64>().unwrap() * 10
        );
        most.push(held);
    }
    assert_eq!(most, [2, 2], "10 s and 1,000 s");
}

/// The file of a mission with this world and these further members.
fn file(world: &str, more: &str) -> String {
    format!(
        r#"{{"schema": "frob.task/1", "execution_authorized": false, "hardware_safety_signoff": false,
"sim_to_real_certified": false, "name": "m", "clock_num_hz": 50, "horizon_ticks": 500,
"requirements": [{{"name": "upright", "channel": "body.tilt", "comparator": "<=", "threshold": "30deg", "scale": "10deg"}}],
"world": {{{world}}}{more}}}"#
    )
}

fn read(world: &str, more: &str) -> Result<TaskSpec, frob_spec::task::TaskError> {
    TaskSpec::read(file(world, more).as_bytes())
}

const FULL: &str = r#""family": "course",
"segments": [{"family": "stairs", "rise": "170mm"}, {"family": "lip"}, {"family": "slope", "slope": "8deg"}],
"lip": "14mm", "slope": "5deg", "friction": "0.8", "payload": "2kg", "speed": "0.5 m/s",
"distance": "900m", "duration": "2h", "acceleration": "1m/s2", "idle_power": "5W", "rolling_loss": "0.01",
"start": {"gap": "10cm", "moving": true, "heading": "-5deg", "turn": false, "back_up": false, "spin": false, "roll_on": false},
"path": [["0m", "0m"], ["4m", "1m"]],
"push": {"impulse": "10N s", "direction": "90deg", "time": "3s"}"#;
const RANGES: &str = r#", "randomization": {
"1.rise": {"range": ["150mm", "190mm"]},
"lip": {"range": ["5mm", "20mm"], "distribution": "log-uniform", "stream": "edges"},
"3.slope": {"range": ["6deg", "9deg"]},
"friction": {"range": ["0.6", "1"]},
"payload": {"range": ["0kg", "4kg"]},
"mass_scale": [0.95, 1.05]},
"study": {"target_rate": "90%", "error_level": "0.05", "worlds": 256},
"robot_family": ["cart", "legged"], "ends": "horizon""#;

#[test]
fn a_file_says_the_same_after_it_is_written_again() {
    let spec = read(FULL, RANGES).unwrap();
    assert_eq!(spec.world.si("payload"), Some(2.));
    assert_eq!(spec.world.si("1.rise"), Some(0.17));
    assert_eq!(spec.world.si("2.height"), None);
    assert_eq!(spec.world.start.place, Place::Gap(0.1));
    assert!(!spec.world.start.may_turn && spec.world.start.moving);
    assert_eq!(spec.world.push.unwrap().impulse_n_s, 10.);
    assert_eq!(spec.study.worlds, Some(256));
    assert_eq!(spec.robot_family, ["cart", "legged"]);
    let bytes = spec.canonical_bytes().unwrap();
    let again = TaskSpec::read(&bytes).unwrap();
    assert_eq!(again.canonical_bytes().unwrap(), bytes);
    assert_eq!(again.task_id().unwrap(), spec.task_id().unwrap());
    // Other spellings of the same numbers are the same mission.
    let respelled = FULL
        .replace("\"14mm\"", "\"1.4cm\"")
        .replace("\"900m\"", "\"0.9 km\"");
    assert_eq!(
        read(&respelled, RANGES).unwrap().task_id().unwrap(),
        spec.task_id().unwrap()
    );
    for t in TEMPLATES {
        let spec = t.with(&[]).unwrap();
        let bytes = spec.canonical_bytes().unwrap();
        let again = TaskSpec::read(&bytes).unwrap();
        assert_eq!(again.canonical_bytes().unwrap(), bytes, "{}", t.name);
    }
}

#[test]
fn a_name_and_a_study_change_no_run() {
    let id = |world: &str, more: &str| read(world, more).unwrap().run_id().unwrap();
    let old = id(FULL, RANGES);
    assert_eq!(id(FULL, &RANGES.replace("90%", "95%")), old);
    assert_eq!(id(FULL, &RANGES.replace("256", "64")), old);
    let task = |more: &str| read(FULL, more).unwrap().task_id().unwrap();
    assert_ne!(task(&RANGES.replace("90%", "95%")), task(RANGES));
    for (from, to) in [
        ("\"14mm\"", "\"15mm\""),
        ("\"2kg\"", "\"3kg\""),
        ("\"turn\": false", "\"turn\": true"),
        ("\"10N s\"", "\"11N s\""),
        ("[\"4m\", \"1m\"]", "[\"4m\", \"1.1m\"]"),
    ] {
        assert!(FULL.contains(from), "{from}");
        assert_ne!(id(&FULL.replace(from, to), RANGES), old, "{to}");
    }
    assert_ne!(id(FULL, &RANGES.replace("\"0.6\"", "\"0.5\"")), old);
}

#[test]
fn every_wrong_value_is_refused_by_name() {
    let lip = r#""family": "lip", "height": "14mm""#;
    let world = |old: &str, new: &str| read(&lip.replace(old, new), "").unwrap_err();
    let more = |text: &str| read(lip, text).unwrap_err();
    let range = |text: &str| more(&format!(", \"randomization\": {{{text}}}"));
    let changed = |old: &str, new: &str| {
        let text = file(lip, "");
        assert!(text.contains(old), "{old}");
        TaskSpec::read(text.replace(old, new).as_bytes()).unwrap_err()
    };
    let start = |text: &str| world("\"14mm\"", &format!("\"14mm\", \"start\": {{{text}}}"));
    for (error, field, observed, required) in [
        (
            world("\"14mm\"", "\"14kg\""),
            "world.height",
            "14kg",
            "the unit mm",
        ),
        (
            world("\"14mm\"", "\"0.6m\""),
            "world.height",
            "0.6m",
            "500mm",
        ),
        (
            world("height", "hieght"),
            "world.hieght",
            "unknown",
            "height",
        ),
        (world("\"lip\"", "\"lap\""), "world.family", "lap", "lip"),
        (
            world("\"14mm\"", "\"14mm\", \"lip\": \"15mm\""),
            "world.lip",
            "stated twice",
            "height",
        ),
        (
            world("\"14mm\"", "\"14mm\", \"payload\": \"2m\""),
            "world.payload",
            "2m",
            "kg",
        ),
        (
            world("\"14mm\"", "\"1.5mm\""),
            "world.edge_radius",
            "2mm",
            "height",
        ),
        (
            world("\"14mm\"", "\"14mm\", \"path\": [[\"0m\", \"0m\"]]"),
            "world.path",
            "fewer than two points",
            "pair",
        ),
        (
            world("\"14mm\"", "\"14mm\", \"push\": {\"impulse\": \"3N s\"}"),
            "world.push.direction",
            "missing",
            "all three",
        ),
        (
            world(
                "\"14mm\"",
                "\"14mm\", \"distance\": \"1km\", \"duration\": \"1h\"",
            ),
            "world.speed",
            "missing",
            "m/s",
        ),
        (
            world(
                "\"14mm\"",
                "\"14mm\", \"distance\": \"3.6km\", \"duration\": \"1h\", \"speed\": \"1m/s\"",
            ),
            "world.speed",
            "1m/s",
            "more than 1m/s",
        ),
        (
            world("\"14mm\"", "\"14mm\", \"distance\": \"0m\""),
            "world.distance",
            "0",
            "more than 0",
        ),
        (
            world("\"14mm\"", "\"14mm\", \"duration\": \"0s\""),
            "world.duration",
            "0",
            "more than 0",
        ),
        (
            start("\"gap\": \"-1m\""),
            "world.start.gap",
            "-1m",
            "from 0",
        ),
        (
            start("\"segment\": 2"),
            "world.start.segment",
            "no such segment",
            "1 to 1",
        ),
        (
            start("\"segment\": 1"),
            "world.start.segment",
            "lip",
            "a slope",
        ),
        (
            read("\"family\": \"flat\", \"start\": {\"gap\": \"0m\"}", "").unwrap_err(),
            "world.start.gap",
            "a flat floor",
            "an obstacle",
        ),
        (
            start("\"trun\": true"),
            "world.start.trun",
            "unknown",
            "turn",
        ),
        (
            range("\"height\": {\"range\": [\"15mm\", \"20mm\"]}"),
            "randomization.height",
            "15mm to 20mm",
            "nominal value 14mm",
        ),
        (
            range("\"height\": {\"range\": [\"0mm\", \"14mm\"]}"),
            "randomization.height",
            "0mm",
            "at least 2.001mm",
        ),
        (
            range("\"height\": {\"range\": [\"14mm\", \"0.6m\"]}"),
            "randomization.height",
            "0.6m",
            "at most 500mm",
        ),
        (
            range("\"height\": {\"range\": [\"10kg\", \"14mm\"]}"),
            "randomization.height",
            "10kg",
            "the unit mm",
        ),
        (
            range("\"rise\": {\"range\": [\"1mm\", \"14mm\"]}"),
            "randomization.rise",
            "no such value",
            "`world` states",
        ),
        (
            range("\"height\": {\"range\": [\"10mm\", \"14mm\"], \"distribution\": \"normal\"}"),
            "randomization.height.distribution",
            "normal",
            "log-uniform",
        ),
        (
            range(
                "\"height\": {\"range\": [\"10mm\", \"14mm\"]}, \"mass_scale\": {\"range\": [\"0.9\", \"1.1\"], \"stream\": \"height\"}",
            ),
            "randomization.mass_scale.stream",
            "height",
            "stream of its own",
        ),
        (
            more(", \"study\": {\"target_rate\": \"100%\"}"),
            "study.target_rate",
            "100%",
            "between",
        ),
        (more(", \"signals\": {}"), "signals", "stated", "without it"),
        (more(", \"nmae\": 1"), "nmae", "unknown", "name"),
        (
            changed(
                "\"execution_authorized\": false",
                "\"execution_authorized\": true",
            ),
            "execution_authorized",
            "not false",
            "authorise",
        ),
        (
            changed("body.tilt", "body.titl"),
            "requirements.1.channel",
            "body.titl",
            "body.tilt",
        ),
        (
            changed("\"10deg\"", "\"0deg\""),
            "requirements.1.scale",
            "0rad",
            "more than 0",
        ),
        (
            changed("\"30deg\"", "\"30mm\""),
            "requirements.1.threshold",
            "30mm",
            "deg or rad",
        ),
        (
            changed("\"<=\"", "\"==\""),
            "requirements.1.comparator",
            "==",
            "<=",
        ),
        (
            changed("\"horizon_ticks\": 500", "\"horizon_ticks\": 0"),
            "horizon_ticks",
            "0",
            "from 1",
        ),
    ] {
        assert_eq!(error.field, field, "{error}");
        assert!(error.observed.contains(observed), "{error}");
        assert!(error.required.contains(required), "{error}");
    }
}

#[test]
fn ranges_that_fit_alone_but_not_together_are_refused() {
    // A 14 mm lip may have edges of 6 mm, and one of 5 mm those of 2 mm.
    let world = r#""family": "lip", "height": "14mm", "edge_radius": "2mm""#;
    let ranges = r#", "randomization": {"height": {"range": ["5mm", "14mm"]}, "edge_radius": {"range": ["2mm", "6mm"]}}"#;
    let error = read(world, ranges).unwrap_err();
    assert_eq!(error.field, "randomization");
    assert_eq!(error.observed, "edge_radius=6mm, height=5mm");
}

#[test]
fn draws_are_repeated_lie_in_their_ranges_and_do_not_depend_on_each_other() {
    let spec = read(FULL, RANGES).unwrap();
    let names: Vec<_> = spec.world.ranges.keys().cloned().collect();
    assert_eq!(names.len(), 6);
    let mut seen: BTreeMap<_, Vec<f64>> = BTreeMap::new();
    let mut seeds = Vec::new();
    for world in 0..400 {
        let drawn = spec.world.draw(9, world);
        assert_eq!(drawn, spec.world.draw(9, world));
        for name in &names {
            let range = &spec.world.ranges[name];
            let value = drawn.si(name).unwrap();
            assert!(
                (range.low.si..=range.high.si).contains(&value),
                "{name} {value}"
            );
            seen.entry(name.clone()).or_default().push(value);
        }
        // What has no range keeps its value.
        assert_eq!(drawn.si("speed"), Some(0.5));
        seeds.push(drawn.seed);
        assert_eq!(
            drawn.ground().unwrap().id().unwrap(),
            drawn.ground().unwrap().id().unwrap()
        );
    }
    seeds.sort_unstable();
    seeds.dedup();
    assert_eq!(seeds.len(), 400);
    for (name, mut values) in seen {
        values.sort_by(f64::total_cmp);
        let range = &spec.world.ranges[&name];
        let share = |part: f64| values[(part * 400.) as usize];
        let middle = if name == "lip" {
            (range.low.si * range.high.si).sqrt()
        } else {
            (range.low.si + range.high.si) / 2.
        };
        // Four standard errors of a median of 400 are a tenth of the range.
        let wide = range.high.si - range.low.si;
        assert!((share(0.5) - middle).abs() < 0.1 * wide, "{name}");
        assert!(share(0.02) < range.low.si + 0.1 * wide, "{name}");
        assert!(share(0.98) > range.high.si - 0.1 * wide, "{name}");
    }
    // A range more leaves the other draws alone, and another seed changes them.
    let fewer = RANGES.replace("\"payload\": {\"range\": [\"0kg\", \"4kg\"]},\n", "");
    let other = read(FULL, &fewer).unwrap();
    assert_eq!(other.world.ranges.len(), 5);
    let (a, b) = (spec.world.draw(9, 3), other.world.draw(9, 3));
    assert_eq!(b.si("payload"), Some(2.));
    for name in names.iter().filter(|n| *n != "payload") {
        assert_eq!(a.si(name), b.si(name), "{name}");
    }
    assert_ne!(a.si("friction"), spec.world.draw(10, 3).si("friction"));
}

#[test]
fn a_span_holds_every_value_that_a_world_can_have() {
    let world = |world: &str, ranges: &str| {
        let more = format!(",\"randomization\":{{{ranges}}}");
        read(world, &more).unwrap().world
    };
    let of = |low, high, source| Span { low, high, source };
    let course = world(
        r#""family":"course","slope":"5deg","friction":"0.6","segments":[{"family":"slope"},{"family":"stairs","rise":"150mm"},
            {"family":"slope","slope":"8deg"},{"family":"lip"}]"#,
        r#""2.rise":{"range":["140mm","160mm"]},"slope":{"range":["4deg","6deg"]}"#,
    );
    // The first slope has the general value and its range, the second one its own.
    let [first, second] = course.along(Family::Slope, "slope")[..] else {
        panic!("two slopes");
    };
    assert_eq!(
        (first.source, second.source),
        (Source::Range, Source::Stated)
    );
    let near = |si: f64, degrees: f64| (si - degrees.to_radians()).abs() < 1e-12;
    assert!(near(first.low, 4.) && near(first.high, 6.) && near(second.high, 8.));
    let rise = course.along(Family::Stairs, "rise");
    assert_eq!(rise, [of(0.14, 0.16, Source::Range)]);
    // What nobody states is what the generator takes.
    let spread = course.along(Family::Stairs, "rise_spread");
    assert_eq!(spread, [of(0.003, 0.003, Source::Generator)]);
    let lip = course.along(Family::Lip, "height");
    assert_eq!(lip, [of(0.02, 0.02, Source::Generator)]);
    assert_eq!(course.friction(), Some(of(0.6, 0.6, Source::Stated)));
    assert_eq!(course.along(Family::Rubble, "height"), []);

    // A general value counts although no stretch is made with it, and once where it is the parameter itself.
    let lip = world(r#""family":"lip","lip":"10mm","slope":"2deg""#, "");
    assert_eq!(lip.along(Family::Slope, "slope").len(), 1);
    assert_eq!(
        lip.along(Family::Lip, "height"),
        [of(0.01, 0.01, Source::Stated)]
    );
    assert_eq!(lip.friction(), Some(of(0.8, 0.8, Source::Generator)));
    // Without a kind of ground only what is stated counts, both names of it.
    let any = br#"{"schema":"frob.task/1","execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":false,
        "world":{"slope":"3deg","lip":"5mm","height":"9mm"}}"#;
    let any = read_world(any).unwrap();
    assert_eq!(any.along(Family::Slope, "slope").len(), 1);
    assert_eq!(any.along(Family::Lip, "height").len(), 2);
    assert_eq!(any.along(Family::Stairs, "rise"), []);
    assert_eq!(any.friction(), None);

    // Every world that is drawn lies in the spans.
    let (slope, rise) = (first, rise[0]);
    for w in 0..200 {
        let drawn = course.draw(7, w);
        for (name, span) in [("slope", slope), ("2.rise", rise)] {
            let si = drawn.si(name).unwrap();
            assert!((span.low..=span.high).contains(&si), "{name} {si}");
        }
    }
}

#[test]
fn a_general_value_holds_for_every_segment_that_states_none() {
    let spec = read(FULL, "").unwrap();
    let ground = spec.world.nominal().ground().unwrap();
    let height = |family: &str| {
        let all = ground.difficulties().iter();
        let of: Vec<_> = all.filter(|d| d.family.name() == family).collect();
        assert_eq!(of.len(), 1, "{family}");
        of[0].value
    };
    let (lip, slope) = (height("lip"), height("slope"));
    let same = read(
        &FULL
            .replace(
                "{\"family\": \"lip\"}",
                "{\"family\": \"lip\", \"height\": \"14mm\"}",
            )
            .replace("\"lip\": \"14mm\",", ""),
        "",
    )
    .unwrap();
    let stated = same.world.nominal().ground().unwrap();
    assert_eq!(stated.shapes_digest(), ground.shapes_digest());
    // The slope of 8 degrees stated for its segment wins over the general one of 5.
    let steeper = read(
        &FULL.replace("\"slope\": \"5deg\"", "\"slope\": \"20deg\""),
        "",
    )
    .unwrap();
    let steeper = steeper.world.nominal().ground().unwrap();
    assert_eq!(steeper.shapes_digest(), ground.shapes_digest());
    assert!(lip > 0. && slope > 0.);
}

#[test]
fn only_a_mission_that_asks_for_a_way_sends_the_robot_on_one() {
    for t in TEMPLATES {
        let goes = t.with(&[]).unwrap().goes();
        assert_eq!(goes, t.name != "stand-on-slope", "{}", t.name);
    }
    let asks = |channel: &str, comparator: &str, unit: &str| {
        file("\"family\": \"flat\"", "")
            .replace("body.tilt", channel)
            .replace("<=", comparator)
            .replace("deg", unit)
    };
    for (channel, comparator, unit, goes) in [
        ("body.moved", ">=", "m", true),
        ("body.moved", "<=", "m", false),
        ("way.error", "<=", "m", true),
        ("contact.slip", "<=", "m/s", false),
    ] {
        let spec = TaskSpec::read(asks(channel, comparator, unit).as_bytes()).unwrap();
        assert_eq!(spec.goes(), goes, "{channel} {comparator}");
    }
    assert!(
        read("\"family\": \"flat\", \"speed\": \"1m/s\"", "")
            .unwrap()
            .goes()
    );
}

#[test]
fn a_run_that_breaks_a_rule_of_the_start_fails_at_that_step() {
    let mission = |rule: &str| {
        let world = format!(r#""family": "flat", "start": {{{rule}}}"#);
        read(&world, "").unwrap()
    };
    let gone = |s: u64| if s <= 1024 { s } else { 2048 - s.min(2048) };
    let back = |s: u64| reading(&[("way.gone", gone(s) as f64 / 1024.)]);
    let judged = judge(&mission("\"back_up\": false"), back);
    assert_eq!(judged.end, Some(End::StartRule("back_up")));
    assert_eq!(judged.truth, ThreeValued::Violated);
    // A 1024th of a metre a step, which adds up without rounding: 51 of them are allowed, the 52nd is too much.
    assert_eq!(judged.steps, 1024 + (BACKED_UP_M * 1024.) as u64 + 1);
    assert_eq!(judge(&mission(""), back).truth, ThreeValued::Satisfied);

    let turn = |s: u64| reading(&[("body.turn", s as f64 * 1e-4)]);
    let judged = judge(&mission("\"turn\": false"), turn);
    // A tenth of a milliradian a step up to 10 degrees, which are 174.5 mrad.
    assert_eq!(
        (judged.end, judged.steps),
        (Some(End::StartRule("turn")), 1746)
    );
    assert_eq!(judge(&mission(""), turn).end, Some(End::Horizon));

    // The wheels spin for 40 steps, and later for good.
    let spin = |s: u64| {
        let slip = if (100..140).contains(&s) || s >= 500 {
            0.3
        } else {
            0.
        };
        reading(&[("contact.slip", slip), ("body.speed", 0.01)])
    };
    let judged = judge(&mission("\"spin\": false"), spin);
    assert_eq!(
        (judged.end, judged.steps),
        (Some(End::StartRule("spin")), 549)
    );
    // A robot that slides as fast as it moves does not spin.
    let slide = |_: u64| reading(&[("contact.slip", 0.3), ("body.speed", 0.3)]);
    assert_eq!(
        judge(&mission("\"spin\": false"), slide).end,
        Some(End::Horizon)
    );

    let error = Judge::new(&mission("\"roll_on\": false"), STEP).unwrap_err();
    assert_eq!(error.field, "world.start.roll_on");
}

#[test]
fn a_clock_must_fit_the_steps_of_the_engine() {
    let spec = read("\"family\": \"flat\"", "").unwrap();
    assert_eq!(Judge::new(&spec, (1, 1000)).unwrap().horizon(), 10_000);
    assert_eq!(Judge::new(&spec, (1, 50)).unwrap().horizon(), 500);
    for step in [(1, 40), (3, 1000), (0, 1)] {
        assert_eq!(
            Judge::new(&spec, step).unwrap_err().field,
            "clock_num_hz",
            "{step:?}"
        );
    }
}

#[test]
fn a_requirement_that_judges_nothing_is_found() {
    let foregone = |channel: &str, comparator: &str, threshold: &str, scale: &str| {
        let text = file("\"family\": \"flat\"", "").replace(
            r#""channel": "body.tilt", "comparator": "<=", "threshold": "30deg", "scale": "10deg""#,
            &format!(
                r#""channel": "{channel}", "comparator": "{comparator}", "threshold": "{threshold}", "scale": "{scale}""#
            ),
        );
        let spec = TaskSpec::read(text.as_bytes()).unwrap();
        assert_eq!(spec.horizon_s(), 10.);
        spec.requirements[0].foregone(spec.horizon_s())
    };
    assert_eq!(foregone("body.tilt", "<=", "180deg", "10deg"), Some(true));
    assert_eq!(foregone("body.tilt", "<=", "30deg", "10deg"), None);
    assert_eq!(foregone("body.tilt", "<", "0deg", "10deg"), Some(false));
    assert_eq!(foregone("time", "<=", "10s", "1s"), Some(true));
    assert_eq!(foregone("time", "<=", "9.9s", "1s"), None);
    assert_eq!(foregone("goal.distance", ">=", "-1km", "1m"), None);
    assert_eq!(foregone("battery.charge", ">", "100%", "10%"), Some(false));
    // Damping comes on top of what a drive may give.
    assert_eq!(foregone("joint.load", "<=", "100%", "10%"), None);
    assert_eq!(foregone("body.speed", ">=", "0m/s", "1m/s"), Some(true));
}

#[test]
fn a_template_takes_other_values_and_refuses_wrong_ones() {
    let lip = template::find("cross-lip").unwrap();
    let spec = lip.with(&[("lip", "20mm"), ("friction", "0.5")]).unwrap();
    assert_eq!(spec.world.si("lip"), Some(0.02));
    assert_eq!(spec.world.si("friction"), Some(0.5));
    let error = |set: &[(&str, &str)]| lip.with(set).unwrap_err().field;
    assert_eq!(error(&[("lip", "20")]), "world.lip");
    assert_eq!(error(&[("lpi", "20mm")]), "world.lpi");
    assert_eq!(error(&[("lip", "20mm"), ("lip", "21mm")]), "world.lip");
    assert_eq!(error(&[("family", "stairs")]), "world.family");
    let unknown = template::find("cross-lap").unwrap_err();
    assert!(unknown.required.contains("cross-lip"), "{unknown}");
}
