//! Walk-ins and reach-ins, stepped live by FrankenSim's cold-room physics.
//!
//! Every room is resolved by FrankenSim's own `kitchen_cold::room_model` from a `kitchen-run`
//! request this module writes from its [`RoomSpec`]s, so the room's air and structure heat
//! capacity, panel and slab conductances, thermostat band, fans and defrost schedule are
//! FrankenSim's. The live step is `kitchen_cold`'s room step with the crew's door instead of the
//! planned one: the room gains through its panels and slab, the door's Gosney-Olama exchange
//! (`fs-airflow`) at the door's actual open fraction, the fans and the defrost heater, gives heat
//! to its stock (`kitchen_food` porous bodies, as `kitchen_cold`'s outage run couples them), and
//! `kitchen_cold::thermostat` takes it through the implicit evaporator. The evaporator's capacity
//! and the compressor's draw come from the `fs-multiphase` Peng-Robinson cycle at the condenser's
//! air, as `kitchen_cold`'s plant solves them.

use std::collections::BTreeMap;
use std::path::Path;

use fs_airflow::opening::{DoorwaySpec, MoistAirState, solve_gosney_olama_infiltration};
use fs_multiphase::{ClosedCycleSummaryV1, CycleOperatingPointV1, RefrigerantModelV1};
use fs_ports::component::RefrigerantSpecies;
use fs_scenario::kitchen::{JsonValue, parse_canonical_json};

use crate::kitchen_appliance::with_cx;
use crate::kitchen_cold::{RoomModel, RoomPhysics, room_model, thermostat};
use crate::kitchen_food::{
    Boundary, ClosureFamily, FoodBody, FoodCard, FoodGeometry, FoodSpec, Surface,
};

const HOUR_S: f64 = 3_600.0;
const DAY_S: f64 = 86_400.0;
/// Seed of the deterministic execution context the food bodies step in.
const SEED: u64 = 9;

/// The commissary assembly the kitchen draws (byte-identical to FrankenSim's exemplar). The crate keeps its own
/// copy because remote builds sync the crate and its dependency roots, not `web/static`; the cold-twin Bun test
/// checks it stays byte-identical to `web/static/kitchen/assets/commissary_catering_3200.fsim.json`.
pub const ASSEMBLY: &str = include_str!("../assets/commissary_catering_3200.fsim.json");

/// The kitchen side of every room: the assembly's ambient and slab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kitchen {
    pub t_k: f64,
    pub rh: f64,
    pub p_pa: f64,
    pub slab_k: f64,
}

/// A room's door, as `kitchen_cold` reads it, and how many leaves it has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoorSpec {
    pub width_m: f64,
    pub height_m: f64,
    /// Seconds one planned opening lasts (the planned day only; the live twin takes the crew's door).
    pub open_seconds: f64,
    /// Curtain transmission (1 = no curtain).
    pub curtain_transmission: f64,
    /// Room air relative humidity.
    pub interior_rh: f64,
    /// Leaves of this size (a two-door reach-in opens up to two).
    pub leaves: f64,
}

/// The refrigeration cycle, as `kitchen_cold` reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CycleSpec {
    pub refrigerant: &'static str,
    pub t_evap_k: f64,
    pub superheat_k: f64,
    pub subcooling_k: f64,
    pub ua_cond_w_k: f64,
    pub swept_m3_s: f64,
    pub eta_isentropic: f64,
    pub eta_motor: f64,
    pub clearance_ratio: f64,
    pub fouling: f64,
    pub shell_loss_fraction: f64,
}

/// One stock class held in the room: a food card, one piece's shape, its mass and packaging.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StockSpec {
    pub class: &'static str,
    pub card: &'static str,
    pub card_text: &'static str,
    pub family: &'static str,
    pub geometry: FoodGeometry,
    pub mass_kg: f64,
    /// Packaging resistance [m^2 K/W]; `None` unpackaged.
    pub packaging_r: Option<f64>,
}

/// A reach-in's box (a walk-in's box is the assembly's `walk_ins` row).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxSpec {
    pub internal_volume_m3: f64,
    pub wall_r_m2_k_w: f64,
    pub setpoint_k: f64,
}

/// A reach-in fixture this twin adds to the assembly (the commissary has none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AddedFixture {
    pub archetype_id: &'static str,
    pub dims_mm: [f64; 3],
    pub rated_power_w: f64,
    pub circuit_id: &'static str,
    pub at_mm: [f64; 2],
    pub box_spec: BoxSpec,
    /// Compressor draw the cycle's displacement is sized to, at `sized_at_k` condenser air [W].
    pub compressor_w: f64,
    pub sized_at_k: f64,
}

/// Everything a room of the twin is built from: one source for the request FrankenSim resolves and
/// for the live step.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomSpec {
    /// `kitchen_cold`'s room id: a walk-in's `walkin_id`, a reach-in's fixture id.
    pub room_id: &'static str,
    pub fixture_id: &'static str,
    pub added: Option<AddedFixture>,
    pub door: DoorSpec,
    pub structure_j_k: f64,
    pub still_air_h_w_m2_k: f64,
    pub hold_limit_k: f64,
    pub openings_by_hour: [f64; 24],
    pub strip_curtain_transmission: f64,
    pub gasket_leak_area_m2: f64,
    pub band_k: f64,
    pub evaporator_fan_w: f64,
    pub condenser_fan_w: f64,
    pub defrost_starts_h: &'static [f64],
    pub defrost_minutes: f64,
    pub defrost_heater_w: f64,
    pub defrost_to_box: f64,
    pub cycle: CycleSpec,
    pub stock: Vec<StockSpec>,
}

fn openings(spans: &[(usize, usize, f64)]) -> [f64; 24] {
    let mut out = [0.0; 24];
    for &(from, to, n) in spans {
        for slot in &mut out[from..to] {
            *slot = n;
        }
    }
    out
}

fn slab(thickness_m: f64, area_m2: f64) -> FoodGeometry {
    FoodGeometry::Slab { thickness_m, area_m2, both_faces: true }
}

macro_rules! card {
    ($id:literal) => {
        include_str!(concat!("../../../../frankensim/data/matdb/kitchen-v1/foods/", $id, "/constitutive.tsv"))
    };
}

/// A Peng-Robinson cycle on R-448A: FrankenSim's commissary walk-in cycle (fs-cli
/// `tests/kitchen_cold.rs`, `cycle`).
const fn r448a(t_evap_k: f64, swept_m3_s: f64, eta_isentropic: f64) -> CycleSpec {
    CycleSpec {
        refrigerant: "R448A",
        t_evap_k,
        superheat_k: 6.0,
        subcooling_k: 4.0,
        ua_cond_w_k: 550.0,
        swept_m3_s,
        eta_isentropic,
        eta_motor: 0.88,
        clearance_ratio: 0.045,
        fouling: 0.0,
        shell_loss_fraction: 0.5,
    }
}

/// The commissary's walk-in cooler as FrankenSim's own commissary cold-room request sets it up
/// (fs-cli `tests/kitchen_cold.rs`: `rooms`, `request`, `cooler_products`): its door, curtain,
/// structure, opening plan, fans, off-cycle defrost, R-448A cycle and stock.
#[must_use]
pub fn walk_in_cooler() -> RoomSpec {
    RoomSpec {
        room_id: "wi-cooler-comm-14x16",
        fixture_id: "walkin-cooler-14x16",
        added: None,
        door: DoorSpec { width_m: 0.965, height_m: 2.3, open_seconds: 12.0, curtain_transmission: 1.0, interior_rh: 0.85, leaves: 1.0 },
        structure_j_k: 250_000.0,
        still_air_h_w_m2_k: 5.0,
        hold_limit_k: 278.15,
        openings_by_hour: openings(&[(5, 6, 6.0), (6, 11, 24.0), (11, 14, 14.0), (14, 17, 18.0), (17, 20, 10.0), (20, 22, 4.0)]),
        strip_curtain_transmission: 0.2,
        gasket_leak_area_m2: 0.0015,
        band_k: 1.5,
        evaporator_fan_w: 150.0,
        condenser_fan_w: 250.0,
        defrost_starts_h: &[2.0, 8.0, 14.0, 20.0],
        defrost_minutes: 30.0,
        defrost_heater_w: 0.0,
        defrost_to_box: 0.0,
        cycle: r448a(266.15, 2.0e-3, 0.68),
        stock: vec![
            StockSpec { class: "raw poultry", card: "chicken-breast-skinless", card_text: card!("chicken-breast-skinless"), family: "muscle", geometry: slab(0.08, 0.03), mass_kg: 180.0, packaging_r: Some(0.2) },
            StockSpec { class: "cheddar", card: "cheese-cheddar-aged", card_text: card!("cheese-cheddar-aged"), family: "plant-tissue", geometry: slab(0.18, 0.1), mass_kg: 80.0, packaging_r: Some(0.01) },
            StockSpec { class: "carrots", card: "carrot-raw", card_text: card!("carrot-raw"), family: "plant-tissue", geometry: FoodGeometry::Cylinder { radius_m: 0.015, length_m: 0.18 }, mass_kg: 60.0, packaging_r: None },
            StockSpec { class: "salmon", card: "salmon-atlantic-fillet", card_text: card!("salmon-atlantic-fillet"), family: "muscle", geometry: slab(0.03, 0.04), mass_kg: 40.0, packaging_r: Some(0.01) },
        ],
    }
}

/// The commissary's walk-in freezer as FrankenSim's own commissary request sets it up: heated
/// speed-rack door with a strip curtain, electric defrost putting 40 % of its heat into the box,
/// R-448A cycle and frozen stock.
#[must_use]
pub fn walk_in_freezer() -> RoomSpec {
    RoomSpec {
        room_id: "wi-freezer-comm-10x14",
        fixture_id: "walkin-freezer-10x14",
        added: None,
        door: DoorSpec { width_m: 0.965, height_m: 2.3, open_seconds: 10.0, curtain_transmission: 0.25, interior_rh: 0.9, leaves: 1.0 },
        structure_j_k: 170_000.0,
        still_air_h_w_m2_k: 5.0,
        hold_limit_k: 278.15,
        openings_by_hour: openings(&[(6, 11, 8.0), (11, 14, 4.0), (14, 17, 6.0), (17, 20, 3.0)]),
        strip_curtain_transmission: 0.2,
        gasket_leak_area_m2: 0.0015,
        band_k: 1.5,
        evaporator_fan_w: 180.0,
        condenser_fan_w: 250.0,
        defrost_starts_h: &[1.0, 7.0, 13.0, 19.0],
        defrost_minutes: 25.0,
        defrost_heater_w: 2_400.0,
        defrost_to_box: 0.4,
        cycle: r448a(245.15, 5.5e-3, 0.65),
        stock: vec![
            StockSpec { class: "fries", card: "potato-fry-shoestring-frozen", card_text: card!("potato-fry-shoestring-frozen"), family: "plant-tissue", geometry: slab(0.1, 0.12), mass_kg: 200.0, packaging_r: Some(0.2) },
            StockSpec { class: "patties", card: "beef-ground-80-20-patty", card_text: card!("beef-ground-80-20-patty"), family: "muscle", geometry: slab(0.08, 0.1), mass_kg: 150.0, packaging_r: Some(0.2) },
            StockSpec { class: "wings", card: "chicken-wing-whole", card_text: card!("chicken-wing-whole"), family: "muscle", geometry: slab(0.1, 0.12), mass_kg: 120.0, packaging_r: Some(0.2) },
            StockSpec { class: "shrimp", card: "shrimp-raw-peeled", card_text: card!("shrimp-raw-peeled"), family: "muscle", geometry: slab(0.05, 0.06), mass_kg: 45.0, packaging_r: Some(0.05) },
        ],
    }
}

/// A small hermetic R-290 cycle, the common charge of current self-contained reach-ins.
/// Estimates: superheat, subcooling, condenser conductance, isentropic and motor efficiencies and
/// clearance of a fractional-horsepower hermetic compressor. The displacement is the one that makes
/// the compressor draw [`AddedFixture::compressor_w`] at [`AddedFixture::sized_at_k`] in
/// FrankenSim's cycle: found once by [`sized`] and pinned below, since each candidate is a full
/// Peng–Robinson cycle solve the browser would otherwise repeat on every load. The test
/// `pinned_reach_in_displacements_draw_their_nameplates` re-sizes them and fails, printing the new
/// value, if FrankenSim's cycle ever moves them.
const fn r290(t_evap_k: f64, ua_cond_w_k: f64, swept_m3_s: f64) -> CycleSpec {
    CycleSpec {
        refrigerant: "R290",
        t_evap_k,
        superheat_k: 6.0,
        subcooling_k: 3.0,
        ua_cond_w_k,
        swept_m3_s,
        eta_isentropic: 0.62,
        eta_motor: 0.82,
        clearance_ratio: 0.04,
        fouling: 0.0,
        shell_loss_fraction: 0.5,
    }
}

/// A 54 in two-section solid-door reach-in refrigerator: FrankenSim's `NSF-REACHIN-2D` archetype
/// (`assets/kitchens/specs/equipment_dimensions.tsv`: 1.372 x 0.813 x 2.057 m, cavity
/// 1.30 x 0.73 x 1.72 m, 120 V 680 W). Estimates, named: 2 in polyurethane walls (R 2.2 m^2 K/W),
/// a 3 C set point, two 0.65 m leaves, a -10 C evaporator, 25 W of ECM evaporator fans and a 35 W
/// condenser fan, the compressor sized to the nameplate less the fans (620 W) at 32.2 C, off-cycle
/// defrost four times a day, 30 kJ/K of liner and shelving, and 60 kg of dairy and produce.
#[must_use]
pub fn reach_in_refrigerator() -> RoomSpec {
    RoomSpec {
        room_id: "reachin-refrigerator-1",
        fixture_id: "reachin-refrigerator-1",
        added: Some(AddedFixture {
            archetype_id: "NSF-REACHIN-2D",
            dims_mm: [1372.0, 813.0, 2057.0],
            rated_power_w: 680.0,
            circuit_id: "ckt-prep-120v-1ph-40a",
            at_mm: [6900.0, 11650.0],
            box_spec: BoxSpec { internal_volume_m3: 1.30 * 0.73 * 1.72, wall_r_m2_k_w: 2.2, setpoint_k: 276.15 },
            compressor_w: 620.0,
            sized_at_k: 305.35,
        }),
        door: DoorSpec { width_m: 0.65, height_m: 1.72, open_seconds: 6.0, curtain_transmission: 1.0, interior_rh: 0.85, leaves: 2.0 },
        structure_j_k: 30_000.0,
        still_air_h_w_m2_k: 5.0,
        hold_limit_k: 278.15,
        openings_by_hour: openings(&[(6, 14, 12.0), (14, 20, 8.0)]),
        strip_curtain_transmission: 1.0,
        gasket_leak_area_m2: 2.0e-4,
        band_k: 2.0,
        evaporator_fan_w: 25.0,
        condenser_fan_w: 35.0,
        defrost_starts_h: &[3.0, 9.0, 15.0, 21.0],
        defrost_minutes: 20.0,
        defrost_heater_w: 0.0,
        defrost_to_box: 0.0,
        cycle: r290(263.15, 110.0, REACH_IN_REFRIGERATOR_SWEPT_M3_S),
        stock: vec![
            StockSpec { class: "cheddar", card: "cheese-cheddar-aged", card_text: card!("cheese-cheddar-aged"), family: "plant-tissue", geometry: slab(0.18, 0.1), mass_kg: 25.0, packaging_r: Some(0.01) },
            StockSpec { class: "carrots", card: "carrot-raw", card_text: card!("carrot-raw"), family: "plant-tissue", geometry: FoodGeometry::Cylinder { radius_m: 0.015, length_m: 0.18 }, mass_kg: 35.0, packaging_r: None },
        ],
    }
}

/// A 27 in single-section solid-door reach-in freezer: FrankenSim's `NSF-REACHIN-FREEZER-1DOOR`
/// archetype (0.686 x 0.813 x 2.057 m, cavity 0.616 x 0.73 x 1.72 m, 120 V 850 W). Estimates,
/// named: 2.5 in polyurethane walls (R 2.8), a -18 C set point, a -30 C evaporator, 25 W evaporator
/// and 40 W condenser fans, the compressor sized to 760 W at 32.2 C, a 400 W electric defrost
/// putting half its heat into the box four times a day, 20 kJ/K of liner and shelving, and 40 kg of
/// frozen stock.
#[must_use]
pub fn reach_in_freezer() -> RoomSpec {
    RoomSpec {
        room_id: "reachin-freezer-1",
        fixture_id: "reachin-freezer-1",
        added: Some(AddedFixture {
            archetype_id: "NSF-REACHIN-FREEZER-1DOOR",
            dims_mm: [686.0, 813.0, 2057.0],
            rated_power_w: 850.0,
            circuit_id: "ckt-prep-120v-1ph-40a",
            at_mm: [6900.0, 13050.0],
            box_spec: BoxSpec { internal_volume_m3: 0.616 * 0.73 * 1.72, wall_r_m2_k_w: 2.8, setpoint_k: 255.15 },
            compressor_w: 760.0,
            sized_at_k: 305.35,
        }),
        door: DoorSpec { width_m: 0.616, height_m: 1.72, open_seconds: 6.0, curtain_transmission: 1.0, interior_rh: 0.9, leaves: 1.0 },
        structure_j_k: 20_000.0,
        still_air_h_w_m2_k: 5.0,
        hold_limit_k: 263.15,
        openings_by_hour: openings(&[(6, 14, 6.0), (14, 20, 4.0)]),
        strip_curtain_transmission: 1.0,
        gasket_leak_area_m2: 1.5e-4,
        band_k: 2.0,
        evaporator_fan_w: 25.0,
        condenser_fan_w: 40.0,
        defrost_starts_h: &[2.0, 8.0, 14.0, 20.0],
        defrost_minutes: 20.0,
        defrost_heater_w: 400.0,
        defrost_to_box: 0.5,
        cycle: r290(243.15, 130.0, REACH_IN_FREEZER_SWEPT_M3_S),
        stock: vec![
            StockSpec { class: "fries", card: "potato-fry-shoestring-frozen", card_text: card!("potato-fry-shoestring-frozen"), family: "plant-tissue", geometry: slab(0.1, 0.12), mass_kg: 25.0, packaging_r: Some(0.2) },
            StockSpec { class: "shrimp", card: "shrimp-raw-peeled", card_text: card!("shrimp-raw-peeled"), family: "muscle", geometry: slab(0.05, 0.06), mass_kg: 15.0, packaging_r: Some(0.05) },
        ],
    }
}

/// The four rooms of the twin.
#[must_use]
pub fn commissary_rooms() -> Vec<RoomSpec> {
    vec![walk_in_cooler(), walk_in_freezer(), reach_in_refrigerator(), reach_in_freezer()]
}

fn species(name: &str) -> Result<RefrigerantSpecies, String> {
    use RefrigerantSpecies::{R134a, R290, R404A, R448A, R744};
    [R290, R404A, R448A, R134a, R744]
        .into_iter()
        .find(|s| s.as_str() == name)
        .ok_or_else(|| format!("refrigerant {name} is not one FrankenSim's cycle knows"))
}

/// The cycle at a condenser air temperature, as `kitchen_cold`'s plant solves it.
fn solve(model: &RefrigerantModelV1, c: &CycleSpec, t_amb_k: f64) -> Result<ClosedCycleSummaryV1, String> {
    model
        .solve_closed_cycle(CycleOperatingPointV1 {
            t_evap_k: c.t_evap_k,
            suction_superheat_k: c.superheat_k,
            t_ambient_k: t_amb_k,
            ua_cond_clean_w_k: c.ua_cond_w_k,
            condenser_fouling_factor: c.fouling,
            subcooling_k: c.subcooling_k,
            swept_volume_m3_s: c.swept_m3_s,
            eta_isentropic: c.eta_isentropic,
            eta_motor: c.eta_motor,
            shell_loss_fraction: c.shell_loss_fraction,
            clearance_ratio: c.clearance_ratio,
            supercritical_pressure_pa: None,
        })
        .map_err(|e| format!("refrigeration cycle at {t_amb_k:.2} K: {e}"))
}

/// Relative draw error at which [`sized`] stops (a part in a billion of the nameplate).
const SIZED_REL_TOL: f64 = 1.0e-9;

/// The reach-ins' displacements [m^3/s], as [`sized`] finds them (see [`r290`]).
const REACH_IN_REFRIGERATOR_SWEPT_M3_S: f64 = 6.487800075129753e-4;
const REACH_IN_FREEZER_SWEPT_M3_S: f64 = 1.2712038710194931e-3;

/// The cycle with its displacement sized so the compressor draws `target_w` at `t_amb_k`
/// (the compressor's draw rises with displacement).
///
/// Each draw is a full Peng–Robinson closed-cycle solve, the twin's costliest call, so the root is
/// bracketed in log-displacement and found by the Illinois variant of regula falsi (superlinear,
/// about ten solves) rather than by bisection (eighty).
#[cfg(test)]
fn sized(model: &RefrigerantModelV1, c: CycleSpec, target_w: f64, t_amb_k: f64) -> Result<CycleSpec, String> {
    let excess = |log_swept: f64| {
        solve(model, &CycleSpec { swept_m3_s: log_swept.exp(), ..c }, t_amb_k).map(|s| s.w_comp_w - target_w)
    };
    let (mut a, mut b) = (1.0e-6_f64.ln(), 1.0e-2_f64.ln());
    let (mut fa, mut fb) = (excess(a)?, excess(b)?);
    if !(fa < 0.0 && fb > 0.0) {
        return Err(format!("no displacement draws {target_w} W at {t_amb_k} K"));
    }
    // The side kept on the last step: the Illinois halving applies when the same end survives twice.
    let mut kept = 0_i8;
    for _ in 0..100 {
        let x = (a * fb - b * fa) / (fb - fa);
        let fx = excess(x)?;
        if fx.abs() <= SIZED_REL_TOL * target_w || (b - a).abs() <= 1.0e-15 {
            return Ok(CycleSpec { swept_m3_s: x.exp(), ..c });
        }
        if fx < 0.0 {
            a = x;
            fa = fx;
            if kept == -1 {
                fb *= 0.5;
            }
            kept = -1;
        } else {
            b = x;
            fb = fx;
            if kept == 1 {
                fa *= 0.5;
            }
            kept = 1;
        }
    }
    Err(format!("displacement for {target_w} W at {t_amb_k} K did not converge"))
}

fn n(x: f64) -> JsonValue {
    JsonValue::Number(x)
}
fn s(x: &str) -> JsonValue {
    JsonValue::String(x.to_owned())
}
fn o(fields: Vec<(&str, JsonValue)>) -> JsonValue {
    JsonValue::Object(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
fn list(xs: &[f64]) -> JsonValue {
    JsonValue::Array(xs.iter().map(|&x| n(x)).collect())
}

fn door_json(d: &DoorSpec) -> JsonValue {
    o(vec![
        ("openings_per_hour", n(0.0)),
        ("open_seconds", n(d.open_seconds)),
        ("door_width_m", n(d.width_m)),
        ("door_height_m", n(d.height_m)),
        ("curtain_transmission", n(d.curtain_transmission)),
        ("interior_rh", n(d.interior_rh)),
    ])
}

fn cycle_json(c: &CycleSpec) -> JsonValue {
    o(vec![
        ("refrigerant", s(c.refrigerant)),
        ("t_evap_k", n(c.t_evap_k)),
        ("suction_superheat_k", n(c.superheat_k)),
        ("subcooling_k", n(c.subcooling_k)),
        ("ua_cond_w_k", n(c.ua_cond_w_k)),
        ("swept_volume_m3_s", n(c.swept_m3_s)),
        ("eta_isentropic", n(c.eta_isentropic)),
        ("eta_motor", n(c.eta_motor)),
        ("clearance_ratio", n(c.clearance_ratio)),
        ("condenser_fouling", n(c.fouling)),
        ("shell_loss_fraction", n(c.shell_loss_fraction)),
    ])
}

/// `kitchen_cold`'s room request for a spec: no products (the twin steps the stock itself, with its
/// cards compiled in, since a browser has no card files) and the condenser in the kitchen.
fn room_json(r: &RoomSpec, evaporator_capacity_w: f64) -> JsonValue {
    let mut fields = vec![
        ("structure_heat_capacity_j_k", n(r.structure_j_k)),
        ("still_air_h_w_m2_k", n(r.still_air_h_w_m2_k)),
        ("hold_limit_k", n(r.hold_limit_k)),
        ("openings_by_hour", list(&r.openings_by_hour)),
        ("strip_curtain_transmission", n(r.strip_curtain_transmission)),
        ("gasket_leak_area_m2", n(r.gasket_leak_area_m2)),
        (
            "refrigeration",
            o(vec![
                ("condenser", s("kitchen")),
                ("thermostat_band_k", n(r.band_k)),
                ("evaporator_fan_w", n(r.evaporator_fan_w)),
                ("condenser_fan_w", n(r.condenser_fan_w)),
                (
                    "defrost",
                    o(vec![
                        ("starts_h", list(r.defrost_starts_h)),
                        ("minutes", n(r.defrost_minutes)),
                        ("heater_w", n(r.defrost_heater_w)),
                        ("heat_to_box_fraction", n(r.defrost_to_box)),
                    ]),
                ),
                ("cycle", cycle_json(&r.cycle)),
            ]),
        ),
        ("products", JsonValue::Array(Vec::new())),
    ];
    if let Some(a) = &r.added {
        fields.push((
            "box",
            o(vec![
                ("internal_volume_m3", n(a.box_spec.internal_volume_m3)),
                ("wall_r_value_m2_k_w", n(a.box_spec.wall_r_m2_k_w)),
                ("setpoint_k", n(a.box_spec.setpoint_k)),
                ("evaporator_capacity_w", n(evaporator_capacity_w)),
            ]),
        ));
        fields.push(("door", door_json(&r.door)));
    }
    o(fields)
}

/// The assembly with the twin's added reach-ins: each a copy of an existing cold fixture's row with
/// its own archetype, size, rating, circuit and place.
fn assembly_with(rooms: &[RoomSpec]) -> Result<JsonValue, String> {
    let mut a = parse_canonical_json(ASSEMBLY).map_err(|e| format!("assembly: {e}"))?;
    let JsonValue::Object(top) = &mut a else {
        return Err("assembly is not an object".to_owned());
    };
    let Some(JsonValue::Array(fixtures)) = top.get_mut("fixtures") else {
        return Err("assembly has no fixtures".to_owned());
    };
    let template = fixtures
        .iter()
        .find(|f| matches!(f, JsonValue::Object(m) if matches!(m.get("fixture_id"), Some(JsonValue::String(id)) if id == "blast-chiller-15pan")))
        .cloned()
        .ok_or("assembly has no blast chiller row to copy")?;
    for r in rooms {
        let Some(added) = &r.added else { continue };
        let mut row = template.clone();
        let JsonValue::Object(m) = &mut row else { unreachable!() };
        for (k, v) in [
            ("fixture_id", s(r.fixture_id)),
            ("archetype_id", s(added.archetype_id)),
            ("width_mm", n(added.dims_mm[0])),
            ("depth_mm", n(added.dims_mm[1])),
            ("height_mm", n(added.dims_mm[2])),
            ("rated_power_w", n(added.rated_power_w)),
            ("circuit_id", s(added.circuit_id)),
            ("x_mm", n(added.at_mm[0])),
            ("y_mm", n(added.at_mm[1])),
            ("cavity_width_mm", JsonValue::Null),
            ("cavity_depth_mm", JsonValue::Null),
            ("cavity_height_mm", JsonValue::Null),
            ("rack_pitch_mm", JsonValue::Null),
        ] {
            m.insert(k.to_owned(), v);
        }
        fixtures.push(row);
    }
    Ok(a)
}

/// A room resolved by FrankenSim and its cycle, before it is stepped.
pub struct Resolved {
    pub spec: RoomSpec,
    pub model: RoomModel<'static>,
    pub cycle_model: RefrigerantModelV1,
    pub kitchen: Kitchen,
    /// The cycle solved at the kitchen air (`duty_air_k`) while resolving, which a room's first
    /// step at that condenser air would otherwise solve again.
    pub duty_kitchen: ClosedCycleSummaryV1,
    pub duty_air_k: f64,
}

/// Resolve `specs` through FrankenSim's `kitchen_run::cold_parts` and `kitchen_cold::room_model`.
/// A reach-in's box carries its (pinned, nameplate-sized) cycle's capacity at the kitchen air as its
/// rated evaporator capacity.
///
/// # Errors
/// FrankenSim refuses the request, a room or a cycle.
pub fn resolve(specs: Vec<RoomSpec>) -> Result<Vec<Resolved>, String> {
    let assembly = parse_canonical_json(ASSEMBLY).map_err(|e| format!("assembly: {e}"))?;
    let amb = |k: &str| -> Result<f64, String> {
        match &assembly {
            JsonValue::Object(m) => match m.get("ambient") {
                Some(JsonValue::Object(a)) => match a.get(k) {
                    Some(JsonValue::Number(x)) => Ok(*x),
                    _ => Err(format!("assembly ambient lacks {k}")),
                },
                _ => Err("assembly lacks ambient".to_owned()),
            },
            _ => Err("assembly is not an object".to_owned()),
        }
    };
    let kitchen_air_k = amb("t_amb_k")?;
    let mut capacity = Vec::with_capacity(specs.len());
    let mut duties = Vec::with_capacity(specs.len());
    let mut models = Vec::with_capacity(specs.len());
    for r in &specs {
        let model = RefrigerantModelV1::for_species(species(r.cycle.refrigerant)?)
            .map_err(|e| format!("{}: refrigerant {}: {e}", r.room_id, r.cycle.refrigerant))?;
        let duty = solve(&model, &r.cycle, kitchen_air_k)?;
        capacity.push(duty.q_evap_w);
        duties.push(duty);
        models.push(model);
    }
    let mut walk_in_doors = Vec::new();
    let mut rooms = Vec::new();
    for (r, cap) in specs.iter().zip(&capacity) {
        if r.added.is_none() {
            walk_in_doors.push((r.room_id, door_json(&r.door)));
        }
        rooms.push((r.room_id, room_json(r, *cap)));
    }
    let top = o(vec![
        ("assembly", assembly_with(&specs)?),
        (
            "operation",
            o(vec![
                (
                    "schedule",
                    o(vec![
                        ("step_s", n(60.0)),
                        ("room_k", n(kitchen_air_k)),
                        ("site_elevation_m", n(0.0)),
                        ("day_types", o(vec![("weekday", o(vec![("days_per_month", n(22.0))])), ("weekend", o(vec![("days_per_month", n(8.0))]))])),
                    ]),
                ),
                ("walk_in_doors", o(walk_in_doors)),
                (
                    "cold_rooms",
                    o(vec![
                        ("step_s", n(60.0)),
                        ("outage_start_h", n(18.0)),
                        ("outage_horizon_h", n(24.0)),
                        ("rooms", o(rooms)),
                    ]),
                ),
            ]),
        ),
    ]);
    let JsonValue::Object(top) = top else { unreachable!() };
    let dir = Path::new(".");
    let (assembly, doors, _month) = crate::kitchen_run::cold_parts(&top, dir)?;
    let kitchen = Kitchen {
        t_k: assembly.ambient.t_amb_k,
        rh: assembly.ambient.rh_amb,
        p_pa: assembly.ambient.barometric_pressure_pa,
        slab_k: assembly.shell.slab_temp_k,
    };
    let mut out = Vec::with_capacity(specs.len());
    for ((spec, cycle_model), duty_kitchen) in specs.into_iter().zip(models).zip(duties) {
        let model = room_model(top.get("operation"), &assembly, &doors, None, dir, spec.room_id)?;
        out.push(Resolved { spec, model, cycle_model, kitchen, duty_kitchen, duty_air_k: kitchen_air_k });
    }
    Ok(out)
}

/// The crew's and the controller's inputs to one step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColdInputs {
    /// Step [s], at most 60.
    pub dt_s: f64,
    /// Open fraction of the door: 0 shut .. 1 one leaf fully open (up to the leaves).
    pub door_fraction: f64,
    /// Heat the crew's food puts into the room air [W] (positive: warm food going in).
    pub food_w: f64,
    /// Air at the condenser [K]; `None`: the kitchen's.
    pub condenser_k: Option<f64>,
    /// Set point [K]; `None`: the room's.
    pub setpoint_k: Option<f64>,
    /// The compressor may run (a power cut or a service lockout stops it).
    pub compressor_enabled: bool,
    /// Force a defrost on or off; `None`: the room's schedule.
    pub defrost: Option<bool>,
}

/// What one step did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColdStep {
    /// Room air after the step [K].
    pub air_k: f64,
    /// Coldest and warmest stock core after the step [K] (`NaN` without stock).
    pub stock_core_min_k: f64,
    pub stock_core_max_k: f64,
    /// Heat the evaporator took from the air [W].
    pub evaporator_w: f64,
    /// The evaporator's capacity at the condenser air (0 in defrost or locked out) [W].
    pub capacity_w: f64,
    /// Fraction of the step the compressor ran.
    pub compressor_on: f64,
    /// Electric draw: compressor and condenser fan in proportion, evaporator fans, defrost heater [W].
    pub electric_w: f64,
    /// The door's whole exchange load as it entered the air's balance [W].
    pub door_w: f64,
    /// The door's exchange load, sensible, latent and frost [W].
    pub door_sensible_w: f64,
    pub door_latent_w: f64,
    pub door_frost_w: f64,
    /// Heat through panels and slab [W].
    pub envelope_w: f64,
    /// Heat the stock gave the air [W] (negative: the stock took heat).
    pub stock_w: f64,
    /// Frost on the evaporator [kg] (doorway moisture into a room below freezing; a defrost clears it).
    pub frost_kg: f64,
    /// A defrost is on.
    pub defrost: bool,
    /// The air is above the room's hold limit.
    pub warm_alarm: bool,
    /// The door has stood open longer than five minutes.
    pub door_alarm: bool,
}

/// The longest a door may stand open before the controller's door alarm sounds [s] (estimate: the
/// door-ajar delay common cold-room controllers ship with).
pub const DOOR_ALARM_S: f64 = 300.0;

/// A cold room in the kitchen, stepped live.
pub struct ColdRoom {
    pub spec: RoomSpec,
    model: RoomModel<'static>,
    physics: RoomPhysics,
    cycle_model: RefrigerantModelV1,
    kitchen: Kitchen,
    stock: Vec<FoodBody>,
    duty_at: Option<(u64, ClosedCycleSummaryV1)>,
    /// Room air [K].
    pub air_k: f64,
    /// Seconds into the day (for the defrost schedule).
    pub time_of_day_s: f64,
    pub frost_kg: f64,
    pub door_open_s: f64,
    /// Books since the room was built [J]: heat gained by the air from outside, taken by the
    /// evaporator, given to the stock (through its faces), and the stock's moisture enthalpy.
    pub gained_j: f64,
    pub removed_j: f64,
    pub to_stock_j: f64,
    pub stock_matter_j: f64,
    pub electric_j: f64,
    stock_h0_j: f64,
    air0_k: f64,
}

impl ColdRoom {
    /// The room at its set point, its stock (when `with_stock`) at the set point, at `time_of_day_s`.
    ///
    /// # Errors
    /// A food card or body is refused.
    pub fn new(r: Resolved, with_stock: bool, time_of_day_s: f64) -> Result<Self, String> {
        let physics = r.model.physics();
        let mut stock = Vec::new();
        if with_stock {
            for q in &r.spec.stock {
                let spec = FoodSpec {
                    card: FoodCard::parse(q.card, q.card_text).map_err(|e| format!("{}: {e}", q.class))?,
                    family: ClosureFamily::parse(q.family).map_err(|e| format!("{}: {e}", q.class))?,
                    geometry: q.geometry,
                    n_cells: 6,
                };
                stock.push(FoodBody::new(&spec, physics.setpoint_k, q.mass_kg).map_err(|e| format!("{}: {e}", q.class))?);
            }
        }
        let stock_h0_j = stock.iter().map(FoodBody::enthalpy_j).sum();
        Ok(Self {
            air_k: physics.setpoint_k,
            air0_k: physics.setpoint_k,
            spec: r.spec,
            model: r.model,
            physics,
            cycle_model: r.cycle_model,
            kitchen: r.kitchen,
            stock,
            // The same solve `duty` makes for this air, already done while resolving.
            duty_at: Some((r.duty_air_k.to_bits(), r.duty_kitchen)),
            time_of_day_s: time_of_day_s.rem_euclid(DAY_S),
            frost_kg: 0.0,
            door_open_s: 0.0,
            gained_j: 0.0,
            removed_j: 0.0,
            to_stock_j: 0.0,
            stock_matter_j: 0.0,
            electric_j: 0.0,
            stock_h0_j,
        })
    }

    /// FrankenSim's resolved physics of the room.
    #[must_use]
    pub fn physics(&self) -> &RoomPhysics {
        &self.physics
    }

    /// FrankenSim's room model (for the planned day and parity).
    #[must_use]
    pub fn model(&self) -> &RoomModel<'static> {
        &self.model
    }

    /// The air temperature the room was built at [K].
    #[must_use]
    pub fn air0_k(&self) -> f64 {
        self.air0_k
    }

    /// The kitchen side.
    #[must_use]
    pub fn kitchen(&self) -> Kitchen {
        self.kitchen
    }

    /// The cycle at condenser air `t_k`, each distinct temperature solved once in a row.
    ///
    /// # Errors
    /// The cycle refuses the temperature.
    pub fn duty(&mut self, t_k: f64) -> Result<ClosedCycleSummaryV1, String> {
        if let Some((bits, d)) = &self.duty_at
            && *bits == t_k.to_bits()
        {
            return Ok(d.clone());
        }
        let d = solve(&self.cycle_model, &self.spec.cycle, t_k)?;
        self.duty_at = Some((t_k.to_bits(), d.clone()));
        Ok(d)
    }

    /// The doorway's Gosney-Olama exchange with one leaf fully open at air `t_k`, as `kitchen_cold`
    /// takes it (its `exchange_w`), split into its parts [W].
    ///
    /// # Errors
    /// The doorway model refuses the state.
    pub fn door_exchange(&self, t_k: f64, transmission: f64) -> Result<(f64, f64, f64, f64, f64), String> {
        let d = self.spec.door;
        let spec = DoorwaySpec::gosney_olama(d.width_m, d.height_m)
            .with_curtain_transmission(transmission)
            .with_barometric_pressure_pa(self.kitchen.p_pa);
        let x = solve_gosney_olama_infiltration(
            spec,
            MoistAirState::new(self.kitchen.t_k, self.kitchen.rh),
            MoistAirState::new(t_k, d.interior_rh),
        )
        .map_err(|e| format!("door exchange: {e}"))?;
        Ok((
            x.total_refrigeration_load_w,
            x.sensible_infiltration_power_w,
            x.latent_infiltration_power_w,
            x.frost_fusion_power_w,
            x.moisture_infiltration_kg_s,
        ))
    }

    fn defrost_scheduled(&self, tod: f64) -> bool {
        self.physics
            .defrost_starts_h
            .iter()
            .any(|&h| (tod - h * HOUR_S).rem_euclid(DAY_S) < self.physics.defrost_minutes * 60.0)
    }

    /// One step.
    ///
    /// # Errors
    /// A bad input, or FrankenSim refuses the doorway, the cycle or a food body.
    pub fn step(&mut self, i: ColdInputs) -> Result<ColdStep, String> {
        if !(i.dt_s.is_finite() && i.dt_s > 0.0 && i.dt_s <= 60.0) {
            return Err(format!("cold-room step must lie in (0, 60] s, got {}", i.dt_s));
        }
        if !(i.door_fraction.is_finite() && (0.0..=self.spec.door.leaves).contains(&i.door_fraction)) {
            return Err(format!("door fraction {} outside [0, {}]", i.door_fraction, self.spec.door.leaves));
        }
        if !i.food_w.is_finite() {
            return Err("food heat must be finite".to_owned());
        }
        let dt = i.dt_s;
        let t = self.air_k;
        let tod = self.time_of_day_s;
        let defrost = i.defrost.unwrap_or_else(|| self.defrost_scheduled(tod));
        let heater_w = if defrost { self.spec.defrost_heater_w } else { 0.0 };
        let fans_w = if defrost && self.spec.defrost_heater_w > 0.0 { 0.0 } else { self.spec.evaporator_fan_w };
        let u = i.door_fraction;
        let (door_w, sens, lat, frost_w, moist) = if u > 0.0 {
            let (total, s, l, f, m) = self.door_exchange(t, self.spec.door.curtain_transmission)?;
            (u * total, u * s, u * l, u * f, u * m)
        } else {
            (0.0, 0.0, 0.0, 0.0, 0.0)
        };
        // kitchen_cold `gains`, the gasket leak off as in the planned day, with the crew's door.
        let envelope_w = self.physics.ua_kitchen_w_k * (self.kitchen.t_k - t) + self.physics.ua_slab_w_k * (self.kitchen.slab_k - t);
        let gain_w = self.physics.ua_kitchen_w_k * (self.kitchen.t_k - t)
            + self.physics.ua_slab_w_k * (self.kitchen.slab_k - t)
            + door_w
            + fans_w
            + heater_w * self.spec.defrost_to_box;
        // The stock trades heat with the air at the step's start, as kitchen_cold's outage run does.
        let mut taken_j = 0.0;
        let mut matter_j = 0.0;
        if !self.stock.is_empty() {
            let (rh, p, h_air) = (self.spec.door.interior_rh, self.kitchen.p_pa, self.spec.still_air_h_w_m2_k);
            let packaging: Vec<Option<f64>> = self.spec.stock.iter().map(|q| q.packaging_r).collect();
            let bodies = &mut self.stock;
            with_cx(SEED, |cx| -> Result<(), String> {
                for (body, r) in bodies.iter_mut().zip(&packaging) {
                    let surface = match r {
                        Some(r) => Surface::Contact { t_k: t, h_c_w_m2_k: 1.0 / (1.0 / h_air + r) },
                        None => Surface::Air { t_k: t, rh, h_w_m2_k: h_air },
                    };
                    let s = body.step(dt, Boundary::all(surface, p), cx).map_err(|e| format!("stock: {e}"))?;
                    taken_j += s.heat_in_j;
                    matter_j += s.stream_enthalpy_in_j;
                }
                Ok(())
            })?;
        }
        let condenser_k = i.condenser_k.unwrap_or(self.kitchen.t_k);
        let duty = self.duty(condenser_k)?;
        let cap = if defrost || !i.compressor_enabled { 0.0 } else { duty.q_evap_w };
        let band = self.physics.band_k;
        let lo = i.setpoint_k.unwrap_or(self.physics.setpoint_k) - 0.5 * band;
        let net_w = gain_w + i.food_w - taken_j / dt;
        let (t1, q) = thermostat(t, net_w, cap, self.physics.c_j_k, lo, band, dt);
        let on = if duty.q_evap_w > 0.0 { q / duty.q_evap_w } else { 0.0 };
        let electric_w = on * (duty.w_comp_w + self.spec.condenser_fan_w) + fans_w + heater_w;
        // Doorway moisture freezes on a coil below the ice point; a defrost melts it off.
        if defrost {
            self.frost_kg = 0.0;
        } else if self.physics.setpoint_k < 273.15 {
            self.frost_kg += moist * dt;
        }
        self.door_open_s = if u > 0.0 { self.door_open_s + dt } else { 0.0 };
        self.gained_j += (gain_w + i.food_w) * dt;
        self.removed_j += q * dt;
        self.to_stock_j += taken_j;
        self.stock_matter_j += matter_j;
        self.electric_j += electric_w * dt;
        self.air_k = t1;
        self.time_of_day_s = (tod + dt).rem_euclid(DAY_S);
        let cores: Vec<f64> = self.stock.iter().map(FoodBody::core_k).collect();
        Ok(ColdStep {
            air_k: t1,
            stock_core_min_k: cores.iter().copied().fold(f64::NAN, f64::min),
            stock_core_max_k: cores.iter().copied().fold(f64::NAN, f64::max),
            evaporator_w: q,
            capacity_w: cap,
            compressor_on: on,
            electric_w,
            door_w,
            door_sensible_w: sens,
            door_latent_w: lat,
            door_frost_w: frost_w,
            envelope_w,
            stock_w: -taken_j / dt,
            frost_kg: self.frost_kg,
            defrost,
            warm_alarm: t1 > self.physics.hold_limit_k,
            door_alarm: self.door_open_s > DOOR_ALARM_S,
        })
    }

    /// First-law closure since the room was built: what the air gained from outside less what the
    /// evaporator took, against what the air, structure and stock hold now (the stock's moisture
    /// enthalpy counted as it moved), relative to the larger of the two flows.
    #[must_use]
    pub fn closure(&self) -> f64 {
        let stock_j: f64 = self.stock.iter().map(FoodBody::enthalpy_j).sum::<f64>() - self.stock_h0_j;
        let held = self.physics.c_j_k * (self.air_k - self.air0_k) + stock_j - self.stock_matter_j;
        (held - (self.gained_j - self.removed_j)).abs() / self.gained_j.abs().max(self.removed_j.abs()).max(1.0)
    }

    /// The stock's core temperatures by class [K].
    #[must_use]
    pub fn stock_cores(&self) -> BTreeMap<&'static str, f64> {
        self.spec.stock.iter().zip(&self.stock).map(|(q, b)| (q.class, b.core_k())).collect()
    }
}

/// The open fraction `kitchen_cold` plans for `hour`: openings times their seconds over the hour.
#[must_use]
pub fn planned_fraction(spec: &RoomSpec, hour: usize) -> f64 {
    spec.openings_by_hour[hour % 24] * spec.door.open_seconds / HOUR_S
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rooms() -> Vec<ColdRoom> {
        resolve(commissary_rooms())
            .expect("resolve")
            .into_iter()
            .map(|r| ColdRoom::new(r, false, 0.0).expect("room"))
            .collect()
    }

    fn inputs(dt_s: f64, door_fraction: f64) -> ColdInputs {
        ColdInputs { dt_s, door_fraction, food_w: 0.0, condenser_k: None, setpoint_k: None, compressor_enabled: true, defrost: None }
    }

    /// The live step is kitchen_cold's own room step: with the door at the hour's planned open
    /// fraction it gives `planned_step`'s air temperature, bit for bit, through a whole day of
    /// openings, defrosts and thermostat cycling.
    #[test]
    fn live_step_is_kitchen_colds_planned_step() {
        for mut room in rooms() {
            let cap = room.model().planned_capacity_w().expect("capacity");
            let dt = 60.0;
            let mut t = room.air_k;
            for step in 0..(DAY_S / dt) as usize {
                let tod = step as f64 * dt;
                let expected = room.model().planned_step(&cap, t, tod, 0.0, dt).expect("planned");
                let u = planned_fraction(&room.spec, (tod / HOUR_S) as usize);
                let s = room.step(inputs(dt, u)).expect("step");
                assert_eq!(s.air_k.to_bits(), expected.to_bits(), "{} at {tod} s: {} vs {expected}", room.spec.room_id, s.air_k);
                t = expected;
            }
        }
    }

    /// The evaporator capacity the twin's cycle gives is the one FrankenSim's room model reports.
    #[test]
    fn cycle_capacity_is_the_room_models() {
        for mut room in rooms() {
            let k = room.kitchen().t_k;
            for t in [k, k + 10.0] {
                let mine = room.duty(t).expect("duty").q_evap_w;
                let theirs = room.model().capacity_w(t).expect("capacity");
                assert_eq!(mine.to_bits(), theirs.to_bits(), "{} at {t} K", room.spec.room_id);
            }
        }
    }

    /// Each reach-in's pinned displacement draws its nameplate compressor power at its sizing air in
    /// FrankenSim's cycle, and sizing it afresh lands on the pinned value; a room's seeded first duty
    /// is bit-for-bit the cycle solved afresh.
    #[test]
    fn pinned_reach_in_displacements_draw_their_nameplates() {
        for spec in [reach_in_refrigerator(), reach_in_freezer()] {
            let a = spec.added.expect("reach-in");
            let r = resolve(vec![spec]).expect("resolve").pop().expect("room");
            let draw = solve(&r.cycle_model, &r.spec.cycle, a.sized_at_k).expect("solve").w_comp_w;
            assert!((draw - a.compressor_w).abs() <= SIZED_REL_TOL * a.compressor_w, "{draw} W against {} W", a.compressor_w);
            let fresh = sized(&r.cycle_model, CycleSpec { swept_m3_s: 1.0e-4, ..r.spec.cycle }, a.compressor_w, a.sized_at_k)
                .expect("sized")
                .swept_m3_s;
            let pinned = r.spec.cycle.swept_m3_s;
            assert!((fresh / pinned - 1.0).abs() < 1.0e-8, "{}: sized {fresh:e} m3/s, pinned {pinned:e}", r.spec.room_id);
            let solved = solve(&r.cycle_model, &r.spec.cycle, r.kitchen.t_k).expect("solve");
            let mut room = ColdRoom::new(r, false, 0.0).expect("room");
            let seeded = room.duty(room.kitchen().t_k).expect("duty");
            assert_eq!(seeded, solved);
        }
    }

    /// With stock, a door left open and warm food going in, the books still close.
    #[test]
    fn books_close_with_stock_door_and_food() {
        let r = resolve(vec![walk_in_cooler()]).expect("resolve").pop().expect("room");
        let mut room = ColdRoom::new(r, true, 6.0 * HOUR_S).expect("room");
        for k in 0..240 {
            let door = if (30..40).contains(&k) { 1.0 } else { 0.0 };
            let food = if (100..110).contains(&k) { 2_000.0 } else { 0.0 };
            room.step(ColdInputs { food_w: food, ..inputs(30.0, door) }).expect("step");
        }
        assert!(room.closure() < 1e-9, "closure {}", room.closure());
    }

    /// Opening the door costs the room: the air warms, the evaporator works harder, and a freezer's
    /// coil frosts, which a defrost clears.
    #[test]
    fn an_open_door_warms_the_air_and_frosts_a_freezer() {
        let rs = resolve(vec![walk_in_freezer()]).expect("resolve");
        let r = rs.into_iter().next().expect("room");
        let mut room = ColdRoom::new(r, false, 4.0 * HOUR_S).expect("room");
        for _ in 0..30 {
            room.step(inputs(60.0, 0.0)).expect("settle");
        }
        let shut = room.air_k;
        let mut s = ColdStep::default();
        for _ in 0..4 {
            s = room.step(inputs(60.0, 1.0)).expect("open");
        }
        assert!(room.air_k > shut, "{} after {shut}", room.air_k);
        assert!(s.door_sensible_w > 0.0 && s.door_latent_w > 0.0 && s.door_frost_w > 0.0);
        assert!(room.frost_kg > 0.0);
        assert!(!s.door_alarm);
        for _ in 0..2 {
            s = room.step(inputs(60.0, 1.0)).expect("open");
        }
        assert!(s.door_alarm, "the door has stood open six minutes");
        let d = room.step(ColdInputs { defrost: Some(true), ..inputs(60.0, 0.0) }).expect("defrost");
        assert!(d.defrost && room.frost_kg == 0.0 && d.capacity_w == 0.0);
    }

    /// A reach-in's day under DOE's closed-door-plus-openings test conditions (75 F room, 8 hours of
    /// openings; assumed six six-second openings an hour per leaf) uses less than the federal
    /// maximum for its class (10 CFR 431.66, 2017: VCS.SC.M 0.05 V + 1.36, VCS.SC.L 0.22 V + 1.38
    /// kWh/day, V in ft^3) and more than a quarter of it. The named estimates of the reach-in specs
    /// are a plausible compliant unit, not a measured one.
    #[test]
    fn reach_ins_land_inside_the_federal_envelope() {
        for (spec, a, b) in [(reach_in_refrigerator(), 0.05, 1.36), (reach_in_freezer(), 0.22, 1.38)] {
            let r = resolve(vec![spec]).expect("resolve").pop().expect("room");
            let v_ft3 = r.spec.added.expect("reach-in").box_spec.internal_volume_m3 * 35.314_666_7;
            let mut room = ColdRoom::new(r, false, 0.0).expect("room");
            let leaves = room.spec.door.leaves;
            let room_75f = 297.039;
            let (dt, mut kwh) = (30.0, 0.0);
            for day in 0..2 {
                for k in 0..(DAY_S / dt) as usize {
                    let tod = k as f64 * dt;
                    let in_test = (8.0 * HOUR_S..16.0 * HOUR_S).contains(&tod);
                    // Six 6 s openings an hour per leaf: open for the first 6 s of each 10 minutes.
                    let door = if in_test && tod.rem_euclid(600.0) < 6.0 { leaves * 6.0 / dt } else { 0.0 };
                    let s = room
                        .step(ColdInputs { condenser_k: Some(room_75f), ..inputs(dt, door.min(leaves)) })
                        .expect("step");
                    if day == 1 {
                        kwh += s.electric_w * dt / 3.6e6;
                    }
                }
            }
            let max = a * v_ft3 + b;
            println!("{}: {kwh:.2} kWh/day, federal maximum {max:.2} kWh/day ({v_ft3:.1} ft3)", room.spec.room_id);
            assert!(kwh < max && kwh > 0.25 * max, "{}: {kwh} kWh against {max}", room.spec.room_id);
        }
    }
}
