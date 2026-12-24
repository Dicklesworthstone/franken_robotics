//! Synthetic only. Inputs are created in the IMU frame from analytic
//! endpoint kinematics. World poses are retained in a separate truth vector.

use frob_control::estimate::*;
use frob_core::{
    id::hash_blob,
    json::{Limits, admit},
    qty::{Time, Velocity},
    testkit::prop::Gen,
};
use frob_lie::{So3, So3Tangent, Vec3};

pub const SOURCE: &[u8] = include_bytes!("../../../../fixtures/reflex/synthetic_trot.json");
pub const G: f64 = 9.81;
const TAU: f64 = std::f64::consts::TAU;

pub fn add(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] + b[i])
}
/// Separate `sin` and `cos` calls behind `black_box` so LLVM cannot fuse them
/// into `__sincos_stret`/`sincos` in release builds (1-ULP difference vs debug).
pub fn sin_cos_det(angle: f64) -> (f64, f64) {
    (angle.sin(), std::hint::black_box(angle).cos())
}
pub fn sub(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] - b[i])
}
pub fn scale(a: Vector, k: f64) -> Vector {
    a.map(|v| v * k)
}
pub fn norm(a: Vector) -> f64 {
    a.into_iter().map(|x| x * x).sum::<f64>().sqrt()
}
pub fn cross([a, b, c]: Vector, [x, y, z]: Vector) -> Vector {
    [b * z - c * y, c * x - a * z, a * y - b * x]
}
pub fn rot([x, y, z]: Vector) -> So3 {
    So3::exp(So3Tangent::new(Vec3::new(x, y, z))).unwrap()
}
pub fn vec(v: Vec3) -> Vector {
    [v.x, v.y, v.z]
}
pub fn apply(r: So3, [x, y, z]: Vector) -> Vector {
    vec(r.rotate(Vec3::new(x, y, z)).unwrap())
}
pub fn pose_error(a: Pose, b: Pose) -> f64 {
    norm(vec(a
        .attitude
        .compose(b.attitude.inverse())
        .unwrap()
        .log()
        .angular))
    .max(norm(sub(a.position, b.position)))
    .max(norm(sub(a.velocity, b.velocity)))
}

pub fn normal(seed: u64, tick: u64, channel: u64, sd: f64) -> Vector {
    // No mutable draw cursor. Changes in support or diagnostics cannot move
    // another foot's, sensor's or time step's random address.
    let stream = Gen::new(seed, tick);
    let unit = |k| ((stream.draw_at(channel, k) >> 11) as f64 + 0.5) * 2_f64.powi(-53);
    std::array::from_fn(|j| {
        let k = 2 * j as u64;
        sd * (-2. * unit(k).ln()).sqrt() * (TAU * unit(k + 1)).cos()
    })
}

#[derive(Clone)]
pub struct Trot {
    pub model: FilterManifest,
    pub seeds: [u64; 2],
    pub bias_seed: u64,
    pub ticks: u64,
    pub dt: f64,
    pub stride: f64,
    pub speed: f64,
    pub height: f64,
    pub heave: f64,
    pub tilt: f64,
    pub reach: f64,
    pub half_track: f64,
    pub pairs: [[usize; 2]; 2],
    pub velocity_sd: f64,
    pub planted: f64,
    pub slip_m: f64,
}

impl Trot {
    pub fn load() -> Self {
        let doc = admit(SOURCE, &Limits::default()).unwrap();
        let root = doc.root();
        let get = |name: &str| &root.get(name).unwrap().value;
        let number = |name| get(name).as_f64_lexeme().unwrap().1;
        let index = |name| u64::try_from(get(name).as_int53().unwrap()).unwrap();
        assert_eq!(get("kind").as_str(), Some("synthetic"));
        assert_eq!(get("schema").as_str(), Some("frob.fixture.trot/1"));
        assert_eq!(number("gravity_m_s2"), G);
        let hz = index("sample_hz");
        let lever = get("base_to_imu_m").as_array().unwrap();
        let pairs = get("contact_pairs").as_array().unwrap();
        let seed = get("seeds").as_array().unwrap();
        let noise = SensorNoise {
            gyro: number("gyro_white_sd").powi(2),
            accel: number("accel_white_sd").powi(2),
            gyro_walk: number("gyro_walk_sd").powi(2),
            accel_walk: number("accel_walk_sd").powi(2),
            lever: number("lever_sd_m").powi(2),
            contact_walk: number("contact_walk_sd").powi(2),
            slip_mps: number("slip_threshold_m_s"),
            slip_factor: number("slip_variance_multiplier"),
        };
        let prior = Prior {
            rotation: [number("initial_tilt_sd_rad").powi(2); 3],
            velocity: [number("initial_velocity_sd_m_s").powi(2); 3],
            position: [number("initial_position_sd_m").powi(2); 3],
            gyro_bias: [number("initial_gyro_bias_sd").powi(2); 3],
            accel_bias: [number("initial_accel_bias_sd").powi(2); 3],
        };
        Self {
            model: FilterManifest {
                sensors: SensorModel::Feet { capacity: 4 },
                convention: ErrorConvention::RightInvariant,
                gravity: [0., 0., -G],
                imu_lever: std::array::from_fn(|i| lever[i].as_f64_lexeme().unwrap().1),
                noise,
                prior,
                initial_bias: Bias::default(),
                sensor_card: format!("synthetic:{}", hash_blob(SOURCE)),
            },
            seeds: std::array::from_fn(|i| seed[i].as_int53().unwrap() as u64),
            bias_seed: index("bias_seed"),
            ticks: index("duration_s") * hz,
            dt: 1. / hz as f64,
            stride: number("stride_hz"),
            speed: number("forward_m_s"),
            height: number("height_m"),
            heave: number("heave_m"),
            tilt: number("roll_pitch_deg").to_radians(),
            reach: number("half_length_m"),
            half_track: number("half_track_m"),
            pairs: std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    pairs[i].value.as_array().unwrap()[j].as_int53().unwrap() as usize
                })
            }),
            velocity_sd: number("joint_velocity_sd_m_s"),
            planted: number("planted_accel_x_m_s2"),
            slip_m: number("planted_slip_m"),
        }
    }

    pub fn kinematics(&self, t: f64) -> (Pose, Vector, Pose) {
        let f = TAU * self.stride;
        let (s, c) = sin_cos_det(f * t);
        let (roll, pitch) = (self.tilt * s, self.tilt * c);
        let (roll_dt, pitch_dt) = (self.tilt * f * c, -self.tilt * f * s);
        let attitude = rot([0., pitch, 0.]).compose(rot([roll, 0., 0.])).unwrap();
        let omega = [roll_dt, pitch_dt * roll.cos(), -pitch_dt * roll.sin()];
        let body = Pose {
            attitude,
            position: [
                self.speed * t,
                0.,
                self.height + self.heave * (2. * f * t).cos(),
            ],
            velocity: [self.speed, 0., -2. * f * self.heave * (2. * f * t).sin()],
        };
        let lever = self.model.imu_lever;
        let imu = Pose {
            attitude,
            position: add(body.position, apply(attitude, lever)),
            velocity: add(body.velocity, apply(attitude, cross(omega, lever))),
        };
        (imu, omega, body)
    }

    pub fn generate(&self, seed: u64, variant: Variant) -> Run {
        let mut model = self.model.clone();
        if matches!(variant, Variant::Frozen | Variant::Bias) {
            model.noise.gyro_walk = 0.;
            model.noise.accel_walk = 0.;
        }
        let n = model.noise;
        let mut bias = Bias::default();
        if variant == Variant::Bias {
            bias.accel[0] = self.planted;
        }
        let initial = self.kinematics(0.).0;
        let mut truth = vec![TruthSample {
            pose: initial,
            planted_bias: Some(bias),
        }];
        let mut packets = Vec::new();
        let stance = (0.5 / (self.stride * self.dt)).round() as u64;
        let ticks = if variant == Variant::Slip {
            4 * stance
        } else {
            self.ticks
        };
        for tick in 1..=ticks {
            let time = tick as f64 * self.dt;
            let previous = truth.last().unwrap().pose;
            let (pose, omega, _) = self.kinematics(time);
            // The interval mean of the analytic derivative at the actual
            // IMU includes centripetal and angular-acceleration lever terms.
            let delta = previous.attitude.inverse().compose(pose.attitude).unwrap();
            let angular = scale(vec(delta.log().angular), 1. / self.dt);
            let acceleration = scale(sub(pose.velocity, previous.velocity), 1. / self.dt);
            let force = apply(
                previous.attitude.inverse(),
                sub(acceleration, model.gravity),
            );
            let imu = ImuPacket {
                tick,
                period: Time::new(self.dt),
                gyro: add(
                    add(angular, bias.gyro),
                    normal(seed, tick, 0, (n.gyro / self.dt).sqrt()),
                ),
                specific_force: add(
                    add(force, bias.accel),
                    normal(seed, tick, 1, (n.accel / self.dt).sqrt()),
                ),
            };
            bias.gyro = add(
                bias.gyro,
                normal(seed, tick, 2, (n.gyro_walk * self.dt).sqrt()),
            );
            bias.accel = add(
                bias.accel,
                normal(seed, tick, 3, (n.accel_walk * self.dt).sqrt()),
            );
            let phase = (tick - 1) / stance;
            let pair = self.pairs[(phase % 2) as usize];
            let middle = self.speed * (phase as f64 + 0.5) * self.dt * stance as f64;
            let mut contacts = [None; 4];
            for id in pair {
                let mut point = [
                    middle + if id < 2 { self.reach } else { -self.reach },
                    if id % 2 == 0 {
                        self.half_track
                    } else {
                        -self.half_track
                    },
                    0.,
                ];
                let mut velocity = [0.; 3];
                if variant == Variant::Slip && phase == 1 && id == pair[0] {
                    let start = stance + 5;
                    if tick > start {
                        let progress = (tick - start) as f64 / (stance - 5) as f64;
                        point[0] += self.slip_m * progress;
                        velocity[0] = self.slip_m / (self.dt * (stance - 5) as f64);
                    }
                }
                let inverse = pose.attitude.inverse();
                let lever = apply(inverse, sub(point, pose.position));
                let derivative = sub(
                    apply(inverse, sub(velocity, pose.velocity)),
                    cross(omega, lever),
                );
                let channel = 4 + 2 * id as u64;
                contacts[id] = Some(FootKinematics {
                    lever: add(lever, normal(seed, tick, channel, n.lever.sqrt())),
                    velocity_body: add(
                        derivative,
                        normal(seed, tick, channel + 1, self.velocity_sd),
                    ),
                    covariance_body: None,
                });
            }
            packets.push((
                imu,
                ProprioPacket {
                    tick,
                    contacts,
                    wheels: None,
                },
            ));
            truth.push(TruthSample {
                pose,
                planted_bias: Some(bias),
            });
        }
        Run {
            model,
            seed,
            initial,
            truth,
            packets,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Nominal,
    Frozen,
    Bias,
    Slip,
}

pub struct Run {
    pub model: FilterManifest,
    pub seed: u64,
    pub initial: Pose,
    pub truth: Vec<TruthSample>,
    pub packets: Vec<(ImuPacket, ProprioPacket)>,
}

impl Run {
    pub fn invariant(&self) -> InvariantEkf {
        InvariantEkf::new(self.model.clone(), self.initial).unwrap()
    }
    pub fn comparator(&self) -> QuaternionEkf {
        QuaternionEkf::new(
            self.initial,
            self.model.initial_bias,
            self.model.gravity,
            self.model.noise,
            self.model.prior,
        )
        .unwrap()
    }
    pub fn manifest(&self) -> ScoringManifest {
        ScoringManifest::new(self.seed, self.packets.len() as u64)
    }
    pub fn score(&self) -> Score {
        score_stream(
            self.manifest(),
            &self.packets,
            &self.truth,
            &mut self.invariant(),
        )
        .unwrap()
    }
    pub fn paired(&self) -> PairedReport {
        paired_report(
            self.manifest(),
            &self.packets,
            &self.truth,
            &mut self.invariant(),
            &mut self.comparator(),
        )
        .unwrap()
    }
}

pub fn wheel_run(model: &FilterManifest, slip: bool) -> Run {
    let mut model = model.clone();
    model.imu_lever = [0.; 3];
    model.sensors = SensorModel::Wheels;
    model.sensor_card = "synthetic:wheel:two-laps:1m:0.5mps".into();
    let steps = 5_027_u64;
    let dt = 4. * TAU / steps as f64;
    let sample = |i: u64| {
        let angle = i as f64 * dt * 0.5;
        let (s, c) = sin_cos_det(angle);
        Pose {
            attitude: rot([0., 0., angle + 0.25 * TAU]),
            velocity: [-0.5 * s, 0.5 * c, 0.],
            position: [c, s, 0.],
        }
    };
    let initial = sample(0);
    let mut truth = vec![TruthSample {
        pose: initial,
        planted_bias: None,
    }];
    let mut packets = Vec::new();
    for tick in 1..=steps {
        let before = sample(tick - 1);
        let pose = sample(tick);
        let accel = scale(sub(pose.velocity, before.velocity), 1. / dt);
        let imu = ImuPacket {
            tick,
            period: Time::new(dt),
            gyro: [0., 0., 0.5],
            specific_force: apply(before.attitude.inverse(), sub(accel, model.gravity)),
        };
        let skidding = slip && (500..550).contains(&tick);
        let speed = if skidding { 0.3 } else { 0. };
        let wheels = Some(WheelOdometry {
            velocity_body: add([0.5 + speed, 0., 0.], normal(75, tick, 19, 0.005)),
            covariance_body: [[2.5e-5, 0., 0.], [0., 2.5e-5, 0.], [0., 0., 2.5e-5]],
            slip: Velocity::new(speed),
        });
        packets.push((
            imu,
            ProprioPacket {
                tick,
                contacts: [None; FEET],
                wheels,
            },
        ));
        truth.push(TruthSample {
            pose,
            planted_bias: None,
        });
    }
    Run {
        model,
        seed: 75,
        initial,
        truth,
        packets,
    }
}
