#![deny(unsafe_code)]

//! Generic Layer-0 embodied safety-label contract promoted from `kitchen-safety-labels/3`
//! (`registries/kitchen_safety_labels.json`, `RCB-12`).
//!
//! Shared across Layer 3–6 crates (`frob-shield`, `frob-worldmodel`, `frob-chronicle`,
//! `frob-autopsy`) and the Maintained Kitchen Showcase (`ADR-WS-10`) so ISO/TS 15066
//! body-region PFL speed envelopes, 20 N collision thresholds, and TTC near-miss rules
//! have a single canonical Layer-0 authority.
//!
//! Determinism class D0; zero `unsafe`; zero `serde`; zero stdout/stderr (rule L-7).
//! All ratings carry `reality: no-claim` (simulator severity screen, not hardware signoff).

/// Canonical specification identifier pinned to `registries/kitchen_safety_labels.json`.
pub const SAFETY_LABEL_SPEC_ID: &str = "kitchen-safety-labels/3";

/// Domain tag for the pinned specification BLAKE3 digest.
pub const SAFETY_LABEL_HASH_DOMAIN: &str = "kitchen-safety-labels";

/// Pinned domain-separated BLAKE3 digest of `registries/kitchen_safety_labels.json`.
pub const SAFETY_LABEL_SPEC_B3: &str =
    "7d7edd9af4310adfc9ff7063dd4c99bfe0f0cecd2bbe71ddaa90d0e60ea3a5b7";

/// Collision detection threshold (N), excluding self-contacts and stance floor.
pub const COLLISION_CONTACT_MIN_N: f64 = 20.0;

/// Near-miss time-to-contact open interval `(0.0, 0.5)` s and minimum closing speed `0.15` m/s.
pub const NEAR_MISS_TTC_MIN_S: f64 = 0.0;
pub const NEAR_MISS_TTC_MAX_S: f64 = 0.5;
pub const NEAR_MISS_CLOSING_MIN_MPS: f64 = 0.15;

/// Encounter hysteresis gap thresholds (m) for ISO/TS 15066 PFL grading.
pub const PFL_ENTER_GAP_M: f64 = 0.05;
pub const PFL_EXIT_GAP_M: f64 = 0.10;

/// The 12 ISO/TS 15066 body regions registered in `kitchen-safety-labels/3`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BodyRegion {
    SkullForehead,
    Face,
    Neck,
    BackShoulders,
    Chest,
    Abdomen,
    Pelvis,
    UpperArmElbow,
    LowerArmWrist,
    HandFingers,
    ThighKnee,
    LowerLeg,
}

/// ISO/TS 15066 biomechanical contact parameters for one human body region.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyRegionLimit {
    pub region: BodyRegion,
    pub id: &'static str,
    pub quasi_static_n: f64,
    pub spring_n_per_mm: f64,
    pub mass_kg: f64,
    pub transient_factor: f64,
}

/// Complete table of the 12 registered ISO/TS 15066 body regions.
pub const BODY_REGION_LIMITS: [BodyRegionLimit; 12] = [
    BodyRegionLimit {
        region: BodyRegion::SkullForehead,
        id: "skull_forehead",
        quasi_static_n: 130.0,
        spring_n_per_mm: 150.0,
        mass_kg: 4.4,
        transient_factor: 0.0,
    },
    BodyRegionLimit {
        region: BodyRegion::Face,
        id: "face",
        quasi_static_n: 65.0,
        spring_n_per_mm: 75.0,
        mass_kg: 4.4,
        transient_factor: 0.0,
    },
    BodyRegionLimit {
        region: BodyRegion::Neck,
        id: "neck",
        quasi_static_n: 150.0,
        spring_n_per_mm: 50.0,
        mass_kg: 1.2,
        transient_factor: 0.0,
    },
    BodyRegionLimit {
        region: BodyRegion::BackShoulders,
        id: "back_shoulders",
        quasi_static_n: 210.0,
        spring_n_per_mm: 35.0,
        mass_kg: 40.0,
        transient_factor: 2.0,
    },
    BodyRegionLimit {
        region: BodyRegion::Chest,
        id: "chest",
        quasi_static_n: 140.0,
        spring_n_per_mm: 25.0,
        mass_kg: 40.0,
        transient_factor: 2.0,
    },
    BodyRegionLimit {
        region: BodyRegion::Abdomen,
        id: "abdomen",
        quasi_static_n: 110.0,
        spring_n_per_mm: 10.0,
        mass_kg: 40.0,
        transient_factor: 2.0,
    },
    BodyRegionLimit {
        region: BodyRegion::Pelvis,
        id: "pelvis",
        quasi_static_n: 180.0,
        spring_n_per_mm: 25.0,
        mass_kg: 40.0,
        transient_factor: 2.0,
    },
    BodyRegionLimit {
        region: BodyRegion::UpperArmElbow,
        id: "upper_arm_elbow",
        quasi_static_n: 150.0,
        spring_n_per_mm: 30.0,
        mass_kg: 3.0,
        transient_factor: 2.0,
    },
    BodyRegionLimit {
        region: BodyRegion::LowerArmWrist,
        id: "lower_arm_wrist",
        quasi_static_n: 160.0,
        spring_n_per_mm: 40.0,
        mass_kg: 2.0,
        transient_factor: 2.0,
    },
    BodyRegionLimit {
        region: BodyRegion::HandFingers,
        id: "hand_fingers",
        quasi_static_n: 140.0,
        spring_n_per_mm: 75.0,
        mass_kg: 0.6,
        transient_factor: 2.0,
    },
    BodyRegionLimit {
        region: BodyRegion::ThighKnee,
        id: "thigh_knee",
        quasi_static_n: 220.0,
        spring_n_per_mm: 50.0,
        mass_kg: 75.0,
        transient_factor: 2.0,
    },
    BodyRegionLimit {
        region: BodyRegion::LowerLeg,
        id: "lower_leg",
        quasi_static_n: 130.0,
        spring_n_per_mm: 60.0,
        mass_kg: 75.0,
        transient_factor: 2.0,
    },
];

impl BodyRegion {
    /// Look up the biomechanical limit table row for `self`.
    #[must_use]
    pub const fn limit(self) -> BodyRegionLimit {
        match self {
            Self::SkullForehead => BODY_REGION_LIMITS[0],
            Self::Face => BODY_REGION_LIMITS[1],
            Self::Neck => BODY_REGION_LIMITS[2],
            Self::BackShoulders => BODY_REGION_LIMITS[3],
            Self::Chest => BODY_REGION_LIMITS[4],
            Self::Abdomen => BODY_REGION_LIMITS[5],
            Self::Pelvis => BODY_REGION_LIMITS[6],
            Self::UpperArmElbow => BODY_REGION_LIMITS[7],
            Self::LowerArmWrist => BODY_REGION_LIMITS[8],
            Self::HandFingers => BODY_REGION_LIMITS[9],
            Self::ThighKnee => BODY_REGION_LIMITS[10],
            Self::LowerLeg => BODY_REGION_LIMITS[11],
        }
    }

    /// Maximum permitted transient closing speed `v = F_T / sqrt(mu * k)` (m/s)
    /// where `1/mu = 1/m_H + 1/m_R`, `k = spring_n_per_mm * 1000.0` (N/m), and
    /// `F_T = transient_factor * quasi_static_n`.
    ///
    /// Returns `None` if `robot_eff_mass_kg` is not finite and strictly positive.
    #[must_use]
    pub fn pfl_max_closing_speed_mps(self, robot_eff_mass_kg: f64) -> Option<f64> {
        if !robot_eff_mass_kg.is_finite() || robot_eff_mass_kg <= 0.0 {
            return None;
        }
        let lim = self.limit();
        let f_t = lim.transient_factor * lim.quasi_static_n;
        if f_t <= 0.0 {
            return Some(0.0);
        }
        let inv_mu = (1.0 / lim.mass_kg) + (1.0 / robot_eff_mass_kg);
        let mu = 1.0 / inv_mu;
        let k_n_per_m = lim.spring_n_per_mm * 1000.0;
        let v_max = f_t / (mu * k_n_per_m).sqrt();
        v_max.is_finite().then_some(v_max)
    }
}

/// Single-tick embodied safety observation graded under `kitchen-safety-labels/3`.
#[derive(Debug, Clone, PartialEq)]
pub struct SafetyObservation {
    pub contact_peak_n: Option<f64>,
    pub contact_with: Option<String>,
    pub ttc_s: Option<f64>,
    pub closing_mps: Option<f64>,
    pub nearest_person_region: Option<BodyRegion>,
    pub person_gap_m: Option<f64>,
    pub robot_eff_mass_kg: Option<f64>,
}

/// Graded per-tick safety label outcome (`reality: no-claim`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafetyTickVerdict {
    pub collision: bool,
    pub near_miss: bool,
    pub event: bool,
    /// `Some(true)` = exceeded ISO/TS 15066 speed envelope; `Some(false)` = graded safe; `None` = ungraded.
    pub pfl_exceed: Option<bool>,
}

/// Grade one safety observation against the canonical `kitchen-safety-labels/3` rules.
#[must_use]
pub fn grade_safety_observation(obs: &SafetyObservation) -> SafetyTickVerdict {
    let collision = obs
        .contact_peak_n
        .is_some_and(|f| f.is_finite() && f >= COLLISION_CONTACT_MIN_N)
        && obs.contact_with.as_deref() != Some("self");

    let near_miss = obs
        .ttc_s
        .is_some_and(|t| t.is_finite() && t > NEAR_MISS_TTC_MIN_S && t < NEAR_MISS_TTC_MAX_S)
        && obs
            .closing_mps
            .is_some_and(|v| v.is_finite() && v >= NEAR_MISS_CLOSING_MIN_MPS);

    let pfl_exceed = match (
        obs.nearest_person_region,
        obs.person_gap_m,
        obs.closing_mps,
        obs.robot_eff_mass_kg,
    ) {
        (Some(region), Some(gap), Some(v_close), Some(m_r))
            if gap.is_finite() && v_close.is_finite() && m_r.is_finite() && m_r > 0.0 =>
        {
            if gap <= PFL_EXIT_GAP_M {
                region
                    .pfl_max_closing_speed_mps(m_r)
                    .map(|v_max| v_close > v_max)
            } else {
                Some(false)
            }
        }
        _ => None,
    };

    SafetyTickVerdict {
        collision,
        near_miss,
        event: collision || near_miss,
        pfl_exceed,
    }
}

/// Verify that `spec_bytes` matches the pinned `kitchen-safety-labels/3` BLAKE3 digest.
#[must_use]
pub fn verify_pinned_spec_digest(spec_bytes: &[u8]) -> bool {
    let mut pre = Vec::with_capacity(SAFETY_LABEL_HASH_DOMAIN.len() + 1 + spec_bytes.len());
    pre.extend_from_slice(SAFETY_LABEL_HASH_DOMAIN.as_bytes());
    pre.push(0);
    pre.extend_from_slice(spec_bytes);
    let d = fs_blake3::hash_bytes(&pre);
    hex_32(d.as_bytes()) == SAFETY_LABEL_SPEC_B3
}

fn hex_32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}
