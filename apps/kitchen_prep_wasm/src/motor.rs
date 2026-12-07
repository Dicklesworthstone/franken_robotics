//! The prep equipment's induction motors: FrankenSim's squirrel-cage machine (`fs-phs`
//! `circuit::induction`, Krause's flux equations with the machine's own magnetic energy, copper and
//! bearing heat), its parameters solved from the motor's nameplate, and the winding's thermal node and
//! protector.
//!
//! **Parameters.** The per-phase T equivalent circuit (stator resistance and leakage, magnetizing
//! reactance, referred rotor leakage and resistance) is solved by Newton's method so that, at the
//! nameplate's rated speed, the machine draws the nameplate's input current at its power factor,
//! delivers its rated output plus friction and windage, and its breakdown torque stands in the
//! nameplate's ratio to the rated torque. Leakage is split 40/60 stator/rotor, the IEEE 112 split for
//! NEMA design B. The power-invariant two-axis machine takes per-phase impedances unchanged.
//!
//! **Estimates, named.**
//! - Nameplate figures of each appliance's motor are typical of its class (see each appliance).
//! - A small motor's core loss is not a separate term in FrankenSim's machine; the fit carries it in
//!   the stator resistance, so it heats the winding as core loss heats the stator.
//! - A single-phase capacitor-run motor is represented by the balanced machine of the same rating:
//!   its run capacitor balances the windings near rated load, not at start.
//! - Resistances are fitted at 75 C and follow copper (stator) and aluminium (cage) with temperature.
//! - Friction and windage are a speed-linear bearing drag in FrankenSim's machine.
//! - Two thermal nodes: the winding (copper, 12 % of the motor's mass at 385 J/(kg K)) and the frame
//!   (the rest at 470 J/(kg K)). At rated losses the winding stands 25 K over the frame and the frame
//!   55 K over the room, 80 K in all (NEMA MG 1, class B); the frame's fan cooling falls to a quarter at
//!   standstill. Copper heat goes to the winding, bearing heat to the frame. The protector sits on the
//!   winding: it opens at 130 C and recloses at 90 C.
//! - The stator is bolted to the frame: its reaction momentum goes to the ground after each step.
//! - A contactor opening the stator leaves no stator current: the rotor coasts against its load.

use core::f64::consts::PI;

use fs_phs::SolveBudget;
use fs_phs::circuit::induction::{
    InductionMotor, InductionMotorParameters, PreparedInductionMotor, phase_voltage_to_alpha_beta,
};

/// A motor's nameplate and build.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nameplate {
    /// Rated shaft output [W].
    pub rated_output_w: f64,
    /// Line-to-line rms voltage of the balanced machine [V].
    pub line_voltage_v: f64,
    /// Rated supply frequency [Hz].
    pub frequency_hz: f64,
    /// Pole pairs.
    pub pole_pairs: u32,
    /// Rated speed [rpm].
    pub rated_speed_rpm: f64,
    /// Full-load efficiency.
    pub efficiency: f64,
    /// Full-load power factor.
    pub power_factor: f64,
    /// Breakdown torque over rated torque.
    pub breakdown_torque_ratio: f64,
    /// Friction and windage at rated speed, as a fraction of rated output.
    pub friction_windage_fraction: f64,
    /// Rotor inertia [kg m^2].
    pub rotor_inertia_kg_m2: f64,
    /// Motor mass [kg], for its thermal capacity.
    pub mass_kg: f64,
}

/// The per-phase equivalent circuit at 75 C [ohm].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EquivalentCircuit {
    pub rs_ohm: f64,
    pub rr_ohm: f64,
    pub xls_ohm: f64,
    pub xlr_ohm: f64,
    pub xm_ohm: f64,
}

#[derive(Clone, Copy)]
struct C(f64, f64);
impl C {
    fn add(self, o: C) -> C {
        C(self.0 + o.0, self.1 + o.1)
    }
    fn mul(self, o: C) -> C {
        C(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
    fn div(self, o: C) -> C {
        let d = o.0 * o.0 + o.1 * o.1;
        C((self.0 * o.0 + self.1 * o.1) / d, (self.1 * o.0 - self.0 * o.1) / d)
    }
    fn abs2(self) -> f64 {
        self.0 * self.0 + self.1 * self.1
    }
}

impl EquivalentCircuit {
    /// Input impedance at slip `s`.
    fn input(&self, s: f64) -> (C, C) {
        let zr = C(self.rr_ohm / s, self.xlr_ohm);
        let jxm = C(0.0, self.xm_ohm);
        let par = jxm.mul(zr).div(jxm.add(zr));
        // Rotor share of the stator current: jXm / (jXm + Zr).
        (C(self.rs_ohm, self.xls_ohm).add(par), jxm.div(jxm.add(zr)))
    }

    /// Air-gap power [W] at slip `s` and phase voltage `v_ph`.
    fn air_gap_w(&self, s: f64, v_ph: f64) -> f64 {
        let (z, share) = self.input(s);
        let i = C(v_ph, 0.0).div(z);
        let ir = i.mul(share);
        3.0 * ir.abs2() * self.rr_ohm / s
    }

    /// Steady input power [W], electromagnetic torque [N m] and phase current [A] at slip `s`.
    pub fn steady(&self, s: f64, v_ph: f64, omega_sync_mech: f64) -> (f64, f64, f64) {
        let (z, _) = self.input(s);
        let i = C(v_ph, 0.0).div(z);
        let p_in = 3.0 * v_ph * i.0;
        (p_in, self.air_gap_w(s, v_ph) / omega_sync_mech, i.abs2().sqrt())
    }

    /// Breakdown torque [N m] by the Thevenin equivalent seen by the rotor.
    fn breakdown_torque_nm(&self, v_ph: f64, omega_sync_mech: f64) -> f64 {
        let jxm = C(0.0, self.xm_ohm);
        let zs = C(self.rs_ohm, self.xls_ohm);
        let vth = C(v_ph, 0.0).mul(jxm).div(zs.add(jxm));
        let zth = jxm.mul(zs).div(zs.add(jxm));
        let x = zth.1 + self.xlr_ohm;
        3.0 * vth.abs2() / (2.0 * omega_sync_mech * (zth.0 + (zth.0 * zth.0 + x * x).sqrt()))
    }
}

impl Nameplate {
    fn phase_voltage_v(&self) -> f64 {
        self.line_voltage_v / 3.0_f64.sqrt()
    }

    fn omega_sync_mech(&self) -> f64 {
        2.0 * PI * self.frequency_hz / f64::from(self.pole_pairs)
    }

    fn rated_slip(&self) -> f64 {
        1.0 - self.rated_speed_rpm * 2.0 * PI / 60.0 / self.omega_sync_mech()
    }

    /// Rated input [W].
    #[must_use]
    pub fn rated_input_w(&self) -> f64 {
        self.rated_output_w / self.efficiency
    }

    /// Rated phase current [A].
    #[must_use]
    pub fn rated_phase_current_a(&self) -> f64 {
        self.rated_input_w() / (3.0 * self.phase_voltage_v() * self.power_factor)
    }

    /// Solve the equivalent circuit (see the module note).
    ///
    /// # Errors
    /// The nameplate is out of range, or Newton's method does not converge.
    pub fn equivalent_circuit(&self) -> Result<EquivalentCircuit, String> {
        let s = self.rated_slip();
        if !(s > 0.0 && s < 0.2 && self.efficiency > 0.2 && self.efficiency < 1.0)
            || !(self.power_factor > 0.2 && self.power_factor < 1.0 && self.breakdown_torque_ratio > 1.2)
        {
            return Err(format!("nameplate {self:?} is not an induction motor's"));
        }
        let v = self.phase_voltage_v();
        let i = self.rated_phase_current_a();
        let zmag = v / i;
        let target = C(zmag * self.power_factor, zmag * (1.0 - self.power_factor.powi(2)).sqrt());
        let p_mech = self.rated_output_w * (1.0 + self.friction_windage_fraction);
        let ws = self.omega_sync_mech();
        let circuit = |x: [f64; 4]| EquivalentCircuit {
            rs_ohm: x[0].exp(),
            rr_ohm: x[1].exp(),
            xls_ohm: 0.4 * x[2].exp(),
            xlr_ohm: 0.6 * x[2].exp(),
            xm_ohm: x[3].exp(),
        };
        let residual = |x: [f64; 4]| -> [f64; 4] {
            let c = circuit(x);
            let (z, _) = c.input(s);
            let pag = c.air_gap_w(s, v);
            let t_rated = pag / ws;
            [
                (z.0 - target.0) / zmag,
                (z.1 - target.1) / zmag,
                ((1.0 - s) * pag - p_mech) / p_mech,
                (c.breakdown_torque_nm(v, ws) / t_rated - self.breakdown_torque_ratio)
                    / self.breakdown_torque_ratio,
            ]
        };
        // Start from the losses and currents the nameplate implies: stator resistance from the stator's
        // share of the losses, rotor resistance from the slip power at about the active current,
        // magnetizing reactance from most of the reactive current, leakage from the breakdown torque.
        let pag = p_mech / (1.0 - s);
        let rs0 = ((self.rated_input_w() - pag) / (3.0 * i * i)).max(0.01 * zmag);
        let ir = i * self.power_factor;
        let rr0 = (s * pag / (3.0 * ir * ir)).max(0.005 * zmag);
        let sin_phi = (1.0 - self.power_factor.powi(2)).sqrt();
        let xm0 = v / (0.8 * i * sin_phi).max(1e-9);
        let t_max = self.breakdown_torque_ratio * pag / ws;
        let sum = 3.0 * v * v / (2.0 * ws * t_max);
        let x0 = ((sum - rs0).powi(2) - rs0 * rs0).max((0.05 * zmag).powi(2)).sqrt();
        let norm = |r: [f64; 4]| r.iter().map(|v| v * v).sum::<f64>().sqrt();
        let newton = |mut x: [f64; 4]| -> Option<[f64; 4]> {
            let mut r = residual(x);
            for _ in 0..200 {
                if norm(r) < 1e-12 {
                    return Some(x);
                }
                let mut jac = [[0.0; 4]; 4];
                for k in 0..4 {
                    let mut xp = x;
                    xp[k] += 1e-7;
                    let rp = residual(xp);
                    for m in 0..4 {
                        jac[m][k] = (rp[m] - r[m]) / 1e-7;
                    }
                }
                let dx = solve4(jac, r.map(|v| -v))?;
                let mut step = 1.0;
                loop {
                    let xn = [0, 1, 2, 3].map(|k| x[k] + step * dx[k]);
                    let rn = residual(xn);
                    if rn.iter().all(|v| v.is_finite()) && norm(rn) < norm(r) {
                        x = xn;
                        r = rn;
                        break;
                    }
                    step *= 0.5;
                    if step < 1e-6 {
                        return None;
                    }
                }
            }
            None
        };
        let starts = [
            [rs0.ln(), rr0.ln(), x0.ln(), xm0.ln()],
            [(0.08 * zmag).ln(), (0.06 * zmag).ln(), (0.15 * zmag).ln(), (1.8 * zmag).ln()],
        ];
        for start in starts {
            if let Some(x) = newton(start) {
                return Ok(circuit(x));
            }
        }
        Err(format!("equivalent circuit did not converge for {self:?}"))
    }
}

fn solve4(mut a: [[f64; 4]; 4], mut b: [f64; 4]) -> Option<[f64; 4]> {
    for col in 0..4 {
        let piv = (col..4).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col].abs() < 1e-300 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for row in col + 1..4 {
            let f = a[row][col] / a[col][col];
            for k in col..4 {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = [0.0; 4];
    for row in (0..4).rev() {
        let s: f64 = (row + 1..4).map(|k| a[row][k] * x[k]).sum();
        x[row] = (b[row] - s) / a[row][row];
    }
    Some(x)
}

/// What feeds the stator over a step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Supply {
    /// Whether the contactor (or drive) is closed.
    pub on: bool,
    /// Supply frequency [Hz].
    pub frequency_hz: f64,
    /// Line-to-line rms voltage [V].
    pub line_voltage_v: f64,
}

/// What one motor step did. Energies over the step [J]; rates are means over it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MotorStep {
    /// Electrical energy into the stator.
    pub electric_j: f64,
    /// Stator and rotor copper heat (the fit's core loss included).
    pub copper_heat_j: f64,
    /// Friction and windage heat.
    pub bearing_heat_j: f64,
    /// Work the shaft did on its load.
    pub load_work_j: f64,
    /// Change of the machine's stored magnetic and kinetic energy.
    pub stored_change_j: f64,
    /// Stator reaction energy handed to the ground (the frame is bolted down).
    pub ground_j: f64,
    /// Mean electromagnetic torque [N m].
    pub torque_nm: f64,
    /// Rms phase current over the step [A].
    pub phase_current_a: f64,
    /// Apparent power over the step [VA].
    pub apparent_va: f64,
}

/// A running motor: FrankenSim's prepared machine, its state, its winding temperature.
pub struct Motor {
    plate: Nameplate,
    circuit: EquivalentCircuit,
    prepared: PreparedInductionMotor,
    params: InductionMotorParameters,
    state: [f64; 7],
    supply_angle_rad: f64,
    shaft_angle_rad: f64,
    winding_c: f64,
    frame_c: f64,
    room_c: f64,
    winding_j_k: f64,
    frame_j_k: f64,
    winding_frame_w_k: f64,
    frame_room_rated_w_k: f64,
    tripped: bool,
    energized_s: f64,
    steps_per_cycle: f64,
}

/// Electrical sub-steps per supply cycle. FrankenSim's discrete-gradient step converges at second
/// order in the rotor's electrical angle per step: against the fitted circuit at the same slip, the
/// stepped machine's input is 5.9 % high at 24 steps, 1.4 % at 48, 0.34 % at 96 and 0.08 % at 192
/// (`stepped_machine_converges_to_its_circuit`). 96 keeps power and torque within 0.4 % and current
/// within 1 %.
const STEPS_PER_CYCLE: f64 = 96.0;
/// The stator's numerical inertia: the frame takes its reaction (see the module note).
const STATOR_INERTIA_KG_M2: f64 = 1.0e3;
const REFERENCE_C: f64 = 75.0;
const PROTECTOR_OPEN_C: f64 = 130.0;
const PROTECTOR_CLOSE_C: f64 = 90.0;
const WINDING_OVER_FRAME_K: f64 = 25.0;
const FRAME_OVER_ROOM_K: f64 = 55.0;
const COPPER_SHARE: f64 = 0.12;

impl Motor {
    /// A motor at rest at room temperature `room_c`, driving a load whose inertia at the motor shaft
    /// is `load_inertia_kg_m2`.
    ///
    /// # Errors
    /// The equivalent circuit does not solve, or FrankenSim refuses the machine.
    pub fn new(plate: Nameplate, load_inertia_kg_m2: f64, room_c: f64) -> Result<Self, String> {
        let circuit = plate.equivalent_circuit()?;
        let w = 2.0 * PI * plate.frequency_hz;
        let rated_omega = plate.rated_speed_rpm * 2.0 * PI / 60.0;
        let params = InductionMotorParameters {
            stator_leakage_inductance_h: circuit.xls_ohm / w,
            rotor_leakage_inductance_h: circuit.xlr_ohm / w,
            magnetizing_inductance_h: circuit.xm_ohm / w,
            stator_resistance_ohm: circuit.rs_ohm,
            rotor_resistance_ohm: circuit.rr_ohm,
            pole_pairs: plate.pole_pairs,
            rotor_inertia_kg_m2: plate.rotor_inertia_kg_m2 + load_inertia_kg_m2,
            stator_inertia_kg_m2: STATOR_INERTIA_KG_M2,
            bearing_drag_nm_s_per_rad: plate.friction_windage_fraction * plate.rated_output_w
                / (rated_omega * rated_omega),
        };
        let model = InductionMotor::new(params).map_err(|e| format!("FrankenSim motor: {e:?}"))?;
        let state = model
            .state([0.0; 2], [0.0; 2], 0.0, [0.0, 0.0])
            .map_err(|e| format!("FrankenSim motor state: {e:?}"))?;
        // Tighter than this stalls on rounding at the magnetic energy's scale.
        let budget = SolveBudget { relative: 1e-9, absolute: 1e-10, max_iterations: 40 };
        let prepared = model
            .prepare_controlled(budget, 8, || false)
            .map_err(|e| format!("FrankenSim motor workspace: {e:?}"))?;
        let rated_losses_w = plate.rated_input_w() - plate.rated_output_w;
        let mut m = Self {
            plate,
            circuit,
            prepared,
            params,
            state,
            supply_angle_rad: 0.0,
            shaft_angle_rad: 0.0,
            winding_c: room_c,
            frame_c: room_c,
            room_c,
            winding_j_k: COPPER_SHARE * plate.mass_kg * 385.0,
            frame_j_k: (1.0 - COPPER_SHARE) * plate.mass_kg * 470.0,
            winding_frame_w_k: rated_losses_w / WINDING_OVER_FRAME_K,
            frame_room_rated_w_k: rated_losses_w / FRAME_OVER_ROOM_K,
            tripped: false,
            energized_s: 0.0,
            steps_per_cycle: STEPS_PER_CYCLE,
        };
        m.set_resistances()?;
        Ok(m)
    }

    fn set_resistances(&mut self) -> Result<(), String> {
        let t = self.winding_c;
        let rs = self.circuit.rs_ohm * (234.5 + t) / (234.5 + REFERENCE_C);
        let rr = self.circuit.rr_ohm * (225.0 + t) / (225.0 + REFERENCE_C);
        self.prepared
            .set_winding_resistances([rs, rr])
            .map_err(|e| format!("FrankenSim motor resistances: {e:?}"))
    }

    /// The fitted equivalent circuit.
    #[must_use]
    pub fn circuit(&self) -> EquivalentCircuit {
        self.circuit
    }

    /// The nameplate.
    #[must_use]
    pub fn nameplate(&self) -> Nameplate {
        self.plate
    }

    /// Rotor speed [rad/s].
    #[must_use]
    pub fn speed_rad_s(&self) -> f64 {
        self.state[5] / self.params.rotor_inertia_kg_m2
    }

    /// Accumulated shaft angle [rad] (for the drawing).
    #[must_use]
    pub fn shaft_angle_rad(&self) -> f64 {
        self.shaft_angle_rad
    }

    /// Winding temperature [C].
    #[must_use]
    pub fn winding_c(&self) -> f64 {
        self.winding_c
    }

    /// Whether the thermal protector is open.
    #[must_use]
    pub fn tripped(&self) -> bool {
        self.tripped
    }

    /// Whether the motor is energized but cannot turn (a jam).
    #[must_use]
    pub fn stalled(&self) -> bool {
        self.energized_s > 1.0 && self.speed_rad_s() < 0.1 * self.plate.omega_sync_mech()
    }

    /// Set the room the motor cools to [C].
    pub fn set_room_c(&mut self, room_c: f64) {
        self.room_c = room_c;
    }

    /// Electrical steps per supply cycle (tests measure convergence).
    #[cfg(test)]
    pub(crate) fn set_steps_per_cycle(&mut self, n: f64) {
        self.steps_per_cycle = n;
    }

    /// Hold the winding and frame at `c` (tests compare with the fit at its reference temperature).
    #[cfg(test)]
    pub(crate) fn hold_temperature_c(&mut self, c: f64) -> Result<(), String> {
        self.winding_c = c;
        self.frame_c = c;
        self.room_c = c;
        self.set_resistances()
    }

    /// Advance `dt_s` with `supply` on the stator and `load_nm(omega)` the load's torque at the motor
    /// shaft at speed `omega` [rad/s] (positive opposes forward rotation).
    ///
    /// # Errors
    /// A bad step, or FrankenSim refusing the machine's step.
    pub fn step(
        &mut self,
        dt_s: f64,
        supply: Supply,
        load_nm: &mut dyn FnMut(f64) -> f64,
    ) -> Result<MotorStep, String> {
        if !(dt_s.is_finite() && dt_s > 0.0 && dt_s <= 5.0) {
            return Err(format!("motor step must lie in (0, 5] s, got {dt_s}"));
        }
        let mut out = MotorStep::default();
        let live = supply.on && !self.tripped && supply.frequency_hz > 0.5 && supply.line_voltage_v > 0.0;
        let j = self.params.rotor_inertia_kg_m2;
        let mut i2_time = 0.0;
        if live {
            self.energized_s += dt_s;
            let n = (dt_s * supply.frequency_hz * self.steps_per_cycle).ceil().max(1.0);
            let h = dt_s / n;
            let w = 2.0 * PI * supply.frequency_hz;
            let vpk = supply.line_voltage_v / 3.0_f64.sqrt() * 2.0_f64.sqrt();
            for _ in 0..n as usize {
                let th = self.supply_angle_rad + 0.5 * w * h;
                let phase = [
                    vpk * th.cos(),
                    vpk * (th - 2.0 * PI / 3.0).cos(),
                    vpk * (th + 2.0 * PI / 3.0).cos(),
                ];
                let v = phase_voltage_to_alpha_beta(phase).map_err(|e| format!("supply: {e:?}"))?;
                let omega = self.state[5] / j;
                let tau = load_nm(omega);
                let u = [v[0], v[1], -tau, 0.0];
                let (mut next, mut outputs) = ([0.0; 7], [0.0; 4]);
                let s = self
                    .prepared
                    .step_controlled(&self.state, &u, h, &mut next, &mut outputs, || false)
                    .map_err(|e| format!("FrankenSim motor step: {e:?}"))?;
                out.electric_j += s.electrical_work_j[0] + s.electrical_work_j[1];
                out.copper_heat_j += s.stator_copper_heat_j + s.rotor_copper_heat_j;
                out.bearing_heat_j += s.bearing_heat_j;
                out.load_work_j -= s.shaft_work_j[0];
                out.stored_change_j += s.native.delta_h;
                out.torque_nm += s.electromagnetic_angular_impulse_nm_s;
                i2_time += (outputs[0] * outputs[0] + outputs[1] * outputs[1]) * h;
                self.shaft_angle_rad += s.shaft_angle_increment_rad[0];
                // The frame takes the stator's reaction.
                let ps = next[6];
                out.ground_j += 0.5 * ps * ps / STATOR_INERTIA_KG_M2;
                out.stored_change_j -= 0.5 * ps * ps / STATOR_INERTIA_KG_M2;
                next[6] = 0.0;
                self.state = next;
                self.supply_angle_rad = (self.supply_angle_rad + w * h) % (2.0 * PI);
            }
        } else {
            self.energized_s = 0.0;
            // No stator current: the rotor coasts against its load and its bearings.
            let n = (dt_s / 1.0e-3).ceil().max(1.0);
            let h = dt_s / n;
            let b = self.params.bearing_drag_nm_s_per_rad;
            for _ in 0..n as usize {
                let omega = self.state[5] / j;
                if omega <= 0.0 {
                    self.state[5] = 0.0;
                    break;
                }
                let tau = load_nm(omega).max(0.0);
                let next = (omega - h * (tau + b * omega) / j).max(0.0);
                let mean = 0.5 * (omega + next);
                // The same explicit terms as the speed update, so the books close exactly.
                out.load_work_j += tau * mean * h;
                out.bearing_heat_j += b * omega * mean * h;
                out.stored_change_j += 0.5 * j * (next * next - omega * omega);
                self.shaft_angle_rad += mean * h;
                self.state[5] = next * j;
            }
            for k in 0..4 {
                self.state[k] = 0.0;
            }
        }
        out.torque_nm /= dt_s;
        let i_alpha_beta_rms = (i2_time / dt_s).sqrt();
        // Power-invariant axes: |i| = sqrt(3) times the rms phase current.
        out.phase_current_a = i_alpha_beta_rms / 3.0_f64.sqrt();
        out.apparent_va = 3.0 * supply.line_voltage_v / 3.0_f64.sqrt() * out.phase_current_a * f64::from(u8::from(live));
        // The winding and frame nodes, backward Euler over the step.
        let speed_share = (self.speed_rad_s() / (self.plate.rated_speed_rpm * 2.0 * PI / 60.0)).clamp(0.0, 1.2);
        let g_fa = self.frame_room_rated_w_k * (0.25 + 0.75 * speed_share);
        let g_wf = self.winding_frame_w_k;
        let (cw, cf) = (self.winding_j_k / dt_s, self.frame_j_k / dt_s);
        let (qw, qf) = (out.copper_heat_j / dt_s, out.bearing_heat_j / dt_s);
        let (a11, a12, a22) = (cw + g_wf, -g_wf, cf + g_wf + g_fa);
        let (b1, b2) = (cw * self.winding_c + qw, cf * self.frame_c + qf + g_fa * self.room_c);
        let det = a11 * a22 - a12 * a12;
        self.winding_c = (b1 * a22 - a12 * b2) / det;
        self.frame_c = (a11 * b2 - a12 * b1) / det;
        if self.winding_c >= PROTECTOR_OPEN_C {
            self.tripped = true;
        } else if self.tripped && self.winding_c <= PROTECTOR_CLOSE_C {
            self.tripped = false;
        }
        self.set_resistances()?;
        Ok(out)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A fractional-horsepower 4-pole motor of the class the prep equipment uses.
    pub(crate) fn half_hp() -> Nameplate {
        Nameplate {
            rated_output_w: 373.0,
            line_voltage_v: 230.0,
            frequency_hz: 60.0,
            pole_pairs: 2,
            rated_speed_rpm: 1_725.0,
            efficiency: 0.72,
            power_factor: 0.72,
            breakdown_torque_ratio: 2.5,
            friction_windage_fraction: 0.015,
            rotor_inertia_kg_m2: 1.8e-3,
            mass_kg: 7.0,
        }
    }

    #[test]
    fn the_fitted_circuit_reproduces_its_nameplate() {
        let p = half_hp();
        let c = p.equivalent_circuit().expect("circuit");
        let s = p.rated_slip();
        let v = p.phase_voltage_v();
        let pag = c.air_gap_w(s, v);
        let (z, _) = c.input(s);
        let i = v / z.abs2().sqrt();
        assert!((i - p.rated_phase_current_a()).abs() < 1e-8 * i, "{i} A");
        assert!(((1.0 - s) * pag - p.rated_output_w * 1.015).abs() < 1e-6, "{} W", (1.0 - s) * pag);
        let t_rated = pag / p.omega_sync_mech();
        let ratio = c.breakdown_torque_nm(v, p.omega_sync_mech()) / t_rated;
        assert!((ratio - 2.5).abs() < 1e-8, "{ratio}");
        assert!(c.rs_ohm > 0.0 && c.rr_ohm > 0.0 && c.xm_ohm > 5.0 * c.xls_ohm, "{c:?}");
    }

    /// Started across the line against its rated torque, FrankenSim's machine settles at the
    /// nameplate's rated speed and draws its rated input (its winding held at the fit's 75 C); the
    /// energy books close every step.
    #[test]
    fn line_start_to_rated_load_closes_its_books() {
        let p = half_hp();
        let mut m = Motor::new(p, 0.0, 22.0).expect("motor");
        m.hold_temperature_c(REFERENCE_C).expect("hold");
        let rated_omega = p.rated_speed_rpm * 2.0 * PI / 60.0;
        let t_out = p.rated_output_w / rated_omega;
        let supply = Supply { on: true, frequency_hz: 60.0, line_voltage_v: 230.0 };
        let mut load = |w: f64| t_out * (w / rated_omega).clamp(0.0, 1.0).powi(2);
        let mut last = MotorStep::default();
        let t0 = std::time::Instant::now();
        let mut steps = 0usize;
        for _ in 0..90 {
            last = m.step(1.0 / 30.0, supply, &mut load).expect("step");
            steps += (1.0 / 30.0 * 60.0 * STEPS_PER_CYCLE).ceil() as usize;
            let books = last.electric_j
                - (last.copper_heat_j + last.bearing_heat_j + last.load_work_j + last.stored_change_j + last.ground_j);
            assert!(books.abs() < 1e-6 * last.electric_j.abs().max(1.0), "books {books} J");
            m.hold_temperature_c(REFERENCE_C).expect("hold");
        }
        let per_step_us = t0.elapsed().as_secs_f64() / steps as f64 * 1e6;
        println!("FrankenSim induction step: {per_step_us:.1} us per electrical step, {:.1} ms per simulated second", per_step_us * 60.0 * STEPS_PER_CYCLE / 1e3);
        let rpm = m.speed_rad_s() * 60.0 / (2.0 * PI);
        let input_w = last.electric_j * 30.0;
        let slip = 1.0 - m.speed_rad_s() / p.omega_sync_mech();
        let (c_in, c_torque, c_i) = m.circuit().steady(slip, p.phase_voltage_v(), p.omega_sync_mech());
        println!(
            "rated load: {rpm:.2} rpm, slip {slip:.5}; stepped {input_w:.2} W, {:.4} N m, {:.4} A; circuit at that slip {c_in:.2} W, {c_torque:.4} N m, {c_i:.4} A",
            last.torque_nm, last.phase_current_a
        );
        // FrankenSim's stepped machine is the fitted circuit: the same power, torque and current at its slip,
        // to the step's convergence (see STEPS_PER_CYCLE).
        assert!((input_w - c_in).abs() < 0.006 * c_in, "{input_w} W stepped against {c_in} W");
        assert!((last.torque_nm - c_torque).abs() < 0.006 * c_torque, "{} N m against {c_torque}", last.torque_nm);
        assert!((last.phase_current_a - c_i).abs() < 0.015 * c_i, "{} A against {c_i} A", last.phase_current_a);
        assert!((rpm - p.rated_speed_rpm).abs() < 15.0, "{rpm} rpm");
        assert!((input_w - p.rated_input_w()).abs() < 0.02 * p.rated_input_w(), "{input_w} W");
        assert!(!m.tripped() && !m.stalled());
    }

    /// The stepped machine against the fitted circuit at the slip it runs at, for steps per cycle.
    #[test]
    fn stepped_machine_converges_to_its_circuit() {
        let p = half_hp();
        let rated_omega = p.rated_speed_rpm * 2.0 * PI / 60.0;
        let t_out = p.rated_output_w / rated_omega;
        let mut errors = Vec::new();
        for n in [24.0, 48.0, 96.0, 192.0] {
            let mut m = Motor::new(p, 0.0, 22.0).expect("motor");
            m.set_steps_per_cycle(n);
            m.hold_temperature_c(REFERENCE_C).expect("hold");
            let supply = Supply { on: true, frequency_hz: 60.0, line_voltage_v: 230.0 };
            let mut load = |w: f64| t_out * (w / rated_omega).clamp(0.0, 1.0).powi(2);
            let mut last = MotorStep::default();
            for _ in 0..60 {
                last = m.step(1.0 / 30.0, supply, &mut load).expect("step");
                m.hold_temperature_c(REFERENCE_C).expect("hold");
            }
            let slip = 1.0 - m.speed_rad_s() / p.omega_sync_mech();
            let (c_in, c_t, c_i) = m.circuit().steady(slip, p.phase_voltage_v(), p.omega_sync_mech());
            println!(
                "{n} steps/cycle: slip {slip:.5}; stepped {:.2} W {:.4} N m {:.4} A; circuit {c_in:.2} W {c_t:.4} N m {c_i:.4} A",
                last.electric_j * 30.0, last.torque_nm, last.phase_current_a
            );
            errors.push(((last.electric_j * 30.0 - c_in) / c_in).abs());
        }
        // Second order: each doubling of the steps cuts the error about fourfold.
        for pair in errors.windows(2) {
            assert!(pair[1] < 0.35 * pair[0], "{errors:?}");
        }
    }

    /// Locked against more than its breakdown torque, the motor stalls, heats and its protector opens.
    #[test]
    fn a_jammed_motor_trips_its_protector() {
        let p = half_hp();
        let mut m = Motor::new(p, 0.0, 22.0).expect("motor");
        let supply = Supply { on: true, frequency_hz: 60.0, line_voltage_v: 230.0 };
        // A jam: the load resists any forward turn with more than the breakdown torque and never drives
        // the rotor backwards (a locked rotor, as dry friction locks it).
        let jam = 2.0 * p.breakdown_torque_ratio * p.rated_output_w / (p.rated_speed_rpm * 2.0 * PI / 60.0);
        let mut load = |w: f64| if w > 0.0 { jam } else { 0.0 };
        let mut t = 0.0;
        while !m.tripped() && t < 300.0 {
            m.step(0.25, supply, &mut load).expect("step");
            t += 0.25;
        }
        assert!(m.tripped(), "still running at {} C after {t} s", m.winding_c());
        assert!(t > 3.0, "a locked rotor takes seconds to trip, took {t} s");
    }
}
