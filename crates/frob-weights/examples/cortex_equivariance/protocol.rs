//! Fixed before data. This is an E0 simulation on the native planar
//! plant, not a reference free-base run or authorization to record a gate.
//! The score is a bounded tracking return. Report the physical reward and
//! the task pass rate separately, including failures in both denominators.
use super::{Cohort, Plan, Result, Tying, velocity};
use frob_core::{
    id::{Blake3, hash_blob},
    proof::CanonicalEncoder,
};
use std::collections::BTreeSet;

pub const SEEDS: [u64; 10] = [
    243_059, 247_337, 250_123, 254_951, 260_017, 267_031, 272_843, 277_373, 283_463, 291_233,
];
pub const ARMS: [&str; 8] = ["N", "A", "E", "Np", "Ap", "Ep", "L", "M"];
pub const LABEL: &str = "native-planar";
pub const DOMAIN: &[u8] = b"frob.cortex.equivariance.planar/1";

/// Hash the implementation and the second reader, including the actual
/// plant, observation action, coordinate optimizer and checkpoint loader.
/// The shell reader hashes the live bytes in this same manifest order.
pub fn registration(small: bool) -> Blake3 {
    let mut digest = CanonicalEncoder::new();
    digest.tag(DOMAIN);
    digest.bool(small);
    macro_rules! sources {
        ($($path:literal),+ $(,)?) => {
            $(digest.blake3(hash_blob(include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"), "/../../", $path
            ))));)+
        };
    }
    sources!(
        "crates/frob-weights/examples/cortex_equivariance.rs",
        "crates/frob-weights/examples/cortex_equivariance/protocol.rs",
        "crates/frob-weights/examples/cortex_equivariance/trace.rs",
        "scripts/e2e/cortex_equivariance.py",
        "crates/frob-learn/src/policy/augmentation/velocity.rs",
        "crates/frob-learn/src/policy/augmentation/velocity/plant.rs",
        "crates/frob-learn/src/policy/augmentation/velocity/cohort.rs",
        "crates/frob-learn/src/policy/augmentation/velocity/diagnostic.rs",
        "crates/frob-learn/src/policy/augmentation/ppo.rs",
        "crates/frob-learn/src/policy/augmentation/admission.rs",
        "crates/frob-learn/src/policy/augmentation.rs",
        "crates/frob-learn/src/policy.rs",
        "crates/frob-learn/src/policy/equivariant.rs",
        "crates/frob-learn/src/policy/equivariant/velocity.rs",
        "crates/frob-learn/src/policy/equivariant/layers.rs",
        "crates/frob-learn/src/policy/equivariant/head.rs",
        "crates/frob-learn/src/ckpt.rs",
        "crates/frob-learn/src/ckpt/manifest.rs",
        "crates/frob-weights/src/safetensors.rs",
        "crates/frob-weights/src/policy.rs",
        "crates/frob-algebra/src/group/quad.rs",
        "crates/frob-algebra/src/group/context.rs",
        "crates/frob-algebra/src/group/context/action.rs",
        "crates/frob-algebra/src/group/context/discover.rs",
        "crates/frob-algebra/src/blocks.rs",
        "crates/frob-algebra/src/blocks/action.rs",
        "crates/frob-algebra/src/blocks/basis.rs",
        "crates/frob-algebra/src/blocks/cache.rs",
        "crates/frob-algebra/src/blocks/character.rs",
        "crates/frob-algebra/src/blocks/containment.rs",
        "crates/frob-algebra/src/blocks/exact.rs",
        "crates/frob-algebra/src/blocks/orbit.rs",
    );
    digest.finish_digest()
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub name: &'static str,
    pub plan: Plan,
    pub tying: Tying,
    pub observed: usize,
    pub free: usize,
    pub development: u32,
}

impl Cell {
    pub fn label(&self) -> &'static str {
        if self.name == "M" {
            velocity::M_LABEL
        } else {
            LABEL
        }
    }
}

pub fn seeds(small: bool) -> &'static [u64] {
    if small { &SEEDS[..2] } else { &SEEDS }
}

pub fn cells(small: bool) -> Result<Vec<Cell>> {
    let mut keys = BTreeSet::new();
    if !SEEDS.iter().all(|&s| keys.insert(s as u32)) {
        return Err("development seed aliases".into());
    }
    let mut base = Plan {
        cohort: Cohort::Symmetric,
        addressed_noise: true,
        evaluation_episodes: if small { 32 } else { 128 },
        ..Plan::default()
    };
    if small {
        base.schedule.truncate(2);
    }
    let mut cells = Vec::new();
    for name in ARMS {
        let tying = match name {
            "N" | "Np" => Tying::None,
            "A" | "Ap" => Tying::Augmentation,
            _ => Tying::Equivariant,
        };
        let mut plan = base.clone();
        if matches!(name, "L" | "M") {
            plan.cohort = Cohort::FrontLidar;
        }
        plan.fit_output_bias = !name.ends_with('p');
        if name == "Ep" {
            plan.hidden = velocity::matched_width(&plan)?;
        }
        let observed = velocity::preview(SEEDS[0], tying, &plan)?.elements().len();
        let expected = if plan.cohort == Cohort::Symmetric {
            4
        } else {
            2
        };
        if observed != expected {
            return Err("unexpected observation-preserving group".into());
        }
        // M uses the symmetric parameterization on the front-lidar inputs.
        // The unmodified front-lidar observation contract remains C2.
        let mut layout = plan.clone();
        if name == "M" {
            layout.cohort = Cohort::Symmetric;
        }
        let free = velocity::parameter_count(tying, &layout)?;
        cells.push(Cell {
            name,
            plan,
            tying,
            observed,
            free,
            development: if small { 64 } else { 512 },
        });
    }
    if cells[0].free != cells[1].free
        || cells[2].free >= cells[0].free
        || cells[3].free != cells[4].free
        || cells[4].free != cells[5].free
        || cells[7].free >= cells[6].free
    {
        return Err("unmatched width, free count or diagnostic".into());
    }
    Ok(cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn experiment_registration_schema_and_digest() {
        let pin = registration(false);
        assert_eq!(pin, registration(false));
        assert_ne!(pin, registration(true));
        assert_eq!(seeds(false).len(), 10);
        assert_eq!(seeds(true), &SEEDS[..2]);
        assert_eq!(cells(false).unwrap().len(), 8);
        assert_eq!(velocity::TARGET, 0.60);
    }

    #[test]
    fn equal_width_and_equal_parameter_matchings_both_built() {
        let c = cells(false).unwrap();
        assert_eq!(
            c.iter().map(|x| x.plan.hidden).collect::<Vec<_>>(),
            [24, 24, 24, 24, 24, 96, 24, 24]
        );
        assert_eq!(
            c.iter().map(|x| x.observed).collect::<Vec<_>>(),
            [4, 4, 4, 4, 4, 4, 2, 2]
        );
        let no_bias = Plan {
            hidden: 24,
            ..c[5].plan.clone()
        };
        assert_eq!(
            velocity::parameter_count(Tying::Equivariant, &no_bias).unwrap() * 4,
            c[3].free
        );
        assert_eq!(c[3].free, c[5].free);
        assert_ne!(c[2].free, c[5].free);
    }

    #[test]
    fn symmetry_breaking_task_refuses_equivariant_request() {
        let loaded = Plan {
            cohort: Cohort::PayloadLeft,
            ..Plan::default()
        };
        assert_eq!(
            velocity::preview(7, Tying::None, &loaded)
                .unwrap()
                .elements(),
            [0]
        );
        assert!(velocity::preview(7, Tying::Equivariant, &loaded).is_err());
        let lidar = velocity::preview(7, Tying::Equivariant, &Plan::default()).unwrap();
        assert_eq!(lidar.elements(), [0, 1]);
        assert!(lidar.dropped().iter().any(|d| d.element == 2));
    }
}
