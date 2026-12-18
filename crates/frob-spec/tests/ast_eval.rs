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
            }),
        },
        ReqExpr::Eventually {
            start_tick: 0,
            end_tick: 4,
            inner: Box::new(ReqExpr::Atom {
                signal: "lip_cleared".to_owned(),
                op: CompareOp::Ge,
                bound: 1.0,
            }),
        },
    ]);
    assert!(expr.validate().is_ok());

    let mut trace = SignalTrace::new(5);
    assert!(trace.insert_signal("torque_nm", vec![0.4, 0.8, 1.1, 1.0, 0.6]));
    assert!(trace.insert_signal("lip_cleared", vec![0.0, 0.0, 0.0, 1.0, 1.0]));
    let ok = eval_expr(&expr, &trace, 0);
    assert_eq!(ok.truth, ThreeValued::Satisfied);
    assert!(ok.margin.expect("margin") > 0.0);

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
