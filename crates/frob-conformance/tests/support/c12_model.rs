//! Exact D0 reference model and generic `DesignSubject` trait for Construction C-12
//! (typed ports, power-conserving wiring, five functors, rational gear/gyrator laws,
//! exact step energy balance, mirror equivalence, and memoized incremental compilation).
//!
//! Specification-first (`N10a-01` §6): `BD-054` and `BD-061..BD-063` move this suite
//! into `frob-design` and bind production types to [`DesignSubject`].

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

use frob_cert::json::JsonValue as J;
use frob_cert::kinds::poly_identity::verify_identity;
use frob_cert::kinds::rules::RuleId;
use frob_cert::limits::COMPILED_LIMITS;
use frob_cert::schema::RuleRejection;
use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_core::canon::CanonWriter;
use frob_core::id::{Blake3, hash_blob};

/// Typed port domain fixed by C-12 §1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PortKind {
    Mechanical,
    Shaft,
    Electrical,
    Thermal,
    Signal,
}

impl PortKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mechanical => "mechanical",
            Self::Shaft => "shaft",
            Self::Electrical => "electrical",
            Self::Thermal => "thermal",
            Self::Signal => "signal",
        }
    }

    #[must_use]
    pub const fn is_power_port(self) -> bool {
        !matches!(self, Self::Signal)
    }
}

/// Port orientation under the positive-into-component power convention (C-12 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PortOrientation {
    /// Positive flow enters the component (`+1`).
    Inward,
    /// Conjugate orientation for an outgoing wire end (`-1`, pairs with `Inward`).
    Outward,
}

/// Declared typed port on a component or composite boundary.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PortDecl {
    pub name: String,
    pub kind: PortKind,
    pub orientation: PortOrientation,
}

/// Typed refusals named by C-12 §7.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesignRefusal {
    /// `FROB-REF-108`: reversed port sign, duplicated power port, or algebraic loop.
    FrobRef108 {
        reason: &'static str,
        detail: String,
        repairs: Vec<&'static str>,
    },
    /// `FROB-REF-101`: incompatible port kinds wired together.
    FrobRef101 {
        lhs: PortKind,
        rhs: PortKind,
        detail: String,
    },
    /// `FROB-REF-114`: module digest or port signature mismatch on import/substitution.
    FrobRef114 { detail: String },
}

impl DesignRefusal {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::FrobRef108 { .. } => "FROB-REF-108",
            Self::FrobRef101 { .. } => "FROB-REF-101",
            Self::FrobRef114 { .. } => "FROB-REF-114",
        }
    }
}

/// Isolated negative-control mutations (`NC-0525`..`NC-0539`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mutant {
    #[default]
    None,
    /// `NC-0525`: skip attached child's mount transform in `F_kin`.
    SkipKinMount,
    /// `NC-0526`: omit child stored energy accumulation in `F_dyn`.
    DropDynStoredEnergy,
    /// `NC-0527`: skip transforming child collision boxes into parent frame in `F_geo`.
    SkipGeoTransform,
    /// `NC-0528`: drop child peak power during `F_bud` composition.
    DropBudgetPower,
    /// `NC-0529`: omit wiring swap automorphism in `F_sym`.
    DropSymWiringAuto,
    /// `NC-0530`: flip flow sign on internal Dirac wire (`f_q = +f_p`).
    FlipDiracWireSign,
    /// `NC-0531`: skip algebraic-loop cycle check.
    SkipAlgebraicLoopCheck,
    /// `NC-0532`: transformer effort sign bug `e1 = +r * e2`.
    GearPlusSign,
    /// `NC-0533`: gyrator effort sign bug `e1 = +k * f2`.
    GyratorPlusSign,
    /// `NC-0534`: explicit Euler (`omega_m`) instead of midpoint (`omega_mid`) in energy step.
    ExplicitEulerEnergy,
    /// `NC-0535`: double-book stored thermal heat as both stored and dissipated.
    DoubleBookThermalHeat,
    /// `NC-0536`: ignore reversed port sign on power wire.
    IgnoreReversedPortSign,
    /// `NC-0537`: ignore duplicated fan-out on power port.
    IgnoreDuplicatePowerPort,
    /// `NC-0538`: omit reflection matrix on `mirror` constructor placement.
    OmitMirrorReflection,
    /// `NC-0539`: omit leaf parameter from incremental memoization key.
    StaleIncrementalKey,
}

/// Exact orthogonal signed-permutation transform `(R, t_mm)` in 3D (`det in {+1, -1}`),
/// tracking handedness parity exactly in integer millimetres (D0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RigidTransform {
    pub rot: [[i8; 3]; 3],
    pub trans_mm: [i64; 3],
}

impl RigidTransform {
    pub const IDENTITY: Self = Self {
        rot: [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
        trans_mm: [0, 0, 0],
    };

    #[must_use]
    pub const fn translation(x: i64, y: i64, z: i64) -> Self {
        Self {
            rot: [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
            trans_mm: [x, y, z],
        }
    }

    #[must_use]
    pub const fn rot_z_90() -> Self {
        Self {
            rot: [[0, -1, 0], [1, 0, 0], [0, 0, 1]],
            trans_mm: [0, 0, 0],
        }
    }

    #[must_use]
    pub const fn rot_z_180() -> Self {
        Self {
            rot: [[-1, 0, 0], [0, -1, 0], [0, 0, 1]],
            trans_mm: [0, 0, 0],
        }
    }

    #[must_use]
    pub const fn reflect_x() -> Self {
        Self {
            rot: [[-1, 0, 0], [0, 1, 0], [0, 0, 1]],
            trans_mm: [0, 0, 0],
        }
    }

    #[must_use]
    pub const fn reflect_y() -> Self {
        Self {
            rot: [[1, 0, 0], [0, -1, 0], [0, 0, 1]],
            trans_mm: [0, 0, 0],
        }
    }

    #[must_use]
    pub const fn det(self) -> i8 {
        let r = self.rot;
        r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
            - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0])
    }

    #[must_use]
    pub const fn parity_flipped(self) -> bool {
        self.det() < 0
    }

    #[must_use]
    pub const fn apply_point(self, p: [i64; 3]) -> [i64; 3] {
        let r = self.rot;
        [
            self.trans_mm[0]
                + (r[0][0] as i64) * p[0]
                + (r[0][1] as i64) * p[1]
                + (r[0][2] as i64) * p[2],
            self.trans_mm[1]
                + (r[1][0] as i64) * p[0]
                + (r[1][1] as i64) * p[1]
                + (r[1][2] as i64) * p[2],
            self.trans_mm[2]
                + (r[2][0] as i64) * p[0]
                + (r[2][1] as i64) * p[1]
                + (r[2][2] as i64) * p[2],
        ]
    }

    #[must_use]
    pub const fn compose(self, rhs: Self) -> Self {
        let mut rot = [[0i8; 3]; 3];
        let mut i = 0;
        while i < 3 {
            let mut j = 0;
            while j < 3 {
                rot[i][j] = self.rot[i][0] * rhs.rot[0][j]
                    + self.rot[i][1] * rhs.rot[1][j]
                    + self.rot[i][2] * rhs.rot[2][j];
                j += 1;
            }
            i += 1;
        }
        let trans_mm = self.apply_point(rhs.trans_mm);
        Self { rot, trans_mm }
    }
}

/// Axis-aligned bounding box in integer millimetres for exact D0 `F_geo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AabbMm {
    pub min: [i64; 3],
    pub max: [i64; 3],
}

impl AabbMm {
    #[must_use]
    pub fn transformed(self, tf: RigidTransform) -> Self {
        let xs = [self.min[0], self.max[0]];
        let ys = [self.min[1], self.max[1]];
        let zs = [self.min[2], self.max[2]];
        let mut lo = [i64::MAX; 3];
        let mut hi = [i64::MIN; 3];
        for &x in &xs {
            for &y in &ys {
                for &z in &zs {
                    let q = tf.apply_point([x, y, z]);
                    for k in 0..3 {
                        lo[k] = lo[k].min(q[k]);
                        hi[k] = hi[k].max(q[k]);
                    }
                }
            }
        }
        Self { min: lo, max: hi }
    }
}

/// Six-component leaf catalogue for C-12 property tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LeafKind {
    Torso,
    HipMotor,
    GearStage,
    LinkInertia,
    Compliance,
    SensorNode,
}

impl LeafKind {
    pub const ALL: [Self; 6] = [
        Self::Torso,
        Self::HipMotor,
        Self::GearStage,
        Self::LinkInertia,
        Self::Compliance,
        Self::SensorNode,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Torso => "torso",
            Self::HipMotor => "hip_motor",
            Self::GearStage => "gear_stage",
            Self::LinkInertia => "link_inertia",
            Self::Compliance => "compliance",
            Self::SensorNode => "sensor_node",
        }
    }

    #[must_use]
    pub const fn has_storage(self) -> bool {
        matches!(self, Self::Torso | Self::LinkInertia | Self::Compliance)
    }

    #[must_use]
    pub fn ports(self) -> Vec<PortDecl> {
        let p = |name: &str, kind, orientation| PortDecl {
            name: name.to_owned(),
            kind,
            orientation,
        };
        match self {
            Self::Torso => vec![
                p("mech_out", PortKind::Mechanical, PortOrientation::Outward),
                p("elec_out", PortKind::Electrical, PortOrientation::Outward),
                p("sig_bus", PortKind::Signal, PortOrientation::Outward),
            ],
            Self::HipMotor => vec![
                p("elec_in", PortKind::Electrical, PortOrientation::Inward),
                p("shaft_out", PortKind::Shaft, PortOrientation::Outward),
                p("therm_out", PortKind::Thermal, PortOrientation::Outward),
            ],
            Self::GearStage => vec![
                p("shaft_in", PortKind::Shaft, PortOrientation::Inward),
                p("shaft_out", PortKind::Shaft, PortOrientation::Outward),
            ],
            Self::LinkInertia => vec![
                p("shaft_in", PortKind::Shaft, PortOrientation::Inward),
                p("mech_in", PortKind::Mechanical, PortOrientation::Inward),
                p("mech_out", PortKind::Mechanical, PortOrientation::Outward),
                p("therm_in", PortKind::Thermal, PortOrientation::Inward),
            ],
            Self::Compliance => vec![
                p("shaft_in", PortKind::Shaft, PortOrientation::Inward),
                p("shaft_out", PortKind::Shaft, PortOrientation::Outward),
            ],
            Self::SensorNode => vec![
                p("sig_in", PortKind::Signal, PortOrientation::Inward),
                p("sig_out", PortKind::Signal, PortOrientation::Outward),
            ],
        }
    }

    #[must_use]
    pub const fn local_box(self) -> AabbMm {
        match self {
            Self::Torso => AabbMm {
                min: [-200, -120, -60],
                max: [200, 120, 60],
            },
            Self::HipMotor => AabbMm {
                min: [-40, -40, -35],
                max: [40, 40, 35],
            },
            Self::GearStage => AabbMm {
                min: [-30, -30, -25],
                max: [30, 30, 25],
            },
            Self::LinkInertia => AabbMm {
                min: [-20, -20, -180],
                max: [20, 20, 0],
            },
            Self::Compliance => AabbMm {
                min: [-25, -25, -25],
                max: [25, 25, 25],
            },
            Self::SensorNode => AabbMm {
                min: [-10, -10, -10],
                max: [10, 10, 10],
            },
        }
    }

    #[must_use]
    pub const fn base_mass_g(self) -> i64 {
        match self {
            Self::Torso => 4_000,
            Self::HipMotor => 650,
            Self::GearStage => 320,
            Self::LinkInertia => 500,
            Self::Compliance => 180,
            Self::SensorNode => 45,
        }
    }

    #[must_use]
    pub const fn base_power_mw(self) -> i64 {
        match self {
            Self::Torso => 15_000,
            Self::HipMotor => 120_000,
            Self::GearStage => 0,
            Self::LinkInertia => 0,
            Self::Compliance => 0,
            Self::SensorNode => 2_500,
        }
    }

    #[must_use]
    pub const fn base_stored_mj(self) -> i64 {
        match self {
            Self::Torso => 12_000,
            Self::HipMotor => 0,
            Self::GearStage => 0,
            Self::LinkInertia => 3_500,
            Self::Compliance => 800,
            Self::SensorNode => 0,
        }
    }

    /// Finite subgroup of `D_2 = {id, rx, ry, r180}` represented as a sorted bitmask of elements.
    #[must_use]
    pub const fn symmetry_mask(self) -> u8 {
        match self {
            // Bit 0 = id, Bit 1 = reflect_x, Bit 2 = reflect_y, Bit 3 = rot_180
            Self::Torso | Self::Compliance | Self::SensorNode => 0b1111,
            Self::HipMotor | Self::GearStage => 0b1001, // {id, rot_180}
            Self::LinkInertia => 0b0011,                // {id, reflect_x}
        }
    }
}

/// Leaf component instance in a design term.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LeafSpec {
    pub id: String,
    pub kind: LeafKind,
    /// Tunable integer mass delta (grams) and power delta (mW) for edit tests (`s8`).
    pub mass_delta_g: i64,
    pub power_delta_mw: i64,
    pub stored_delta_mj: i64,
    pub mount: RigidTransform,
}

/// Internal wire connecting `(from_child, from_port)` to `(to_child, to_port)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Wire {
    pub from_child: usize,
    pub from_port: String,
    pub to_child: usize,
    pub to_port: String,
    /// Whether the wire carries a reversed-sign defect (for negative tests / fixtures).
    pub force_same_orientation: bool,
}

/// Operadic wiring node combining `n` child terms with per-slot mounts, internal wires,
/// and optional wiring automorphism bitmask (e.g. `mirror` swap symmetries).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WiringSpec {
    pub label: String,
    pub slot_mounts: Vec<RigidTransform>,
    pub wires: Vec<Wire>,
    /// Extra symmetry generators induced by symmetric slot wiring (bits 1=rx, 2=ry, 3=r180).
    pub wiring_automorphism_mask: u8,
}

/// Design term in the C-12 wiring operad.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DesignTerm {
    Leaf(LeafSpec),
    Compose {
        wiring: WiringSpec,
        children: Vec<DesignTerm>,
    },
    /// Symmetry constructor reflecting a subterm across `X` or `Y` (stored unexpanded!).
    Mirror {
        label: String,
        axis_x: bool,
        child: Box<DesignTerm>,
    },
}

impl DesignTerm {
    /// Content-addressed BLAKE3 identity of this term (D0 canonical bytes).
    #[must_use]
    pub fn content_hash(&self, mutant: Mutant) -> Blake3 {
        let mut w = CanonWriter::new();
        let _ = w.value().and_then(|v| self.write_canon(v, mutant));
        let bytes = w.finish().expect("canonical term bytes");
        hash_blob(bytes.as_bytes())
    }

    fn write_canon(
        &self,
        v: frob_core::canon::Value<'_>,
        mutant: Mutant,
    ) -> Result<(), frob_core::canon::CanonError> {
        v.object(|o| match self {
            Self::Leaf(leaf) => {
                o.str("id", &leaf.id)?;
                o.str("kind", leaf.kind.as_str())?;
                if mutant != Mutant::StaleIncrementalKey {
                    o.int53("mass_delta_g", leaf.mass_delta_g)?;
                    o.int53("power_delta_mw", leaf.power_delta_mw)?;
                    o.int53("stored_delta_mj", leaf.stored_delta_mj)?;
                }
                o.str("tag", "leaf")?;
                write_tf(o, "mount", leaf.mount)?;
                Ok(())
            }
            Self::Compose { wiring, children } => {
                o.member("children", |cv| {
                    cv.array(|ca| {
                        for ch in children {
                            ca.push(|ev| ch.write_canon(ev, mutant))?;
                        }
                        Ok(())
                    })
                })?;
                o.str("label", &wiring.label)?;
                o.member("slot_mounts", |mv| {
                    mv.array(|ma| {
                        for &tf in &wiring.slot_mounts {
                            ma.push(|ev| ev.object(|to| write_tf(to, "tf", tf)))?;
                        }
                        Ok(())
                    })
                })?;
                o.str("tag", "compose")?;
                o.member("wires", |wv| {
                    wv.array(|wa| {
                        for wire in &wiring.wires {
                            wa.push(|ev| {
                                ev.object(|wo| {
                                    wo.int53("from_child", wire.from_child as i64)?;
                                    wo.str("from_port", &wire.from_port)?;
                                    wo.bool("same_ori", wire.force_same_orientation)?;
                                    wo.int53("to_child", wire.to_child as i64)?;
                                    wo.str("to_port", &wire.to_port)?;
                                    Ok(())
                                })
                            })?;
                        }
                        Ok(())
                    })
                })?;
                o.int53("wiring_auto", i64::from(wiring.wiring_automorphism_mask))?;
                Ok(())
            }
            Self::Mirror {
                label,
                axis_x,
                child,
            } => {
                o.bool("axis_x", *axis_x)?;
                o.member("child", |cv| child.write_canon(cv, mutant))?;
                o.str("label", label)?;
                o.str("tag", "mirror")?;
                Ok(())
            }
        })
    }

    /// Substitute `replacement` into child slot `slot` of a `Compose` term.
    #[must_use]
    pub fn substitute_slot(&self, slot: usize, replacement: DesignTerm) -> Self {
        match self {
            Self::Compose { wiring, children } if slot < children.len() => {
                let mut next = children.clone();
                next[slot] = replacement;
                Self::Compose {
                    wiring: wiring.clone(),
                    children: next,
                }
            }
            other => other.clone(),
        }
    }
}

fn write_tf(
    o: &mut frob_core::canon::Object<'_>,
    key: &str,
    tf: RigidTransform,
) -> Result<(), frob_core::canon::CanonError> {
    o.member(key, |v| {
        v.array(|a| {
            for row in tf.rot {
                for c in row {
                    a.push_int53(i64::from(c))?;
                }
            }
            for t in tf.trans_mm {
                a.push_int53(t)?;
            }
            Ok(())
        })
    })
}

/// Image of `F_kin`: placed bodies with world transform and parity bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KinBody {
    pub id: String,
    pub kind: LeafKind,
    pub world_tf: RigidTransform,
    pub parity_flipped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KinImage {
    pub bodies: Vec<KinBody>,
}

/// Image of `F_dyn`: external boundary ports, internal wire count, storage flag, and total stored energy (mJ).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynImage {
    pub external_ports: Vec<PortDecl>,
    pub internal_wires: usize,
    pub has_storage: bool,
    pub stored_energy_mj: i64,
}

/// Image of `F_geo`: sorted multiset of placed collision boxes in root frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeoImage {
    pub boxes: Vec<AabbMm>,
}

/// Image of `F_bud`: monotone resource summary `(mass_g, peak_power_mw)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetImage {
    pub mass_g: i64,
    pub peak_power_mw: i64,
}

/// Image of `F_sym`: finite subgroup of `D_2` (bitmask closed under group multiplication).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SymImage {
    pub group_mask: u8,
}

impl SymImage {
    /// Close a bitmask over `D_2 = {0: id, 1: rx, 2: ry, 3: r180}` under composition.
    #[must_use]
    pub const fn close_d2(mut mask: u8) -> u8 {
        mask |= 0b0001; // identity always present
        let has_rx = (mask & 0b0010) != 0;
        let has_ry = (mask & 0b0100) != 0;
        let has_r180 = (mask & 0b1000) != 0;
        if (has_rx && has_ry) || (has_rx && has_r180) || (has_ry && has_r180) {
            0b1111
        } else {
            mask & 0b1111
        }
    }
}

/// Canonical D0 byte serialization for comparing functor images (`F(compose) == F(w)(F(t_i))`).
impl KinImage {
    #[must_use]
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        let mut w = CanonWriter::new();
        let _ = w.value().and_then(|v| {
            v.array(|a| {
                for b in &self.bodies {
                    a.push(|ev| {
                        ev.object(|o| {
                            o.str("id", &b.id)?;
                            o.str("kind", b.kind.as_str())?;
                            o.bool("parity", b.parity_flipped)?;
                            write_tf(o, "tf", b.world_tf)?;
                            Ok(())
                        })
                    })?;
                }
                Ok(())
            })
        });
        w.finish().expect("kin canon").into_bytes()
    }
}

impl DynImage {
    #[must_use]
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        let mut w = CanonWriter::new();
        let _ = w.value().and_then(|v| {
            v.object(|o| {
                o.member("ext_ports", |pv| {
                    pv.array(|pa| {
                        for p in &self.external_ports {
                            pa.push(|ev| {
                                ev.object(|po| {
                                    po.str("kind", p.kind.as_str())?;
                                    po.str("name", &p.name)?;
                                    po.bool("out", p.orientation == PortOrientation::Outward)?;
                                    Ok(())
                                })
                            })?;
                        }
                        Ok(())
                    })
                })?;
                o.bool("has_storage", self.has_storage)?;
                o.int53("internal_wires", self.internal_wires as i64)?;
                o.int53("stored_energy_mj", self.stored_energy_mj)?;
                Ok(())
            })
        });
        w.finish().expect("dyn canon").into_bytes()
    }
}

impl GeoImage {
    #[must_use]
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        let mut w = CanonWriter::new();
        let _ = w.value().and_then(|v| {
            v.array(|a| {
                for b in &self.boxes {
                    a.push(|ev| {
                        ev.array(|ba| {
                            for c in b.min.into_iter().chain(b.max) {
                                ba.push_int53(c)?;
                            }
                            Ok(())
                        })
                    })?;
                }
                Ok(())
            })
        });
        w.finish().expect("geo canon").into_bytes()
    }
}

impl BudgetImage {
    #[must_use]
    pub fn to_canonical_bytes(self) -> Vec<u8> {
        let mut w = CanonWriter::new();
        let _ = w.value().and_then(|v| {
            v.object(|o| {
                o.int53("mass_g", self.mass_g)?;
                o.int53("peak_power_mw", self.peak_power_mw)?;
                Ok(())
            })
        });
        w.finish().expect("budget canon").into_bytes()
    }
}

impl SymImage {
    #[must_use]
    pub fn to_canonical_bytes(self) -> Vec<u8> {
        let mut w = CanonWriter::new();
        let _ = w.value().and_then(|v| {
            v.object(|o| {
                o.int53("group_mask", i64::from(self.group_mask))?;
                Ok(())
            })
        });
        w.finish().expect("sym canon").into_bytes()
    }
}

/// Complete five-functor compilation bundle for a design term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledDesign {
    pub kin: KinImage,
    pub dyn_img: DynImage,
    pub geo: GeoImage,
    pub budget: BudgetImage,
    pub sym: SymImage,
}

impl CompiledDesign {
    #[must_use]
    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.kin.to_canonical_bytes());
        out.push(0);
        out.extend_from_slice(&self.dyn_img.to_canonical_bytes());
        out.push(0);
        out.extend_from_slice(&self.geo.to_canonical_bytes());
        out.push(0);
        out.extend_from_slice(&self.budget.to_canonical_bytes());
        out.push(0);
        out.extend_from_slice(&self.sym.to_canonical_bytes());
        out
    }
}

/// Generic subject trait for C-12 (`N10a-01` §6): `BD-054` / `BD-061..BD-063` bind production
/// `frob-design` / `frob-model` implementations to this trait and run `laws_c12` unchanged.
pub trait DesignSubject {
    fn eval_kin(&self, term: &DesignTerm) -> Result<KinImage, DesignRefusal>;
    fn eval_dyn(&self, term: &DesignTerm) -> Result<DynImage, DesignRefusal>;
    fn eval_geo(&self, term: &DesignTerm) -> Result<GeoImage, DesignRefusal>;
    fn eval_budget(&self, term: &DesignTerm) -> Result<BudgetImage, DesignRefusal>;
    fn eval_sym(&self, term: &DesignTerm) -> Result<SymImage, DesignRefusal>;

    fn compose_kin(&self, wiring: &WiringSpec, children: &[KinImage]) -> KinImage;
    fn compose_dyn(
        &self,
        wiring: &WiringSpec,
        children: &[DynImage],
    ) -> Result<DynImage, DesignRefusal>;
    fn compose_geo(&self, wiring: &WiringSpec, children: &[GeoImage]) -> GeoImage;
    fn compose_budget(&self, wiring: &WiringSpec, children: &[BudgetImage]) -> BudgetImage;
    fn compose_sym(&self, wiring: &WiringSpec, children: &[SymImage]) -> SymImage;
}

/// Exact D0 reference implementation of [`DesignSubject`] parameterized by isolated [`Mutant`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ReferenceSubject {
    pub mutant: Mutant,
}

impl ReferenceSubject {
    #[must_use]
    pub const fn new(mutant: Mutant) -> Self {
        Self { mutant }
    }

    pub fn compile_full(&self, term: &DesignTerm) -> Result<CompiledDesign, DesignRefusal> {
        Ok(CompiledDesign {
            kin: self.eval_kin(term)?,
            dyn_img: self.eval_dyn(term)?,
            geo: self.eval_geo(term)?,
            budget: self.eval_budget(term)?,
            sym: self.eval_sym(term)?,
        })
    }

    /// Memoized incremental compiler reusing subterm products by content hash.
    pub fn compile_incremental(
        &self,
        term: &DesignTerm,
        memo: &mut BTreeMap<Blake3, CompiledDesign>,
    ) -> Result<(CompiledDesign, usize, usize), DesignRefusal> {
        let mut hits = 0usize;
        let mut misses = 0usize;
        let compiled = self.compile_memo_rec(term, memo, &mut hits, &mut misses)?;
        Ok((compiled, hits, misses))
    }

    fn compile_memo_rec(
        &self,
        term: &DesignTerm,
        memo: &mut BTreeMap<Blake3, CompiledDesign>,
        hits: &mut usize,
        misses: &mut usize,
    ) -> Result<CompiledDesign, DesignRefusal> {
        let key = term.content_hash(self.mutant);
        if let Some(cached) = memo.get(&key) {
            *hits += 1;
            return Ok(cached.clone());
        }
        *misses += 1;
        let result = match term {
            DesignTerm::Leaf(_) => self.compile_full(term)?,
            DesignTerm::Compose { wiring, children } => {
                let mut child_compiled = Vec::with_capacity(children.len());
                for ch in children {
                    child_compiled.push(self.compile_memo_rec(ch, memo, hits, misses)?);
                }
                let kins: Vec<_> = child_compiled.iter().map(|c| c.kin.clone()).collect();
                let dyns: Vec<_> = child_compiled.iter().map(|c| c.dyn_img.clone()).collect();
                let geos: Vec<_> = child_compiled.iter().map(|c| c.geo.clone()).collect();
                let buds: Vec<_> = child_compiled.iter().map(|c| c.budget).collect();
                let syms: Vec<_> = child_compiled.iter().map(|c| c.sym).collect();
                CompiledDesign {
                    kin: self.compose_kin(wiring, &kins),
                    dyn_img: self.compose_dyn(wiring, &dyns)?,
                    geo: self.compose_geo(wiring, &geos),
                    budget: self.compose_budget(wiring, &buds),
                    sym: self.compose_sym(wiring, &syms),
                }
            }
            DesignTerm::Mirror {
                label: _,
                axis_x,
                child,
            } => {
                let inner = self.compile_memo_rec(child, memo, hits, misses)?;
                let refl = if self.mutant == Mutant::OmitMirrorReflection {
                    RigidTransform::IDENTITY
                } else if *axis_x {
                    RigidTransform::reflect_x()
                } else {
                    RigidTransform::reflect_y()
                };
                let kin = KinImage {
                    bodies: inner
                        .kin
                        .bodies
                        .into_iter()
                        .map(|b| {
                            let tf = refl.compose(b.world_tf);
                            KinBody {
                                id: format!("m_{}", b.id),
                                kind: b.kind,
                                world_tf: tf,
                                parity_flipped: tf.parity_flipped(),
                            }
                        })
                        .collect(),
                };
                let mut boxes: Vec<_> = inner
                    .geo
                    .boxes
                    .into_iter()
                    .map(|bx| bx.transformed(refl))
                    .collect();
                boxes.sort();
                CompiledDesign {
                    kin,
                    dyn_img: inner.dyn_img,
                    geo: GeoImage { boxes },
                    budget: inner.budget,
                    sym: inner.sym,
                }
            }
        };
        memo.insert(key, result.clone());
        Ok(result)
    }

    fn validate_wiring(
        &self,
        wiring: &WiringSpec,
        children: &[DynImage],
    ) -> Result<Vec<PortDecl>, DesignRefusal> {
        let mut power_degree: BTreeMap<(usize, String), usize> = BTreeMap::new();
        let mut used_ports: BTreeSet<(usize, String)> = BTreeSet::new();
        let mut adj: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();

        for wire in &wiring.wires {
            let Some(from_child) = children.get(wire.from_child) else {
                return Err(DesignRefusal::FrobRef114 {
                    detail: format!("wire source child {} out of range", wire.from_child),
                });
            };
            let Some(to_child) = children.get(wire.to_child) else {
                return Err(DesignRefusal::FrobRef114 {
                    detail: format!("wire target child {} out of range", wire.to_child),
                });
            };
            let Some(p_from) = from_child
                .external_ports
                .iter()
                .find(|p| p.name == wire.from_port)
            else {
                return Err(DesignRefusal::FrobRef114 {
                    detail: format!(
                        "missing port `{}` on child {}",
                        wire.from_port, wire.from_child
                    ),
                });
            };
            let Some(p_to) = to_child
                .external_ports
                .iter()
                .find(|p| p.name == wire.to_port)
            else {
                return Err(DesignRefusal::FrobRef114 {
                    detail: format!("missing port `{}` on child {}", wire.to_port, wire.to_child),
                });
            };

            // 1. Port kind check (`FROB-REF-101`).
            if p_from.kind != p_to.kind {
                return Err(DesignRefusal::FrobRef101 {
                    lhs: p_from.kind,
                    rhs: p_to.kind,
                    detail: format!(
                        "port type mismatch `{}` ({}) -> `{}` ({})",
                        p_from.name,
                        p_from.kind.as_str(),
                        p_to.name,
                        p_to.kind.as_str()
                    ),
                });
            }

            // 2. Port sign / orientation check (`FROB-REF-108`).
            let same_orientation = wire.force_same_orientation
                || (p_from.orientation == p_to.orientation && p_from.kind.is_power_port());
            if same_orientation && self.mutant != Mutant::IgnoreReversedPortSign {
                return Err(DesignRefusal::FrobRef108 {
                    reason: "reversed-port-sign",
                    detail: format!(
                        "power sign mismatch on wire ({}, {}) -> ({}, {})",
                        wire.from_child, wire.from_port, wire.to_child, wire.to_port
                    ),
                    repairs: vec![
                        "Flip the port orientation on one end of the wire",
                        "Verify inward-positive power sign convention on the junction",
                    ],
                });
            }

            // 3. No copied power ports (`FROB-REF-108`).
            if p_from.kind.is_power_port() {
                for endpoint in [
                    (wire.from_child, wire.from_port.clone()),
                    (wire.to_child, wire.to_port.clone()),
                ] {
                    let count = power_degree.entry(endpoint.clone()).or_insert(0);
                    *count += 1;
                    if *count > 1 && self.mutant != Mutant::IgnoreDuplicatePowerPort {
                        return Err(DesignRefusal::FrobRef108 {
                            reason: "copied-power-port",
                            detail: format!(
                                "power port ({}, {}) connected {} times",
                                endpoint.0, endpoint.1, *count
                            ),
                            repairs: vec![
                                "Remove the duplicate connection on the power port",
                                "Insert an explicit power-conserving junction element",
                            ],
                        });
                    }
                }
            }

            used_ports.insert((wire.from_child, wire.from_port.clone()));
            used_ports.insert((wire.to_child, wire.to_port.clone()));

            // Record instantaneous feedthrough edge only when NEITHER endpoint breaks causality via storage.
            if p_from.kind.is_power_port() && !from_child.has_storage && !to_child.has_storage {
                adj.entry(wire.from_child)
                    .or_default()
                    .insert(wire.to_child);
            }
        }

        // 4. Algebraic loop check over instantaneous feedthrough graph (`FROB-REF-108`).
        if self.mutant != Mutant::SkipAlgebraicLoopCheck && has_directed_cycle(&adj) {
            return Err(DesignRefusal::FrobRef108 {
                reason: "algebraic-loop",
                detail: format!(
                    "instantaneous algebraic loop detected in wiring `{}`",
                    wiring.label
                ),
                repairs: vec![
                    "Insert the missing storage or compliance element on the cycle",
                    "Break direct feedthrough with a rotational inertia or elastic element",
                ],
            });
        }

        // Expose all unwired ports, qualified deterministically by slot index.
        let mut external_ports = Vec::new();
        for (idx, child) in children.iter().enumerate() {
            for port in &child.external_ports {
                if !used_ports.contains(&(idx, port.name.clone())) {
                    external_ports.push(PortDecl {
                        name: format!("s{idx}.{}", port.name),
                        kind: port.kind,
                        orientation: port.orientation,
                    });
                }
            }
        }
        external_ports.sort();
        Ok(external_ports)
    }
}

fn has_directed_cycle(adj: &BTreeMap<usize, BTreeSet<usize>>) -> bool {
    let mut state: BTreeMap<usize, u8> = BTreeMap::new(); // 0=unvisited, 1=visiting, 2=done
    fn dfs(
        u: usize,
        adj: &BTreeMap<usize, BTreeSet<usize>>,
        state: &mut BTreeMap<usize, u8>,
    ) -> bool {
        state.insert(u, 1);
        if let Some(nbrs) = adj.get(&u) {
            for &v in nbrs {
                match state.get(&v).copied().unwrap_or(0) {
                    1 => return true,
                    0 => {
                        if dfs(v, adj, state) {
                            return true;
                        }
                    }
                    _ => {}
                }
            }
        }
        state.insert(u, 2);
        false
    }
    for &node in adj.keys() {
        if state.get(&node).copied().unwrap_or(0) == 0 && dfs(node, adj, &mut state) {
            return true;
        }
    }
    false
}

impl DesignSubject for ReferenceSubject {
    fn eval_kin(&self, term: &DesignTerm) -> Result<KinImage, DesignRefusal> {
        match term {
            DesignTerm::Leaf(leaf) => Ok(KinImage {
                bodies: vec![KinBody {
                    id: leaf.id.clone(),
                    kind: leaf.kind,
                    world_tf: leaf.mount,
                    parity_flipped: leaf.mount.parity_flipped(),
                }],
            }),
            DesignTerm::Compose { wiring, children } => {
                // Note: the `SkipKinMount` mutant intentionally violates functoriality on direct
                // `eval_kin(Compose)` while `compose_kin` composes properly, matching KA-075!
                let mut child_imgs = Vec::with_capacity(children.len());
                for ch in children {
                    child_imgs.push(self.eval_kin(ch)?);
                }
                if self.mutant == Mutant::SkipKinMount {
                    let mut bodies = Vec::new();
                    for ch in child_imgs {
                        bodies.extend(ch.bodies);
                    }
                    return Ok(KinImage { bodies });
                }
                Ok(self.compose_kin(wiring, &child_imgs))
            }
            DesignTerm::Mirror { axis_x, child, .. } => {
                let inner = self.eval_kin(child)?;
                let refl = if self.mutant == Mutant::OmitMirrorReflection {
                    RigidTransform::IDENTITY
                } else if *axis_x {
                    RigidTransform::reflect_x()
                } else {
                    RigidTransform::reflect_y()
                };
                Ok(KinImage {
                    bodies: inner
                        .bodies
                        .into_iter()
                        .map(|b| {
                            let tf = refl.compose(b.world_tf);
                            KinBody {
                                id: format!("m_{}", b.id),
                                kind: b.kind,
                                world_tf: tf,
                                parity_flipped: tf.parity_flipped(),
                            }
                        })
                        .collect(),
                })
            }
        }
    }

    fn eval_dyn(&self, term: &DesignTerm) -> Result<DynImage, DesignRefusal> {
        match term {
            DesignTerm::Leaf(leaf) => {
                let mut ports = leaf.kind.ports();
                ports.sort();
                Ok(DynImage {
                    external_ports: ports,
                    internal_wires: 0,
                    has_storage: leaf.kind.has_storage(),
                    stored_energy_mj: leaf.kind.base_stored_mj() + leaf.stored_delta_mj,
                })
            }
            DesignTerm::Compose { wiring, children } => {
                let mut child_imgs = Vec::with_capacity(children.len());
                for ch in children {
                    child_imgs.push(self.eval_dyn(ch)?);
                }
                let mut out = self.compose_dyn(wiring, &child_imgs)?;
                if self.mutant == Mutant::DropDynStoredEnergy {
                    out.stored_energy_mj = 0;
                }
                Ok(out)
            }
            DesignTerm::Mirror { child, .. } => self.eval_dyn(child),
        }
    }

    fn eval_geo(&self, term: &DesignTerm) -> Result<GeoImage, DesignRefusal> {
        match term {
            DesignTerm::Leaf(leaf) => Ok(GeoImage {
                boxes: vec![leaf.kind.local_box().transformed(leaf.mount)],
            }),
            DesignTerm::Compose { wiring, children } => {
                let mut child_imgs = Vec::with_capacity(children.len());
                for ch in children {
                    child_imgs.push(self.eval_geo(ch)?);
                }
                if self.mutant == Mutant::SkipGeoTransform {
                    let mut boxes = Vec::new();
                    for ch in child_imgs {
                        boxes.extend(ch.boxes);
                    }
                    boxes.sort();
                    return Ok(GeoImage { boxes });
                }
                Ok(self.compose_geo(wiring, &child_imgs))
            }
            DesignTerm::Mirror { axis_x, child, .. } => {
                let inner = self.eval_geo(child)?;
                let refl = if self.mutant == Mutant::OmitMirrorReflection {
                    RigidTransform::IDENTITY
                } else if *axis_x {
                    RigidTransform::reflect_x()
                } else {
                    RigidTransform::reflect_y()
                };
                let mut boxes: Vec<_> = inner
                    .boxes
                    .into_iter()
                    .map(|b| b.transformed(refl))
                    .collect();
                boxes.sort();
                Ok(GeoImage { boxes })
            }
        }
    }

    fn eval_budget(&self, term: &DesignTerm) -> Result<BudgetImage, DesignRefusal> {
        match term {
            DesignTerm::Leaf(leaf) => Ok(BudgetImage {
                mass_g: leaf.kind.base_mass_g() + leaf.mass_delta_g,
                peak_power_mw: leaf.kind.base_power_mw() + leaf.power_delta_mw,
            }),
            DesignTerm::Compose { wiring, children } => {
                let mut child_imgs = Vec::with_capacity(children.len());
                for ch in children {
                    child_imgs.push(self.eval_budget(ch)?);
                }
                let mut out = self.compose_budget(wiring, &child_imgs);
                if self.mutant == Mutant::DropBudgetPower {
                    out.peak_power_mw = 0;
                }
                Ok(out)
            }
            DesignTerm::Mirror { child, .. } => self.eval_budget(child),
        }
    }

    fn eval_sym(&self, term: &DesignTerm) -> Result<SymImage, DesignRefusal> {
        match term {
            DesignTerm::Leaf(leaf) => Ok(SymImage {
                group_mask: SymImage::close_d2(leaf.kind.symmetry_mask()),
            }),
            DesignTerm::Compose { wiring, children } => {
                let mut child_imgs = Vec::with_capacity(children.len());
                for ch in children {
                    child_imgs.push(self.eval_sym(ch)?);
                }
                let out = self.compose_sym(wiring, &child_imgs);
                if self.mutant == Mutant::DropSymWiringAuto {
                    return Ok(SymImage {
                        group_mask: SymImage::close_d2(
                            child_imgs
                                .iter()
                                .fold(0b1111_u8, |acc, c| acc & c.group_mask),
                        ),
                    });
                }
                Ok(out)
            }
            DesignTerm::Mirror { child, .. } => self.eval_sym(child),
        }
    }

    fn compose_kin(&self, wiring: &WiringSpec, children: &[KinImage]) -> KinImage {
        let mut bodies = Vec::new();
        for (idx, ch) in children.iter().enumerate() {
            let slot_tf = wiring
                .slot_mounts
                .get(idx)
                .copied()
                .unwrap_or(RigidTransform::IDENTITY);
            for b in &ch.bodies {
                let tf = slot_tf.compose(b.world_tf);
                bodies.push(KinBody {
                    id: format!("{}.{}.{}", wiring.label, idx, b.id),
                    kind: b.kind,
                    world_tf: tf,
                    parity_flipped: tf.parity_flipped(),
                });
            }
        }
        KinImage { bodies }
    }

    fn compose_dyn(
        &self,
        wiring: &WiringSpec,
        children: &[DynImage],
    ) -> Result<DynImage, DesignRefusal> {
        let external_ports = self.validate_wiring(wiring, children)?;
        let internal_wires =
            children.iter().map(|c| c.internal_wires).sum::<usize>() + wiring.wires.len();
        let has_storage = children.iter().any(|c| c.has_storage);
        let stored_energy_mj = children.iter().map(|c| c.stored_energy_mj).sum();
        Ok(DynImage {
            external_ports,
            internal_wires,
            has_storage,
            stored_energy_mj,
        })
    }

    fn compose_geo(&self, wiring: &WiringSpec, children: &[GeoImage]) -> GeoImage {
        let mut boxes = Vec::new();
        for (idx, ch) in children.iter().enumerate() {
            let slot_tf = wiring
                .slot_mounts
                .get(idx)
                .copied()
                .unwrap_or(RigidTransform::IDENTITY);
            for &bx in &ch.boxes {
                boxes.push(bx.transformed(slot_tf));
            }
        }
        boxes.sort();
        GeoImage { boxes }
    }

    fn compose_budget(&self, _wiring: &WiringSpec, children: &[BudgetImage]) -> BudgetImage {
        BudgetImage {
            mass_g: children.iter().map(|c| c.mass_g).sum(),
            peak_power_mw: children.iter().map(|c| c.peak_power_mw).sum(),
        }
    }

    fn compose_sym(&self, wiring: &WiringSpec, children: &[SymImage]) -> SymImage {
        let shared = children.iter().fold(0b1111_u8, |acc, c| acc & c.group_mask);
        SymImage {
            group_mask: SymImage::close_d2(shared | wiring.wiring_automorphism_mask),
        }
    }
}

/// Deterministic SplitMix64 generator for reproducible D0 property tests.
#[derive(Debug, Clone)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn gen_range(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound
    }
}

/// Generate a random valid design term of depth `<= max_depth` over the 6-leaf catalogue.
pub fn random_design_term(rng: &mut SplitMix64, max_depth: usize, tag: usize) -> DesignTerm {
    if max_depth == 0 || rng.gen_range(3) == 0 {
        let kind = LeafKind::ALL[rng.gen_range(LeafKind::ALL.len())];
        let tx = ((rng.next_u64() % 201) as i64) - 100;
        let ty = ((rng.next_u64() % 201) as i64) - 100;
        let tz = ((rng.next_u64() % 201) as i64) - 100;
        let rot_tf = match rng.gen_range(4) {
            0 => RigidTransform::IDENTITY,
            1 => RigidTransform::rot_z_90(),
            2 => RigidTransform::rot_z_180(),
            _ => RigidTransform::reflect_x(),
        };
        return DesignTerm::Leaf(LeafSpec {
            id: format!("leaf_{tag}"),
            kind,
            mass_delta_g: (rng.next_u64() % 50) as i64,
            power_delta_mw: ((rng.next_u64() % 20) as i64) * 100,
            stored_delta_mj: ((rng.next_u64() % 10) as i64) * 50,
            mount: RigidTransform::translation(tx, ty, tz).compose(rot_tf),
        });
    }
    let arity = 2 + rng.gen_range(2); // 2 or 3 children
    let mut children = Vec::with_capacity(arity);
    let mut slot_mounts = Vec::with_capacity(arity);
    for idx in 0..arity {
        children.push(random_design_term(
            rng,
            max_depth - 1,
            tag.wrapping_mul(7).wrapping_add(idx + 1),
        ));
        let tx = ((rng.next_u64() % 401) as i64) - 200;
        let ty = ((rng.next_u64() % 401) as i64) - 200;
        let tz = ((rng.next_u64() % 201) as i64) - 100;
        let rot = match rng.gen_range(3) {
            0 => RigidTransform::IDENTITY,
            1 => RigidTransform::rot_z_90(),
            _ => RigidTransform::rot_z_180(),
        };
        slot_mounts.push(RigidTransform::translation(tx, ty, tz).compose(rot));
    }
    let wiring_automorphism_mask = match rng.gen_range(4) {
        0 => 0b0000,
        1 => 0b0010,
        2 => 0b0100,
        _ => 0b1000,
    };
    DesignTerm::Compose {
        wiring: WiringSpec {
            label: format!("w_{tag}"),
            slot_mounts,
            wires: Vec::new(),
            wiring_automorphism_mask,
        },
        children,
    }
}

/// Exact symbolic polynomial verification of `T-15` transformer law (`e1*f1 + e2*f2 = 0`)
/// and gyrator law (`e1*f1 + e2*f2 = 0`) via `frob_cert::kinds::poly_identity::verify_identity`.
#[must_use]
pub fn verify_two_port_polynomial_checked(
    is_gyrator: bool,
    plus_sign_bug: bool,
) -> Result<(), RuleRejection> {
    fn obj<const N: usize>(fields: [(&str, J); N]) -> J {
        J::Obj(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }
    // Variables: [x0 = r/k, x1 = e2 (transformer) or f1 (gyrator), x2 = f1 (transformer) or f2 (gyrator)]
    let vars = if is_gyrator {
        vec![J::Str("k".into()), J::Str("f1".into()), J::Str("f2".into())]
    } else {
        vec![J::Str("r".into()), J::Str("e2".into()), J::Str("f1".into())]
    };

    // lhs = e1*f1 + e2*f2 after substituting the two-port constitutive equations.
    // Transformer: e1 = (-/+ r*e2), f2 = r*f1 -> lhs = (-/+ r*e2)*f1 + e2*(r*f1)
    // Gyrator:     e1 = (-/+ k*f2), e2 = k*f1 -> lhs = (-/+ k*f2)*f1 + (k*f1)*f2
    let mut nodes: Vec<J> = vars
        .iter()
        .map(|name| obj([("op", J::Str("var".into())), ("name", name.clone())]))
        .collect();
    // Node 3: x0 * x1
    let n3 = nodes.len() as i64;
    nodes.push(obj([
        ("op", J::Str("product".into())),
        ("args", J::Arr(vec![J::Int(0), J::Int(1)])),
    ]));
    // Node 4: x0 * x2
    let n4 = nodes.len() as i64;
    nodes.push(obj([
        ("op", J::Str("product".into())),
        ("args", J::Arr(vec![J::Int(0), J::Int(2)])),
    ]));
    // Term 1 & Term 2:
    let (raw_t1, t2) = if is_gyrator {
        // e1 * f1 = (-/+ k*f2) * f1, e2 * f2 = (k*f1) * f2
        let p1 = nodes.len() as i64;
        nodes.push(obj([
            ("op", J::Str("product".into())),
            ("args", J::Arr(vec![J::Int(n4), J::Int(1)])),
        ]));
        let p2 = nodes.len() as i64;
        nodes.push(obj([
            ("op", J::Str("product".into())),
            ("args", J::Arr(vec![J::Int(n3), J::Int(2)])),
        ]));
        (p1, p2)
    } else {
        // e1 * f1 = (-/+ r*e2) * f1, e2 * f2 = e2 * (r*f1)
        let p1 = nodes.len() as i64;
        nodes.push(obj([
            ("op", J::Str("product".into())),
            ("args", J::Arr(vec![J::Int(n3), J::Int(2)])),
        ]));
        let p2 = nodes.len() as i64;
        nodes.push(obj([
            ("op", J::Str("product".into())),
            ("args", J::Arr(vec![J::Int(1), J::Int(n4)])),
        ]));
        (p1, p2)
    };
    let t1 = if plus_sign_bug {
        raw_t1
    } else {
        let neg = nodes.len() as i64;
        nodes.push(obj([("op", J::Str("neg".into())), ("arg", J::Int(raw_t1))]));
        neg
    };
    let root = nodes.len() as i64;
    nodes.push(obj([
        ("op", J::Str("sum".into())),
        ("args", J::Arr(vec![J::Int(t1), J::Int(t2)])),
    ]));
    let lhs = obj([("nodes", J::Arr(nodes)), ("root", J::Int(root))]);
    // Whole integers omit "/1" under BD-026 Rational::parse_slash_strict.
    let rhs = obj([
        (
            "nodes",
            J::Arr(vec![obj([
                ("op", J::Str("const".into())),
                ("value", J::Str("0".into())),
            ])]),
        ),
        ("root", J::Int(0)),
    ]);
    let payload = obj([("lhs", lhs), ("rhs", rhs), ("variables", J::Arr(vars))]);
    verify_identity(&payload, &COMPILED_LIMITS).map(|_| ())
}

#[must_use]
pub fn verify_two_port_polynomial(is_gyrator: bool, plus_sign_bug: bool) -> bool {
    verify_two_port_polynomial_checked(is_gyrator, plus_sign_bug).is_ok()
}

/// Returns `true` iff the plus-sign mutant is rejected specifically for polynomial
/// inequality (`RuleId::PolyIdentityCheckFailed`) rather than a schema or parse error.
#[must_use]
pub fn verify_two_port_polynomial_rejected_for_inequality(is_gyrator: bool) -> bool {
    matches!(
        verify_two_port_polynomial_checked(is_gyrator, true),
        Err(err) if err.rule == RuleId::PolyIdentityCheckFailed
    )
}

/// Exact rational two-stage gear train fixture (`KA-078`: `r1 = 3`, `r2 = 5/2`, input `(2, 7)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwoStageGearTrace {
    pub stage1_out_effort: Rat,
    pub stage1_out_flow: Rat,
    pub composite_ratio: Rat,
    pub stage2_out_effort: Rat,
    pub stage2_out_flow: Rat,
    pub stage1_power: Rat,
    pub wire_power: Rat,
    pub stage2_power: Rat,
    pub total_external_power: Rat,
}

#[must_use]
pub fn evaluate_two_stage_gear(mutant: Mutant) -> TwoStageGearTrace {
    let r1 = ri(3);
    let r2 = r(5, 2);
    let e1 = ri(2);
    let f1 = ri(7);

    let f1_out = &r1 * &f1; // 21
    let e1_out = if mutant == Mutant::GearPlusSign {
        &e1 / &r1
    } else {
        -(&e1 / &r1) // -2/3
    };
    let stage1_power = &(&e1 * &f1) + &(&e1_out * &f1_out);

    // Internal Dirac wire: e2_in = e1_out, f2_in = -f1_out (or +f1_out under FlipDiracWireSign).
    let e2_in = e1_out.clone();
    let f2_in = if mutant == Mutant::FlipDiracWireSign {
        f1_out.clone()
    } else {
        -&f1_out // -21
    };
    let wire_power = &(&e1_out * &f1_out) + &(&e2_in * &f2_in);

    let f2_out = &r2 * &f2_in; // -105/2
    let e2_out = if mutant == Mutant::GearPlusSign {
        &e2_in / &r2
    } else {
        -(&e2_in / &r2) // +4/15
    };
    let stage2_power = &(&e2_in * &f2_in) + &(&e2_out * &f2_out);
    let total_external_power = &(&e1 * &f1) + &(&e2_out * &f2_out);

    TwoStageGearTrace {
        stage1_out_effort: e1_out,
        stage1_out_flow: f1_out,
        composite_ratio: &r1 * &r2, // 15/2
        stage2_out_effort: e2_out,
        stage2_out_flow: f2_out,
        stage1_power,
        wire_power,
        stage2_power,
        total_external_power,
    }
}

/// Exact rational Dirac wiring power check over `n_wires` random internal power junctions.
#[must_use]
pub fn check_random_wiring_power_zero(seed: u64, n_wires: usize, mutant: Mutant) -> Rat {
    let mut rng = SplitMix64::new(seed ^ 0xC120_5200);
    let mut total = Rat::zero();
    for _ in 0..n_wires {
        let e = r(
            ((rng.next_u64() % 41) as i64) - 20,
            1 + (rng.next_u64() % 7) as i64,
        );
        let f_p = r(
            ((rng.next_u64() % 41) as i64) - 20,
            1 + (rng.next_u64() % 7) as i64,
        );
        let f_q = if mutant == Mutant::FlipDiracWireSign {
            f_p.clone()
        } else {
            -&f_p
        };
        let wire_p = &(&e * &f_p) + &(&e * &f_q);
        total = &total + &wire_p;
    }
    total
}

/// One step of the exact rational motor–gear–link energy ledger (`KA-076`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnergyLedgerStep {
    pub step: usize,
    pub omega_next: Rat,
    pub supplied: Rat,
    pub delta_stored: Rat,
    pub dissipated: Rat,
    pub exported: Rat,
    pub thermal_stored: Rat,
    pub residual: Rat,
}

/// Simulate `steps` exact rational steps of the motor (`k=1/2`) -> gear (`r=4`) -> inertia (`J=2`)
/// chain with damping `b=1/2`, load torque `tau_load=1/4`, current `I=3`, step `h=1/5`.
///
/// When `capture_heat_in_thermal_node` is true, damper heat enters a thermal storage node
/// (counted in `delta_stored`, zero dissipated loss) unless `Mutant::DoubleBookThermalHeat`
/// erroneously books it in BOTH `delta_stored` and `dissipated`.
#[must_use]
pub fn simulate_motor_gear_link(
    steps: usize,
    capture_heat_in_thermal_node: bool,
    mutant: Mutant,
) -> Vec<EnergyLedgerStep> {
    let k = r(1, 2);
    let ratio = ri(4);
    let inertia = ri(2);
    let damping = r(1, 2);
    let tau_load = r(1, 4);
    let current = ri(3);
    let h = r(1, 5);
    let half = r(1, 2);

    // Eliminating gyrator + transformer: tau_drive = (k * I) / r = 3/8, V = (k / r) * omega.
    let tau_drive = &(&k * &current) / &ratio;
    let ke_over_r = &k / &ratio;

    let mut omega = Rat::zero();
    let mut out = Vec::with_capacity(steps);
    let denom = &inertia + &(&(&damping * &h) * &half);
    let coeff = &inertia - &(&(&damping * &h) * &half);
    let net_drive = &tau_drive - &tau_load;

    for step in 0..steps {
        let omega_next = &(&(&omega * &coeff) + &(&h * &net_drive)) / &denom;
        let omega_mid = &(&omega + &omega_next) * &half;
        let v_mid = &ke_over_r * &omega_mid;

        // Supplied electrical energy = V_mid * I * h (identically equals tau_drive * omega_mid * h).
        let supplied = &(&v_mid * &current) * &h;
        let mech_delta_stored = if mutant == Mutant::ExplicitEulerEnergy {
            // Deliberate bug: uses omega instead of omega_mid for delta_stored.
            &(&inertia * &(&omega_next - &omega)) * &omega
        } else {
            // Exact identity: 1/2 J (omega_next^2 - omega^2) = J (omega_next - omega) omega_mid.
            &(&(&inertia * &half) * &(&(&omega_next * &omega_next) - &(&omega * &omega)))
                + &Rat::zero()
        };
        let heat = &(&(&damping * &omega_mid) * &omega_mid) * &h;
        let (delta_stored, dissipated, thermal_stored) = if capture_heat_in_thermal_node {
            let stored = &mech_delta_stored + &heat;
            let diss = if mutant == Mutant::DoubleBookThermalHeat {
                heat.clone()
            } else {
                Rat::zero()
            };
            (stored, diss, heat)
        } else {
            (mech_delta_stored, heat, Rat::zero())
        };
        let exported = &(&tau_load * &omega_mid) * &h;
        let residual = &supplied - &(&(&delta_stored + &dissipated) + &exported);

        out.push(EnergyLedgerStep {
            step,
            omega_next: omega_next.clone(),
            supplied,
            delta_stored,
            dissipated,
            exported,
            thermal_stored,
            residual,
        });
        omega = omega_next;
    }
    out
}

/// Build the algebraic-loop fixture (2 ideal transformers in a ring) and its fixed version
/// (with 1 rotational inertia inserted on the return wire).
#[must_use]
pub fn algebraic_loop_term(with_inertia: bool) -> DesignTerm {
    let gear = |id: &str| {
        DesignTerm::Leaf(LeafSpec {
            id: id.to_owned(),
            kind: LeafKind::GearStage,
            mass_delta_g: 0,
            power_delta_mw: 0,
            stored_delta_mj: 0,
            mount: RigidTransform::IDENTITY,
        })
    };
    if !with_inertia {
        DesignTerm::Compose {
            wiring: WiringSpec {
                label: "ring_loop".into(),
                slot_mounts: vec![RigidTransform::IDENTITY, RigidTransform::IDENTITY],
                wires: vec![
                    Wire {
                        from_child: 0,
                        from_port: "shaft_out".into(),
                        to_child: 1,
                        to_port: "shaft_in".into(),
                        force_same_orientation: false,
                    },
                    Wire {
                        from_child: 1,
                        from_port: "shaft_out".into(),
                        to_child: 0,
                        to_port: "shaft_in".into(),
                        force_same_orientation: false,
                    },
                ],
                wiring_automorphism_mask: 0,
            },
            children: vec![gear("g0"), gear("g1")],
        }
    } else {
        let inertia = DesignTerm::Leaf(LeafSpec {
            id: "j_break".into(),
            kind: LeafKind::Compliance,
            mass_delta_g: 0,
            power_delta_mw: 0,
            stored_delta_mj: 0,
            mount: RigidTransform::IDENTITY,
        });
        DesignTerm::Compose {
            wiring: WiringSpec {
                label: "ring_with_storage".into(),
                slot_mounts: vec![
                    RigidTransform::IDENTITY,
                    RigidTransform::IDENTITY,
                    RigidTransform::IDENTITY,
                ],
                wires: vec![
                    Wire {
                        from_child: 0,
                        from_port: "shaft_out".into(),
                        to_child: 1,
                        to_port: "shaft_in".into(),
                        force_same_orientation: false,
                    },
                    Wire {
                        from_child: 1,
                        from_port: "shaft_out".into(),
                        to_child: 2,
                        to_port: "shaft_in".into(),
                        force_same_orientation: false,
                    },
                    Wire {
                        from_child: 2,
                        from_port: "shaft_out".into(),
                        to_child: 0,
                        to_port: "shaft_in".into(),
                        force_same_orientation: false,
                    },
                ],
                wiring_automorphism_mask: 0,
            },
            children: vec![gear("g0"), gear("g1"), inertia],
        }
    }
}

/// Build the reversed-port-sign or duplicated-power-port fixture (`FROB-REF-108`).
#[must_use]
pub fn planted_port_defect_term(duplicate_power_port: bool) -> DesignTerm {
    let motor = DesignTerm::Leaf(LeafSpec {
        id: "m0".into(),
        kind: LeafKind::HipMotor,
        mass_delta_g: 0,
        power_delta_mw: 0,
        stored_delta_mj: 0,
        mount: RigidTransform::IDENTITY,
    });
    let gear1 = DesignTerm::Leaf(LeafSpec {
        id: "g1".into(),
        kind: LeafKind::GearStage,
        mass_delta_g: 0,
        power_delta_mw: 0,
        stored_delta_mj: 0,
        mount: RigidTransform::IDENTITY,
    });
    if !duplicate_power_port {
        DesignTerm::Compose {
            wiring: WiringSpec {
                label: "reversed_sign".into(),
                slot_mounts: vec![RigidTransform::IDENTITY, RigidTransform::IDENTITY],
                wires: vec![Wire {
                    from_child: 0,
                    from_port: "shaft_out".into(),
                    to_child: 1,
                    to_port: "shaft_in".into(),
                    force_same_orientation: true,
                }],
                wiring_automorphism_mask: 0,
            },
            children: vec![motor, gear1],
        }
    } else {
        let gear2 = DesignTerm::Leaf(LeafSpec {
            id: "g2".into(),
            kind: LeafKind::GearStage,
            mass_delta_g: 0,
            power_delta_mw: 0,
            stored_delta_mj: 0,
            mount: RigidTransform::IDENTITY,
        });
        DesignTerm::Compose {
            wiring: WiringSpec {
                label: "dup_power_port".into(),
                slot_mounts: vec![
                    RigidTransform::IDENTITY,
                    RigidTransform::IDENTITY,
                    RigidTransform::IDENTITY,
                ],
                wires: vec![
                    Wire {
                        from_child: 0,
                        from_port: "shaft_out".into(),
                        to_child: 1,
                        to_port: "shaft_in".into(),
                        force_same_orientation: false,
                    },
                    Wire {
                        from_child: 0,
                        from_port: "shaft_out".into(),
                        to_child: 2,
                        to_port: "shaft_in".into(),
                        force_same_orientation: false,
                    },
                ],
                wiring_automorphism_mask: 0,
            },
            children: vec![motor, gear1, gear2],
        }
    }
}

/// Build the modular quadruped both with `Mirror` (twice) and in hand-expanded form (`s7`).
#[must_use]
pub fn quadruped_mirror_and_expanded() -> (DesignTerm, DesignTerm) {
    let make_leg = |prefix: &str, tf: RigidTransform| DesignTerm::Compose {
        wiring: WiringSpec {
            label: format!("leg_{prefix}"),
            slot_mounts: vec![
                tf,
                tf.compose(RigidTransform::translation(0, 0, -50)),
                tf.compose(RigidTransform::translation(0, 0, -100)),
            ],
            wires: vec![
                Wire {
                    from_child: 0,
                    from_port: "shaft_out".into(),
                    to_child: 1,
                    to_port: "shaft_in".into(),
                    force_same_orientation: false,
                },
                Wire {
                    from_child: 1,
                    from_port: "shaft_out".into(),
                    to_child: 2,
                    to_port: "shaft_in".into(),
                    force_same_orientation: false,
                },
            ],
            wiring_automorphism_mask: 0,
        },
        children: vec![
            DesignTerm::Leaf(LeafSpec {
                id: format!("{prefix}_hip"),
                kind: LeafKind::HipMotor,
                mass_delta_g: 0,
                power_delta_mw: 0,
                stored_delta_mj: 0,
                mount: RigidTransform::IDENTITY,
            }),
            DesignTerm::Leaf(LeafSpec {
                id: format!("{prefix}_gear"),
                kind: LeafKind::GearStage,
                mass_delta_g: 0,
                power_delta_mw: 0,
                stored_delta_mj: 0,
                mount: RigidTransform::IDENTITY,
            }),
            DesignTerm::Leaf(LeafSpec {
                id: format!("{prefix}_link"),
                kind: LeafKind::LinkInertia,
                mass_delta_g: 0,
                power_delta_mw: 0,
                stored_delta_mj: 0,
                mount: RigidTransform::IDENTITY,
            }),
        ],
    };

    let torso = || {
        DesignTerm::Leaf(LeafSpec {
            id: "torso".into(),
            kind: LeafKind::Torso,
            mass_delta_g: 0,
            power_delta_mw: 0,
            stored_delta_mj: 0,
            mount: RigidTransform::IDENTITY,
        })
    };

    let fl_tf = RigidTransform::translation(220, 140, 0);
    let fl_leg = make_leg("fl", fl_tf);

    // Mirror-built: mirror FL across Y -> FR; mirror front pair across X -> rear pair.
    let front_pair = DesignTerm::Compose {
        wiring: WiringSpec {
            label: "front_pair".into(),
            slot_mounts: vec![RigidTransform::IDENTITY, RigidTransform::IDENTITY],
            wires: Vec::new(),
            wiring_automorphism_mask: 0b0100, // reflect_y
        },
        children: vec![
            fl_leg.clone(),
            DesignTerm::Mirror {
                label: "mirror_fr".into(),
                axis_x: false,
                child: Box::new(fl_leg),
            },
        ],
    };
    let mirrored = DesignTerm::Compose {
        wiring: WiringSpec {
            label: "quad_mirrored".into(),
            slot_mounts: vec![
                RigidTransform::IDENTITY,
                RigidTransform::IDENTITY,
                RigidTransform::IDENTITY,
            ],
            wires: Vec::new(),
            wiring_automorphism_mask: 0b0110, // reflect_x + reflect_y -> full D_2
        },
        children: vec![
            torso(),
            front_pair.clone(),
            DesignTerm::Mirror {
                label: "mirror_rear".into(),
                axis_x: true,
                child: Box::new(front_pair),
            },
        ],
    };

    // Hand-expanded: four explicit legs with proper (non-reflected) placements matching
    // every single reflected body's world position and AABB!
    let fr_leg = make_leg("fr", RigidTransform::translation(220, -140, 0));
    let rl_leg = make_leg("rl", RigidTransform::translation(-220, 140, 0));
    let rr_leg = make_leg("rr", RigidTransform::translation(-220, -140, 0));
    let fl_exp = make_leg("fl", fl_tf);
    let expanded = DesignTerm::Compose {
        wiring: WiringSpec {
            label: "quad_expanded".into(),
            slot_mounts: vec![RigidTransform::IDENTITY; 5],
            wires: Vec::new(),
            wiring_automorphism_mask: 0b0110,
        },
        children: vec![torso(), fl_exp, fr_leg, rl_leg, rr_leg],
    };

    (mirrored, expanded)
}

/// Compare two `CompiledDesign`s for `mirror` vs hand-expanded equivalence (C-12.S7):
/// bodies paired by `(kind, world_translation)` with equal `Geo`, `Dyn` (up to port
/// qualification prefix), `Budget`, and `Sym`, allowing IDs and parity bit to differ.
#[must_use]
pub fn mirror_equivalent_to_expanded(mirrored: &CompiledDesign, expanded: &CompiledDesign) -> bool {
    let mut m_placements: Vec<(LeafKind, [i64; 3])> = mirrored
        .kin
        .bodies
        .iter()
        .map(|b| (b.kind, b.world_tf.trans_mm))
        .collect();
    let mut e_placements: Vec<(LeafKind, [i64; 3])> = expanded
        .kin
        .bodies
        .iter()
        .map(|b| (b.kind, b.world_tf.trans_mm))
        .collect();
    m_placements.sort();
    e_placements.sort();

    let m_ext_kinds: Vec<(PortKind, PortOrientation)> = {
        let mut v: Vec<_> = mirrored
            .dyn_img
            .external_ports
            .iter()
            .map(|p| (p.kind, p.orientation))
            .collect();
        v.sort();
        v
    };
    let e_ext_kinds: Vec<(PortKind, PortOrientation)> = {
        let mut v: Vec<_> = expanded
            .dyn_img
            .external_ports
            .iter()
            .map(|p| (p.kind, p.orientation))
            .collect();
        v.sort();
        v
    };

    m_placements == e_placements
        && mirrored.geo == expanded.geo
        && mirrored.budget == expanded.budget
        && mirrored.sym == expanded.sym
        && mirrored.dyn_img.internal_wires == expanded.dyn_img.internal_wires
        && mirrored.dyn_img.has_storage == expanded.dyn_img.has_storage
        && mirrored.dyn_img.stored_energy_mj == expanded.dyn_img.stored_energy_mj
        && m_ext_kinds == e_ext_kinds
}

/// Apply one deterministic leaf parameter edit to a random leaf inside `term`.
#[must_use]
pub fn apply_leaf_edit(term: &DesignTerm, rng: &mut SplitMix64) -> DesignTerm {
    match term {
        DesignTerm::Leaf(leaf) => {
            let mut next = leaf.clone();
            next.mass_delta_g = next
                .mass_delta_g
                .wrapping_add(((rng.next_u64() % 17) as i64) - 8);
            next.power_delta_mw = next
                .power_delta_mw
                .wrapping_add((((rng.next_u64() % 9) as i64) - 4) * 50);
            next.stored_delta_mj = next
                .stored_delta_mj
                .wrapping_add((((rng.next_u64() % 7) as i64) - 3) * 25);
            DesignTerm::Leaf(next)
        }
        DesignTerm::Compose { wiring, children } => {
            let mut next_children = children.clone();
            if !next_children.is_empty() {
                let slot = rng.gen_range(next_children.len());
                next_children[slot] = apply_leaf_edit(&next_children[slot], rng);
            }
            DesignTerm::Compose {
                wiring: wiring.clone(),
                children: next_children,
            }
        }
        DesignTerm::Mirror {
            label,
            axis_x,
            child,
        } => DesignTerm::Mirror {
            label: label.clone(),
            axis_x: *axis_x,
            child: Box::new(apply_leaf_edit(child, rng)),
        },
    }
}
