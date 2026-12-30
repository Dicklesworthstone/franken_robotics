#![forbid(unsafe_code)]

//! Owned integration tests for `frob-spec` requirement AST & 3-valued Kleene evaluator (`RCB-07D`).

use frob_spec::ast::{AstError, CompareOp, ReqExpr};
use frob_spec::eval::{SignalTrace, ThreeValued, eval_expr};

#[test]
fn requirement_ast_validates_and_evaluates_three_valued_temporal_margins() {
    // Threshold Cart climb requirement: Always[0,4](torque_nm <= 1.2) AND Eventually[0,4](lip_cleared >= 1.0)
    let expr = ReqExpr::And(vec![
        ReqExpr::Always {
            start_tick: 0,
            end_tick: 4,
            inner: Box::new(ReqExpr::Atom {
                signal: "torque_nm".to_owned(),
                op: CompareOp::Le,
                bound: 1.2,
                scale: 1.0,
            }),
        },
        ReqExpr::Eventually {
            start_tick: 0,
            end_tick: 4,
            inner: Box::new(ReqExpr::Atom {
                signal: "lip_cleared".to_owned(),
                op: CompareOp::Ge,
                bound: 1.0,
                scale: 1.0,
            }),
        },
    ]);
    assert!(expr.validate().is_ok());

    let mut trace = SignalTrace::new(5);
    assert!(trace.insert_signal("torque_nm", vec![0.4, 0.8, 1.1, 1.0, 0.6]));
    assert!(trace.insert_signal("lip_cleared", vec![0.0, 0.0, 0.0, 1.0, 1.0]));
    let ok = eval_expr(&expr, &trace, 0);
    assert_eq!(ok.truth, ThreeValued::Satisfied);
    // `lip_cleared` reaches its bound exactly (1.0 >= 1.0), so the Eventually
    // robustness is exactly 0 and the conjunction's minimum is 0: satisfied on
    // the boundary, with no slack.
    assert_eq!(ok.margin, Some(0.0));

    // With slack on both conjuncts the margin is the smaller slack: the torque
    // peak 1.1 against 1.2, not the 0.25 by which the lip is cleared.
    let mut slack = SignalTrace::new(5);
    assert!(slack.insert_signal("torque_nm", vec![0.4, 0.8, 1.1, 1.0, 0.6]));
    assert!(slack.insert_signal("lip_cleared", vec![0.0, 0.0, 0.0, 1.25, 1.0]));
    let roomy = eval_expr(&expr, &slack, 0);
    assert_eq!(roomy.truth, ThreeValued::Satisfied);
    assert_eq!(roomy.margin, Some(1.2 - 1.1));

    // Violated trace: peak torque hits 1.5 > 1.2
    let mut bad_trace = SignalTrace::new(5);
    assert!(bad_trace.insert_signal("torque_nm", vec![0.4, 1.5, 1.1, 1.0, 0.6]));
    assert!(bad_trace.insert_signal("lip_cleared", vec![0.0, 0.0, 1.0, 1.0, 1.0]));
    let viol = eval_expr(&expr, &bad_trace, 0);
    assert_eq!(viol.truth, ThreeValued::Violated);
    assert!(viol.margin.expect("margin") < 0.0);

    // Truncated trace: horizon exceeds trace ticks -> Unknown (honest 3-valued Kleene semantics!)
    let mut short = SignalTrace::new(3);
    assert!(short.insert_signal("torque_nm", vec![0.4, 0.8, 1.0]));
    assert!(short.insert_signal("lip_cleared", vec![0.0, 0.0, 0.0]));
    let unk = eval_expr(&expr, &short, 0);
    assert_eq!(unk.truth, ThreeValued::Unknown);

    // Negative control: inverted window [5, 2] fails validation
    let bad_ast = ReqExpr::Always {
        start_tick: 5,
        end_tick: 2,
        inner: Box::new(ReqExpr::Atom {
            signal: "x".to_owned(),
            op: CompareOp::Ge,
            bound: 0.0,
            scale: 1.0,
        }),
    };
    assert_eq!(
        bad_ast.validate(),
        Err(AstError::InvertedWindow {
            start_tick: 5,
            end_tick: 2
        })
    );
}

#[test]
fn ftask_and_fmission_parse_canonically_with_deterministic_ids() {
    use frob_spec::mission::{MissionSpec, QuantifierKind};
    use frob_spec::task::TaskSpec;

    let ftask_src = br#"{
"schema": "frob.task/1",
"execution_authorized": false, "hardware_safety_signoff": false, "sim_to_real_certified": false,
"name": "threshold-cart-lip-12mm",
"robot_family": "cart-2wd",
"clock_num_hz": 1000, "horizon_ticks": 2000,
"requirements": [{"name": "climb-clear", "channel": "goal.distance", "operator": "eventually",
  "comparator": "<=", "threshold": "0mm", "scale": "10cm", "window_ticks": 2000}],
"world": {"family": "lip", "lip": "12mm"}
}"#;
    let task_a = TaskSpec::read(ftask_src).expect("read .ftask");
    let task_b = TaskSpec::read(ftask_src).expect("read .ftask again");
    assert_eq!(
        task_a.task_id().expect("id a"),
        task_b.task_id().expect("id b")
    );
    assert!(TaskSpec::read(br#"{"schema": "wrong/0"}"#).is_err());

    let fmission_src = r#"
schema = "frob.mission/1"
name = "threshold-12mm-mission"
quantifier = "forall-worlds"
world_family = "threshold-lip-12mm"
acceptance_task = "threshold-cart-lip-12mm"
max_wall_ms = 5000
"#;
    let m = MissionSpec::parse_toml(fmission_src).expect("parse .fmission");
    assert_eq!(m.quantifier, QuantifierKind::ForAllWorlds);
    assert_eq!(m.digest().expect("d1"), m.digest().expect("d2"));
}

#[test]
fn eval_expr_computes_commutative_worst_margins_and_fails_closed_on_unvalidated_ast() {
    let mut trace = SignalTrace::new(4);
    assert!(trace.insert_signal("x", vec![1.1, 6.0, 0.5, 0.2]));

    // Commutative STL margins in And: worst violation (-5.0) must not be masked by an earlier mild violation (-0.1).
    let mild = ReqExpr::Atom {
        signal: "x".to_owned(),
        op: CompareOp::Le,
        bound: 1.0,
        scale: 1.0,
    };
    let severe = ReqExpr::Atom {
        signal: "x".to_owned(),
        op: CompareOp::Le,
        bound: -3.9,
        scale: 1.0,
    };
    let ab = eval_expr(&ReqExpr::And(vec![mild.clone(), severe.clone()]), &trace, 0);
    let ba = eval_expr(&ReqExpr::And(vec![severe, mild]), &trace, 0);
    assert_eq!(ab.truth, ThreeValued::Violated);
    assert_eq!(ba.truth, ThreeValued::Violated);
    assert!((ab.margin.expect("ab") - (-5.0)).abs() < 1e-12);
    assert!((ba.margin.expect("ba") - (-5.0)).abs() < 1e-12);

    // Always scans the full window for the worst violation (-5.0 at tick 1, not -0.1 at tick 0).
    let always = ReqExpr::Always {
        start_tick: 0,
        end_tick: 3,
        inner: Box::new(ReqExpr::Atom {
            signal: "x".to_owned(),
            op: CompareOp::Le,
            bound: 1.0,
            scale: 1.0,
        }),
    };
    let aw = eval_expr(&always, &trace, 0);
    assert_eq!(aw.truth, ThreeValued::Violated);
    assert!((aw.margin.expect("always worst") - (-5.0)).abs() < 1e-12);

    // Unvalidated NaN bound or inverted window must yield Unknown / None rather than Violated(NaN) or vacuous Satisfied.
    let nan_atom = ReqExpr::Atom {
        signal: "x".to_owned(),
        op: CompareOp::Le,
        bound: f64::NAN,
        scale: 1.0,
    };
    assert_eq!(eval_expr(&nan_atom, &trace, 0).truth, ThreeValued::Unknown);
    assert!(eval_expr(&nan_atom, &trace, 0).margin.is_none());

    let inv_window = ReqExpr::Always {
        start_tick: 3,
        end_tick: 1,
        inner: Box::new(ReqExpr::Atom {
            signal: "x".to_owned(),
            op: CompareOp::Ge,
            bound: 0.0,
            scale: 1.0,
        }),
    };
    assert_eq!(
        eval_expr(&inv_window, &trace, 0).truth,
        ThreeValued::Unknown
    );
}

#[test]
fn kleene_unknown_outcomes_never_emit_misleading_margins_and_int53_never_truncates() {
    use frob_spec::mission::{FMISSION_SCHEMA, MissionSpec, QuantifierKind};

    let mut trace = SignalTrace::new(3);
    assert!(trace.insert_signal("ok_sig", vec![0.2, 0.3, 0.4]));
    assert!(trace.insert_signal("bad_sig", vec![2.0, 2.0, 2.0]));

    let sat = ReqExpr::Atom {
        signal: "ok_sig".to_owned(),
        op: CompareOp::Le,
        bound: 1.0,
        scale: 1.0,
    };
    let viol = ReqExpr::Atom {
        signal: "bad_sig".to_owned(),
        op: CompareOp::Le,
        bound: 1.0,
        scale: 1.0,
    };
    let unk = ReqExpr::Atom {
        signal: "missing_sig".to_owned(),
        op: CompareOp::Le,
        bound: 1.0,
        scale: 1.0,
    };

    // And(Satisfied(+0.8), Unknown) -> (Unknown, None), never Some(+0.8)
    let and_unk = eval_expr(&ReqExpr::And(vec![sat.clone(), unk.clone()]), &trace, 0);
    assert_eq!(and_unk.truth, ThreeValued::Unknown);
    assert!(
        and_unk.margin.is_none(),
        "Unknown And must not emit positive margin: {and_unk:?}"
    );

    // Or(Violated(-1.0), Unknown) -> (Unknown, None), never Some(-1.0)
    let or_unk = eval_expr(&ReqExpr::Or(vec![viol.clone(), unk]), &trace, 0);
    assert_eq!(or_unk.truth, ThreeValued::Unknown);
    assert!(
        or_unk.margin.is_none(),
        "Unknown Or must not emit negative margin: {or_unk:?}"
    );

    // Truncated Always / Eventually -> (Unknown, None)
    let trunc_always = eval_expr(
        &ReqExpr::Always {
            start_tick: 0,
            end_tick: 5,
            inner: Box::new(sat),
        },
        &trace,
        0,
    );
    assert_eq!(trunc_always.truth, ThreeValued::Unknown);
    assert!(trunc_always.margin.is_none());

    let trunc_ev = eval_expr(
        &ReqExpr::Eventually {
            start_tick: 0,
            end_tick: 5,
            inner: Box::new(viol),
        },
        &trace,
        0,
    );
    assert_eq!(trunc_ev.truth, ThreeValued::Unknown);
    assert!(trunc_ev.margin.is_none());

    // Canonical encoding fails closed instead of silently clamping > i64::MAX to 1
    let huge_mission = MissionSpec {
        schema: FMISSION_SCHEMA.to_owned(),
        name: "overflow-test".to_owned(),
        quantifier: QuantifierKind::ForAllWorlds,
        world_family: "wf".to_owned(),
        acceptance_task: "task".to_owned(),
        max_wall_ms: u64::MAX,
    };
    assert!(
        huge_mission.canonical_bytes().is_err(),
        "u64::MAX max_wall_ms must fail canonical int53 encoding rather than clamp to 1"
    );
}

#[test]
fn overflowing_margins_are_never_masked_by_mild_finite_siblings() {
    let mut trace = SignalTrace::new(2);
    assert!(trace.insert_signal("mild", vec![1.1, 1.1]));
    assert!(trace.insert_signal("catastrophic", vec![1.0e308, -1.0e308]));

    // And(mild -0.1 violation, -inf violation) must report Violated with margin None, not Some(-0.1).
    let and_expr = ReqExpr::And(vec![
        ReqExpr::Atom {
            signal: "mild".to_owned(),
            op: CompareOp::Le,
            bound: 1.0,
            scale: 1.0,
        },
        ReqExpr::Atom {
            signal: "catastrophic".to_owned(),
            op: CompareOp::Le,
            bound: -1.0e308,
            scale: 1.0,
        },
    ]);
    let and_res = eval_expr(&and_expr, &trace, 0);
    assert_eq!(and_res.truth, ThreeValued::Violated);
    assert!(
        and_res.margin.is_none(),
        "overflowing -inf violation must not be masked as Some(-0.1): {and_res:?}"
    );

    // Always with one mild violation tick (-0.1) and one -inf violation tick must report margin None.
    let mut always_trace = SignalTrace::new(2);
    assert!(always_trace.insert_signal("s", vec![-0.9e308, 1.0e308]));
    let always_expr = ReqExpr::Always {
        start_tick: 0,
        end_tick: 1,
        inner: Box::new(ReqExpr::Atom {
            signal: "s".to_owned(),
            op: CompareOp::Le,
            bound: -1.0e308,
            scale: 1.0,
        }),
    };
    let aw_res = eval_expr(&always_expr, &always_trace, 0);
    assert_eq!(aw_res.truth, ThreeValued::Violated);
    assert!(aw_res.margin.is_none());

    // Symmetric Or / Eventually: a +inf satisfied branch must not be masked by a mild finite +0.1 branch.
    let or_expr = ReqExpr::Or(vec![
        ReqExpr::Atom {
            signal: "mild".to_owned(),
            op: CompareOp::Ge,
            bound: 1.0,
            scale: 1.0,
        },
        ReqExpr::Atom {
            signal: "catastrophic".to_owned(),
            op: CompareOp::Ge,
            bound: -1.0e308,
            scale: 1.0,
        },
    ]);
    let or_res = eval_expr(&or_expr, &trace, 0);
    assert_eq!(or_res.truth, ThreeValued::Satisfied);
    assert!(or_res.margin.is_none());

    let ev_expr = ReqExpr::Eventually {
        start_tick: 0,
        end_tick: 1,
        inner: Box::new(ReqExpr::Atom {
            signal: "catastrophic".to_owned(),
            op: CompareOp::Ge,
            bound: -1.0e308,
            scale: 1.0,
        }),
    };
    let ev_res = eval_expr(&ev_expr, &trace, 0);
    assert_eq!(ev_res.truth, ThreeValued::Satisfied);
    assert!(ev_res.margin.is_none());
}
