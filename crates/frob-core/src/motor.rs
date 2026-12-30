//! Motors with their gears, a battery, and the account of the energy that a run moves, as plain numbers (RC2-16).
//!
//! `frob-actuate` fills these types from a card. Nothing here depends on a FrankenSim build. SI units, temperatures in
//! kelvin. A motor stands here as the direct-current motor that draws the same power from the same bus: the heat of its
//! winding is `R i²`, its torque `k i`, and no more than the voltage of the bus drives it. For a motor with three phases
//! those are the values from line to line, and its currents are 0.87 times the peak of a phase.

pub const ZERO_CELSIUS_K: f64 = 273.15;
/// Temperature of the surroundings of every motor, 25 °C.
pub const AMBIENT_K: f64 = 298.15;
/// A run whose account misses more than this share of the energy that it moved, or whose contacts made more than this
/// share, supports no statement about energy.
pub const MOST_MISSING: f64 = 0.01;
/// The same for what the time step of the simulation takes or makes. A free fall of 0.3 m at 2 ms has 0.8 %.
pub const MOST_STEPPED: f64 = 0.02;
/// A robot with motors is solved in steps of at most this length.
pub const LONGEST_STEP_S: f64 = 0.0005;
/// Nor may a step be longer than the time in which the vibration of a rotor on its gear goes on by this angle in radians.
/// A whole vibration then takes about eight steps.
pub const MOST_GEAR_PHASE: f64 = 0.8;
/// A step is cut into no more parts than this. A run whose gears vibrate faster still says that its energy is not known.
pub const MOST_PARTS: u32 = 64;

/// The longest step in seconds that a run with these motors may have.
///
/// Eight quadrupeds of 5 to 8 kg trotted for 4 s with three motors at four steps (RC2-16). At 2 ms the motors and the body
/// rang against each other: with qdd-m the step made up to 59 % of the energy, and one robot fell that stands at every
/// shorter step. At 1 ms qdd-l was still off by up to 3.7 %. At 0.5 ms no error was above 1.1 %.
#[must_use]
pub fn longest_step_s<'a>(motors: impl IntoIterator<Item = &'a Drivetrain>) -> f64 {
    let motors = motors.into_iter().map(Drivetrain::gear_rad_s);
    motors.fold(LONGEST_STEP_S, |s, fast| s.min(MOST_GEAR_PHASE / fast))
}

/// Into how many parts a step of `step_s` is cut so that none is longer than `longest_s`. It is a power of two, and at most
/// [`MOST_PARTS`].
#[must_use]
pub fn step_parts(step_s: f64, longest_s: f64) -> u32 {
    let mut parts = 1;
    while step_s > longest_s * f64::from(parts) && parts < MOST_PARTS {
        parts *= 2;
    }
    parts
}

/// A motor with its gear. The torque of the motor is `torque_constant * current`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drivetrain {
    pub rotor_inertia_kg_m2: f64,
    pub torque_constant_nm_a: f64,
    pub back_emf_v_s: f64,
    /// Of the winding at `resistance_at_k`, and its relative growth per kelvin.
    pub resistance_ohm: f64,
    pub resistance_at_k: f64,
    pub copper_per_k: f64,
    /// Relative loss of torque constant and back-EMF per kelvin above `resistance_at_k`.
    pub magnet_per_k: f64,
    pub inductance_q_h: f64,
    pub inductance_d_h: f64,
    pub pole_pairs: f64,
    pub peak_current_a: f64,
    pub continuous_current_a: f64,
    pub current_loop_hz: f64,
    /// Losses in the iron: a torque that opposes every turn, and one that grows with the speed.
    pub iron_nm: f64,
    pub eddy_nm_s: f64,
    /// Friction at the rotor: dry, on breaking away, the speed that separates the two, and viscous.
    pub coulomb_nm: f64,
    pub breakaway_nm: f64,
    pub stribeck_rad_s: f64,
    pub viscous_nm_s: f64,
    /// Turns of the rotor per turn of the joint.
    pub ratio: f64,
    pub stiffness_nm_rad: f64,
    pub damping_nm_s: f64,
    /// Half of the free play at the joint.
    pub half_backlash_rad: f64,
    /// Share of the power that passes the gear when the motor drives the joint, and when the joint drives the motor.
    pub efficiency_forward: f64,
    pub efficiency_back: f64,
    /// From the winding to the surroundings.
    pub thermal_k_w: f64,
    pub heat_capacity_j_k: f64,
    /// The motor gives up current from the first temperature on and has none left at the second.
    pub derate_k: f64,
    pub hottest_k: f64,
    /// Share of the heat of gear and bearings that ends in the winding.
    pub gear_heat_share: f64,
    /// Voltage of the ideal supply when no battery is given.
    pub supply_v: f64,
}

impl Drivetrain {
    /// Current of the motor for a torque at the joint, without any loss.
    #[must_use]
    pub fn current_for(&self, joint_nm: f64) -> f64 {
        joint_nm / (self.torque_constant_nm_a * self.ratio)
    }

    /// The same motor with its currents cut so that it gives at most `joint_nm` at the joint.
    #[must_use]
    pub fn limited_to(mut self, joint_nm: f64) -> Self {
        let most = self.current_for(joint_nm);
        self.peak_current_a = self.peak_current_a.min(most);
        self.continuous_current_a = self.continuous_current_a.min(self.peak_current_a);
        self
    }

    /// Angular frequency at which the rotor vibrates on its gear while the joint stands still.
    #[must_use]
    pub fn gear_rad_s(&self) -> f64 {
        (self.stiffness_nm_rad / self.rotor_inertia_kg_m2).sqrt() / self.ratio
    }

    /// Largest torque at the joint, without any loss.
    #[must_use]
    pub fn peak_nm(&self) -> f64 {
        self.peak_current_a * self.torque_constant_nm_a * self.ratio
    }

    /// Temperature of a winding that starts at `start_k` and carries a current whose mean square is `square_a2` for
    /// `seconds`, or for ever. Only the heat of the winding itself counts, and its resistance grows with it. For ever is
    /// `f64::INFINITY` when each kelvin adds more heat than the motor sheds.
    #[must_use]
    pub fn warmed(&self, start_k: f64, square_a2: f64, seconds: Option<f64>) -> f64 {
        // C dT/dt = R0 (1 + a (T - T0)) i² - (T - Ta) / Rth  =  C (base + slope T)
        let heat = self.resistance_ohm * square_a2;
        let shed = 1. / self.thermal_k_w;
        let base = (heat * (1. - self.copper_per_k * self.resistance_at_k) + shed * AMBIENT_K)
            / self.heat_capacity_j_k;
        let slope = (heat * self.copper_per_k - shed) / self.heat_capacity_j_k;
        match seconds {
            None if slope < 0. => -base / slope,
            None => f64::INFINITY,
            Some(t) if (slope * t).abs() < 1e-12 => start_k + (base + slope * start_k) * t,
            Some(t) => start_k + (base / slope + start_k) * (slope * t).exp_m1(),
        }
    }
}

/// A battery behind one resistance. Its open-circuit voltage grows linearly with the charge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub empty_v: f64,
    pub full_v: f64,
    pub resistance_ohm: f64,
    /// Usable energy.
    pub capacity_wh: f64,
    /// The battery gives no more current than keeps the bus above this.
    pub cutoff_v: f64,
    /// A resistor on the bus burns what would lift the voltage above this, or charge faster than `charge_a`.
    pub clamp_v: f64,
    pub discharge_a: f64,
    pub charge_a: f64,
}

/// How warm and how full a run starts.
#[derive(Clone, Debug, PartialEq)]
pub struct MotorStart {
    /// Share of the usable energy that is in the battery.
    pub charge: f64,
    /// Winding of each motor in the order of [`MotorSet::joints`]. Empty means [`AMBIENT_K`] for all.
    pub winding_k: Vec<f64>,
}

impl Default for MotorStart {
    fn default() -> Self {
        Self {
            charge: 1.,
            winding_k: Vec::new(),
        }
    }
}

/// The motors of a robot. A driven joint that is not listed keeps its ideal drive.
#[derive(Clone, Debug, PartialEq)]
pub struct MotorSet {
    pub joints: Vec<(String, Drivetrain)>,
    /// `None` is a supply that holds its voltage and takes back everything.
    pub battery: Option<Battery>,
    pub start: MotorStart,
}

/// A place that energy goes to or comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// The chemical energy of the battery, or the ideal supply.
    Battery,
    PackResistance,
    BrakeResistor,
    Copper,
    Core,
    Gear,
    /// Bearings of the motors, and the damping of the joints that the file states.
    Friction,
    /// Contacts, joint stops, and dry friction of the joints that the file states.
    Contact,
    /// Links and rotors.
    Kinetic,
    Potential,
    /// Springs of the joints, twist of the gears, and the magnetic field of the windings.
    Spring,
    /// What the time step of the simulation takes away or makes, on the body and between the motors and the body.
    Integration,
    /// Ideal drives, pushes, tendons and fluids.
    Outside,
}

impl Line {
    pub const ALL: [Self; 13] = [
        Self::Battery,
        Self::PackResistance,
        Self::BrakeResistor,
        Self::Copper,
        Self::Core,
        Self::Gear,
        Self::Friction,
        Self::Contact,
        Self::Kinetic,
        Self::Potential,
        Self::Spring,
        Self::Integration,
        Self::Outside,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Battery => "battery",
            Self::PackResistance => "pack-resistance",
            Self::BrakeResistor => "brake-resistor",
            Self::Copper => "copper",
            Self::Core => "core",
            Self::Gear => "gear",
            Self::Friction => "friction",
            Self::Contact => "contact",
            Self::Kinetic => "kinetic",
            Self::Potential => "potential",
            Self::Spring => "spring",
            Self::Integration => "integration",
            Self::Outside => "outside",
        }
    }
}

/// The energy that went into each [`Line`], in joules, and negative where it came from. If nothing is missing, the lines
/// add up to zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flow([f64; Line::ALL.len()]);

impl Flow {
    pub fn add(&mut self, line: Line, joules: f64) {
        self.0[line as usize] += joules;
    }

    #[must_use]
    pub const fn get(&self, line: Line) -> f64 {
        self.0[line as usize]
    }

    #[must_use]
    pub fn sum(&self) -> f64 {
        self.0.iter().sum()
    }

    /// Half of what all lines gave and took.
    #[must_use]
    pub fn moved(&self) -> f64 {
        self.0.iter().map(|x| x.abs()).sum::<f64>() / 2.
    }
}

/// Why the battery could not give what the motors asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brownout {
    Empty,
    /// Its limit of current.
    Current,
    /// The lowest voltage of the bus.
    Voltage,
}

impl Brownout {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Current => "current-limit",
            Self::Voltage => "lowest-voltage",
        }
    }
}

/// Something that a run ran into.
#[derive(Clone, Debug, PartialEq)]
pub enum MotorEvent {
    /// The battery throttled every motor.
    Brownout {
        why: Brownout,
        bus_v: f64,
        current_a: f64,
    },
    /// A winding became so warm that its motor gives up current.
    Derated { joint: String },
    /// A winding reached its limit, and its motor gives nothing.
    TooHot { joint: String },
    /// A motor was asked for more than its largest current, or for more than the voltage can drive.
    CurrentLimit { joint: String },
}

impl MotorEvent {
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Brownout { .. } => "brownout",
            Self::Derated { .. } => "derated",
            Self::TooHot { .. } => "too-hot",
            Self::CurrentLimit { .. } => "current-limit",
        }
    }
}

/// What one motor did in a run.
#[derive(Clone, Debug, PartialEq)]
pub struct JointAccount {
    pub joint: String,
    /// Drawn from the bus, less what went back.
    pub electrical_j: f64,
    pub copper_j: f64,
    pub core_j: f64,
    pub gear_j: f64,
    pub friction_j: f64,
    /// Work of the gear on the joint, less what the joint gave back.
    pub shaft_j: f64,
    pub peak_current_a: f64,
    /// Time integral of the square of the current.
    pub square_a2_s: f64,
    pub winding_k: f64,
    pub hottest_k: f64,
}

/// The account of a run from its start.
#[derive(Clone, Debug, PartialEq)]
pub struct EnergyAccount {
    pub seconds: f64,
    pub flow: Flow,
    /// Sum over the steps of [`Flow::moved`].
    pub moved_j: f64,
    /// Heat that the windings hold above their start. It is part of the losses and no line of its own.
    pub heat_stored_j: f64,
    pub joints: Vec<JointAccount>,
    /// Driven joints that have no motor. What they gave stands under [`Line::Outside`].
    pub ideal: Vec<String>,
    /// Charge of the battery at the end, and the lowest voltage of the bus.
    pub battery: Option<(f64, f64)>,
    /// First step of each kind of event for each motor, counted from 1, in order.
    pub events: Vec<(u64, MotorEvent)>,
}

impl EnergyAccount {
    /// What the lines miss, as a share of the energy that the run moved.
    #[must_use]
    pub fn residual(&self) -> f64 {
        share(self.flow.sum(), self.moved_j)
    }

    /// What the time step took or made, as a share of the energy that the run moved.
    #[must_use]
    pub fn integration(&self) -> f64 {
        share(self.flow.get(Line::Integration), self.moved_j)
    }

    /// Energy that contacts made and did not take back, as the same share.
    #[must_use]
    pub fn made_by_contacts(&self) -> f64 {
        share(-self.flow.get(Line::Contact), self.moved_j).max(0.)
    }

    /// Why this account supports no statement about energy, if it supports none.
    #[must_use]
    pub fn doubt(&self) -> Option<String> {
        let percent = |x: f64| 100. * x.abs();
        if self.residual().abs() > MOST_MISSING {
            return Some(format!(
                "the account misses {:.2} % of the energy that the run moved; at most {} % may be missing",
                percent(self.residual()),
                percent(MOST_MISSING)
            ));
        }
        if self.made_by_contacts() > MOST_MISSING {
            return Some(format!(
                "the contacts made {:.2} % of the energy that the run moved; at most {} % is allowed",
                percent(self.made_by_contacts()),
                percent(MOST_MISSING)
            ));
        }
        if self.integration().abs() > MOST_STEPPED {
            return Some(format!(
                "the time step took or made {:.2} % of the energy that the run moved; at most {} % is allowed, and a shorter step has less",
                percent(self.integration()),
                percent(MOST_STEPPED)
            ));
        }
        (!self.ideal.is_empty()).then(|| {
            format!(
                "no motor is given for {}, so what the run drew is not known",
                self.ideal.join(", ")
            )
        })
    }

    /// Hottest winding of the run and its joint.
    #[must_use]
    pub fn hottest(&self) -> Option<(&str, f64)> {
        self.joints
            .iter()
            .map(|j| (j.joint.as_str(), j.hottest_k))
            .max_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Energy taken from the battery or the supply, less what went back.
    #[must_use]
    pub fn drawn_j(&self) -> f64 {
        -self.flow.get(Line::Battery)
    }
}

fn share(part: f64, whole: f64) -> f64 {
    if part == 0. { 0. } else { part / whole }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn motor() -> Drivetrain {
        Drivetrain {
            rotor_inertia_kg_m2: 1e-4,
            torque_constant_nm_a: 0.1,
            back_emf_v_s: 0.1,
            resistance_ohm: 0.2,
            resistance_at_k: 298.15,
            copper_per_k: 0.00393,
            magnet_per_k: 0.,
            inductance_q_h: 1e-4,
            inductance_d_h: 1e-4,
            pole_pairs: 14.,
            peak_current_a: 40.,
            continuous_current_a: 12.,
            current_loop_hz: 1500.,
            iron_nm: 0.01,
            eddy_nm_s: 2e-5,
            coulomb_nm: 0.01,
            breakaway_nm: 0.015,
            stribeck_rad_s: 2.,
            viscous_nm_s: 4e-5,
            ratio: 9.,
            stiffness_nm_rad: 10_000.,
            damping_nm_s: 1.5,
            half_backlash_rad: 0.,
            efficiency_forward: 0.95,
            efficiency_back: 0.93,
            thermal_k_w: 1.5,
            heat_capacity_j_k: 100.,
            derate_k: 368.15,
            hottest_k: 403.15,
            gear_heat_share: 0.25,
            supply_v: 48.,
        }
    }

    #[test]
    fn a_joint_limit_becomes_a_limit_of_current() {
        let m = motor();
        assert!((m.peak_nm() - 36.).abs() < 1e-12); // 40 A · 0.1 Nm/A · 9
        let cut = m.limited_to(9.);
        assert!((cut.peak_current_a - 10.).abs() < 1e-12);
        assert!((cut.continuous_current_a - 10.).abs() < 1e-12);
        assert_eq!(m.limited_to(100.), m);
    }

    #[test]
    fn a_step_is_short_enough_for_every_gear() {
        // sqrt(10000 / 1e-4) / 9 = 1111 rad/s: 0.72 ms go by for 0.8 rad, and the general limit of 0.5 ms is shorter.
        let slow = motor();
        assert!((slow.gear_rad_s() - 1e4 / 9.).abs() < 1e-9);
        let parts = |motors: &[&Drivetrain], step_s| {
            step_parts(step_s, longest_step_s(motors.iter().copied()))
        };
        assert_eq!(parts(&[&slow], 0.002), 4);
        assert_eq!(parts(&[&slow], 0.0005), 1);
        assert_eq!(parts(&[&slow], 0.0006), 2);
        // Four times as fast: 0.18 ms, and the next power of two gives 0.125 ms.
        let fast = Drivetrain {
            stiffness_nm_rad: 160_000.,
            ..motor()
        };
        assert_eq!(parts(&[&fast], 0.002), 16);
        assert_eq!(parts(&[&slow, &fast], 0.002), 16, "the fastest decides");
        let rigid = Drivetrain {
            stiffness_nm_rad: 1e12,
            ..motor()
        };
        assert_eq!(parts(&[&rigid], 0.002), MOST_PARTS);
        assert_eq!(step_parts(0.002, f64::INFINITY), 1);
    }

    #[test]
    fn a_winding_warms_as_worked_out_by_hand() {
        // Without growth of the resistance: 10 A in 0.2 ohm are 20 W, 30 K above the surroundings after a long time, with
        // a time constant of 150 s.
        let plain = Drivetrain {
            copper_per_k: 0.,
            ..motor()
        };
        let end = plain.warmed(AMBIENT_K, 100., None);
        assert!((end - AMBIENT_K - 30.).abs() < 1e-9, "{end}");
        let after = plain.warmed(AMBIENT_K, 100., Some(150.));
        assert!((after - AMBIENT_K - 30. * (1. - (-1f64).exp())).abs() < 1e-9);
        // With it, the end satisfies T = Ta + Rth i² R(T).
        let m = motor();
        let end = m.warmed(AMBIENT_K, 100., None);
        let back = AMBIENT_K + 1.5 * 100. * 0.2 * (1. + 0.00393 * (end - 298.15));
        assert!((end - back).abs() < 1e-9 && end > AMBIENT_K + 30.);
        assert!((m.warmed(AMBIENT_K, 100., Some(1e5)) - end).abs() < 1e-9);
        // A winding that is warmer than its end cools down to it.
        assert!(m.warmed(380., 100., Some(50.)) < 380.);
        assert!((m.warmed(380., 0., None) - AMBIENT_K).abs() < 1e-9);
        // 1.5 K/W · i² · 0.2 ohm · 0.00393 / K = 1 at 848 A²: above, it never settles.
        assert!(m.warmed(AMBIENT_K, 840., None).is_finite());
        assert_eq!(m.warmed(AMBIENT_K, 850., None), f64::INFINITY);
        assert!(m.warmed(AMBIENT_K, 850., Some(10.)).is_finite());
    }

    #[test]
    fn an_account_adds_up_and_says_what_is_missing() {
        let mut flow = Flow::default();
        flow.add(Line::Battery, -10.);
        flow.add(Line::Copper, 6.);
        flow.add(Line::Potential, 4.);
        assert_eq!((flow.sum(), flow.moved()), (0., 10.));
        let mut account = EnergyAccount {
            seconds: 1.,
            flow,
            moved_j: 10.,
            heat_stored_j: 6.,
            joints: Vec::new(),
            ideal: Vec::new(),
            battery: None,
            events: Vec::new(),
        };
        assert_eq!(account.doubt(), None);
        assert_eq!(account.drawn_j(), 10.);
        account.flow.add(Line::Copper, -0.2);
        assert!((account.residual() + 0.02).abs() < 1e-12);
        assert!(account.doubt().unwrap().contains("misses 2.00 %"));
        account.flow.add(Line::Copper, 0.35);
        account.flow.add(Line::Contact, -0.15);
        assert!(account.doubt().unwrap().contains("contacts made 1.50 %"));
        account.flow.add(Line::Contact, 0.15);
        account.flow.add(Line::Copper, -0.15);
        account.flow.add(Line::Integration, -0.25);
        account.flow.add(Line::Copper, 0.25);
        assert!(account.doubt().unwrap().contains("made 2.50 %"));
        account.flow.add(Line::Integration, 0.25);
        account.flow.add(Line::Copper, -0.25);
        account.ideal.push("knee".into());
        assert!(account.doubt().unwrap().contains("knee"));
    }

    #[test]
    fn every_line_has_its_own_name_and_place() {
        for (i, line) in Line::ALL.into_iter().enumerate() {
            assert_eq!(line as usize, i);
            let same = Line::ALL.iter().filter(|l| l.name() == line.name());
            assert_eq!(same.count(), 1);
        }
    }
}
