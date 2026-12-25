//! Where a wheeled base ends up when its wheels turn at given speeds for a given time (`BD-033`,
//! `INT-FSIM-05`).
//!
//! Forward speed v and yaw rate ω, held for a time Δt, move the axle midpoint along an arc of angle
//! δ = ω·Δt. The displacement is the chord of that arc:
//!
//! ```text
//! Δp = v·Δt·sinc(δ/2)·(cos(θ + δ/2), sin(θ + δ/2)),   θ ← θ + δ,   sinc(x) = sin(x)/x, sinc(0) = 1
//! ```
//!
//! The formula has no branch on ω and subtracts no nearly equal sines, so it stays accurate for
//! nearly straight motion. [`Heading`] stores the direction as (cos θ, sin θ) with a count of whole
//! turns: a tiny δ is not lost when θ is large, as it is when both are added as plain angles.
//!
//! This is the project's own oracle for ideal rolling. It uses `frob_core::qty` and the
//! deterministic functions of `fs-math`, and shares no code with a simulator. `crates/frob-fsim`'s
//! `admission` test includes this file by path, because that crate may not depend on this one.

use std::f64::consts::{PI, TAU};

use frob_core::qty::{Angle, AngularVelocity, Length, Time, Velocity};
use fs_math::det;

/// Below this size of x, `sinc` uses 1 − x²/6. The dropped term x⁴/120 is at most 2⁻⁵²/120 there,
/// less than half a unit in the last place of the result.
pub const SINC_SERIES_LIMIT: f64 = 1.0 / 8192.0;

/// Largest accepted difference of each test family of `INT-FSIM-05`, in metres.
pub const TOLERANCE_M: f64 = 1e-12;

/// sin(x)/x, and 1 at x = 0.
#[must_use]
pub fn sinc(x: f64) -> f64 {
    if x.abs() <= SINC_SERIES_LIMIT {
        1.0 - x * x / 6.0
    } else {
        det::sin(x) / x
    }
}

/// A direction in the plane and the number of whole turns made to reach it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heading {
    cos: f64,
    sin: f64,
    turns: i64,
}

impl Heading {
    /// The heading at `angle`.
    #[must_use]
    pub fn new(angle: Angle) -> Self {
        let (sin, cos) = det::sin_cos(angle.value());
        let turns = whole_turns(angle.value() - det::atan2(sin, cos));
        Self { cos, sin, turns }
    }

    /// Cosine and sine of the heading.
    #[must_use]
    pub const fn direction(self) -> [f64; 2] {
        [self.cos, self.sin]
    }

    /// Whole turns; the remaining angle lies in [−π, π].
    #[must_use]
    pub const fn turns(self) -> i64 {
        self.turns
    }

    /// This heading turned by `delta`, which may be more than a turn.
    #[must_use]
    pub fn turned(self, delta: Angle) -> Self {
        let (sin_delta, cos_delta) = det::sin_cos(delta.value());
        let [cos, sin] = self.rotated(cos_delta, sin_delta);
        let gained = det::atan2(sin, cos) - det::atan2(self.sin, self.cos);
        Self {
            cos,
            sin,
            turns: self.turns + whole_turns(delta.value() - gained),
        }
    }

    /// Angle turned since `earlier`. It keeps small differences that [`Heading::angle`] would round.
    #[must_use]
    pub fn since(self, earlier: Self) -> Angle {
        let part = det::atan2(
            self.sin * earlier.cos - self.cos * earlier.sin,
            self.cos * earlier.cos + self.sin * earlier.sin,
        );
        let gained = det::atan2(self.sin, self.cos) - det::atan2(earlier.sin, earlier.cos);
        let turns = self.turns - earlier.turns + whole_turns(gained - part);
        Angle::new(turns as f64 * TAU + part)
    }

    /// The heading as one angle, rounded to a double.
    #[must_use]
    pub fn angle(self) -> Angle {
        Angle::new(self.turns as f64 * TAU + det::atan2(self.sin, self.cos))
    }

    fn rotated(self, cos: f64, sin: f64) -> [f64; 2] {
        [
            self.cos * cos - self.sin * sin,
            self.sin * cos + self.cos * sin,
        ]
    }
}

/// Nearest whole number of turns in an angle that is close to a multiple of 2π.
fn whole_turns(angle: f64) -> i64 {
    (angle / TAU).round() as i64
}

/// Position of the axle midpoint and heading of the base.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub x: Length,
    pub y: Length,
    pub heading: Heading,
}

impl Pose {
    /// The origin, facing `angle`.
    #[must_use]
    pub fn at_origin(angle: Angle) -> Self {
        Self {
            x: Length::new(0.0),
            y: Length::new(0.0),
            heading: Heading::new(angle),
        }
    }

    /// Position in metres.
    #[must_use]
    pub const fn position(self) -> [f64; 2] {
        [self.x.value(), self.y.value()]
    }
}

/// Forward speed and yaw rate of a differential drive from its wheel speeds and track.
#[must_use]
pub fn twist_of_wheels(
    left: Velocity,
    right: Velocity,
    track: Length,
) -> (Velocity, AngularVelocity) {
    (
        (left + right) * 0.5,
        AngularVelocity::new((right - left).value() / track.value()),
    )
}

/// Move `pose` for one step `dt` at constant forward speed and yaw rate. Input that is not finite
/// gives a result that is not finite.
#[must_use]
pub fn chord_step(pose: Pose, speed: Velocity, yaw_rate: AngularVelocity, dt: Time) -> Pose {
    let delta = yaw_rate.value() * dt.value();
    let half = 0.5 * delta;
    let (sin_half, cos_half) = det::sin_cos(half);
    let [along_x, along_y] = pose.heading.rotated(cos_half, sin_half);
    let length = speed * dt * sinc(half);
    Pose {
        x: pose.x + length * along_x,
        y: pose.y + length * along_y,
        heading: pose.heading.turned(Angle::new(delta)),
    }
}

/// Move `pose` for the whole `duration` in one step.
#[must_use]
pub fn chord(pose: Pose, speed: Velocity, yaw_rate: AngularVelocity, duration: Time) -> Pose {
    chord_step(pose, speed, yaw_rate, duration)
}

/// One run of `INT-FSIM-05`: a base at the origin whose wheels keep their speeds for `steps` steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Run {
    pub name: &'static str,
    pub heading: Angle,
    pub left: Velocity,
    pub right: Velocity,
    pub track: Length,
    pub dt: Time,
    pub steps: u32,
}

impl Run {
    const fn new(name: &'static str, heading: f64, wheels: [f64; 2], dt: f64, steps: u32) -> Self {
        Self {
            name,
            heading: Angle::new(heading),
            left: Velocity::new(wheels[0]),
            right: Velocity::new(wheels[1]),
            track: Length::new(0.5),
            dt: Time::new(dt),
            steps,
        }
    }

    /// Final pose by the chord formula, one step at a time.
    #[must_use]
    pub fn stepped(&self) -> Pose {
        let (speed, yaw_rate) = twist_of_wheels(self.left, self.right, self.track);
        (0..self.steps).fold(Pose::at_origin(self.heading), |pose, _| {
            chord_step(pose, speed, yaw_rate, self.dt)
        })
    }

    /// Final pose by the chord formula in a single step.
    #[must_use]
    pub fn one_shot(&self) -> Pose {
        let (speed, yaw_rate) = twist_of_wheels(self.left, self.right, self.track);
        let duration = self.dt * f64::from(self.steps);
        chord(Pose::at_origin(self.heading), speed, yaw_rate, duration)
    }
}

const STEP: f64 = 1.0 / 400.0;
const NEARLY_STRAIGHT: [f64; 2] = [1.0, 1.0 + 6.0e-13];

/// Exact straight travel: one metre at four headings.
pub const STRAIGHT: [Run; 4] = [
    Run::new("heading 0", 0.0, [1.0, 1.0], STEP, 400),
    Run::new("heading pi/2", PI / 2.0, [1.0, 1.0], STEP, 400),
    Run::new("heading 32", 32.0, [1.0, 1.0], STEP, 400),
    Run::new("heading 1e6", 1.0e6, [1.0, 1.0], STEP, 400),
];

/// Nearly zero curvature: ω·Δt is below half the spacing of doubles at 32 rad (`KA-775`, `CX-352`).
pub const NEAR_STRAIGHT: Run = Run::new("near-straight", 32.0, NEARLY_STRAIGHT, STEP, 400);

/// [`NEAR_STRAIGHT`] with five whole turns taken off its heading.
pub const NEAR_STRAIGHT_WRAPPED: Run = Run::new(
    "near-straight, wrapped",
    32.0 - 10.0 * PI,
    NEARLY_STRAIGHT,
    STEP,
    400,
);

/// 1 m/s and 0.5 rad/s for two seconds.
pub const ARC: Run = Run::new("800-step arc", 0.0, [0.875, 1.125], STEP, 800);

/// Unit speed through half a turn in one second (`KA-776`). A step of 0.25 s is the longest that
/// `fs-mbd` accepts.
pub const HALF_TURN: Run = Run::new("half turn", 0.0, [1.0 - PI / 4.0, 1.0 + PI / 4.0], 0.25, 4);

/// The member of one family with the largest difference.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Family {
    pub name: &'static str,
    /// Where the drive under test ended, in metres.
    pub got: [f64; 2],
    /// Where it should have ended, in metres.
    pub want: [f64; 2],
    /// Distance between the two in metres.
    pub worst_m: f64,
}

impl Family {
    /// Whether the family is inside [`TOLERANCE_M`]. A difference that is not a number is not.
    #[must_use]
    pub fn agrees(&self) -> bool {
        self.worst_m <= TOLERANCE_M
    }
}

/// Run the four families of `INT-FSIM-05` through `drive`, which returns the final position in
/// metres of a [`Run`].
pub fn compare_families(mut drive: impl FnMut(&Run) -> [f64; 2]) -> [Family; 4] {
    let straight = STRAIGHT.map(|run| (drive(&run), Heading::new(run.heading).direction()));
    let unwrapped = drive(&NEAR_STRAIGHT);
    let wrapped = drive(&NEAR_STRAIGHT_WRAPPED);
    let stepped = [
        (drive(&ARC), ARC.one_shot().position()),
        (drive(&HALF_TURN), [0.0, std::f64::consts::FRAC_2_PI]),
    ];
    [
        worst("straight", &straight),
        worst(
            "near-straight",
            &[(unwrapped, NEAR_STRAIGHT.stepped().position())],
        ),
        worst("wrapped", &[(wrapped, unwrapped)]),
        worst("incremental", &stepped),
    ]
}

/// The pair of positions that lie furthest apart. A position that is not a number is furthest, so a
/// broken run cannot pass.
fn worst(name: &'static str, pairs: &[([f64; 2], [f64; 2])]) -> Family {
    let mut family = Family {
        name,
        got: [0.0; 2],
        want: [0.0; 2],
        worst_m: -1.0,
    };
    for &(got, want) in pairs {
        let off = distance(got, want);
        if off.is_nan() || off > family.worst_m {
            family = Family {
                name,
                got,
                want,
                worst_m: off,
            };
        }
        if off.is_nan() {
            break;
        }
    }
    family
}

/// Distance between two points in metres.
#[must_use]
pub fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    det::hypot(a[0] - b[0], a[1] - b[1])
}
