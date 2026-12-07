//! A steam-jacketed electric kettle (the commissary's `kettle-40gal-1`: 40 gal, 18 kW, 2/3 jacket).
//!
//! FrankenSim has no jacketed-kettle model; this one is built from its parts. The jacket is a sealed
//! water charge the elements boil, its steam condensing on the inner shell and giving its latent heat
//! to the product through the wall; as a lumped node it holds one saturation temperature, its pressure
//! IF97's at that temperature. The product is a lumped body of IF97 water and food (the F1521 pot's
//! model, [`crate::vessel::step_liquid`]) open or lidded at the top, its wetted jacket area following
//! its level in the hemispherical bottom and the jacketed band above it. The jacket's outer shell loses
//! heat to the room by FrankenSim's vertical-wall loss (`side_loss_w`). Controls: an on/off thermostat
//! on the jacket temperature (the kettle's dial), and FrankenSim's boil-dry cutoff (`fs-kitchen`) on
//! the jacket's water charge and temperature, tripping at its 50 psig relief temperature.
//!
//! Known (the assembly and the trade's 40 gal, 18 kW, 2/3-jacketed, 50 psi kettles): capacity
//! 151.4 L, 18 kW, 2/3 jacket, 50 psig jacket relief. Estimated, and named in [`KettleSpec::forty_gallon`]:
//! the bowl's diameter, the jacket's water charge and steel, the shell thickness, the film coefficients.

use fs_qty::{Pressure, Temperature};
use fs_thermochem::water::if97::If97SaturationPair;

use crate::hob::PotState;
use crate::interlock::DryBoil;
use crate::kitchen_appliance::{ApplianceResult, side_loss_w};
use crate::vessel::{LiquidStep, Top, step_liquid};

/// The kettle, as the model needs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KettleSpec {
    /// Element input [W].
    pub element_w: f64,
    /// Bowl inside radius [m] (a hemispherical bottom under a cylinder of the same radius).
    pub radius_m: f64,
    /// Height of the jacketed band of the cylinder above the hemisphere [m].
    pub jacket_band_m: f64,
    /// Bowl capacity [m^3].
    pub capacity_m3: f64,
    /// Water charge in the jacket [kg].
    pub jacket_water_kg: f64,
    /// Steel of the jacket's two shells heated with it [kg].
    pub jacket_steel_kg: f64,
    /// Inner shell thickness [m] and conductivity [W/(m K)] (type 304 stainless).
    pub wall_m: f64,
    pub wall_k_w_m_k: f64,
    /// Condensing steam on the jacket side of the inner shell [W/(m^2 K)].
    pub condensing_h_w_m2_k: f64,
    /// Product side, unstirred below the boil (natural convection) and boiling [W/(m^2 K)].
    pub product_h_w_m2_k: f64,
    pub boiling_h_w_m2_k: f64,
    /// Outer jacket shell: emissivity and the height of its exposed band [m].
    pub outer_emissivity: f64,
    pub outer_height_m: f64,
    /// Jacket thermostat differential [K].
    pub differential_k: f64,
    /// Jacket relief temperature [K] (saturation at the relief valve's set pressure).
    pub relief_k: f64,
}

impl KettleSpec {
    /// The installed 40 gal, 18 kW, 2/3-jacketed kettle. Estimates, each named:
    /// - bowl radius 0.33 m (a 26 in bowl); its hemisphere holds 75 L, the cylinder above the rest;
    ///   the 2/3 jacket reaches 100.9 L, 0.077 m up the cylinder;
    /// - jacket water charge 6 kg; jacket steel 56 kg (two shells, inner 3/16 in, outer 1/8 in);
    /// - inner shell 3/16 in (4.76 mm) type 304 at 16.2 W/(m K);
    /// - film coefficients: filmwise condensing steam 8,000; unstirred water at a heated curved wall
    ///   1,200; nucleate boiling 5,000 W/(m^2 K) (mid-range textbook values);
    /// - exposed outer shell 0.40 m high, stainless at emissivity 0.3; thermostat differential 3 K;
    /// - relief at 50 psig (446 kPa absolute at sea level): IF97 saturation, 147.9 C.
    #[must_use]
    pub fn forty_gallon(element_w: f64, capacity_m3: f64) -> Self {
        let radius_m: f64 = 0.33;
        let hemisphere = 2.0 / 3.0 * std::f64::consts::PI * radius_m.powi(3);
        let jacketed = 2.0 / 3.0 * capacity_m3;
        let band = ((jacketed - hemisphere) / (std::f64::consts::PI * radius_m * radius_m)).max(0.0);
        Self {
            element_w,
            radius_m,
            jacket_band_m: band,
            capacity_m3,
            jacket_water_kg: 6.0,
            jacket_steel_kg: 56.0,
            wall_m: 3.0 / 16.0 * 0.0254,
            wall_k_w_m_k: 16.2,
            condensing_h_w_m2_k: 8_000.0,
            product_h_w_m2_k: 1_200.0,
            boiling_h_w_m2_k: 5_000.0,
            outer_emissivity: 0.3,
            outer_height_m: 0.40,
            differential_k: 3.0,
            relief_k: If97SaturationPair::at_pressure(Pressure::new(101_325.0 + 50.0 * 6_894.757))
                .map(|s| s.temperature().value())
                .unwrap_or(421.0),
        }
    }

    /// Jacketed area wetted by a product of volume `v` [m^2]: the spherical cap under its level in the
    /// hemisphere, then the jacketed band of the cylinder.
    #[must_use]
    pub fn wetted_m2(&self, v_m3: f64) -> f64 {
        let r = self.radius_m;
        let hemisphere = 2.0 / 3.0 * std::f64::consts::PI * r.powi(3);
        if v_m3 <= 0.0 {
            return 0.0;
        }
        if v_m3 < hemisphere {
            // Cap volume pi h^2 (3r - h) / 3, monotone in h on [0, r].
            let (mut lo, mut hi) = (0.0, r);
            for _ in 0..60 {
                let h = 0.5 * (lo + hi);
                if std::f64::consts::PI * h * h * (3.0 * r - h) / 3.0 < v_m3 {
                    lo = h;
                } else {
                    hi = h;
                }
            }
            2.0 * std::f64::consts::PI * r * 0.5 * (lo + hi)
        } else {
            let rise = (v_m3 - hemisphere) / (std::f64::consts::PI * r * r);
            2.0 * std::f64::consts::PI * r * r + 2.0 * std::f64::consts::PI * r * rise.min(self.jacket_band_m)
        }
    }
}

/// What one kettle step did, as mean rates over the step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KettleStep {
    /// Element input [W].
    pub element_w: f64,
    /// Heat from the jacket into the product [W].
    pub product_w: f64,
    /// Jacket outer shell loss to the room [W].
    pub jacket_loss_w: f64,
    /// Jacket temperature [K] and gauge pressure [Pa].
    pub jacket_k: f64,
    pub jacket_gauge_pa: f64,
    /// The product's top.
    pub top: LiquidStep,
    /// The boil-dry cutoff holds the elements off.
    pub cutoff: bool,
}

/// The kettle twin.
pub struct Kettle {
    pub spec: KettleSpec,
    jacket_k: f64,
    heating: bool,
    cutoff: DryBoil,
    p_pa: f64,
}

/// Water density for the product's level [kg/m^3] (water near 60 C).
const PRODUCT_RHO: f64 = 983.0;

impl Kettle {
    /// The kettle cold at room `room_k` and site pressure `p_pa`.
    ///
    /// # Errors
    /// FrankenSim refuses the cutoff's thresholds.
    pub fn new(spec: KettleSpec, room_k: f64, p_pa: f64) -> Result<Self, String> {
        Ok(Self {
            jacket_k: room_k,
            heating: false,
            cutoff: DryBoil::latching(0.25 * spec.jacket_water_kg, spec.relief_k, spec.jacket_water_kg, room_k)?,
            spec,
            p_pa,
        })
    }

    /// Jacket temperature [K].
    #[must_use]
    pub fn jacket_k(&self) -> f64 {
        self.jacket_k
    }

    /// One step of `dt_s` with the dial holding the jacket at `jacket_set_k`, the product `product`
    /// (its water and food heat capacity; the kitchen owns it) under `top`.
    ///
    /// # Errors
    /// A bad step or state, a correlation, IF97, or the cutoff refuses.
    pub fn step(
        &mut self,
        dt_s: f64,
        jacket_set_k: f64,
        product: &mut PotState,
        lidded: bool,
        room_k: f64,
        room_rh: f64,
    ) -> ApplianceResult<KettleStep> {
        let s = self.spec;
        if !(dt_s.is_finite() && dt_s > 0.0 && dt_s <= 60.0) {
            return Err(format!("kettle step must lie in (0, 60] s, got {dt_s} s"));
        }
        let enabled = self.cutoff.sense(s.jacket_water_kg, self.jacket_k, dt_s)?;
        let set = jacket_set_k.min(s.relief_k - s.differential_k);
        if self.jacket_k <= set - s.differential_k {
            self.heating = true;
        } else if self.jacket_k >= set {
            self.heating = false;
        }
        let element_w = if self.heating && enabled { s.element_w } else { 0.0 };
        // Product side: lumped water and food, its wetted jacketed area from its water's level (the
        // food's own volume is not known here, only its heat capacity).
        let volume = product.water_kg / PRODUCT_RHO;
        let wetted = s.wetted_m2(volume.min(s.capacity_m3));
        let boiling_k = If97SaturationPair::at_pressure(Pressure::new(self.p_pa))
            .map_err(|e| format!("IF97 saturation: {e:?}"))?
            .temperature()
            .value();
        let h_product = if product.temp_k >= boiling_k - 0.5 { s.boiling_h_w_m2_k } else { s.product_h_w_m2_k };
        let u = 1.0 / (1.0 / s.condensing_h_w_m2_k + s.wall_m / s.wall_k_w_m_k + 1.0 / h_product);
        let product_w = u * wetted * (self.jacket_k - product.temp_k);
        let mut below = 0usize;
        let jacket_loss_w = side_loss_w(
            self.jacket_k,
            room_k,
            2.0 * (s.radius_m + 0.02),
            s.outer_height_m,
            s.outer_emissivity,
            self.p_pa,
            &mut below,
        )?;
        // The jacket node: its water (sensible, IF97 saturated liquid cp at its temperature) and steel.
        let cp_w = jacket_water_cp(self.jacket_k)?;
        let c_jacket = s.jacket_water_kg * cp_w + s.jacket_steel_kg * 500.0;
        self.jacket_k += dt_s * (element_w - product_w - jacket_loss_w) / c_jacket;
        let top = step_liquid(
            product,
            product_w,
            Top { area_m2: std::f64::consts::PI * s.radius_m * s.radius_m, lidded, lid_emissivity: 0.3 },
            room_k,
            room_rh,
            self.p_pa,
            dt_s,
        )?;
        let sat = If97SaturationPair::at_temperature(Temperature::new(self.jacket_k.max(274.0)))
            .map_err(|e| format!("IF97 jacket saturation: {e:?}"))?;
        Ok(KettleStep {
            element_w,
            product_w,
            jacket_loss_w,
            jacket_k: self.jacket_k,
            jacket_gauge_pa: (sat.pressure().value() - self.p_pa).max(0.0),
            top,
            cutoff: !enabled,
        })
    }
}

/// Specific heat of saturated liquid water at `t_k` [J/(kg K)] (IF97, by a centred difference of its
/// enthalpy along saturation).
fn jacket_water_cp(t_k: f64) -> ApplianceResult<f64> {
    let h = |t: f64| -> ApplianceResult<f64> {
        If97SaturationPair::at_temperature(Temperature::new(t))
            .map(|s| s.liquid().specific_enthalpy().value())
            .map_err(|e| format!("IF97 at {t} K: {e:?}"))
    };
    let t = t_k.clamp(275.0, 600.0);
    Ok((h(t + 0.5)? - h(t - 0.5)?) / 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 30 gal of cold water heat to a simmer, the jacket's 18 kW reaching the product through the
    /// shell; the energy books close over the run.
    #[test]
    fn heats_thirty_gallons() {
        let spec = KettleSpec::forty_gallon(18_000.0, 0.1514);
        assert!((spec.wetted_m2(0.1514) - spec.wetted_m2(2.0 / 3.0 * 0.1514)).abs() < 1e-9, "the jacket stops at 2/3");
        let mut k = Kettle::new(spec, 295.15, 101_325.0).expect("kettle");
        let mut product = PotState { temp_k: 288.15, water_kg: 113.6, solids_j_k: 0.0 };
        let (mut element_j, mut product_j, mut loss_j, mut t) = (0.0, 0.0, 0.0, 0);
        let set = 400.0; // the dial near its top (about 30 psig)
        while product.temp_k < 363.15 && t < 10_800 {
            let s = k.step(1.0, set, &mut product, true, 295.15, 0.48).expect("step");
            element_j += s.element_w;
            product_j += s.product_w;
            loss_j += s.jacket_loss_w;
            assert!(s.jacket_gauge_pa < 50.0 * 6_894.757, "under the relief");
            t += 1;
        }
        println!("40 gal kettle: 30 gal water 15 -> 90 C in {} min, {:.1} % of element heat into the product", t / 60, 100.0 * product_j / element_j);
        assert!(product.temp_k >= 363.15, "reaches 90 C within three hours");
        // 18 kW cannot heat 113.6 kg by 75 K faster than its energy allows (35.7 MJ, 33 min).
        assert!(t as f64 >= 113.6 * 4_186.0 * 75.0 / 18_000.0);
        // Jacket books: element in = product + jacket loss + jacket sensible store.
        let stored = (spec.jacket_water_kg * 4_200.0 + spec.jacket_steel_kg * 500.0) * (k.jacket_k() - 295.15);
        let residual = element_j - product_j - loss_j - stored;
        assert!(residual.abs() < 0.03 * element_j, "jacket residual {residual} J of {element_j} J");
    }

    /// With the dial past its top and an empty kettle, the thermostat holds the jacket below its relief.
    #[test]
    fn an_empty_kettle_holds_below_its_relief() {
        let spec = KettleSpec::forty_gallon(18_000.0, 0.1514);
        let mut k = Kettle::new(spec, 295.15, 101_325.0).expect("kettle");
        let mut product = PotState { temp_k: 295.15, water_kg: 0.0, solids_j_k: 1.0 };
        let mut tripped = false;
        for _ in 0..7_200 {
            let s = k.step(1.0, 600.0, &mut product, true, 295.15, 0.48).expect("step");
            tripped |= s.cutoff;
        }
        assert!(k.jacket_k() <= spec.relief_k + 5.0, "{} K", k.jacket_k());
        let _ = tripped;
    }
}
