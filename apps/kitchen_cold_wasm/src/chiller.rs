//! The commissary's blast chiller, stepped live as FrankenSim's `kitchen_cooling` steps one.
//!
//! `kitchen_cooling`'s blast chiller is one cabinet air node on a lumped cooling-coil card
//! (`fs-airflow` `LumpedCoolingCoilCard`: capacity derated by ambient, box temperature and altitude,
//! a second-law COP), losing through its cabinet walls and loaded by the food, with
//! `kitchen_cold::thermostat` for the coil. This twin is that step (`kitchen_cooling`'s
//! `Medium::Chiller`), with the crew's door (`fs-airflow` Gosney-Olama) and the food's heat as
//! inputs, and the electric draw from the card's COP.

use fs_airflow::component::LumpedCoolingCoilCard;
use fs_airflow::opening::{DoorwaySpec, MoistAirState, solve_gosney_olama_infiltration};

use crate::kitchen_cold::thermostat;
use crate::rooms::Kitchen;

/// The cabinet and its control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChillerSpec {
    /// Cabinet air set point [K] (hard chill about -20 C, soft chill about -2 C).
    pub setpoint_k: f64,
    pub band_k: f64,
    /// Cabinet walls' conductance to the kitchen [W/K].
    pub ua_w_k: f64,
    /// Cabinet air, racks and liner heat capacity [J/K].
    pub c_j_k: f64,
    pub air_rh: f64,
    /// Door clear opening [m].
    pub door_w_m: f64,
    pub door_h_m: f64,
    /// Evaporator fans while chilling [W].
    pub fans_w: f64,
}

/// FrankenSim's blast-chiller coil cards, the file `kitchen_cooling` reads
/// (`data/matdb/kitchen-v1/surfaces/lumped-cooling-coil-blast-chiller`), compiled in.
pub const COIL_CARDS: &str = include_str!(
    "../../../../frankensim/data/matdb/kitchen-v1/surfaces/lumped-cooling-coil-blast-chiller/constitutive.tsv"
);

/// The 20-pan card of [`COIL_CARDS`] (6.5 kW at a -30 C box and 32 C kitchen, COP 1.85).
///
/// # Errors
/// The card does not parse.
pub fn coil_20pan() -> Result<LumpedCoolingCoilCard, String> {
    LumpedCoolingCoilCard::from_matdb_constitutive_tsv(COIL_CARDS, "blast_chiller_20pan")
        .map_err(|e| format!("coil card blast_chiller_20pan: {e:?}"))
}

/// The commissary's 15-pan roll-in: FrankenSim's 20-pan coil card stands in (FrankenSim has 5- and
/// 20-pan cards, none for 15 pans), on hard chill. Estimates, named: the wall conductance and heat
/// capacity scaled from FrankenSim's 5-pan test cabinet (3 W/K, 60 kJ/K) by the 15-pan cavity's
/// 0.90 m^3 against about 0.25 m^3 (8 W/K, 160 kJ/K), the cavity's 0.75 x 1.58 m door
/// (`equipment_dimensions.tsv`), 80 % cabinet humidity as FrankenSim's test, and 300 W of fans.
#[must_use]
pub const fn commissary_15pan() -> ChillerSpec {
    ChillerSpec {
        setpoint_k: 253.15,
        band_k: 1.0,
        ua_w_k: 8.0,
        c_j_k: 160_000.0,
        air_rh: 0.8,
        door_w_m: 0.75,
        door_h_m: 1.58,
        fans_w: 300.0,
    }
}

/// What one step did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChillerStep {
    pub air_k: f64,
    /// Heat the coil took [W] and its capacity at this air and kitchen [W].
    pub coil_w: f64,
    pub capacity_w: f64,
    pub cop: f64,
    pub electric_w: f64,
    pub door_w: f64,
    /// The cabinet air sat outside the card's validity and was evaluated at its edge.
    pub clamped: bool,
}

/// A blast chiller in the kitchen.
pub struct BlastChiller {
    pub spec: ChillerSpec,
    pub card: LumpedCoolingCoilCard,
    kitchen: Kitchen,
    pub air_k: f64,
    pub gained_j: f64,
    pub removed_j: f64,
    pub electric_j: f64,
    air0_k: f64,
}

impl BlastChiller {
    /// The chiller at its set point.
    #[must_use]
    pub fn new(spec: ChillerSpec, card: LumpedCoolingCoilCard, kitchen: Kitchen) -> Self {
        Self { air_k: spec.setpoint_k, air0_k: spec.setpoint_k, spec, card, kitchen, gained_j: 0.0, removed_j: 0.0, electric_j: 0.0 }
    }

    /// One step of `dt_s` with the door at `door_fraction`, `food_w` from the food into the air (the
    /// food's floor and top heat less its vapour's latent heat, as `kitchen_cooling` loads the node),
    /// at `setpoint_k` (`None`: the spec's), the coil `on`.
    ///
    /// # Errors
    /// A bad input or the doorway or card refusing its state.
    pub fn step(&mut self, dt_s: f64, door_fraction: f64, food_w: f64, setpoint_k: Option<f64>, on: bool) -> Result<ChillerStep, String> {
        if !(dt_s.is_finite() && dt_s > 0.0 && dt_s <= 60.0 && (0.0..=1.0).contains(&door_fraction) && food_w.is_finite()) {
            return Err(format!("chiller step {dt_s} s, door {door_fraction}, food {food_w} W refused"));
        }
        let t = self.air_k;
        let k = self.kitchen;
        let door_w = if door_fraction > 0.0 {
            let spec = DoorwaySpec::gosney_olama(self.spec.door_w_m, self.spec.door_h_m).with_barometric_pressure_pa(k.p_pa);
            door_fraction
                * solve_gosney_olama_infiltration(spec, MoistAirState::new(k.t_k, k.rh), MoistAirState::new(t, self.spec.air_rh))
                    .map_err(|e| format!("chiller door: {e}"))?
                    .total_refrigeration_load_w
        } else {
            0.0
        };
        let (lo_b, hi_b) = self.card.t_box_bounds_k;
        let clamped = !(lo_b..=hi_b).contains(&t);
        let (cap, cop) = self
            .card
            .evaluate_capacity_and_cop(t.clamp(lo_b, hi_b), k.t_k, k.p_pa)
            .map_err(|e| format!("coil card {}: {e:?}", self.card.model_id))?;
        let cap = if on { cap } else { 0.0 };
        // kitchen_cooling `Medium::Chiller`: gain = walls + food; the door and fans join it here.
        let fans_w = if on { self.spec.fans_w } else { 0.0 };
        let gain = self.spec.ua_w_k * (k.t_k - t) + food_w + door_w + fans_w;
        let lo = setpoint_k.unwrap_or(self.spec.setpoint_k) - 0.5 * self.spec.band_k;
        let (t1, q) = thermostat(t, gain, cap, self.spec.c_j_k, lo, self.spec.band_k, dt_s);
        let electric_w = if q > 0.0 { q / cop } else { 0.0 } + fans_w;
        self.air_k = t1;
        self.gained_j += gain * dt_s;
        self.removed_j += q * dt_s;
        self.electric_j += electric_w * dt_s;
        Ok(ChillerStep { air_k: t1, coil_w: q, capacity_w: cap, cop, electric_w, door_w, clamped })
    }

    /// First-law closure since it was built, relative to the larger flow.
    #[must_use]
    pub fn closure(&self) -> f64 {
        let held = self.spec.c_j_k * (self.air_k - self.air0_k);
        (held - (self.gained_j - self.removed_j)).abs() / self.gained_j.abs().max(self.removed_j.abs()).max(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kitchen() -> Kitchen {
        Kitchen { t_k: 295.15, rh: 0.48, p_pa: 101_325.0, slab_k: 291.15 }
    }

    /// At the card's nominal box and ambient the coil delivers the card's nominal capacity.
    #[test]
    fn the_card_gives_its_nominal_capacity() {
        let card = coil_20pan().expect("card");
        let (q, cop) = card.evaluate_capacity_and_cop(243.15, 305.15, 101_325.0).expect("card");
        assert!((q - 6_500.0).abs() < 1e-6 && (cop - 1.85).abs() < 1e-6, "{q} W, COP {cop}");
    }

    /// A load of hot food warms the cabinet; the coil pulls it back to its set point; the books close.
    #[test]
    fn pulls_down_a_hot_load_and_closes_its_books() {
        let mut c = BlastChiller::new(commissary_15pan(), coil_20pan().expect("card"), kitchen());
        // Ten minutes with the door open loading, the food giving 4 kW, then 50 minutes shut with
        // the food still giving 2.5 kW.
        let mut peak = c.air_k;
        for k in 0..60 {
            let (door, food) = if k < 2 { (1.0, 4_000.0) } else if k < 10 { (0.0, 4_000.0) } else { (0.0, 2_500.0) };
            let s = c.step(60.0, door, food, None, true).expect("step");
            peak = peak.max(s.air_k);
        }
        assert!(peak > commissary_15pan().setpoint_k + 0.5, "the open door and the load warm the air: {peak}");
        assert!((c.air_k - commissary_15pan().setpoint_k).abs() < 1.5, "back near set point: {}", c.air_k);
        assert!(c.closure() < 1e-12, "closure {}", c.closure());
    }
}
