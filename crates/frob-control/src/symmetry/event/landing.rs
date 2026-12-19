//! Registered four-foot contact transition. Each generator transports
//! the *whole* simultaneous landing to a second design. The four rows
//! select four distinct perturbations of this same coupled map.

mod model;

use self::model::{DIM, DOF, G, Plant, Sole};
use super::{Error, Laws, Pair, Pairing, grazing};
use crate::symmetry::fixtures::{design, leg_design};
use crate::symmetry::parity::Action;
use crate::symmetry::use_group::{Conditions, Gravity, Instant, Twist, UseGroup};
use frob_algebra::SignedPermOp;
use frob_algebra::group::context::{Anchor, ObsGroup, Support};
use frob_core::id::{Blake3, hash_blob};
use frob_core::qty::Ratio;
use frob_sense::symmetry::guard::{Current, Observed};

const ODD: &[u8] = include_bytes!("../../../../../fixtures/symmetry/quad-odd-soles.fbot");
const DROP: &[u8] = include_bytes!("../../../../../fixtures/symmetry/drop-landing.ftask");
const GRAZE: &[u8] = include_bytes!("../../../../../fixtures/symmetry/graze-landing.ftask");
const NAMES: [&str; 4] = ["fl", "fr", "rl", "rr"];
const GENERATORS: [(usize, &str); 2] = [(1, "m_lr"), (2, "m_fa")];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandingMode {
    Physical,
    /// Plant the error of treating roll as a polar x component in m_lr.
    WrongRoll,
}

fn soles(design_name: &str) -> Result<[Sole; 4], Error> {
    match design_name {
        "quad-sym" => Ok([Sole {
            stiffness: 22000.,
            damping: 40.,
        }; 4]),
        "quad-odd-soles" => {
            let doc = design::document(ODD, "frob.design/1", design_name)?;
            let root = doc.root();
            let names = root
                .get("site_order")
                .and_then(|v| v.as_array())
                .unwrap_or_default();
            if root.get("inherits").and_then(|v| v.as_str()) != Some("quad-sym")
                || !names.iter().map(|v| v.as_str()).eq(NAMES.map(Some))
            {
                return Err(Error::Invalid("unknown sole placement"));
            }
            let positive = |key| {
                root.get(key)
                    .and_then(|x| design::numbers::<4>(x))
                    .filter(|row| row.iter().all(|&x| x > 0))
                    .ok_or(Error::Invalid("expected positive sole coefficients"))
            };
            let k = positive("sole_stiffness_n_m")?;
            let c = positive("sole_damping_ns_m")?;
            Ok(std::array::from_fn(|i| Sole {
                stiffness: k[i] as f64,
                damping: c[i] as f64,
            }))
        }
        _ => Err(Error::Invalid("unknown landing design")),
    }
}

#[derive(Debug)]
pub struct Landing {
    geometry: ObsGroup,
    observed: Observed,
    plant: Plant,
    tangential_mm_s: i64,
}

impl Landing {
    /// Two sides, two central differences per coordinate, and the
    /// nominal plus perturbed step for each role and each side.
    pub const MAX_STEPS: u64 = (GENERATORS.len() * (2 * 4 * DIM + 4 * 4)) as u64;

    /// The derivative is for the frictionless normal chart. The
    /// tangential velocity is passive and still enters the live context.
    pub fn load(design_name: &str, task: &str) -> Result<Self, Error> {
        let bytes = match task {
            "drop-landing" => DROP,
            "graze-landing" => GRAZE,
            _ => return Err(Error::Invalid("unregistered landing task")),
        };
        let doc = design::document(bytes, "frob.task/1", task)?;
        let root = doc.root();
        if root.get("scene").and_then(|v| v.as_str()) != Some("level")
            || root.get("event").and_then(|v| v.as_str()) != Some("landing")
        {
            return Err(Error::Invalid("expected level landing"));
        }
        let read = |key| {
            root.get(key)
                .and_then(|v| v.as_int53().ok())
                .ok_or(Error::Invalid("missing landing condition"))
        };
        let tangential_mm_s = read("tangential_mm_s")?;
        let drop_um = read("drop_um")?;
        let normal = read("normal_nm_s")?;
        let incoming = match (drop_um, normal) {
            (height, 0) if height > 0 => -(2. * G * (height as f64 * 1e-6)).sqrt(),
            (0, v) if v < 0 => v as f64 * 1e-9,
            _ => {
                return Err(Error::Invalid(
                    "expected free fall or specified impact speed",
                ));
            }
        };
        let geometry = leg_design("quad-sym")?;
        let mut hips = [[0.; 2]; 4];
        for (r, site) in hips.iter_mut().zip(&geometry.mechanical().layout().sites) {
            let Anchor::Grid([x, y, 0]) = site.at else {
                return Err(Error::Invalid("expected level landing geometry"));
            };
            *r = [x as f64 * 1e-6, y as f64 * 1e-6];
        }
        let plant = Plant {
            hips,
            soles: soles(design_name)?,
            incoming,
        };
        // Reacquire observation symmetry with the actual ordered cards.
        // Transport to a different model never promotes a broken mirror
        // into the current controller's Γ_obs or Γ_use.
        let mut key = geometry.key().clone();
        key.soles = Some(plant.soles.map(Sole::id).to_vec());
        let observation = geometry.mechanical().clone().observe(key)?;
        let observed = Observed::new(observation, hash_blob(bytes));
        Ok(Self {
            geometry,
            observed,
            plant,
            tangential_mm_s,
        })
    }

    #[must_use]
    pub fn sole_ids(&self) -> [Blake3; 4] {
        self.plant.soles.map(Sole::id)
    }

    /// The action on the common chassis before attaching the sole
    /// cards. It relates two models, never a controller permission.
    pub fn chassis(&self, g: usize) -> Result<Action<'_>, Error> {
        Action::new(&self.geometry, g)
    }

    /// Actual stabilizers immediately before the simultaneous landing.
    pub fn context(&self) -> Result<UseGroup, Error> {
        let current = Current {
            observation: self.observed.group().key(),
            family: self.observed.family(),
        };
        let v = self
            .tangential_mm_s
            .checked_mul(1000)
            .ok_or(Error::Invalid("speed overflow"))?;
        UseGroup::compute(
            &self.observed,
            current,
            &Instant {
                conditions: Conditions {
                    gravity: Gravity::Exact([0, 0, -1]),
                    patch: Vec::new(),
                    twist: Twist {
                        linear: [v, 0, 0],
                        angular: [0; 3],
                    },
                },
                mode: vec![
                    Support {
                        loaded: false,
                        slipping: false,
                        phase: 0
                    };
                    4
                ],
            },
        )
    }

    /// Evaluate both D₂ generators. The pre-impact and post-impact
    /// chart is [heave, roll, pitch, four heights] then the speeds.
    pub fn check(&self, laws: Laws, mode: LandingMode) -> Result<Vec<Pair>, Error> {
        self.check_metered(laws, mode, &|| true)
    }

    /// The callback must admit each physical step before it starts.
    /// A grazing report consumes no steps. Denial aborts the comparison.
    pub fn check_metered(
        &self,
        laws: Laws,
        mode: LandingMode,
        permit: &dyn Fn() -> bool,
    ) -> Result<Vec<Pair>, Error> {
        let mut reports = Vec::with_capacity(8);
        for (g, generator) in GENERATORS {
            let op = self.chassis(g)?;
            let iso = op.cartesian()?;
            let [mut roll, pitch, _] = iso
                .axial_exact([1, 1, 0])
                .ok_or(Error::Invalid("missing roll and pitch signs"))?;
            if mode == LandingMode::WrongRoll && g == 1 {
                roll = 1;
            }
            let mut action = SignedPermOp::identity(DIM);
            let mut image = self.plant;
            if laws == Laws::Exchange {
                for (i, &j) in op.sites().iter().enumerate() {
                    image.soles[j] = self.plant.soles[i];
                }
            }
            for base in [0, DOF] {
                action.signs[base + 1] = roll as i8;
                action.signs[base + 2] = pitch as i8;
                for (i, &j) in op.sites().iter().enumerate() {
                    action.perm[base + 3 + i] = base + 3 + j;
                }
            }

            let mut maps = None;
            for (i, &j) in op.sites().iter().enumerate() {
                let a = self.plant.crossing(i)?;
                let b = image.crossing(j)?;
                let verdict = if let Some(flag) = grazing(&a, &b) {
                    flag
                } else {
                    let x = self.plant.initial();
                    let y: [f64; DIM] = action
                        .try_to_matrix()?
                        .matvec(&x)?
                        .try_into()
                        .map_err(|_| Error::Invalid("wrong landing chart"))?;
                    if maps.is_none() {
                        maps = Some((
                            self.plant.derivative(x, permit)?,
                            image.derivative(y, permit)?,
                        ));
                    }
                    let (source, target) = maps
                        .as_ref()
                        .ok_or(Error::Invalid("missing landing maps"))?;
                    let mut delta = [0.; DIM];
                    delta[DOF + 3 + i] = 0.001;
                    Pairing {
                        action: &action,
                        scale: &Plant::scale(),
                        source,
                        image: target,
                    }
                    .measure(
                        &delta,
                        |d| self.plant.change(x, d, permit),
                        |d| image.change(y, d, permit),
                    )?
                };
                reports.push(Pair {
                    generator,
                    source: NAMES[i],
                    image: NAMES[j],
                    source_law: self.plant.soles[i].id(),
                    image_law: image.soles[j].id(),
                    original_norm: Ratio::new(a.transversality_norm()),
                    image_norm: Ratio::new(b.transversality_norm()),
                    verdict,
                });
            }
        }
        Ok(reports)
    }
}
