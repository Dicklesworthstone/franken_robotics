//! G1 direct gate filters for the M1 actuator and lifted-spring checks.
//! The individual constructions can run today. The full referee suites
//! still belong to their recording Beads, even after every plant fires.
use std::f64::consts::{PI, TAU};

use frob_actuate::{
    phs::{MotorPhsElement, MotorPhsState},
    thermal::ThermalModel,
};
use frob_conformance::{
    compendium::d4::{self, ThermalNodeParams, ThermalRegime},
    control_runner::{ControlEval, ka3_constructions},
    known_answers::conventions_to_skeleton_controls::eval_ka_257,
    tiers::{Budget, Ctx, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable},
};
use frob_core::qty::{
    AngularVelocity, Current, HeatCapacity, Inductance, MomentOfInertia, Resistance, Temperature,
    ThermalResistance, Time, Torque, TorqueConstant, Voltage,
};
use frob_lie::{LieGroup, So2};

fn clean(ctx: &Ctx, number: u16) -> Result<(), String> {
    let key = format!("ka_{number}");
    let path = ctx
        .workspace_root
        .join("crates/frob-conformance/fixtures/ka3_controls")
        .join(format!("{key}.toml"));
    let plant =
        std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let input = plant.replacen("mode = \"planted\"", "mode = \"clean\"", 1);
    if input == plant {
        return Err(format!("KA-{number}: missing planted mode"));
    }
    match ka3_constructions::evaluate(&ctx.workspace_root, &key, &input) {
        ControlEval::DidNotFail { .. } => Ok(()),
        other => Err(format!("KA-{number} clean evaluation: {other:?}")),
    }
}

fn pending(result: Result<(), String>, remaining: &str) -> Outcome {
    match result {
        Err(detail) => Outcome::fail(detail),
        Ok(()) => Outcome::Obligation {
            reason: remaining.into(),
        },
    }
}

fn motor(ctx: &Ctx) -> Result<(), String> {
    clean(ctx, 183)?;
    let motor = MotorPhsElement {
        inductance: Inductance::new(0.01),
        resistance: Resistance::new(1.),
        torque_constant: TorqueConstant::new(0.1),
        rotor_inertia: MomentOfInertia::new(0.01),
    };
    // Balance shaft torque at the midpoint to hold the rotor stationary.
    // The locked circuit then has the independent RL solution below.
    let mut state = MotorPhsState {
        current: Current::new(0.),
        rotor_speed: AngularVelocity::new(0.),
    };
    let dt = Time::new(0.0001);
    let impedance = 2. * motor.inductance.value() / dt.value();
    for step in 1..=100 {
        let mid_current =
            (24. + impedance * state.current.value()) / (impedance + motor.resistance.value());
        let load = Torque::new(motor.torque_constant.value() * mid_current);
        let report = motor.step_implicit_midpoint(state, Voltage::new(24.), load, dt);
        let residual = report.power_balance_residual.value();
        state = report.next_state;
        if !report.structurally_passive
            || !residual.is_finite()
            || residual.abs() > 1e-9
            || !state.rotor_speed.value().is_finite()
            || state.rotor_speed.value().abs() > 1e-12
        {
            return Err(format!("locked rotor at step {step}: {report:?}"));
        }
    }
    let (current, tau) = d4::motor_axis_locked_rotor_current(24., 1., 0.01, 0.01);
    let measured = state.current.value();
    if tau == 0.01 && (measured - current).abs() <= current * 0.01 {
        Ok(())
    } else {
        Err(format!(
            "locked rotor at {tau} s: {measured} A, expected {current} A"
        ))
    }
}

fn winding() -> Result<(), String> {
    // BD-072's 20 A example and KA-185's 40 A example use different cards.
    let card = ThermalModel {
        winding_resistance: Resistance::new(0.20),
        thermal_resistance: ThermalResistance::new(1.25),
        heat_capacity: HeatCapacity::new(120.),
        ambient_temp: Temperature::new(298.15),
        derate_start_temp: Temperature::new(398.15),
        max_temp: Temperature::new(428.15),
    };
    let constant = card.steady_state_temperature(Current::new(20.)).value();
    let params = ThermalNodeParams {
        c_th: card.heat_capacity.value(),
        g_th: card.thermal_resistance.value().recip(),
        r_0: card.winding_resistance.value(),
        alpha: 0.00393,
        t_0: card.ambient_temp.value(),
        t_amb: card.ambient_temp.value(),
    };
    let corrected = d4::thermal_runaway_analysis(&params, 20.);
    let limit = card.max_temp.value();
    if let ThermalRegime::Stable { t_eq, .. } = corrected.regime
        && (constant - 398.15).abs() < 1e-10
        && constant < limit
        && t_eq > limit
        && (t_eq - (298.15 + 80. / 0.4856)).abs() < 1e-10
    {
        Ok(())
    } else {
        Err(format!(
            "20 A constant-resistance T={constant} K, corrected {corrected:?}"
        ))
    }
}

fn spring() -> Result<(), String> {
    if eval_ka_257()? != "turns=1" {
        return Err("KA-257 lost the branch-cut crossing".into());
    }
    let half = So2::from_angle(PI).map_err(|e| format!("{e:?}"))?;
    let full = half.compose(half).map_err(|e| format!("{e:?}"))?;
    let restore = |turns| {
        So2::try_from_unit_complex(full.cos(), full.sin(), turns).map_err(|e| format!("{e:?}"))
    };
    let angle = restore(full.turns())?.lifted_angle();
    let lost = restore(0)?.lifted_angle();
    let energy = |x: f64| 0.25 * x * x;
    if full.turns() == 1
        && (angle - TAU).abs() <= 1e-12
        && lost.abs() <= 1e-12
        && (energy(angle) - energy(lost) - PI * PI).abs() <= 1e-12
        && (-0.5 * angle + PI).abs() <= 1e-12
    {
        Ok(())
    } else {
        Err(format!(
            "lifted spring: {full:?}, restored {angle}, without turns {lost}"
        ))
    }
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let electrical = Entry {
        id: "actuator:locked_rotor@referee",
        tier: Tier::G1KnownAnswers,
        site: Site::Referee,
        gates: &["GATE-SINEW-01"],
        controls: &["NC-1451"],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |ctx| pending(motor(ctx), "N15a-24 requires the full motor response suite"),
    };
    entries.extend([
        electrical,
        Entry {
            id: "actuator:breakaway_and_backlash@referee",
            gates: &["GATE-SINEW-04"],
            controls: &["NC-1449", "NC-1450"],
            run: |ctx| {
                pending(
                    clean(ctx, 181).and_then(|()| clean(ctx, 182)),
                    "N15b-37 requires all six stepped friction and transmission cases",
                )
            },
            ..electrical
        },
        Entry {
            id: "actuator:thermal_runaway@referee",
            gates: &["GATE-SINEW-05"],
            controls: &["NC-1453"],
            run: |ctx| {
                pending(
                    clean(ctx, 185),
                    "BD-072 requires the full thermal trajectory and tangency checks",
                )
            },
            ..electrical
        },
        Entry {
            id: "actuator:winding_limit@host",
            site: Site::Host,
            gates: &["GATE-SINEW-05"],
            controls: &[],
            run: |_| {
                pending(
                    winding(),
                    "N15a-26 requires the verb and sizing refusals on the worked cards",
                )
            },
            ..electrical
        },
        Entry {
            id: "actuator:lifted_spring@referee",
            gates: &["GATE-MARROW-06"],
            controls: &["NC-1895", "NC-1896"],
            run: |_| {
                pending(
                    spring(),
                    "N13-36 requires the snapshot campaign and single-turn encoder witness",
                )
            },
            ..electrical
        },
    ]);
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
