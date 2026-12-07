//! A heavy-duty commercial microwave oven (`NSF-MICROWAVE-COMM`, which the commissary lacks; the
//! kitchen places it).
//!
//! FrankenSim's own physics, as its kitchen-lab oven rig runs them: `fs-em`'s 2.45 GHz
//! `DielectricHeating1dComponent` (a coherent multilayer plane wave into the food, its permittivity the
//! Debye-plus-ionic model of the food's water and salt, reflection and absorption per layer, the
//! magnetron's duty cycle, and the refusal when the dish's edge is too short against the penetration
//! depth for a plane wave to stand in for its edge heating) feeding `fs-porous`'s `PorousSolver1d` (the
//! food card's porous body: conduction, moisture and evaporation at its top). The food is a slab in a
//! dish, its top facing the waves and the cavity air, its floor on the dish.
//!
//! Estimated, and named: 1,800 W output (heavy-duty commercial ovens run 1,000-2,100 W; FrankenSim's
//! lab rig caps its microwave at 1,800 W) at the lab rig's 66 % magnetron efficiency; 208 V; 150 W of
//! fan, lamp and controls while it runs; the waves entering through the top only (a 1D model: the
//! bottom-feed and stirrer of a real cavity are not resolved); 10 W/(m^2 K) still cavity air at room
//! temperature; the dish's floor insulated; the card's ash taken as its salt.
//!
//! The cavity: FrankenSim's plane wave is one pass, and on a single pass a moist food reflects or
//! transmits much of what reaches it. In a closed metal cavity that power is not lost: it returns to
//! the food from the walls until it is absorbed or the walls take it. With the food absorbing a fraction
//! `a` of each pass and the walls [`WALL_LOSS`] of each bounce, the food takes
//! `a / (1 - (1 - a)(1 - WALL_LOSS))` of the magnetron's output, each pass distributed through its depth
//! as the first pass is.

use fs_em::dielectric_component::{
    AttenuationModel, DielectricCellSpec, DielectricHeating1dComponent, DielectricHeating1dConfig,
    DielectricHeating1dState, DielectricHeatingError, FoodDielectricComposition, LayerDielectricSpec,
    MICROWAVE_2450_MHZ_HZ, PowerModulationMode,
};
use fs_porous::solver1d::saturation_vapor_pressure_water_pa;
use fs_porous::{BoundaryCondition1d, FaceFluxMode, Geometry1d, PorousSolver1d, PorousState1d, StepConfig1d};
use fs_ports::component::Component;

use crate::kitchen_appliance::{ApplianceResult, with_cx};
use crate::kitchen_food::{ClosureFamily, FoodCard, chilton_colburn_h_m, material};

pub const RATED_OUTPUT_W: f64 = 1_800.0;
pub const MAGNETRON_EFFICIENCY: f64 = 0.66;
pub const SUPPLY_V: f64 = 208.0;
pub const AUXILIARY_W: f64 = 150.0;
pub const CAVITY_H_W_M2_K: f64 = 10.0;
/// Fraction of the power the cavity's metal walls absorb at each bounce (an estimate: polished
/// stainless at 2.45 GHz absorbs well under a percent per reflection; seams, the door screen and the
/// waveguide bring a loaded cavity's per-bounce loss to a few percent).
pub const WALL_LOSS: f64 = 0.05;
const CELLS: usize = 10;

/// The food cards the microwave takes, and the closure family each is built with.
pub const FOODS: [(&str, &str, &str); 4] = [
    (
        "broccoli-floret-raw",
        "plant-tissue",
        include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/broccoli-floret-raw/constitutive.tsv"),
    ),
    (
        "pasta-semolina-cooked",
        "dough",
        include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/pasta-semolina-cooked/constitutive.tsv"),
    ),
    (
        "potato-russet-whole",
        "plant-tissue",
        include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/potato-russet-whole/constitutive.tsv"),
    ),
    (
        "sauce-marinara-tomato",
        "plant-tissue",
        include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/sauce-marinara-tomato/constitutive.tsv"),
    ),
];

/// What one microwave step did.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MicrowaveStep {
    /// Mean, coldest and hottest cell, and top surface temperatures [K].
    pub mean_k: f64,
    pub coldest_k: f64,
    pub hottest_k: f64,
    pub surface_k: f64,
    /// Microwave power the food absorbed [W].
    pub absorbed_w: f64,
    /// Electricity drawn [W].
    pub electric_w: f64,
    /// Fraction of the incident power reflected at the food's top.
    pub reflected: f64,
    /// Effective penetration depth [m].
    pub penetration_m: f64,
    /// FrankenSim refused the plane-wave model for this dish (its edge too short against the
    /// penetration depth): the step heated nothing.
    pub edge_refusal: bool,
    /// Water in the food [kg].
    pub water_kg: f64,
}

/// The microwave and the dish of food in it.
pub struct Microwave {
    solver: PorousSolver1d,
    state: PorousState1d,
    rf: DielectricHeating1dComponent,
    rf_state: DielectricHeating1dState,
    p_pa: f64,
    seed: u64,
}

impl Microwave {
    /// A dish of `mass_kg` of the food card `food` (one of [`FOODS`]) at `t0_k`, spread over a dish
    /// `dish_l_m` x `dish_w_m`, in the oven.
    ///
    /// # Errors
    /// An unknown food, FrankenSim's card, porous material, solver or dielectric model refuses.
    pub fn new(food: &str, mass_kg: f64, t0_k: f64, dish_l_m: f64, dish_w_m: f64, p_pa: f64) -> ApplianceResult<Self> {
        let (id, family, text) = FOODS
            .iter()
            .find(|(id, _, _)| *id == food)
            .ok_or_else(|| format!("the microwave has no food card {food}"))?;
        let card = FoodCard::parse(id, text)?;
        let (porous, _assumptions) = material(&card, ClosureFamily::parse(family)?)?;
        let rho = card.get("proximate", "rho_ref_20c")?;
        let area = dish_l_m * dish_w_m;
        if !(mass_kg > 0.0 && area > 0.0) {
            return Err(format!("{mass_kg} kg on a {dish_l_m} x {dish_w_m} m dish is not a dish of food"));
        }
        let thickness = mass_kg / (rho * area);
        let solver = PorousSolver1d::new(
            Geometry1d::Slab { area_m2: area, thickness_m: thickness },
            CELLS,
            porous,
            StepConfig1d { theta: 1.0, max_newton_iters: 24, thermal_rel_tol: 1.0e-10 },
        )
        .map_err(|e| format!("porous food: {e:?}"))?;
        let state = solver.initial_uniform_state(t0_k, 0.0).map_err(|e| format!("porous food: {e:?}"))?;
        let composition = FoodDielectricComposition {
            water_mass_fraction: card.water_fraction()?,
            salt_mass_fraction: card.get("proximate", "ash")?,
            freezing_temp_k: 271.2,
            mushy_half_width_k: 1.5,
        };
        let rf = DielectricHeating1dComponent::new(DielectricHeating1dConfig {
            rated_power_w: RATED_OUTPUT_W,
            frequency_hz: MICROWAVE_2450_MHZ_HZ,
            magnetron_efficiency: MAGNETRON_EFFICIENCY,
            modulation: PowerModulationMode::MagnetronDutyCycle { period_s: 30.0 },
            attenuation_model: AttenuationModel::CoherentPlaneWave,
            tray_length_m: dish_l_m,
            tray_width_m: dish_w_m,
            cells: vec![
                DielectricCellSpec {
                    thickness_m: thickness / CELLS as f64,
                    dielectric: LayerDielectricSpec::FoodComposition(composition),
                };
                CELLS
            ],
        })
        .map_err(|e| format!("dielectric model: {e:?}"))?;
        Ok(Self {
            solver,
            state,
            rf,
            rf_state: DielectricHeating1dState::new(),
            p_pa,
            seed: 2_450,
        })
    }

    /// One step of `dt_s` at power level `level` (0..1, the magnetron's duty), the door open or shut
    /// (open: the interlock holds the magnetron off), in room air at `room_k`, `room_rh`.
    ///
    /// # Errors
    /// FrankenSim's dielectric model or porous solver refuses.
    pub fn step(&mut self, dt_s: f64, level: f64, door_open: bool, room_k: f64, room_rh: f64) -> ApplianceResult<MicrowaveStep> {
        if !(dt_s.is_finite() && dt_s > 0.0 && (0.0..=1.0).contains(&level)) {
            return Err(format!("microwave step {dt_s} s at level {level} refused"));
        }
        self.seed += 1;
        let n = CELLS;
        let mut heat = vec![0.0_f64; n];
        let mut out = MicrowaveStep::default();
        let running = !door_open && level > 0.0;
        if running {
            let mut inputs = Vec::with_capacity(n + 4);
            inputs.push(SUPPLY_V);
            inputs.push(RATED_OUTPUT_W);
            inputs.push(level.max(0.05));
            // The waves come in at the top: the solver's outer cell first.
            for k in 0..n {
                inputs.push(self.state.cells[n - 1 - k].temperature_k);
            }
            inputs.push(room_k);
            let mut next = self.rf_state.clone();
            let mut outputs = vec![0.0_f64; n + 3];
            let seed = self.seed;
            let r = with_cx(seed, |cx| self.rf.propose(&self.rf_state, dt_s, &inputs, &mut next, &mut outputs, cx));
            match r {
                Ok(_) => {
                    self.rf_state = next;
                    // The cavity's re-incidence over the step's incident power (rated output while the
                    // magnetron is on).
                    let incident_w = RATED_OUTPUT_W * outputs[2 + n].clamp(0.0, 1.0);
                    let pass = if incident_w > 0.0 { (self.rf_state.last_food_power_w / incident_w).clamp(0.0, 1.0) } else { 0.0 };
                    let cavity = if pass > 0.0 { 1.0 / (1.0 - (1.0 - pass) * (1.0 - WALL_LOSS)) } else { 1.0 };
                    for k in 0..n {
                        heat[n - 1 - k] = cavity * (-outputs[1 + k]).max(0.0);
                    }
                    out.absorbed_w = cavity * self.rf_state.last_food_power_w;
                    out.reflected = self.rf_state.last_reflected_fraction;
                    out.penetration_m = self.rf_state.last_effective_dp_m;
                    out.electric_w = SUPPLY_V * outputs[0] + AUXILIARY_W;
                }
                Err(DielectricHeatingError::EdgeFocusRefusal { penetration_depth_m, .. }) => {
                    out.edge_refusal = true;
                    out.penetration_m = penetration_depth_m;
                    out.electric_w = AUXILIARY_W;
                }
                Err(e) => return Err(format!("dielectric model: {e:?}")),
            }
        }
        let surface_k = self.state.cells[n - 1].temperature_k;
        let h_m = chilton_colburn_h_m(CAVITY_H_W_M2_K, 0.5 * (surface_k + room_k), self.p_pa)?;
        let bc = BoundaryCondition1d {
            inner: FaceFluxMode::Insulated,
            outer: FaceFluxMode::Convective {
                h_conv_w_m2_k: CAVITY_H_W_M2_K,
                t_ambient_k: room_k,
                h_mass_m_s: h_m,
                p_vapor_ambient_pa: room_rh * saturation_vapor_pressure_water_pa(room_k),
                p_ambient_pa: self.p_pa,
                surface_oil_film: false,
                oil_transfer_conductance_m_per_pa_s: 0.0,
                luikov_mass_transfer: None,
            },
        };
        let any_heat = heat.iter().any(|q| *q > 0.0);
        let seed = self.seed;
        let (next, _receipt) = with_cx(seed, |cx| {
            self.solver
                .advance_step(&self.state, dt_s, bc, if any_heat { Some(heat.as_slice()) } else { None }, cx)
        })
        .map_err(|e| format!("porous food: {e:?}"))?;
        self.state = next;
        let temps: Vec<f64> = self.state.cells.iter().map(|c| c.temperature_k).collect();
        out.mean_k = temps.iter().sum::<f64>() / n as f64;
        out.coldest_k = temps.iter().copied().fold(f64::INFINITY, f64::min);
        out.hottest_k = temps.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        out.surface_k = temps[n - 1];
        out.water_kg = self.state.cells.iter().map(|c| c.m_w).sum();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A third-pan of cooked macaroni (1.2 kg) at fridge temperature heats through in a few minutes on
    /// full power; the shut-door interlock holds the magnetron off.
    #[test]
    fn reheats_macaroni() {
        let mut m = Microwave::new("pasta-semolina-cooked", 1.2, 277.15, 0.325, 0.176, 101_325.0).expect("microwave");
        let mut absorbed = 0.0;
        let mut first = None;
        let mut t = 0;
        while t < 900 {
            let s = m.step(1.0, 1.0, false, 295.15, 0.48).expect("step");
            assert!(!s.edge_refusal, "a third-pan is wide enough for the plane wave");
            absorbed += s.absorbed_w;
            first.get_or_insert(s);
            t += 1;
            if s.coldest_k >= 347.15 {
                break;
            }
        }
        let f = first.expect("a step");
        println!(
            "microwave: macaroni 4 -> 74 C coldest in {t} s, {:.0} W absorbed at the start ({:.0} % reflected, Dp {:.1} mm)",
            f.absorbed_w,
            100.0 * f.reflected,
            1e3 * f.penetration_m
        );
        assert!(t < 900, "heats through within 15 min");
        assert!(absorbed > 0.0 && f.absorbed_w <= RATED_OUTPUT_W);
        let open = m.step(1.0, 1.0, true, 295.15, 0.48).expect("open");
        assert_eq!(open.absorbed_w, 0.0);
    }
}
