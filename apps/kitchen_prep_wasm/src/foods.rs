//! Foods the prep equipment works, from FrankenSim's own material database.
//!
//! - Cutting: the `kitchen-atkins-cutting-v1` card pack (`data/matdb/kitchen-v1/surfaces/
//!   atkins-blade-food-cutting`): fracture toughness, shear yield, Young's modulus, flank friction,
//!   Archard wear coefficient and reference edge radius per food.
//! - Bulk properties: the food's proximate composition card (`data/matdb/kitchen-v1/foods/*`,
//!   USDA FoodData Central fractions) evaluated by FrankenSim's Choi–Okos evaluator
//!   (`fs-thermochem`, ASHRAE 1986 table): density, specific heat and conductivity at the food's
//!   temperature, and its water fraction.
//!
//! Two inputs are not in those cards and are named estimates here: the fat melting point that
//! FrankenSim's slicer uses to predict fat smearing (milk fat 304 K, beef fat 305 K, as FrankenSim's
//! kitchen engine takes them; 330 K, above any kitchen temperature, for fat-free produce and bread)
//! and the Taylor–Quinney fraction of plastic work released as heat (0.85, the engine's value).

use fs_qty::Temperature;
use fs_thermochem::caloric::proximate::{ChoiOkosEvaluator, ProximateComposition, ProximateFractions};

use crate::cutting::FoodCuttingParams;

const ATKINS_CARDS: &str = include_str!(
    "../../../../frankensim/data/matdb/kitchen-v1/surfaces/atkins-blade-food-cutting/constitutive.tsv"
);

/// A food the prep equipment can take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Food {
    RawCarrot,
    RawOnion,
    RawPotato,
    AgedCheddar,
    RawBeef,
    CrustyBread,
    /// Lean bread dough at 60 % baker's hydration (mixer only).
    BreadDough60,
    /// Lean bread dough at 70 % baker's hydration (mixer only).
    BreadDough70,
    /// Pizza dough at 62 % hydration (mixer only).
    PizzaDough62,
}

impl Food {
    /// The food for a browser code; unknown codes are refused.
    pub fn from_code(code: u32) -> Result<Self, String> {
        Ok(match code {
            0 => Self::RawCarrot,
            1 => Self::RawOnion,
            2 => Self::RawPotato,
            3 => Self::AgedCheddar,
            4 => Self::RawBeef,
            5 => Self::CrustyBread,
            10 => Self::BreadDough60,
            11 => Self::BreadDough70,
            12 => Self::PizzaDough62,
            _ => return Err(format!("no food with code {code}")),
        })
    }

    /// The FrankenSim proximate food card.
    fn proximate_card(self) -> &'static str {
        match self {
            Self::RawCarrot => include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/carrot-raw/constitutive.tsv"),
            Self::RawOnion => include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/onion-yellow-raw/constitutive.tsv"),
            Self::RawPotato => include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/potato-russet-whole/constitutive.tsv"),
            Self::AgedCheddar => include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/cheese-cheddar-aged/constitutive.tsv"),
            Self::RawBeef => include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/beef-top-sirloin/constitutive.tsv"),
            Self::CrustyBread => include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/bread-white-crumb/constitutive.tsv"),
            Self::BreadDough60 => include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/bread-dough-lean-60pct/constitutive.tsv"),
            Self::BreadDough70 => include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/bread-dough-lean-70pct/constitutive.tsv"),
            Self::PizzaDough62 => include_str!("../../../../frankensim/data/matdb/kitchen-v1/foods/pizza-dough-62pct/constitutive.tsv"),
        }
    }

    /// The model name of the food's Atkins cutting card, if it has one.
    fn atkins_model(self) -> Option<&'static str> {
        Some(match self {
            Self::RawCarrot => "raw_carrot",
            Self::RawOnion => "raw_onion",
            Self::RawPotato => "raw_potato",
            Self::AgedCheddar => "cheddar_cheese",
            Self::RawBeef => "raw_beef",
            Self::CrustyBread => "crusty_bread",
            Self::BreadDough60 | Self::BreadDough70 | Self::PizzaDough62 => return None,
        })
    }

    /// Fat melting point for FrankenSim's smearing prediction [K] (see the module note).
    fn fat_melt_k(self) -> f64 {
        match self {
            Self::AgedCheddar => 304.15,
            Self::RawBeef => 305.15,
            _ => 330.0,
        }
    }

    /// Whether the food is a dough (the mixer's foods).
    #[must_use]
    pub fn is_dough(self) -> bool {
        matches!(self, Self::BreadDough60 | Self::BreadDough70 | Self::PizzaDough62)
    }
}

/// One `parameter` value of a FrankenSim constitutive card.
fn card_value(card: &str, model: &str, name: &str) -> Result<f64, String> {
    card.lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .find(|c| c.len() >= 4 && c[0] == "parameter" && c[1] == model && c[2] == name)
        .ok_or_else(|| format!("card model {model} lacks {name}"))?[3]
        .parse::<f64>()
        .map_err(|e| format!("card {model}.{name}: {e}"))
}

/// Bulk properties of a food at one temperature, from its proximate card by Choi–Okos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BulkProperties {
    /// Bulk density (gas pores included) [kg/m^3].
    pub density_kg_m3: f64,
    /// Apparent specific heat (latent heat of any ice included) [J/(kg K)].
    pub cp_j_kg_k: f64,
    /// Effective conductivity [W/(m K)].
    pub conductivity_w_m_k: f64,
    /// Total water mass fraction.
    pub water_fraction: f64,
}

/// The food's proximate composition from its FrankenSim card.
fn composition(food: Food) -> Result<ProximateComposition, String> {
    let card = food.proximate_card();
    let v = |name: &str| card_value(card, "proximate", name);
    let fractions = ProximateFractions {
        water: v("water")?,
        protein: v("protein")?,
        fat: v("fat")?,
        carbohydrate: v("carbohydrate")?,
        fiber: v("fiber")?,
        ash: v("ash")?,
    };
    let comp = ProximateComposition::new(fractions, v("x_b")?, v("t_f_k")?)
        .map_err(|e| format!("{food:?} proximate card: {e:?}"))?;
    match v("porosity_gas") {
        Ok(p) if p > 0.0 => comp.with_porosity_gas(p).map_err(|e| format!("{food:?} porosity: {e:?}")),
        _ => Ok(comp),
    }
}

/// Bulk properties of `food` at `t_k`.
///
/// # Errors
/// The card does not parse, or the evaluator refuses the temperature.
pub fn bulk(food: Food, t_k: f64) -> Result<BulkProperties, String> {
    let comp = composition(food)?;
    let eval = ChoiOkosEvaluator::ashrae_default()
        .evaluate(&comp, Temperature::new(t_k))
        .map_err(|e| format!("{food:?} at {t_k} K: {e:?}"))?;
    Ok(BulkProperties {
        density_kg_m3: eval.density().value(),
        cp_j_kg_k: eval.cp_apparent().value(),
        conductivity_w_m_k: eval.k_effective().value(),
        water_fraction: card_value(food.proximate_card(), "proximate", "water")?,
    })
}

/// FrankenSim's cutting parameters for `food` at `t_k`: its Atkins card, with the bulk properties
/// of its proximate card at that temperature.
///
/// # Errors
/// The food has no cutting card (a dough), a card does not parse, or the evaluator refuses.
pub fn cutting(food: Food, t_k: f64) -> Result<FoodCuttingParams, String> {
    let model = food.atkins_model().ok_or_else(|| format!("{food:?} has no cutting card"))?;
    let b = bulk(food, t_k)?;
    let c = |name: &str| card_value(ATKINS_CARDS, model, name);
    let params = FoodCuttingParams {
        fracture_toughness_gc_j_m2: c("fracture_toughness_gc")?,
        shear_yield_k_pa: c("shear_yield_k")?,
        youngs_modulus_e_pa: c("youngs_modulus_e")?,
        flank_friction_mu: c("flank_friction_mu")?,
        archard_wear_coeff_inv_pa: c("archard_wear_coeff")?,
        edge_radius_ref_m: c("edge_radius_ref_m")?,
        taylor_quinney_beta: 0.85,
        density_kg_m3: b.density_kg_m3,
        specific_heat_j_kg_k: b.cp_j_kg_k,
        thermal_conductivity_w_m_k: b.conductivity_w_m_k,
        water_mass_fraction: b.water_fraction,
        fat_melt_temp_k: food.fat_melt_k(),
    };
    params.validate().map_err(|e| format!("{food:?} cutting parameters: {e}"))?;
    Ok(params)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_food_has_choi_okos_properties_and_every_solid_food_a_cutting_card() {
        for code in [0, 1, 2, 3, 4, 5, 10, 11, 12] {
            let food = Food::from_code(code).expect("food");
            let b = bulk(food, 293.15).expect("bulk");
            assert!(b.density_kg_m3 > 300.0 && b.density_kg_m3 < 1_400.0, "{food:?} {b:?}");
            assert!(b.cp_j_kg_k > 1_500.0 && b.cp_j_kg_k < 4_200.0, "{food:?} {b:?}");
            assert!(b.conductivity_w_m_k > 0.05 && b.conductivity_w_m_k < 0.7, "{food:?} {b:?}");
            if !food.is_dough() {
                let c = cutting(food, 293.15).expect("cutting");
                assert!(c.fracture_toughness_gc_j_m2 > 0.0);
            }
        }
        // Carrot: FrankenSim's kitchen engine takes 1040 kg/m^3 and 3890 J/(kg K) by hand; the card's
        // composition gives the same to within a few percent.
        let carrot = bulk(Food::RawCarrot, 293.15).expect("carrot");
        assert!((carrot.density_kg_m3 - 1_040.0).abs() < 60.0, "{carrot:?}");
        assert!((carrot.cp_j_kg_k - 3_890.0).abs() < 200.0, "{carrot:?}");
        assert!(Food::from_code(99).is_err());
    }
}
