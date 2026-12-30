//! Motors with gears, windings and one battery in the place of ideal drives, and the account of the energy that a run
//! moves (RC2-16).
//!
//! The engine integrates every rotor along the way that its joint really went. The torque that the joint felt during the
//! step and the one of that second pass differ a little. That is an error of the time step, and the account books it as
//! [`Line::Integration`]. [`EnergyAccount::residual`] is what else is missing.
use super::drive::{InputKind, SceneInput};
use super::{
    JointKind, RefereeRefusal, RefereeRefusalKind, RefereeScene, Se3, Vec3, WorldCommand,
    WorldStepReport, upstream,
};
use crate::mechanism::Effort;
use crate::motor::{
    AMBIENT_K, Battery, Brownout, Drivetrain, EnergyAccount, Flow, JointAccount, Line, MotorEvent,
    MotorSet,
};
use fs_io::mjcf::MjcfActuatorKind;
use fs_mbd::articulated::BaseState;
use fs_mbd::articulated::joint_dynamics::mechanical_energy;
use fs_runtime::robotics_world::{
    CoggingHarmonic, ComplianceLaw, DrivetrainCommand, DrivetrainSpec, DrivetrainState,
    DrivetrainStepReceipt, MotorFrictionParams, PmsmMotorParams, RoboticsWorld, SharedDcBusReceipt,
    SharedDcBusSpec, SharedDcBusState, TransmissionKind,
};

/// The engine divides a step at most this often to follow a rotor on the spring of its gear.
const SUBSTEPS: usize = 64;
/// A battery with this share of its charge left is empty.
const AT_LIMIT: f64 = 1e-6;

/// One motor of the scene. Its place in the list is the engine's index.
#[derive(Debug, Clone)]
struct Motor {
    dof: usize,
    qpos: usize,
    link: usize,
    /// Its control input, and the range that the file gives this input.
    input: usize,
    range: Option<[f64; 2]>,
    kind: InputKind,
    drive: Drivetrain,
}

impl Motor {
    /// A drive closes its loop on the encoder of the motor, and the engine follows that loop within the step.
    fn command(&self, input: f64) -> DrivetrainCommand {
        let input = self
            .range
            .map_or(input, |[low, high]| input.clamp(low, high));
        let loop_on = |target_q, target_qd, kp_joint, kd_joint| DrivetrainCommand::MotorEncoderPd {
            target_q,
            target_qd,
            kp_joint,
            kd_joint,
            ff_torque: 0.,
        };
        match self.kind {
            InputKind::Effort { gear } => DrivetrainCommand::JointTorque(gear * input),
            InputKind::Speed { gain } => loop_on(0., input, 0., gain),
            InputKind::Position { stiffness, damping } => loop_on(input, 0., stiffness, damping),
        }
    }
}

/// Spring of a joint that the file states.
#[derive(Debug, Clone, Copy)]
struct Spring {
    dof: usize,
    qpos: usize,
    stiffness: f64,
    rest: f64,
}

/// What the motors of a scene are, and what they did since its start.
#[derive(Debug, Clone)]
pub(super) struct Motors {
    set: MotorSet,
    motors: Vec<Motor>,
    /// The inputs as they were before the motors took over.
    inputs: Vec<SceneInput>,
    /// Damping of the joints that the file states.
    damping: Vec<(usize, f64)>,
    springs: Vec<Spring>,
    /// Whether anything beside the motors, the contacts and that damping can do work on the robot.
    others: bool,
    pub(super) book: Book,
}

/// The part that changes from step to step. A checkpoint of the scene holds it too.
#[derive(Debug, Clone)]
pub(super) struct Book {
    step: u64,
    before: Option<Energies>,
    /// Speeds of the joints at the start of the step, and what weight and rotation ask of them there.
    speeds: Vec<f64>,
    bias: Vec<f64>,
    /// Booked between two steps.
    pending: Flow,
    start_k: Vec<f64>,
    account: EnergyAccount,
}

/// Energy that the robot and its motors hold in one state.
#[derive(Debug, Clone, Copy, Default)]
struct Energies {
    links: f64,
    potential: f64,
    rotors: f64,
    /// In gears and windings.
    springs: f64,
}

/// The state of the motors that a mission can judge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotorReading {
    /// The warmest winding at present.
    pub winding_k: f64,
    /// Voltage of the bus and charge of the battery, where the robot has one.
    pub battery: Option<(f64, f64)>,
}

fn refused(reason: impl Into<String>) -> RefereeRefusal {
    RefereeRefusal::new(
        RefereeRefusalKind::InvalidParameter { field: "motors" },
        reason,
    )
}

fn motor_spec(d: &Drivetrain) -> DrivetrainSpec {
    let (forward, back) = if frob_core::planted!(crate::planted::CATALOG, "nc-2909") {
        (1., 1.)
    } else {
        (d.efficiency_forward, d.efficiency_back)
    };
    DrivetrainSpec {
        motor: PmsmMotorParams {
            rotor_inertia_kg_m2: d.rotor_inertia_kg_m2,
            torque_constant_nm_per_a: d.torque_constant_nm_a,
            back_emf_v_s_per_rad: d.back_emf_v_s,
            phase_resistance_ohm: d.resistance_ohm,
            q_inductance_h: d.inductance_q_h,
            d_inductance_h: d.inductance_d_h,
            pole_pairs: d.pole_pairs,
            bus_voltage_v: d.supply_v,
            peak_current_a: d.peak_current_a,
            continuous_current_a: d.continuous_current_a,
            magnetic_saturation_current_a: 0.,
            current_loop_bandwidth_hz: d.current_loop_hz,
            max_field_weakening_current_a: 0.,
            iron_loss_nm: d.iron_nm,
            eddy_loss_nms_rad: d.eddy_nm_s,
            cogging: [CoggingHarmonic::default(); 2],
            cogging_count: 0,
            copper_alpha_per_k: d.copper_per_k,
            magnet_alpha_per_k: d.magnet_per_k,
            t_ref_k: d.resistance_at_k,
            r_th_k_per_w: d.thermal_k_w,
            c_th_j_per_k: d.heat_capacity_j_k,
            t_amb_k: AMBIENT_K,
            t_derate_start_k: d.derate_k,
            t_shutdown_k: d.hottest_k,
            gear_heat_fraction: d.gear_heat_share,
        },
        friction: MotorFrictionParams {
            coulomb_nm: d.coulomb_nm,
            static_nm: d.breakaway_nm,
            stribeck_vel_rad_s: d.stribeck_rad_s,
            viscous_nms_rad: d.viscous_nm_s,
            grease_temp_beta_per_k: 0.,
            t_ref_k: AMBIENT_K,
        },
        transmission: TransmissionKind::PlanetaryQdd {
            ratio: d.ratio,
            compliance: ComplianceLaw::Cubic {
                k1: d.stiffness_nm_rad,
                k3: 0.,
            },
            structural_damping: d.damping_nm_s,
            backlash_half_rad: d.half_backlash_rad,
            efficiency_fwd: forward,
            efficiency_back: back,
            mesh_ripple_order: 0.,
            mesh_ripple_fraction: 0.,
            peak_torque_nm: None,
        },
        holding_brake_torque_nm: 0.,
        motor_encoder_bits: 0,
        output_encoder_bits: 0,
        max_substeps: SUBSTEPS,
    }
}

fn bus_spec(b: &Battery) -> SharedDcBusSpec {
    SharedDcBusSpec {
        v_empty_v: b.empty_v,
        v_full_v: b.full_v,
        internal_resistance_ohm: b.resistance_ohm,
        capacity_wh: b.capacity_wh,
        v_min_cutoff_v: b.cutoff_v,
        v_regen_clamp_v: b.clamp_v,
        max_discharge_current_a: b.discharge_a,
        max_charge_current_a: b.charge_a,
    }
}

/// The engine books the friction of the bearings and what the gear takes of the power as one. The second part follows
/// from the efficiency.
fn gear_loss(d: &Drivetrain, r: &DrivetrainStepReceipt) -> f64 {
    let lost = if r.is_backdriving {
        1. - d.efficiency_back
    } else {
        1. / d.efficiency_forward - 1.
    };
    (lost * r.output_mechanical_work_j.abs()).min(r.friction_dissipated_j)
}

/// The engine finds the voltage of the bus by halving, so it meets the limit that holds only nearly. The nearer one of
/// the two counts, as a share of the limit.
fn brownout(b: &Battery, now: SharedDcBusState, r: &SharedDcBusReceipt) -> Brownout {
    let current_left = b.discharge_a - r.pack_current_a;
    let voltage_left = r.bus_voltage_v - b.cutoff_v;
    if now.soc_fraction <= AT_LIMIT {
        Brownout::Empty
    } else if current_left * b.cutoff_v <= voltage_left * b.discharge_a {
        Brownout::Current
    } else {
        Brownout::Voltage
    }
}

impl Motors {
    fn fresh_book(set: &MotorSet, ideal: Vec<String>) -> Book {
        let start_k: Vec<f64> = (0..set.joints.len())
            .map(|i| set.start.winding_k.get(i).copied().unwrap_or(AMBIENT_K))
            .collect();
        let joint = |((joint, _), &start): (&(String, Drivetrain), &f64)| JointAccount {
            joint: joint.clone(),
            electrical_j: 0.,
            copper_j: 0.,
            core_j: 0.,
            gear_j: 0.,
            friction_j: 0.,
            shaft_j: 0.,
            peak_current_a: 0.,
            square_a2_s: 0.,
            winding_k: start,
            hottest_k: start,
        };
        Book {
            step: 0,
            before: None,
            speeds: Vec::new(),
            bias: Vec::new(),
            pending: Flow::default(),
            account: EnergyAccount {
                seconds: 0.,
                flow: Flow::default(),
                moved_j: 0.,
                heat_stored_j: 0.,
                joints: set.joints.iter().zip(&start_k).map(joint).collect(),
                ideal,
                battery: set.battery.map(|b| {
                    let open = b.empty_v + (b.full_v - b.empty_v) * set.start.charge;
                    (set.start.charge, open)
                }),
                events: Vec::new(),
            },
            start_k,
        }
    }

    /// The inputs as a controller sees them.
    pub(super) fn inputs(&self) -> &[SceneInput] {
        &self.inputs
    }

    /// The largest effort of each joint that has a motor.
    pub(super) fn limits(&self) -> impl Iterator<Item = (usize, Effort)> {
        let limit = |m: &Motor| (m.link, Effort::Limit(m.drive.peak_nm()));
        self.motors.iter().map(limit)
    }

    /// Notes something the first time that it happens.
    fn event(&mut self, event: MotorEvent) {
        let known = self
            .book
            .account
            .events
            .iter()
            .any(|(_, e)| match (e, &event) {
                (MotorEvent::Brownout { .. }, MotorEvent::Brownout { .. }) => true,
                (a, b) => a == b,
            });
        if !known {
            self.book.account.events.push((self.book.step, event));
        }
    }

    /// What contacts, stops and dry friction took in a step beyond the work that the engine books for them. The engine
    /// takes the speed at the end of the step for that work, so a blow that stops a body does none, and what it takes shows
    /// as a `loss` of the step. That loss is half of all impulses times the change of speed. What the other forces have in it
    /// is known, and the rest is that of the contacts.
    fn caught(&self, world: &RoboticsWorld, loss: f64, h: f64) -> f64 {
        let (force, v) = (world.last_qfrc_actuator(), world.qvel());
        let gained = |dof: usize| v[dof] - self.book.speeds[dof];
        let mut others: f64 = (0..v.len())
            .map(|i| gained(i) * (force[i] - self.book.bias[i]))
            .sum();
        for &(dof, damping) in &self.damping {
            others -= gained(dof) * damping * v[dof];
        }
        let mut own = 0.;
        for s in &self.springs {
            others -= gained(s.dof) * s.stiffness * (world.qpos()[s.qpos] - s.rest);
            own += 0.5 * s.stiffness * (h * v[s.dof]).powi(2);
        }
        loss - own - 0.5 * h * others
    }

    fn book_step(
        &mut self,
        scene: &RefereeScene,
        report: &WorldStepReport,
        h: f64,
    ) -> Result<(), RefereeRefusal> {
        let after = scene.energies(self)?;
        let before = self.book.before.replace(after).unwrap_or(after);
        self.book.step += 1;
        let mut flow = std::mem::take(&mut self.book.pending);
        let world = &scene.scene.world;
        let bus = world.last_shared_dc_bus_receipt();
        let throttled = bus.is_some_and(|b| b.brownout_limited);

        // The motors, from the current to the joint.
        let (mut heat, mut felt, mut given, mut drawn) = (0., 0., 0., 0.);
        for (i, motor) in self.motors.clone().iter().enumerate() {
            let missing = || upstream("a motor has no record of the step");
            let r = world.last_drivetrain_receipt(i).ok_or_else(missing)?;
            let state = world.drivetrain_state(i).ok_or_else(missing)?;
            let d = &motor.drive;
            felt += h * world.last_qfrc_actuator()[motor.dof] * world.qvel()[motor.dof];
            given += r.output_mechanical_work_j;
            drawn += r.electrical_input_j;
            let in_gear = gear_loss(d, &r);
            let gear = in_gear + r.structural_damping_dissipated_j + r.hysteresis_dissipated_j;
            let friction = r.friction_dissipated_j - in_gear;
            if !frob_core::planted!(crate::planted::CATALOG, "nc-2907") {
                flow.add(Line::Copper, r.copper_loss_j);
            }
            flow.add(Line::Core, r.core_loss_j);
            flow.add(Line::Gear, gear);
            flow.add(Line::Friction, friction);
            heat += d.heat_capacity_j_k * (state.winding_temp_k - self.book.start_k[i]);

            let joint = &mut self.book.account.joints[i];
            joint.electrical_j += r.electrical_input_j;
            joint.copper_j += r.copper_loss_j;
            joint.core_j += r.core_loss_j;
            joint.gear_j += gear;
            joint.friction_j += friction;
            joint.shaft_j += r.output_mechanical_work_j;
            joint.peak_current_a = joint.peak_current_a.max(r.motor_current_a.abs());
            let resistance = d.resistance_ohm
                * (1. + d.copper_per_k * (state.winding_temp_k - d.resistance_at_k));
            joint.square_a2_s += r.copper_loss_j / resistance;
            joint.winding_k = state.winding_temp_k;
            joint.hottest_k = joint.hottest_k.max(state.winding_temp_k);
            let name = joint.joint.clone();
            if state.winding_temp_k >= d.derate_k {
                self.event(MotorEvent::Derated {
                    joint: name.clone(),
                });
            }
            if state.winding_temp_k >= d.hottest_k {
                self.event(MotorEvent::TooHot {
                    joint: name.clone(),
                });
            }
            // In a brownout every motor is cut, and that is the battery's doing.
            if r.voltage_limited && !throttled {
                self.event(MotorEvent::CurrentLimit { joint: name });
            }
        }

        // The battery, or the ideal supply.
        match (self.set.battery, bus, world.shared_dc_bus_state()) {
            (Some(battery), Some(r), Some(now)) => {
                let mut stored = r.pack_chemical_delta_j;
                if stored > 0. && frob_core::planted!(crate::planted::CATALOG, "nc-2908") {
                    stored = -stored;
                }
                flow.add(Line::Battery, stored);
                flow.add(Line::PackResistance, r.pack_joule_loss_j);
                flow.add(Line::BrakeResistor, r.brake_chopper_dissipated_j);
                if let Some((charge, lowest)) = &mut self.book.account.battery {
                    *charge = now.soc_fraction;
                    *lowest = lowest.min(r.bus_voltage_v);
                }
                if throttled {
                    self.event(MotorEvent::Brownout {
                        why: brownout(&battery, now, &r),
                        bus_v: r.bus_voltage_v,
                        current_a: r.pack_current_a,
                    });
                }
            }
            (None, ..) => flow.add(Line::Battery, -drawn),
            _ => return Err(upstream("the battery has no record of the step")),
        }

        // The body. Its own record is exact for the step that the engine made. How far the energy of the new state is from
        // that is the error of the time step.
        let e = &report.metric_receipt.energy;
        let damped = |&(dof, damping): &(usize, f64)| h * damping * world.qvel()[dof].powi(2);
        let damped: f64 = self.damping.iter().map(damped).sum();
        let (links, potential) = (
            after.links - before.links,
            after.potential - before.potential,
        );
        let stepped = e.kinetic_change_j - e.bias_work_j;
        let caught = if e.constraint_work_j == 0. {
            0.
        } else {
            self.caught(world, e.numerical_loss_j - e.gyro_numerical_loss_j, h)
        };
        flow.add(Line::Contact, caught - e.constraint_work_j);
        flow.add(Line::Friction, damped);
        flow.add(Line::Kinetic, links + after.rotors - before.rotors);
        flow.add(Line::Potential, potential);
        flow.add(
            Line::Spring,
            e.spring_passive_change_j + after.springs - before.springs,
        );
        flow.add(
            Line::Integration,
            e.numerical_loss_j - caught - (links + potential - stepped),
        );
        flow.add(Line::Integration, given - felt);
        if self.others {
            // Who else did work cannot be read from the engine. It is what the body has and nobody named so far gave.
            let named = felt + e.constraint_work_j - damped - e.numerical_loss_j;
            flow.add(Line::Outside, named - stepped - e.spring_passive_change_j);
        }

        let account = &mut self.book.account;
        account.seconds += h;
        account.moved_j += flow.moved();
        for line in Line::ALL {
            account.flow.add(line, flow.get(line));
        }
        account.heat_stored_j = heat;
        Ok(())
    }
}

impl RefereeScene {
    /// Puts motors in the place of the ideal drives of the joints that `set` lists, and joins them to its battery. A
    /// limit of effort that the file states becomes a limit of the current. The other joints keep their drives.
    ///
    /// # Errors
    /// Names a joint that a motor cannot drive, and numbers that the engine refuses.
    pub fn attach_motors(&mut self, set: &MotorSet) -> Result<(), RefereeRefusal> {
        if self.motors.is_some() {
            return Err(refused("the robot has its motors already"));
        }
        let warm = set.start.winding_k.len();
        if set.joints.is_empty() || (warm != 0 && warm != set.joints.len()) {
            return Err(refused(format!(
                "{} motors with {warm} temperatures",
                set.joints.len()
            )));
        }
        let inputs = self.inputs().map_err(refused)?;
        let drives = self.drives().map_err(refused)?;
        let mut motors: Vec<Motor> = Vec::with_capacity(set.joints.len());
        for (joint, drive) in &set.joints {
            let (link, qpos, dof) = self.scalar_joint(joint)?;
            if self.scene.world.model().links()[link].joint().kind() != JointKind::Revolute {
                return Err(refused(format!(
                    "the joint `{joint}` slides; a motor turns"
                )));
            }
            if motors.iter().any(|m| m.link == link) {
                return Err(refused(format!("the joint `{joint}` has two motors")));
            }
            let of_joint = |(_, i): &(usize, &SceneInput)| i.link as usize == link;
            let mut found = inputs.iter().enumerate().filter(of_joint);
            let (Some((input, of)), None) = (found.next(), found.next()) else {
                return Err(refused(format!(
                    "the joint `{joint}` needs exactly one drive for a motor to replace"
                )));
            };
            let drive = match drives[link].0.most() {
                Some([back, forth]) if back.min(forth) > 0. => drive.limited_to(back.min(forth)),
                Some(_) => {
                    return Err(refused(format!(
                        "the drive of the joint `{joint}` pushes one way only; a motor turns both ways"
                    )));
                }
                None => *drive,
            };
            motors.push(Motor {
                dof,
                qpos,
                link,
                input,
                range: self
                    .scene
                    .actuator_specs
                    .get(input)
                    .filter(|a| a.ctrl_limited)
                    .and_then(|a| a.ctrl_range),
                kind: of.kind,
                drive,
            });
        }
        for (motor, (joint, _)) in motors.iter().zip(&set.joints) {
            self.silence(motor.input)?;
            self.scene
                .world
                .set_joint_actuator_frc_range(motor.link, None)
                .map_err(upstream)?;
            // The inertia that the file gives the joint is that of the rotor of its ideal drive. The motor brings its own.
            let world = &mut self.scene.world;
            if world.model().links()[motor.link]
                .joint()
                .dynamics()
                .armature()
                > 0.
            {
                world
                    .set_link_joint_armature_damping(motor.link, Some(0.), None)
                    .map_err(upstream)?;
            }
            self.scene
                .add_joint_drivetrain_by_name(joint, motor_spec(&motor.drive))
                .map_err(upstream)?;
        }
        if let Some(battery) = &set.battery {
            self.scene
                .set_shared_dc_bus(bus_spec(battery), set.start.charge)
                .map_err(upstream)?;
        }

        let model = self.scene.world.model();
        let (mut damping, mut springs) = (Vec::new(), Vec::new());
        let fluid = self.scene.world.fluid_medium();
        let mut others = inputs.len() > motors.len()
            || self.scene.tendon_count() > 0
            || fluid.density_kg_m3 != 0.
            || fluid.viscosity_pa_s != 0.;
        for (i, link) in model.links().iter().enumerate() {
            let joint = link.joint();
            let passive = joint.dynamics();
            others |= passive.damping_poly() != [0.; 2];
            if passive.damping() > 0. {
                match model.dof_adr(i) {
                    Some(dof) if joint.is_scalar() => damping.push((dof, passive.damping())),
                    _ => others = true,
                }
            }
            if let (true, Some(dof), Some(qpos)) = (
                joint.is_scalar() && passive.stiffness() > 0.,
                model.dof_adr(i),
                model.qpos_adr(i),
            ) {
                springs.push(Spring {
                    dof,
                    qpos,
                    stiffness: passive.stiffness(),
                    rest: passive.spring_ref(),
                });
            }
        }
        let has_motor = |i: usize| motors.iter().any(|m| m.input == i);
        let names = self.facts.controls.iter().enumerate();
        let ideal = names.filter(|(i, _)| !has_motor(*i));
        let ideal = ideal.map(|(_, name)| name.clone()).collect();
        self.motors = Some(Motors {
            book: Motors::fresh_book(set, ideal),
            set: set.clone(),
            motors,
            inputs,
            damping,
            springs,
            others,
        });
        self.start_motors()
    }

    /// The joints whose drive a motor can replace: they turn, and exactly one input acts on them.
    ///
    /// # Errors
    /// A drive that no controller could use either.
    pub fn driven_joints(&self) -> Result<Vec<String>, RefereeRefusal> {
        let inputs = self.inputs().map_err(refused)?;
        let links = self.scene.world.model().links();
        let turns = |i: usize| links[i].joint().kind() == JointKind::Revolute;
        let one = |i: usize| {
            inputs
                .iter()
                .filter(|input| input.link as usize == i)
                .count()
                == 1
        };
        let named = self.scene.joint_link_by_name.iter();
        let mut driven: Vec<_> = named.filter(|(_, i)| turns(**i) && one(**i)).collect();
        driven.sort_by_key(|(_, i)| **i);
        Ok(driven.into_iter().map(|(name, _)| name.clone()).collect())
    }

    /// Switches off a drive that a motor replaces.
    fn silence(&mut self, input: usize) -> Result<(), RefereeRefusal> {
        let Some(actuator) = self.scene.actuator_specs.get(input) else {
            // A servo of a robot whose file has no drives.
            let servo = &mut self.servos[input - self.scene.actuator_specs.len()];
            (servo.kp, servo.kd) = (0., 0.);
            return Ok(());
        };
        let (kind, bias) = (actuator.kind, actuator.bias_type.clone());
        let biased = bias.is_some_and(|b| b != "none");
        if kind == MjcfActuatorKind::General
            && biased
            && actuator.bias_prm.get(1).is_some_and(|kp| *kp != 0.)
        {
            return Err(refused(
                "a motor cannot replace a `general` drive with a position in its bias; write it as `position`",
            ));
        }
        self.scene.set_actuator_gain(input, 0.).map_err(upstream)?;
        if kind == MjcfActuatorKind::Position || (kind == MjcfActuatorKind::General && biased) {
            self.scene.set_actuator_kv(input, 0.).map_err(upstream)?;
        }
        Ok(())
    }

    /// Gives motors and battery the state that a run starts with. The engine renews them at every new start: cold, and
    /// with the rotors turning along with their joints.
    pub(super) fn start_motors(&mut self) -> Result<(), RefereeRefusal> {
        let Some(motors) = &mut self.motors else {
            return Ok(());
        };
        let ideal = std::mem::take(&mut motors.book.account.ideal);
        motors.book = Motors::fresh_book(&motors.set, ideal);
        let start = motors.book.start_k.clone();
        for (i, start) in start.into_iter().enumerate() {
            let state = self.scene.drivetrain_state(i);
            let state = state.ok_or_else(|| upstream("a motor has no state"))?;
            let warm = DrivetrainState {
                winding_temp_k: start,
                ..state
            };
            self.scene.set_drivetrain_state(i, warm).map_err(upstream)?;
        }
        Ok(())
    }

    /// Hands each motor its command for the next step.
    pub(super) fn command_motors(&mut self, control: &[f64]) -> Result<(), RefereeRefusal> {
        let Some(motors) = &mut self.motors else {
            return Ok(());
        };
        for (i, motor) in motors.motors.iter().enumerate() {
            self.scene
                .set_drivetrain_command(i, motor.command(control[motor.input]))
                .map_err(upstream)?;
        }
        motors.book.speeds = self.scene.world.qvel().to_vec();
        motors.book.bias = self.scene.world.bias_forces().map_err(upstream)?;
        if motors.book.before.is_none() {
            let now = self.energies_now()?;
            if let Some(motors) = &mut self.motors {
                motors.book.before = Some(now);
            }
        }
        Ok(())
    }

    /// Steps a robot whose drives are servos of ours, or motors in their place.
    pub(super) fn step_servos(
        &mut self,
        h: f64,
        command: &WorldCommand,
    ) -> Result<WorldStepReport, RefereeRefusal> {
        if self.motors.is_some() {
            self.scene.world.step_drivetrains(h, command)
        } else {
            self.scene.step(h, command)
        }
        .map_err(upstream)
    }

    /// Books the step that was just made.
    pub(super) fn book_motors(
        &mut self,
        report: &WorldStepReport,
        h: f64,
    ) -> Result<(), RefereeRefusal> {
        let Some(mut motors) = self.motors.take() else {
            return Ok(());
        };
        let booked = motors.book_step(self, report, h);
        self.motors = Some(motors);
        booked
    }

    /// Where each motor turns with a joint, and the inertia of its rotor there.
    pub(super) fn rotors(&self) -> Vec<(usize, f64)> {
        let motors = self.motors.iter().flat_map(|motors| &motors.motors);
        let reflected = |m: &Drivetrain| m.ratio * m.ratio * m.rotor_inertia_kg_m2;
        motors.map(|m| (m.dof, reflected(&m.drive))).collect()
    }

    /// Changes the speeds of all joints at once and leaves everything else as it is: the engine would renew windings,
    /// currents and battery with the state. The rotors jump along with their joints.
    pub(super) fn jump_to(&mut self, v: &[f64]) -> Result<(), RefereeRefusal> {
        let before = match &self.motors {
            Some(_) => Some(self.energies_now()?),
            None => None,
        };
        let count = self.scene.drivetrain_count();
        let states: Vec<_> = (0..count).map(|i| self.scene.drivetrain_state(i)).collect();
        let bus = self.scene.shared_dc_bus_state();
        let world = &mut self.scene.world;
        let (time, q) = (world.time_s(), world.qpos().to_vec());
        let old = world.qvel().to_vec();
        world.reset_state(time, &q, v).map_err(upstream)?;
        let Some(motors) = &self.motors else {
            return Ok(());
        };
        for (i, (motor, state)) in motors.motors.iter().zip(states).enumerate() {
            let state = state.ok_or_else(|| upstream("a motor has no state"))?;
            let jump = motor.drive.ratio * (v[motor.dof] - old[motor.dof]);
            let next = DrivetrainState {
                motor_vel_rad_s: state.motor_vel_rad_s + jump,
                ..state
            };
            self.scene.set_drivetrain_state(i, next).map_err(upstream)?;
        }
        if let Some(bus) = bus {
            self.scene.set_shared_dc_bus_state(bus).map_err(upstream)?;
        }
        let after = self.energies_now()?;
        if let (Some(motors), Some(before)) = (&mut self.motors, before) {
            let given = after.links + after.rotors - before.links - before.rotors;
            motors.book.pending.add(Line::Kinetic, given);
            motors.book.pending.add(Line::Outside, -given);
            motors.book.before = Some(after);
        }
        Ok(())
    }

    fn energies_now(&self) -> Result<Energies, RefereeRefusal> {
        match &self.motors {
            Some(motors) => self.energies(motors),
            None => Ok(Energies::default()),
        }
    }

    fn energies(&self, motors: &Motors) -> Result<Energies, RefereeRefusal> {
        let world = &self.scene.world;
        let [x, y, z] = world.config().gravity_world;
        let still = BaseState::stationary(Se3::identity());
        let body = mechanical_energy(
            world.model(),
            still,
            world.qpos(),
            world.qvel(),
            Vec3::new(x, y, z),
        )
        .map_err(upstream)?;
        let mut out = Energies {
            links: body.total_kinetic_j,
            potential: body.gravity_potential_j,
            ..Energies::default()
        };
        for (i, motor) in motors.motors.iter().enumerate() {
            let missing = || upstream("a motor has no state");
            let spec = world.drivetrain_spec(i).ok_or_else(missing)?;
            let state = world.drivetrain_state(i).ok_or_else(missing)?;
            let (q, v) = (world.qpos()[motor.qpos], world.qvel()[motor.dof]);
            let gear = spec.evaluate_output(&state, q, v).map_err(upstream)?;
            let half = |a: f64, x: f64| 0.5 * a * x * x;
            out.rotors += half(motor.drive.rotor_inertia_kg_m2, state.motor_vel_rad_s);
            out.springs += gear.elastic_stored_j
                + gear.hysteresis_stored_j
                + half(motor.drive.inductance_q_h, state.motor_current_a);
        }
        Ok(out)
    }

    /// The account of the energy since the start, if the robot has motors.
    #[must_use]
    pub fn energy_account(&self) -> Option<&EnergyAccount> {
        self.motors.as_ref().map(|m| &m.book.account)
    }

    /// The motors that the robot has.
    #[must_use]
    pub fn motor_set(&self) -> Option<&MotorSet> {
        self.motors.as_ref().map(|m| &m.set)
    }

    /// How warm the windings are and what the battery holds.
    #[must_use]
    pub fn motor_reading(&self) -> Option<MotorReading> {
        self.motors.as_ref()?;
        let world = &self.scene.world;
        let windings = (0..world.drivetrain_count()).filter_map(|i| world.drivetrain_state(i));
        Some(MotorReading {
            winding_k: windings.map(|s| s.winding_temp_k).fold(0., f64::max),
            battery: world
                .shared_dc_bus_state()
                .map(|b| (b.bus_voltage_v, b.soc_fraction)),
        })
    }

    /// The state of the motors and the battery that the digest of a scene covers.
    pub(super) fn motor_state(scene: &super::LoadedRoboticsScene) -> Option<Vec<f64>> {
        let count = scene.drivetrain_count();
        if count == 0 {
            return None;
        }
        let mut out = Vec::with_capacity(5 * count + 2);
        for s in (0..count).filter_map(|i| scene.drivetrain_state(i)) {
            out.extend([
                s.motor_pos_rad,
                s.motor_vel_rad_s,
                s.motor_current_a,
                s.hysteresis_z,
            ]);
            if !frob_core::planted!(crate::planted::CATALOG, "nc-2910") {
                out.push(s.winding_temp_k);
            }
        }
        if let Some(bus) = scene.shared_dc_bus_state() {
            out.extend([bus.soc_fraction, bus.bus_voltage_v]);
        }
        Some(out)
    }
}
