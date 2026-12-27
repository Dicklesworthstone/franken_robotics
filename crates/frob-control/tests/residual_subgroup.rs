//! Per-tick reference comparisons. The six-pod matrices are synthetic
//! adversarial systems. The second lane drives the existing 12-DoF PD
//! controller and the native articulated-body referee with shielded actions.
#![forbid(unsafe_code)]

#[path = "support/symmetric.rs"]
mod symmetric;
use frob_actuate::envelope::MotorEnvelope;
use frob_algebra::group::context::{Anchor, Breaker, Channel, Placement, Subgroup};
use frob_algebra::{
    BlockPolicy, DenseMatrix, DenseReason,
    FiniteGroup::{D2, Dn},
    SignedPermOp, solve_dense,
};
use frob_control::symmetry::{
    Error,
    allocation::{AllocationController, Applied, ControlLoop, Drive, Execution, Interval, Sample},
};
use frob_core::id::hash_blob;
use frob_core::m1_contracts::{Proposed, TorqueCmd};
use frob_core::qty::{
    AngularVelocity, Current, Ratio, Resistance, Time, Torque, TorqueConstant, Voltage,
};
use frob_core::refusal::RefusalCode;
use frob_sense::symmetry::guard::Observed;
use std::collections::VecDeque;
use std::io::{self, Write};
use symmetric::{robot, stand};

const DT: f64 = 0.0005;
// Independent of the implementation's acceptance threshold.
const TOLERANCE: f64 = 1e-12;
fn drive(velocity: f64) -> Drive {
    Drive {
        motor: MotorEnvelope {
            torque_constant: TorqueConstant::new(0.2),
            phase_resistance: Resistance::new(0.5),
            max_bus_voltage: Voltage::new(48.),
            max_phase_current: Current::new(25.),
        },
        velocity: AngularVelocity::new(velocity),
        derating: Ratio::new(1.),
        active: None,
    }
}

fn proposal(tick: u64, torques_nm: Vec<f64>) -> Proposed<TorqueCmd> {
    Proposed::new(TorqueCmd { tick, torques_nm })
}

fn sample(observed: Observed, tick: u64) -> Sample {
    let count = observed.group().mechanical().layout().sites.len();
    let n = observed.group().key().actuators.len();
    let drives = (0..n).map(|i| drive(0.3 * (i as f64 - 2.))).collect();
    let rhs = (0..n)
        .map(|i| (i as f64 - 2.) * 0.37 + tick as f64 * 0.05)
        .collect();
    Sample {
        tick,
        acquired: tick,
        period: Time::new(DT),
        law: hash_blob(b"residual-allocation/1"),
        observation: observed.group().key().clone(),
        family: observed.family(),
        observed,
        context: stand(count),
        allocation: DenseMatrix::identity(n),
        drives,
        base: Ok(proposal(tick, rhs)),
    }
}
fn six(tick: u64) -> Sample {
    sample(robot(Dn(6), 1, |_| {}), tick)
}
fn point(index: usize) -> Placement {
    Placement {
        at: Anchor::Spoke {
            radius_um: 320_000,
            index,
            z_um: 0,
        },
        facing: None,
        card: hash_blob(b"one-sided"),
    }
}

#[derive(Default)]
struct Replay {
    samples: VecDeque<Sample>,
    output: Vec<Applied>,
}
impl ControlLoop for Replay {
    fn acquire(&mut self) -> Result<Option<Sample>, Error> {
        Ok(self.samples.pop_front())
    }
    fn apply(&mut self, tick: Applied) -> Result<(), Error> {
        self.output.push(tick);
        Ok(())
    }
}
fn replay(sequence: Vec<Sample>, policy: BlockPolicy) -> Result<Vec<Applied>, Error> {
    let mut io = Replay {
        samples: sequence.into(),
        output: Vec::new(),
    };
    AllocationController::new(policy).run(&mut io)?;
    Ok(io.output)
}

fn compare(lane: &str, actual: &[Applied], reference: &[Applied]) {
    assert_eq!(actual.len(), reference.len());
    assert!(!actual.is_empty());
    for (t, (a, b)) in actual.iter().zip(reference).enumerate() {
        let command = a.command.inner();
        let dense = b.command.inner();
        assert_eq!(command.tick, dense.tick);
        assert_eq!(command.torques_nm.len(), dense.torques_nm.len());
        assert_eq!(a.key, b.key);
        assert_eq!(a.group, b.group);
        assert_eq!(a.lost, b.lost);
        assert_eq!(a.generators, b.generators);
        assert_eq!(a.retained, b.retained);
        assert_eq!(a.saturation, b.saturation);
        assert_eq!(a.overload, b.overload);
        assert_eq!(a.slip, b.slip);
        assert_eq!(a.command.clamped_channels(), b.command.clamped_channels());
        assert_eq!(b.execution, Execution::ReferenceOnly);
        assert!(b.factor_dims.is_empty());
        assert!(a.refusal.is_none() && b.refusal.is_none());
        assert!(a.residual.value() <= TOLERANCE && b.residual.value() <= TOLERANCE);
        let error = command
            .torques_nm
            .iter()
            .zip(&dense.torques_nm)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0_f64, f64::max);
        assert!(error <= TOLERANCE);
        let work_error = (a.work.value() - b.work.value()).abs();
        assert!(work_error <= TOLERANCE);
        writeln!(io::stdout().lock(),
            "allocation lane={lane} step={t} tick={} key={} lost={:?} retained={:?} generators={:?} generation={} factor_count={} dims={:?} cause={:?} full={:?} actual={:?} diff={} work_j={} full_work_j={} work_diff={work_error} relative_residual={} tolerance={} ns={} full_ns={} overload={} slip={} infeasible=false",
            command.tick,a.key,a.lost,a.retained,a.generators,a.generation,a.factor_dims.len(),a.factor_dims,a.execution,
            dense.torques_nm,command.torques_nm,error,a.work.value(),b.work.value(),a.residual.value(),TOLERANCE,
            a.elapsed.as_nanos(),b.elapsed.as_nanos(),a.overload,a.slip).unwrap();
    }
}

fn six_fixture(t: u64) -> Sample {
    let mut s = six(t);
    let mut m = DenseMatrix::zeros(6, 6);
    for i in 0..6 {
        m.set(i, i, 2.5);
        m.set(i, (i + 1) % 6, -0.25);
        m.set(i, (i + 5) % 6, -0.25);
    }
    if (3..9).contains(&t) {
        s.context.mode[0].loaded = false;
        m.set(0, 0, 4.);
        if t >= 6 {
            s.context.conditions.patch.push(point(1));
            m.set(1, 1, 3.25);
        }
    }
    let rhs = vec![2.5 + 0.01 * t as f64, 1., 0.5, 0., -0.5, -1.];
    s.base = Ok(proposal(t, rhs));
    s.allocation = m;
    s
}

#[test]
fn six_module_residual_replay() {
    let input: Vec<_> = (0..12).map(six_fixture).collect();
    let reduced = replay(input.clone(), BlockPolicy::Checked).unwrap();
    let dense = replay(input.clone(), BlockPolicy::ReferenceOnly).unwrap();
    assert_eq!(reduced.len(), 12);
    compare("synthetic-six", &reduced, &dense);
    for (i, a) in reduced.iter().enumerate() {
        let (order, generation) = match i {
            0..=2 => (12, 1),
            3..=5 => (2, 2),
            6..=8 => (1, 2),
            _ => (12, 3),
        };
        assert_eq!(a.retained.len(), order);
        assert_eq!(a.generation, generation);
        if order == 1 {
            assert_eq!(a.execution, Execution::Identity);
            assert!(a.factor_dims.is_empty());
        } else {
            assert_eq!(
                a.execution,
                if i % 3 == 0 {
                    Execution::Revalidated
                } else {
                    Execution::Reduced
                }
            );
            assert!(a.factor_dims.iter().all(|&d| d < 6));
            assert!(!a.factor_dims.is_empty());
        }
    }
    assert_eq!(reduced[0].key, reduced[9].key);
    assert_ne!(reduced[0].generation, reduced[9].generation);
    assert_eq!(reduced[4].retained, [0, 6]);
    assert!(reduced[4].lost.contains(&(1, Breaker::Contacts)));
    assert!(reduced[7].lost.contains(&(6, Breaker::Terrain)));
    // Mutants execute old factors on the boundary, delay the switch,
    // or discard the odd component of a unilateral load.
    let b = &input[3].base.as_ref().unwrap().inner().torques_nm;
    let stale = solve_dense(&input[2].allocation, b).unwrap();
    let defect = input[3].allocation.matvec(&stale).unwrap();
    assert!((defect[0] - b[0]).abs() / b[0].abs() > 0.2);
    assert!((stale[0] - reduced[3].command.inner().torques_nm[0]).abs() > 0.1);
    assert_eq!(reduced[3].command.inner(), dense[3].command.inner());
    assert_ne!(reduced[3].command.inner(), reduced[2].command.inner());
    let actual = &reduced[4].command.inner().torques_nm;
    let rhs = &input[4].base.as_ref().unwrap().inner().torques_nm;
    let averaged: Vec<_> = (0..6).map(|i| (rhs[i] + rhs[(6 - i) % 6]) / 2.).collect();
    let projected = solve_dense(&input[4].allocation, &averaged).unwrap();
    assert!((actual[1] - actual[5]).abs() > 0.4 && (projected[1] - projected[5]).abs() < 1e-12);
}

#[test]
fn product_of_lost_mirrors_preserves_power_and_tensor_order() {
    let obs = robot(D2, 1, |key| {
        key.actuators = vec![2, 1, 3, 0];
        key.sensors = vec![
            Channel::Polar(0),
            Channel::Axial(0),
            Channel::Polar(1),
            Channel::Axial(1),
            Channel::Polar(2),
            Channel::Axial(2),
        ];
    });
    let mut seq = Vec::new();
    for t in 0..3 {
        let mut s = sample(obs.clone(), t);
        s.context.mode[1].loaded = false;
        s.context.mode[2].loaded = false;
        seq.push(s);
    }
    let applied = replay(seq.clone(), BlockPolicy::Checked).unwrap();
    compare(
        "quadruped-product",
        &applied,
        &replay(seq, BlockPolicy::ReferenceOnly).unwrap(),
    );
    assert_eq!(applied[1].retained, [0, 3]);
    assert_eq!(applied[1].generators, [3]);
    assert_eq!(applied[1].execution, Execution::Reduced);
    let group = obs.group();
    let (_, lr) = group.channels(1).unwrap();
    let (body, motors) = group.channels(3).unwrap();
    let (reflected, _) = group.channels(1).unwrap();
    assert_eq!(reflected.signs, [1, -1, -1, 1, 1, -1]);
    assert_eq!(body.signs, [-1, -1, -1, -1, 1, 1]);
    assert_eq!(motors.perm, [1, 0, 3, 2]);
    assert_ne!(motors, lr);
    let velocity = [0.5, -0.125, -0.25, 0.75];
    let torque = &applied[1].command.inner().torques_nm;
    let image = |op: &SignedPermOp, x: &[f64]| op.try_to_matrix().unwrap().matvec(x).unwrap();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let paired = dot(&image(motors, &velocity), &image(motors, torque));
    assert!((paired - dot(&velocity, torque)).abs() < TOLERANCE);
    assert_eq!(image(motors, &image(motors, torque)), *torque);
}

#[test]
fn sensor_sole_load_goal_terrain_and_simultaneous_changes_reacquire_from_current_evidence() {
    let mut seq = Vec::new();
    for tick in 0..14 {
        let obs = robot(Dn(6), 1, |key| match tick / 2 {
            1 => key.calibration = Some(vec![point(0)]),
            2 => key.soles.as_mut().unwrap()[0] = hash_blob(b"wet"),
            3 => key.payload = Some(vec![point(0)]),
            4 => key.task = Some(vec![point(0)]),
            6 => {
                key.actuators.rotate_left(1);
                key.sensors.rotate_right(1);
                key.payload = Some(vec![point(0)]);
            }
            _ => {}
        });
        let mut s = sample(obs, tick);
        if tick >= 10 {
            s.context.conditions.patch.push(point(1));
        }
        if tick >= 12 {
            s.context.mode[2].loaded = false;
        }
        seq.push(s);
    }
    let out = replay(seq.clone(), BlockPolicy::Checked).unwrap();
    compare(
        "synthetic-mutations",
        &out,
        &replay(seq, BlockPolicy::ReferenceOnly).unwrap(),
    );
    assert_eq!(out.len(), 14);
    for (k, reason) in [
        Breaker::Calibration,
        Breaker::Soles,
        Breaker::Payload,
        Breaker::Task,
        Breaker::Terrain,
    ]
    .into_iter()
    .enumerate()
    {
        let i = 2 * (1 + k);
        assert!(out[i].lost.contains(&(1, reason)));
        assert_eq!(out[i].execution, Execution::Revalidated);
        assert_ne!(out[i].key, out[i - 1].key);
        assert!(out[i].generation > out[i - 1].generation);
        assert_eq!(out[i + 1].execution, Execution::Reduced);
        assert_eq!(out[i + 1].retained, if k == 4 { [0, 8] } else { [0, 6] });
    }
    assert_eq!(out[12].execution, Execution::Identity);
    assert_eq!(out[12].retained, [0]);
}

#[test]
fn rotation_only_groups_do_not_borrow_dihedral_factors() {
    let mut seq = Vec::new();
    for tick in 0..4 {
        let mut s = six(tick);
        s.context.conditions.twist.angular[2] = 1;
        if tick >= 2 {
            for i in [1, 3, 5] {
                s.context.mode[i].loaded = false;
            }
        }
        seq.push(s);
    }
    let out = replay(seq.clone(), BlockPolicy::Checked).unwrap();
    compare(
        "synthetic-cyclic",
        &out,
        &replay(seq, BlockPolicy::ReferenceOnly).unwrap(),
    );
    assert_eq!(out[0].retained, [0, 1, 2, 3, 4, 5]);
    assert_eq!(out[3].retained, [0, 2, 4]);
    for a in out {
        assert!(a.factor_dims.is_empty());
        assert_eq!(a.execution, Execution::RotationOnly);
        assert_eq!(a.generation, 0);
    }
    for invalid in [
        vec![],
        vec![1],
        vec![0, 0],
        vec![0, 2],
        vec![0, 6, 7],
        vec![0, 12],
    ] {
        assert!(Subgroup::new(Dn(6), invalid).is_err());
    }
}

#[test]
fn active_constraints_limits_and_unannounced_saturation_invalidate_on_first_tick() {
    let mut seq = Vec::new();
    for tick in 0..10 {
        let mut s = six(tick);
        match tick {
            2 | 3 => {
                s.drives[0].active = Some(Interval {
                    lower: Torque::new(-0.1),
                    upper: Torque::new(0.1),
                })
            }
            4 | 5 => s.drives[0].derating = Ratio::new(0.5),
            6 | 7 => s.base = Ok(proposal(tick, vec![9., 1., -1., 0., 0., 0.])),
            _ => {}
        }
        seq.push(s);
    }
    let out = replay(seq.clone(), BlockPolicy::Checked).unwrap();
    compare(
        "synthetic-limits",
        &out,
        &replay(seq, BlockPolicy::ReferenceOnly).unwrap(),
    );
    for i in (0..10).step_by(2) {
        assert_eq!(out[i].execution, Execution::Revalidated);
        assert_eq!(out[i + 1].execution, Execution::Reduced);
        assert_eq!(out[i].generation, 1 + i as u64 / 2);
        if (2..=6).contains(&i) {
            assert_eq!(out[i].retained, [0, 6]);
            assert!(out[i].lost.contains(&(1, Breaker::JointLimits)));
        }
    }
    assert_eq!(out[2].command.inner().torques_nm[0], -0.1);
    assert_eq!(out[6].overload, 1);
    assert_eq!(out[6].command.clamped_channels(), 1);
    assert_eq!(out[6].command.inner().torques_nm[0], 5.);
    assert_eq!(out[8].overload, 0);
}

#[test]
fn a_commutator_can_veto_but_never_authorize_a_group() {
    let mut m = six(0);
    m.allocation.set(2, 2, 1.5);
    let out = replay(vec![m], BlockPolicy::Checked).unwrap();
    assert_eq!(out[0].execution, Execution::Dense(DenseReason::Commutator));
    assert!(out[0].factor_dims.is_empty());
    let mut trivial = six(1);
    trivial.context.mode[0].loaded = false;
    trivial.context.conditions.patch.push(point(1));
    let out = replay(vec![trivial], BlockPolicy::Checked).unwrap();
    assert_eq!(out[0].execution, Execution::Identity);
    let obs = robot(Dn(6), 1, |o| o.calibration = None);
    assert!(matches!(
        replay(vec![sample(obs, 2)], BlockPolicy::Checked),
        Err(Error::Revoked(Breaker::UnknownContext))
    ));
}

#[test]
fn rollback_retirement_and_skipped_tick_never_revive_old_factors() {
    let mut controller = AllocationController::new(BlockPolicy::Checked);
    let mut io = Replay {
        samples: VecDeque::from([six(0), six(1), six(0)]),
        output: Vec::new(),
    };
    assert!(matches!(
        controller.run(&mut io),
        Err(Error::Revoked(Breaker::Stale))
    ));
    assert_eq!(io.output.len(), 2);
    let mut stale = six(2);
    stale.acquired = 1;
    io.samples.push_back(stale);
    assert!(matches!(
        controller.run(&mut io),
        Err(Error::Revoked(Breaker::Stale))
    ));
    assert_eq!(io.output.len(), 2);
    io.samples.extend([six(3), six(5), six(6)]);
    controller.run(&mut io).unwrap();
    assert_eq!(io.output[2].execution, Execution::Revalidated);
    assert_eq!(io.output[3].execution, Execution::Revalidated);
    assert_eq!(io.output[4].execution, Execution::Reduced);
    assert_eq!(io.output[4].generation, 3);
}

#[test]
fn denied_and_infeasible_commands_are_never_consumed() {
    let mut revoked = six(1);
    let err = revoked
        .observed
        .license(
            frob_sense::symmetry::guard::Current {
                observation: &revoked.observation,
                family: hash_blob(b"revoked"),
            },
            revoked.observed.group().elements(),
        )
        .unwrap_err();
    assert_eq!(err.code, RefusalCode::FrobRef443);
    revoked.base = Err(err.clone());
    let mut singular = six(1);
    singular.allocation = DenseMatrix::zeros(6, 6);
    let mut bad = six(1);
    bad.drives[1].active = Some(Interval {
        lower: Torque::new(6.),
        upper: Torque::new(7.),
    });
    let mut invalid = six(1);
    invalid.base = Ok(proposal(1, vec![f64::NAN; 6]));
    let mut stale = six(1);
    stale.observation.actuators.reverse();
    for (index, case) in [revoked, singular, bad, invalid, stale]
        .into_iter()
        .enumerate()
    {
        let mut io = Replay {
            samples: VecDeque::from([six(0), case, six(2)]),
            output: Vec::new(),
        };
        let error = AllocationController::new(BlockPolicy::Checked)
            .run(&mut io)
            .unwrap_err();
        assert_eq!(io.output.len(), 1);
        match (index, error) {
            (0, Error::Refused(reason)) => assert_eq!(err, reason),
            (1, Error::Algebra(_)) => {}
            (2, Error::Invalid("infeasible actuator interval")) => {}
            (3, Error::Refused(reason)) => assert_eq!(reason.code, RefusalCode::FrobRef701),
            (4, Error::Refused(reason)) => assert_eq!(reason.code, RefusalCode::FrobRef443),
            other => panic!("unexpected failure {other:?}"),
        }
        writeln!(
            io::stdout().lock(),
            "allocation lane=negative case={index} tick=1 consumed=false infeasible={}",
            index == 2
        )
        .unwrap();
    }
}

use frob_control::symmetry::stance::{StanceController, StanceState};
use frob_control::{PdGains, QuadrupedStanceController};
use frob_core::qty::{Angle, Length, Mass};
use frob_dyn::{PlanarLink, SerialRevoluteChain, integrate_chain_rk4_noether};
use frob_model::{JointKind, JointSpec, LinkSpec, PrincipalInertia, RobotModel};

fn articulated_quadruped() -> Observed {
    // Native 13-link topology. The stance plane uses four rectangular
    // foot locations. The existing referee integrates each hip axis and
    // each two-link sagittal chain, not a free-floating torso.
    let mut links = vec![LinkSpec {
        name: "body".into(),
        mass: Mass::new(8.),
        inertia: PrincipalInertia {
            ixx: 0.30,
            iyy: 0.30,
            izz: 0.56,
        },
        com_xyz_m: [0.; 3],
    }];
    let mut joints = Vec::new();
    for foot in ["fl", "fr", "rl", "rr"] {
        let mut parent = "body".to_owned();
        for (part, mass, inertia, length) in [
            ("hip", 0.4, 0.004, 0.08),
            ("thigh", 1.2, 0.012, 0.22),
            ("calf", 0.8, 0.008, 0.22),
        ] {
            let child = format!("{foot}_{part}");
            links.push(LinkSpec {
                name: child.clone(),
                mass: Mass::new(mass),
                inertia: PrincipalInertia {
                    ixx: inertia,
                    iyy: inertia,
                    izz: inertia,
                },
                com_xyz_m: [0.5 * length, 0., 0.],
            });
            joints.push(JointSpec {
                name: format!("{child}_pitch"),
                parent,
                child: child.clone(),
                kind: JointKind::Revolute,
            });
            parent = child;
        }
    }
    let model = RobotModel::build("residual-quad", "quadruped-12dof", links, joints).unwrap();
    assert_eq!((model.links.len(), model.joints.len()), (13, 12));
    let template = robot(D2, 3, |_| {});
    let mut body = template.group().mechanical().layout().clone();
    body.model = model.model_id.clone();
    let mut key = template.group().key().clone();
    key.model = model.model_id;
    // The right motor orientation compensates a reversed signed gear.
    for leg in [1, 3] {
        for j in &mut body.sites[leg].joints {
            j.gear = -6;
            j.motor_direction = -1;
        }
    }
    let observed = body.discover().unwrap().observe(key).unwrap();
    assert_eq!(observed.elements().elements(), [0, 1, 2, 3]);
    Observed::new(observed, template.family())
}

struct Plant {
    observed: Observed,
    controller: StanceController,
    state: StanceState,
    reference: bool,
    map: DenseMatrix,
    output: Vec<Applied>,
    integrated_work: Vec<f64>,
}
fn gear(i: usize) -> f64 {
    if (i / 3).is_multiple_of(2) { 6. } else { -6. }
}
impl Plant {
    fn new(reference: bool) -> Self {
        let nominal = QuadrupedStanceController::new(
            PdGains { kp: 18., kd: 1.5 },
            PdGains { kp: 18., kd: 1.5 },
            PdGains { kp: 12., kd: 1. },
        );
        Self {
            observed: articulated_quadruped(),
            controller: StanceController::new(nominal, Length::new(0.25)),
            state: StanceState {
                q: std::array::from_fn(|j| Angle::new([0., 0.35, -0.70][j % 3] + 0.002 * j as f64)),
                qd: std::array::from_fn(|j| AngularVelocity::new(0.01 * (j as f64 - 5.))),
                reference: std::array::from_fn(|j| Angle::new([0.04, 0.41, -0.76][j % 3])),
            },
            reference,
            map: DenseMatrix::identity(12),
            output: Vec::new(),
            integrated_work: Vec::new(),
        }
    }
}

impl ControlLoop for Plant {
    fn acquire(&mut self) -> Result<Option<Sample>, Error> {
        let t = self.output.len() as u64;
        if t >= 16 {
            return Ok(None);
        }
        let mut s = sample(self.observed.clone(), t);
        if (4..13).contains(&t) {
            s.context.mode[1].loaded = false;
            s.context.mode[2].loaded = false;
        }
        if (8..10).contains(&t) {
            s.context.mode[0].phase = 1;
        }
        let output = self.controller.tick(
            &self.observed,
            symmetric::live(&self.observed),
            &s.context,
            &self.state,
            t,
        )?;
        assert!(output.refusal.is_none() && output.difference <= output.tolerance);
        s.base = Ok(if self.reference {
            output.unrestricted
        } else {
            output.proposed
        });
        s.law = self.controller.schedule().unwrap().report().controller.0;
        // A supported thigh and calf share a compliant drive. For x in
        // motor order, joint torque is R M x and speed is Mᵀ Rᵀ q̇.
        for leg in 0..4 {
            if s.context.mode[leg].loaded {
                let i = 3 * leg;
                s.allocation.set(i + 1, i + 1, 1.10);
                s.allocation.set(i + 2, i + 2, 1.08);
                s.allocation.set(i + 1, i + 2, 0.03);
                s.allocation.set(i + 2, i + 1, 0.03);
            }
        }
        let rate: Vec<_> = (0..12)
            .map(|i| gear(i) * self.state.qd[i].value())
            .collect();
        let shaft = s.allocation.transpose().matvec(&rate)?;
        s.drives = shaft.into_iter().map(drive).collect();
        self.map = s.allocation.clone();
        Ok(Some(s))
    }
    fn apply(&mut self, a: Applied) -> Result<(), Error> {
        let mut tau = self.map.matvec(&a.command.inner().torques_nm)?;
        let mut power = 0.;
        for (i, x) in tau.iter_mut().enumerate() {
            *x *= gear(i);
            power += *x * self.state.qd[i].value();
        }
        assert!((a.work.value() - power * DT).abs() <= TOLERANCE);
        let hip = SerialRevoluteChain {
            links: vec![PlanarLink {
                mass_kg: 0.4,
                inertia_com: 0.004,
                length_m: 0.08,
                com_x_m: 0.04,
                damping_nms: 0.02,
            }],
            gravity_mps2: 0.,
        };
        let sagittal = SerialRevoluteChain {
            links: vec![
                PlanarLink {
                    mass_kg: 1.2,
                    inertia_com: 0.012,
                    length_m: 0.22,
                    com_x_m: 0.11,
                    damping_nms: 0.04,
                },
                PlanarLink {
                    mass_kg: 0.8,
                    inertia_com: 0.008,
                    length_m: 0.22,
                    com_x_m: 0.11,
                    damping_nms: 0.03,
                },
            ],
            gravity_mps2: 9.80665,
        };
        let q = self.state.q.map(Angle::value);
        let qd = self.state.qd.map(AngularVelocity::value);
        let mut work = 0.;
        for leg in 0..4 {
            let i = 3 * leg;
            for (chain, r) in [(&hip, i..i + 1), (&sagittal, i + 1..i + 3)] {
                let (next, velocity, ledger) = integrate_chain_rk4_noether(
                    chain,
                    &q[r.clone()],
                    &qd[r.clone()],
                    &tau[r.clone()],
                    DT,
                )
                .unwrap();
                assert!(ledger.relative_residual.abs() < 1e-9);
                work += ledger.w_act_j;
                for (k, j) in r.enumerate() {
                    self.state.q[j] = Angle::new(next[k]);
                    self.state.qd[j] = AngularVelocity::new(velocity[k]);
                }
            }
        }
        self.integrated_work.push(work);
        self.output.push(a);
        Ok(())
    }
}

#[test]
fn quadruped_stance_closed_loop_replay() {
    let mut checked = Plant::new(false);
    let mut dense = Plant::new(true);
    AllocationController::new(BlockPolicy::Checked)
        .run(&mut checked)
        .unwrap();
    AllocationController::new(BlockPolicy::ReferenceOnly)
        .run(&mut dense)
        .unwrap();
    assert_eq!(checked.output.len(), 16);
    compare("quadruped-12dof", &checked.output, &dense.output);
    assert!(checked.output.iter().any(|a| a.work.value().abs() > 1e-8));
    for (t, (a, b)) in checked
        .integrated_work
        .iter()
        .zip(&dense.integrated_work)
        .enumerate()
    {
        assert!((a - b).abs() <= TOLERANCE);
        let tick = &checked.output[t];
        let first = matches!(t, 0 | 4 | 10 | 13);
        let identity = (8..10).contains(&t);
        let expected = if identity {
            Execution::Identity
        } else if first {
            Execution::Revalidated
        } else {
            Execution::Reduced
        };
        assert_eq!(tick.execution, expected);
        if matches!(t, 5..=7 | 11 | 12) {
            assert_eq!(tick.retained, [0, 3]);
        }
    }
    for i in 0..12 {
        assert!((checked.state.q[i].value() - dense.state.q[i].value()).abs() <= TOLERANCE);
        assert!((checked.state.qd[i].value() - dense.state.qd[i].value()).abs() <= TOLERANCE);
    }
}

#[test]
fn signed_intervals_follow_the_surviving_motor_signs() {
    let obs = robot(D2, 1, |key| key.actuators = vec![2, 1, 3, 0]);
    let mut seq = Vec::new();
    for t in 0..4 {
        let mut s = sample(obs.clone(), t);
        s.context.mode[1].loaded = false;
        s.context.mode[2].loaded = false;
        s.base = Ok(proposal(t, vec![0.25, -0.25, 0.125, -0.125]));
        // The surviving half-turn interchanges rows 0 and 1 and reverses
        // pitch. Its image of [-1,2] must be [-2,1].
        s.drives[0].active = Some(Interval {
            lower: Torque::new(-1.),
            upper: Torque::new(2.),
        });
        s.drives[1].active = if t < 2 {
            Some(Interval {
                lower: Torque::new(-2.),
                upper: Torque::new(1.),
            })
        } else {
            s.drives[0].active
        };
        seq.push(s);
    }
    let out = replay(seq.clone(), BlockPolicy::Checked).unwrap();
    compare(
        "signed-bounds",
        &out,
        &replay(seq, BlockPolicy::ReferenceOnly).unwrap(),
    );
    assert_eq!(out[1].retained, [0, 3]);
    assert_eq!(out[1].execution, Execution::Reduced);
    assert_eq!(out[2].execution, Execution::Identity);
    assert!(out[2].lost.contains(&(3, Breaker::JointLimits)));
}

#[test]
fn rhs_only_saturation_changes_and_slip_are_visible_on_the_boundary() {
    let mut seq = Vec::new();
    for t in 0..6 {
        let mut s = six(t);
        if t >= 2 {
            s.base = Ok(proposal(t, vec![7., 1., -1., 0., 0., 0.]));
        }
        if t >= 4 {
            s.context.mode[1].slipping = true;
        }
        seq.push(s);
    }
    let out = replay(seq.clone(), BlockPolicy::Checked).unwrap();
    compare(
        "synthetic-rhs",
        &out,
        &replay(seq, BlockPolicy::ReferenceOnly).unwrap(),
    );
    assert_eq!(out[1].execution, Execution::Reduced);
    assert_eq!(out[2].execution, Execution::Revalidated);
    assert_eq!(out[3].retained, [0, 6]);
    assert_eq!(out[3].execution, Execution::Reduced);
    assert_eq!(out[4].execution, Execution::Identity);
    assert!(out[4].slip);
    assert!(out[4].lost.contains(&(6, Breaker::Contacts)));
}

#[test]
fn operator_schedule_and_speed_limits_each_start_new_generations() {
    let mut seq = Vec::new();
    for t in 0..10 {
        let mut s = six(t);
        if t >= 2 {
            s.law = hash_blob(b"retuned-base-law");
        }
        if t >= 4 {
            for j in 0..6 {
                s.allocation.set(j, j, 1.25);
            }
        }
        if (6..8).contains(&t) {
            // At 220 rad/s the bus voltage leaves only 8 A headroom.
            s.drives[0].velocity = AngularVelocity::new(220.);
        }
        seq.push(s);
    }
    let out = replay(seq.clone(), BlockPolicy::Checked).unwrap();
    compare(
        "synthetic-operator",
        &out,
        &replay(seq, BlockPolicy::ReferenceOnly).unwrap(),
    );
    for i in (0..10).step_by(2) {
        assert_eq!(out[i].execution, Execution::Revalidated);
        assert_eq!(out[i + 1].execution, Execution::Reduced);
        assert_eq!(out[i].generation, 1 + i as u64 / 2);
        assert_eq!(out[i].key, out[i + 1].key);
        if i > 0 {
            assert_ne!(out[i - 1].key, out[i].key);
        }
    }
    assert_eq!(out[6].retained, [0, 6]);
    assert_eq!(out[8].key, out[4].key);
}

#[test]
fn exact_saturation_and_fixed_zero_faces_use_the_full_twin() {
    for command in [5., -5., 5. - 0.25 * TOLERANCE, 0.] {
        let mut next = six(1);
        let mut first = six(0);
        if command == 0. {
            for s in [&mut first, &mut next] {
                s.drives[0].active = Some(Interval {
                    lower: Torque::new(0.),
                    upper: Torque::new(0.),
                });
            }
        }
        next.base = Ok(proposal(1, vec![command, 1., 0., 0., 0., -1.]));
        let seq = vec![first, next];
        let out = replay(seq.clone(), BlockPolicy::Checked).unwrap();
        let dense = replay(seq, BlockPolicy::ReferenceOnly).unwrap();
        assert_eq!(out[1].command, dense[1].command);
        assert_ne!(out[1].execution, Execution::Reduced);
        assert_eq!(out[1].saturation, dense[1].saturation);
    }
}

#[test]
fn revoked_acquisition_consumes_time_but_issues_no_effort() {
    let mut controller = AllocationController::new(BlockPolicy::Checked);
    let mut sample = six(1);
    let stop = sample
        .observed
        .license(
            frob_sense::symmetry::guard::Current {
                observation: &sample.observation,
                family: hash_blob(b"denied"),
            },
            sample.observed.group().elements(),
        )
        .unwrap_err();
    sample.base = Err(stop.clone());
    let mut io = Replay {
        samples: VecDeque::from([six(0), sample.clone(), sample, six(1), six(2)]),
        output: Vec::new(),
    };
    for _ in 0..2 {
        assert_eq!(controller.run(&mut io), Err(Error::Refused(stop.clone())));
        assert_eq!(io.output.len(), 1);
    }
    assert_eq!(controller.run(&mut io), Err(Error::Revoked(Breaker::Stale)));
    controller.run(&mut io).unwrap();
    assert_eq!(io.output.len(), 2);
    assert_eq!(io.output[1].command.inner().tick, 2);
    assert_eq!(io.output[1].execution, Execution::Revalidated);
}

#[test]
fn a_zero_prime_cannot_mask_an_operator_defect_or_poor_conditioning() {
    for almost_commuting in [true, false] {
        let mut seq = vec![six(0), six(1)];
        for s in &mut seq {
            let mut rhs = vec![0.; 6];
            if almost_commuting {
                for i in 0..6 {
                    s.allocation.set(i, i, 0.01);
                }
                s.allocation.set(2, 2, 0.01 + 2e-14);
                if s.tick == 1 {
                    rhs[2] = 0.04;
                }
            } else {
                // Perfectly equivariant, tiny eigenvalue on the constant
                // mode. A zero first proposal cannot certify later RHSs.
                for i in 0..6 {
                    for j in 0..6 {
                        let identity = if i == j { 1. } else { 0. };
                        s.allocation.set(i, j, identity - (1. - 1e-6) / 6.);
                    }
                }
                if s.tick == 1 {
                    rhs.fill(4e-6);
                }
            }
            s.base = Ok(proposal(s.tick, rhs));
        }
        let checked = replay(seq.clone(), BlockPolicy::Checked).unwrap();
        let dense = replay(seq, BlockPolicy::ReferenceOnly).unwrap();
        compare("synthetic-forward-error", &checked, &dense);
        let loaded = &checked[1];
        assert_eq!(loaded.command, dense[1].command);
        assert!(loaded.factor_dims.is_empty());
        if almost_commuting {
            assert_eq!(loaded.execution, Execution::Dense(DenseReason::Commutator));
            assert!((loaded.command.inner().torques_nm[2] - 4.).abs() > 5e-12);
        } else {
            assert_eq!(
                loaded.execution,
                Execution::Dense(DenseReason::Conditioning)
            );
            assert!((loaded.command.inner().torques_nm[2] - 4.).abs() < 1e-8);
        }
    }
}

#[test]
fn small_motor_discrepancies_must_also_bound_total_work() {
    let mut seq = vec![six_fixture(0), six_fixture(1)];
    for s in &mut seq {
        // Artificially large integration window amplifies even sub-ulp
        // shaft uncertainty into uncertainty above the work budget.
        s.period = Time::new(1e6);
        if s.tick == 0 {
            s.base = Ok(proposal(0, vec![0.; 6]));
        }
    }
    let out = replay(seq.clone(), BlockPolicy::Checked).unwrap();
    let dense = replay(seq, BlockPolicy::ReferenceOnly).unwrap();
    assert_eq!(out[0].execution, Execution::Revalidated);
    assert_eq!(
        out[1].execution,
        Execution::Dense(DenseReason::Conditioning)
    );
    assert_eq!(out[1].work, dense[1].work);
    assert!(out[1].work.value().abs() > 1e3);
}

#[test]
fn proper_subgroup_narrow_active_bounds_do_not_hide_motor_cap_overload() {
    let obs = robot(D2, 1, |_| {});
    let active = Some(Interval {
        lower: Torque::new(-1.0),
        upper: Torque::new(1.0),
    });
    for (lane, interior, boundary, overloaded, active_face) in [
        (
            "proper-cap-pos",
            vec![2.5, 2.0, -2.0, -3.5],
            vec![5.0_f64.next_up(), 2.0, -2.0, -3.0],
            vec![6.0, 2.0, -2.0, -3.0],
            vec![1.0 + 0.25 * TOLERANCE, 2.0, -2.0, -3.0],
        ),
        (
            "proper-cap-neg",
            vec![3.5, 2.0, -2.0, -2.5],
            vec![3.0, 2.0, -2.0, (-5.0_f64).next_down()],
            vec![3.0, 2.0, -2.0, -6.0],
            vec![3.0, 2.0, -2.0, -1.0 - 0.25 * TOLERANCE],
        ),
    ] {
        let mut seq = Vec::with_capacity(5);
        for (tick, torques) in [
            (0, vec![2.0, 2.0, -2.0, -2.0]),
            (1, interior),
            (2, boundary),
            (3, overloaded),
            (4, active_face),
        ] {
            let mut s = sample(obs.clone(), tick);
            s.context.mode[1].loaded = false;
            s.context.mode[2].loaded = false;
            for d in &mut s.drives {
                d.active = active;
            }
            s.base = Ok(proposal(tick, torques));
            seq.push(s);
        }
        let checked = replay(seq.clone(), BlockPolicy::Checked).unwrap();
        let dense = replay(seq, BlockPolicy::ReferenceOnly).unwrap();
        assert_eq!(checked[0].retained, [0, 3]);
        assert_eq!(checked[0].generators, [3]);
        assert_eq!(checked[0].execution, Execution::Revalidated);
        assert_eq!(checked[0].generation, 1);
        assert_eq!(checked[0].factor_dims, [2, 2]);
        assert_eq!(checked[0].overload, 0);
        assert_eq!(checked[1].retained, [0, 3]);
        assert_eq!(checked[1].execution, Execution::Reduced);
        assert_eq!(checked[1].generation, 1);
        assert_eq!(checked[1].overload, 0);
        compare(lane, &checked, &dense);
        assert_eq!(checked[2].retained, [0, 3]);
        assert_eq!(checked[2].execution, Execution::Revalidated);
        assert_eq!(checked[2].generation, 2);
        assert_eq!(checked[2].factor_dims, [2, 2]);
        assert_eq!(checked[2].overload, 1);
        assert_eq!(checked[3].retained, [0, 3]);
        assert_eq!(checked[3].execution, Execution::Reduced);
        assert_eq!(checked[3].generation, 2);
        assert_eq!(checked[3].overload, 1);
        assert_eq!(checked[4].retained, [0, 3]);
        assert_eq!(checked[4].execution, Execution::Revalidated);
        assert_eq!(checked[4].generation, 3);
        assert_eq!(checked[4].factor_dims, [2, 2]);
        assert_eq!(checked[4].overload, 0);
    }
}
