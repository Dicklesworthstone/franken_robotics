use frob_algebra::FiniteGroup;
use frob_algebra::group::context::{
    Anchor, BodyLayout, Channel, Direction, Joint, Module, Observation, Support,
};
use frob_control::symmetry::use_group::{Conditions, Gravity, Instant, Twist};
use frob_core::id::hash_blob;
use frob_core::m1_contracts::ModelId;
use frob_sense::symmetry::guard::{Current, Observed};

pub fn robot(
    family: FiniteGroup,
    joints: usize,
    change: impl FnOnce(&mut Observation),
) -> Observed {
    let anchors = match family {
        FiniteGroup::C2 => vec![
            Anchor::Grid([0, 160_000, 0]),
            Anchor::Grid([0, -160_000, 0]),
        ],
        // Mechanical order FL, FR, RL, RR.
        FiniteGroup::D2 => [(1, 1), (1, -1), (-1, 1), (-1, -1)]
            .map(|(x, y)| Anchor::Grid([x * 310_000, y * 160_000, 0]))
            .to_vec(),
        FiniteGroup::Dn(n) => (0..n)
            .map(|index| Anchor::Spoke {
                radius_um: 320_000,
                index,
                z_um: 0,
            })
            .collect(),
    };
    let n = anchors.len();
    let model =
        ModelId::from_canonical_bytes(format!("measured-layout-{family:?}-{joints}").as_bytes());
    let body = BodyLayout {
        model: model.clone(),
        candidates: family,
        chassis_moments: [30, 30, 56],
        sites: anchors
            .into_iter()
            .map(|at| Module {
                at,
                card: hash_blob(b"identical leg"),
                joints: (0..joints)
                    .map(|j| Joint {
                        axis: Direction {
                            axis: if joints == 1 { 1 } else { j.min(1) },
                            sign: 1,
                        },
                        limits: [-2_000_000, 2_000_000],
                        gear: 6,
                        motor_direction: 1,
                        actuator_card: hash_blob(b"motor/6"),
                    })
                    .collect(),
            })
            .collect(),
    };
    let mut key = Observation {
        model,
        sensors: (0..n * joints).map(Channel::Position).collect(),
        actuators: (0..n * joints).collect(),
        calibration: Some(vec![]),
        soles: Some(vec![hash_blob(b"rubber"); n]),
        payload: Some(vec![]),
        task: Some(vec![]),
    };
    change(&mut key);
    let group = body.discover().unwrap().observe(key).unwrap();
    Observed::new(group, hash_blob(b"floor-family"))
}

pub fn live(obs: &Observed) -> Current<'_> {
    Current {
        observation: obs.group().key(),
        family: obs.family(),
    }
}

pub fn stand(n: usize) -> Instant {
    Instant {
        conditions: Conditions {
            gravity: Gravity::Exact([0, 0, -1]),
            patch: vec![],
            twist: Twist {
                linear: [0; 3],
                angular: [0; 3],
            },
        },
        mode: vec![
            Support {
                loaded: true,
                slipping: false,
                phase: 0
            };
            n
        ],
    }
}
