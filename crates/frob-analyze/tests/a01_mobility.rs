#![forbid(unsafe_code)]
//! First-order mobility against closed, metric, singular and shared-joint
//! controls. Re-evaluate the reported rates directly in the model frame.
use frob_analyze::mobility::Lattice;
use frob_analyze::mobility::{Design, Edit, Error, Options, Report, Severity, analyze, kinematics};
use frob_core::exact::{Budget, HOST_BITS, Rational as Q, linalg};
use frob_model::kinematics::{Error as ModelError, Graph};
use std::io::Write;

const SARRUS: &str = include_str!("../fixtures/a01/sarrus.fbot");
const BENNETT: &str = include_str!("../fixtures/a01/bennett.fbot");
const CHANGED: &str = include_str!("../fixtures/a01/bennett-perturbed.fbot");
const FOUR: &str = include_str!("../fixtures/a01/four-bar.fbot");
const SPHERE: &str = include_str!("../fixtures/a01/spherical.fbot");
const OPEN: &str = include_str!("../fixtures/a01/open-3r.fbot");
const STEER: &str = include_str!("../fixtures/a01/ackermann-steer.fbot");
const WATT: &str = include_str!("../fixtures/a01/watt.fbot");
const FIVE: &str = include_str!("../fixtures/a01/five-bar.fbot");
const CASES: [&str; 9] = [
    SARRUS, BENNETT, CHANGED, FOUR, SPHERE, OPEN, STEER, WATT, FIVE,
];

fn run(input: &str) -> Report {
    analyze(input.as_bytes(), &Options::default()).expect("admitted assembly")
}

fn checked(input: &str, mobility: usize, count: i64, ranks: &[usize]) -> Report {
    let start = std::time::Instant::now();
    let report = run(input);
    let elapsed = start.elapsed();
    let d = Design::read(input.as_bytes()).unwrap();
    let m = &report.total;
    assert_eq!(m.mobility, mobility);
    assert_eq!(m.count, count);
    assert_eq!(m.sample_ranks, ranks);
    assert_eq!(m.rank, *ranks.iter().max().unwrap());
    assert_eq!(m.basis.len(), mobility);
    assert_eq!(m.redundant.len() as i64, mobility as i64 - count);
    assert!(m.first_order);
    let mut b = Budget::new("A-01 test", "rational", HOST_BITS);
    let graph = Graph::compile(&d, &mut b).unwrap();
    let s = graph.assemble(&report.samples[m.sample], &mut b).unwrap();
    assert_eq!(linalg::rank(&mut b, &m.basis).unwrap(), mobility);
    for v in &m.basis {
        assert_eq!(v.len(), graph.width());
        for cycle in graph.cycles() {
            let mut rates = [vec![Q::from(0); 6], vec![Q::from(0); 6]];
            for (rate, limb) in rates.iter_mut().zip(&cycle.limbs) {
                for &j in limb {
                    for k in graph.coordinates(j) {
                        for (sum, coefficient) in rate.iter_mut().zip(&s[k]) {
                            *sum = sum
                                .plus(&coefficient.times(&v[k], &mut b).unwrap(), &mut b)
                                .unwrap();
                        }
                    }
                }
            }
            assert_eq!(rates[0], rates[1]);
        }
    }
    writeln!(
        std::io::stdout().lock(),
        "a01 name={} mobility={} count={} sample_ranks={:?} lattice={} wall_us={}",
        d.name,
        mobility,
        count,
        ranks,
        report.lattice.field(),
        elapsed.as_micros()
    )
    .expect("A-01 observation");
    assert!(
        elapsed < std::time::Duration::from_millis(400),
        "{} took {elapsed:?}",
        d.name
    );
    report
}

#[test]
fn sarrus_rank_1_count_0() {
    let report = checked(SARRUS, 1, 0, &[5, 5, 5]);
    assert_eq!(report.loops[0].motion, report.total);
    assert_eq!(report.findings[0].code, "A-01.platform.over-constrained");
    assert_eq!(report.findings[0].severity, Severity::Info);
    assert_eq!(report.stage_refusal(), None);
    assert_ne!(report.total.count, report.total.mobility as i64, "CX-019");
}

#[test]
fn bennett_rank_1_count_minus_2() {
    let report = checked(BENNETT, 1, -2, &[3, 3, 3]);
    assert_ne!(report.total.count, report.total.mobility as i64, "CX-019");
    assert!(report.numeric_tolerance.is_none());
}

#[test]
fn four_bar_rank_1() {
    checked(FOUR, 1, -2, &[3, 3, 2]);
    checked(SPHERE, 1, -2, &[3, 3, 3]);
}

#[test]
fn bennett_perturbed_locked_110() {
    let report = checked(CHANGED, 0, -2, &[4]);
    assert_eq!(report.stage_refusal(), Some("FROB-REF-110"));
    assert_eq!(report.findings[0].code, "A-01.bennett.locked");
    let [
        Edit::RemoveClosure(name),
        Edit::HigherFreedom(_),
        Edit::RestoreAxis { joint, axis },
    ] = report.findings[0].repairs.as_slice()
    else {
        panic!("missing ranked axis repair")
    };
    assert_eq!(name, "bennett");
    assert_eq!(joint, "q2");
    let mut b = Budget::new("A-01 repair", "axis ratio", HOST_BITS);
    assert!(axis[1].is_zero());
    assert_eq!(
        axis[0].divide(&axis[2], &mut b).unwrap(),
        "3/4".parse().unwrap()
    );
    let mut d = Design::read(CHANGED.as_bytes()).unwrap();
    let kinematic = d.joints.iter_mut().find(|j| &j.name == joint).unwrap();
    let kinematics::Generator::Rotation { axis: restored, .. } = &mut kinematic.basis[0] else {
        panic!("changed joint")
    };
    *restored = axis.clone();
    let graph = Graph::compile(&d, &mut b).unwrap();
    let screws = graph
        .assemble(&vec![Q::from(0); graph.width()], &mut b)
        .unwrap();
    let rows = screws.iter().map(|r| r.to_vec()).collect::<Vec<_>>();
    assert_eq!(linalg::rank(&mut b, &rows).unwrap(), 3);
}

#[test]
fn open_chain_sum_of_freedoms() {
    let report = checked(OPEN, 3, 3, &[0]);
    assert!(report.loops.is_empty() && report.findings.is_empty());
    let floating = OPEN.replace("\"body\":\"base\"", "\"body\":\"base\",\"floating\":true");
    assert_eq!(run(&floating).total.mobility, 3);
    let free = analyze(
        floating.as_bytes(),
        &Options {
            unconstrained: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        (
            free.total.mobility,
            free.total.count,
            free.total.basis.len()
        ),
        (9, 9, 9)
    );
    assert_eq!(free.findings[0].code, "A-01.under-actuated");
}

#[test]
fn shared_joint_two_loops() {
    let report = checked(WATT, 1, -5, &[6, 6, 6]);
    assert_eq!(report.total.coordinates.len(), 7);
    assert_eq!(report.loops.len(), 2);
    assert!(
        report.loops.iter().all(
            |c| c.motion.mobility == 1 && c.motion.coordinates.contains(&"pivot[0]".to_owned())
        )
    );
    checked(FIVE, 2, -1, &[3, 3, 3]);
}

#[test]
fn synthetic_ackermann_steering() {
    assert!(Design::read(STEER.as_bytes()).unwrap().synthetic);
    assert_eq!(
        checked(STEER, 1, -2, &[3, 3, 3]).loops[0].motion.mobility,
        1
    );
}

#[test]
fn singular_sample_does_not_lower_mobility() {
    let m = run(FOUR).total;
    assert!(m.singular_sample());
    assert_eq!(m.coordinates.len() - m.sample_ranks[2], 2);
    assert_eq!(m.mobility, 1);
}

#[test]
fn numeric_rank_flagged() {
    let near = FOUR.replace(
        "\"1/3\",\"-1/3\"]",
        "\"1/3\",\"-333333333334/1000000000000\"]",
    );
    assert!(matches!(
        analyze(near.as_bytes(), &Options::default()),
        Err(Error::Model(ModelError::Unassembled(_)))
    ));
    let opts = Options {
        unconstrained: false,
        numeric_tolerance: Some("1/100000000".parse().unwrap()),
    };
    let m = analyze(near.as_bytes(), &opts).unwrap();
    assert_eq!(m.numeric_tolerance, opts.numeric_tolerance);
    assert_eq!(m.total.sample_ranks, [3, 3, 2]);
    assert_eq!(m.total.mobility, 1);
    assert!(
        analyze(FOUR.as_bytes(), &opts)
            .unwrap()
            .numeric_tolerance
            .is_none()
    );
    assert!(
        analyze(
            near.replace("-333333333334/1000000000000", "0").as_bytes(),
            &opts
        )
        .is_err()
    );
}

#[test]
fn lattice_field_not_run_at_m1() {
    for input in CASES {
        let report = run(input);
        assert_eq!(report.lattice, Lattice::NotRun);
        assert_eq!(report.lattice.field(), "not-run");
        assert_eq!(report, run(&format!(" \n {input}  ")));
    }
}

#[test]
fn common_frame_and_reversing_cycle_preserve_motion() {
    // (x,y,z) -> (3-y,4+x,z-2) turns every z-axis about the world z-axis.
    let moved = FOUR
        .replace(
            "\"axis\":[0,0,1]}",
            "\"screws\":[{\"axis\":[0,0,1],\"point\":[3,4,-2],\"pitch\":0}]}",
        )
        .replace("[0,2,0]", "[1,4,-2]")
        .replace("[5,0,0]", "[3,9,-2]")
        .replace("[5,2,0]", "[1,9,-2]");
    for input in [moved, FOUR.replace("\"joint\":\"c\"", "\"joint\":\"b\"")] {
        let r = run(&input);
        assert_ne!(r.memo_key, run(FOUR).memo_key);
        assert_eq!(r.total.basis, run(FOUR).total.basis);
        assert_eq!(r.total.sample_ranks, [3, 3, 2]);
    }
}

#[test]
fn invalid_design_or_unsupported_pose_never_gives_a_number() {
    for input in [
        FOUR.replace("\"class\":\"R\"", "\"class\":\"P\""),
        FOUR.replace("[0,0,1]", "[0,0,0]"),
        FOUR.replace("\"joint\":\"c\"", "\"joint\":\"missing\""),
        FOUR.replace("\"parent\":\"right\"", "\"parent\":\"absent\""),
        FOUR.replace("\"schema\":", "\"name\":\"extra\",\"schema\":"),
        FOUR.replace("\"schema\":", "\"undocumented\":0,\"schema\":"),
        FOUR.replace("[1,-1,1,-1]", "[1,0,1]"),
        FOUR.replace(",[1,-1,1,-1]", ""),
    ] {
        assert!(
            analyze(input.as_bytes(), &Options::default()).is_err(),
            "{input}"
        );
    }
    for input in CASES {
        assert_eq!(run(input), run(input));
    }
}
