use frob_algebra::group::context::{
    Anchor, BodyLayout, Channel, Direction, Joint, Module, ObsGroup, Observation, Placement,
};
use frob_algebra::{FiniteGroup, SignedPermOp};
use frob_core::{id::hash_blob, m1_contracts::ModelId};
use frob_learn::policy::{augmentation::Axis, equivariant::Architecture};

pub fn axes(n: usize) -> Vec<Axis> {
    vec![
        Axis {
            lower: -1.,
            upper: 1.,
            sigma: 0.32
        };
        n
    ]
}

pub fn fixture(group: FiniteGroup) -> ObsGroup {
    let model = ModelId::from_canonical_bytes(format!("equivariant-{group:?}").as_bytes());
    let anchors: Vec<_> = match group {
        FiniteGroup::C2 => [125_000, -125_000]
            .map(|y| Anchor::Grid([0, y, 0]))
            .to_vec(),
        FiniteGroup::D2 => [(1, 1), (1, -1), (-1, 1), (-1, -1)]
            .map(|(x, y)| Anchor::Grid([x * 260_000, y * 190_000, 0]))
            .to_vec(),
        FiniteGroup::Dn(n) => {
            assert_eq!(n, 3, "the chiral robot has exactly three beams");
            (0..n)
                .map(|index| Anchor::Spoke {
                    index,
                    radius_um: 240_000,
                    z_um: 0,
                })
                .collect()
        }
    };
    let n = anchors.len();
    let sites = anchors
        .iter()
        .map(|&at| Module {
            at,
            card: hash_blob(b"servo module"),
            joints: vec![Joint {
                axis: Direction { axis: 1, sign: 1 },
                limits: [-1_000_000, 1_000_000],
                gear: 1,
                motor_direction: 1,
                actuator_card: hash_blob(b"drive"),
            }],
        })
        .collect();
    let mut sensors = (0..n).map(Channel::Velocity).collect::<Vec<_>>();
    let mut calibration = Vec::new();
    if group == FiniteGroup::Dn(3) {
        // Three identical tangential beams all facing counterclockwise.
        // Their chirality removes every mirror but leaves the 3-cycle.
        for at in anchors {
            calibration.push(Placement {
                at,
                facing: Some(Direction { axis: 1, sign: 1 }),
                card: hash_blob(b"laser"),
            });
        }
        sensors.extend((0..n).map(Channel::Reading));
    } else if group == FiniteGroup::D2 {
        sensors.extend((0..3).map(Channel::Axial));
    }
    let body = BodyLayout {
        model: model.clone(),
        candidates: group,
        chassis_moments: [7, 7, 8],
        sites,
    };
    body.discover()
        .unwrap()
        .observe(Observation {
            model,
            sensors,
            actuators: (0..n).collect(),
            calibration: Some(calibration),
            soles: Some(vec![hash_blob(b"sole"); n]),
            payload: Some(vec![]),
            task: Some(vec![]),
        })
        .unwrap()
}

pub fn with_sensor(group: &ObsGroup, payload: bool) -> ObsGroup {
    let mut key = group.key().clone();
    if payload {
        key.payload = Some(vec![Placement {
            at: Anchor::Grid([0, 117_000, 0]),
            facing: None,
            card: hash_blob(b"left payload"),
        }]);
    } else {
        key.calibration = Some(vec![Placement {
            at: Anchor::Grid([326_000, 0, 0]),
            facing: Some(Direction { axis: 0, sign: 1 }),
            card: hash_blob(b"front lidar"),
        }]);
        key.sensors.push(Channel::Reading(0));
    }
    group.mechanical().clone().observe(key).unwrap()
}

pub fn net(group: &ObsGroup, widths: &[usize]) -> Architecture {
    Architecture::new(group, group, &axes(group.key().actuators.len()), widths).unwrap()
}

pub fn vector(n: usize, seed: u64) -> Vec<f64> {
    let mut state = seed;
    (0..n)
        .map(|_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 32) as f64 / 2_147_483_648.) - 1.
        })
        .collect()
}

pub fn act(op: &SignedPermOp, x: &[f64]) -> Vec<f64> {
    assert_eq!(op.perm.len(), x.len());
    let mut y = vec![0.; x.len()];
    for (i, &j) in op.perm.iter().enumerate() {
        y[j] = f64::from(op.signs[i]) * x[i];
    }
    y
}

pub fn defect(x: &[f64], y: &[f64]) -> f64 {
    assert_eq!(x.len(), y.len());
    assert!(x.iter().chain(y).all(|e| e.is_finite()));
    let scale = x.iter().chain(y).fold(1_f64, |s, v| s.max(v.abs()));
    x.iter()
        .zip(y)
        .map(|(a, b)| (a - b).abs() / scale)
        .fold(0_f64, f64::max)
}
