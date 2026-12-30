//! Where a robot should be at a given time: a path in the floor, and a speed along it that starts and ends gently.
use super::{Target, wrapped};
use std::f64::consts::{PI, TAU};

/// A path in the floor.
#[derive(Debug, Clone, PartialEq)]
pub enum Path {
    /// Straight ahead from a point.
    Line { from: [f64; 2], heading: f64 },
    /// Two circles that touch in the starting point, left one first. Its tangent there is `heading`.
    Eight {
        from: [f64; 2],
        heading: f64,
        radius_m: f64,
    },
    /// Straight pieces; at each corner the robot turns on the spot.
    Corners(Vec<[f64; 2]>),
}

/// A path, run through at `speed` with ramps of `acceleration`.
#[derive(Debug, Clone, PartialEq)]
pub struct Course {
    pub path: Path,
    pub length_m: f64,
    pub speed: f64,
    pub acceleration: f64,
    /// Turn rate at corners.
    pub turn_rate: f64,
    /// Time before anything moves.
    pub wait_s: f64,
}

/// Distance and speed after time `t` on a stretch from standstill to standstill.
fn ramp(length: f64, speed: f64, acceleration: f64, t: f64) -> (f64, f64) {
    if length <= 0. || t <= 0. {
        return (0., 0.);
    }
    let speed = speed.min((length * acceleration).sqrt());
    let (rise, total) = (speed / acceleration, length / speed + speed / acceleration);
    if t < rise {
        (acceleration * t * t / 2., acceleration * t)
    } else if t < total - rise {
        (speed * (t - rise / 2.), speed)
    } else if t < total {
        let left = total - t;
        (
            length - acceleration * left * left / 2.,
            acceleration * left,
        )
    } else {
        (length, 0.)
    }
}

/// Duration of such a stretch.
fn duration(length: f64, speed: f64, acceleration: f64) -> f64 {
    if length <= 0. {
        return 0.;
    }
    let speed = speed.min((length * acceleration).sqrt());
    length / speed + speed / acceleration
}

impl Path {
    /// Length of one figure of eight.
    pub fn eight_length(radius_m: f64) -> f64 {
        2. * TAU * radius_m
    }
}

impl Course {
    /// Time from the start to the final standstill.
    pub fn duration_s(&self) -> f64 {
        self.wait_s
            + match &self.path {
                Path::Corners(points) => legs(points)
                    .map(|(length, turn, ..)| {
                        self.turning(turn).1 + duration(length, self.speed, self.acceleration)
                    })
                    .sum(),
                _ => duration(self.length_m, self.speed, self.acceleration),
            }
    }

    /// Turn rate and time for a turn on the spot.
    fn turning(&self, angle: f64) -> (f64, f64) {
        (
            angle.signum() * self.turn_rate,
            angle.abs() / self.turn_rate,
        )
    }

    pub fn at(&self, time_s: f64) -> Target {
        let mut t = (time_s - self.wait_s).max(0.);
        match &self.path {
            Path::Line { from, heading } => {
                let (s, speed) = ramp(self.length_m, self.speed, self.acceleration, t);
                let (y, x) = heading.sin_cos();
                Target {
                    at: [from[0] + s * x, from[1] + s * y],
                    heading: *heading,
                    speed,
                    turn_rate: 0.,
                }
            }
            Path::Eight {
                from,
                heading,
                radius_m,
            } => {
                let (s, speed) = ramp(self.length_m, self.speed, self.acceleration, t);
                let round = TAU * radius_m;
                let laps = (s / round).floor();
                let left = laps.rem_euclid(2.) < 1.;
                let turned = (s - laps * round) / radius_m;
                let hand = if left { 1. } else { -1. };
                let angle = heading + hand * turned;
                let center = heading + hand * PI / 2.;
                let at = |k: usize| {
                    let part = |a: f64| if k == 0 { a.cos() } else { a.sin() };
                    from[k] + radius_m * (part(center) - part(center + hand * turned))
                };
                Target {
                    at: [at(0), at(1)],
                    heading: wrapped(angle),
                    speed,
                    turn_rate: if speed > 0. {
                        hand * speed / radius_m
                    } else {
                        0.
                    },
                }
            }
            Path::Corners(points) => {
                let mut last = Target {
                    at: points.first().copied().unwrap_or_default(),
                    ..Target::default()
                };
                for (length, turn, from, before) in legs(points) {
                    let (rate, lasts) = self.turning(turn);
                    if t < lasts {
                        return Target {
                            at: from,
                            heading: wrapped(before + rate * t),
                            speed: 0.,
                            turn_rate: rate,
                        };
                    }
                    t -= lasts;
                    let heading = before + turn;
                    let (s, speed) = ramp(length, self.speed, self.acceleration, t);
                    let (y, x) = heading.sin_cos();
                    last = Target {
                        at: [from[0] + s * x, from[1] + s * y],
                        heading: wrapped(heading),
                        speed,
                        turn_rate: 0.,
                    };
                    let whole = duration(length, self.speed, self.acceleration);
                    if t < whole {
                        return last;
                    }
                    t -= whole;
                }
                last
            }
        }
    }
}

/// Length, turn before it, starting point and heading before that turn, for each straight piece.
fn legs(points: &[[f64; 2]]) -> impl Iterator<Item = (f64, f64, [f64; 2], f64)> + '_ {
    let heading = |a: [f64; 2], b: [f64; 2]| (b[1] - a[1]).atan2(b[0] - a[0]);
    points.windows(2).enumerate().map(move |(i, w)| {
        let now = heading(w[0], w[1]);
        let before = if i == 0 {
            now
        } else {
            heading(points[i - 1], w[0])
        };
        let length = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        (length, wrapped(now - before), w[0], before)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Position, heading, speed and turn rate of a course belong together at every instant.
    fn consistent(course: &Course) {
        let (h, end) = (1e-5, course.duration_s());
        for k in 1..400 {
            let t = end * f64::from(k) / 400. + 1.3e-4;
            let (a, now, b) = (course.at(t - h), course.at(t), course.at(t + h));
            let moved = [
                (b.at[0] - a.at[0]) / (2. * h),
                (b.at[1] - a.at[1]) / (2. * h),
            ];
            let speed = [now.speed * now.heading.cos(), now.speed * now.heading.sin()];
            assert!(
                (moved[0] - speed[0]).hypot(moved[1] - speed[1]) < 1e-4,
                "{t}: {moved:?} {speed:?}"
            );
            let turned = wrapped(b.heading - a.heading) / (2. * h);
            assert!(
                (turned - now.turn_rate).abs() < 1e-4,
                "{t}: {turned} {}",
                now.turn_rate
            );
        }
        assert_eq!(course.at(end + 1.).speed, 0.);
    }

    fn course(path: Path, length_m: f64) -> Course {
        Course {
            path,
            length_m,
            speed: 0.4,
            acceleration: 0.3,
            turn_rate: 0.8,
            wait_s: 0.5,
        }
    }

    #[test]
    fn a_course_moves_as_it_says() {
        consistent(&course(
            Path::Line {
                from: [1., 2.],
                heading: 0.7,
            },
            3.,
        ));
        let eight = course(
            Path::Eight {
                from: [0.2, 0.1],
                heading: -0.4,
                radius_m: 0.5,
            },
            Path::eight_length(0.5),
        );
        consistent(&eight);
        let end = eight.at(eight.duration_s() + 1.);
        assert!((end.at[0] - 0.2).hypot(end.at[1] - 0.1) < 1e-9);
        let corners = course(
            Path::Corners(vec![[0., 0.], [1., 0.], [1., 2.], [0., 1.]]),
            0.,
        );
        let end = corners.at(corners.duration_s() + 1.);
        assert!(end.at[0].hypot(end.at[1] - 1.) < 1e-12);
        assert!((wrapped(end.heading - (-0.75 * PI))).abs() < 1e-12);
    }

    #[test]
    fn a_short_stretch_never_reaches_its_speed() {
        let short = course(
            Path::Line {
                from: [0.; 2],
                heading: 0.,
            },
            0.1,
        );
        consistent(&short);
        let top = (0..1000)
            .map(|k| short.at(f64::from(k) * 0.002).speed)
            .fold(0., f64::max);
        assert!((top - (0.1_f64 * 0.3).sqrt()).abs() < 1e-3, "{top}");
    }
}
