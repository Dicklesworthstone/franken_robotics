//! Any robot in one pose, as plain numbers for a check before simulation (RC2-13).
//! Links, joint axes and possible floor contacts are in the frame of the pose, z up, SI units.
//! Nothing here names a robot family, and nothing depends on a FrankenSim build.
use crate::model::{Drive, Joint, Point, Robot, Shape, add};

/// Shapes this close to the lowest point can touch the floor, as in the import's contact guess.
pub const FLOOR_BAND_M: f64 = 0.005;

/// How a link moves against its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// The base. It has six degrees of freedom and no drive.
    Free,
    Rigid,
    /// About `axis` (unit length) through `at`.
    Turn {
        axis: Point,
        at: Point,
    },
    /// Along `axis` (unit length).
    Slide {
        axis: Point,
    },
}

/// What drives a joint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effort {
    Passive,
    /// Largest torque (N m) or force (N) in either direction.
    Limit(f64),
    /// Largest torque or force backwards and forwards, both as sizes. One of them may be zero.
    Sides([f64; 2]),
    /// Driven, and the design states no limit. A check of strength is then undecided.
    NotStated,
}

impl Effort {
    /// A drive with these largest efforts backwards and forwards.
    pub fn up_to([back, forth]: [f64; 2]) -> Self {
        if back == forth {
            Self::Limit(back)
        } else {
            Self::Sides([back, forth])
        }
    }

    /// The largest efforts backwards and forwards, where the design states them.
    pub const fn most(self) -> Option<[f64; 2]> {
        match self {
            Self::Limit(most) => Some([most, most]),
            Self::Sides(most) => Some(most),
            Self::Passive | Self::NotStated => None,
        }
    }

    /// The same drive, seen along an axis that points the other way.
    pub const fn reversed(self) -> Self {
        match self {
            Self::Sides([back, forth]) => Self::Sides([forth, back]),
            same => same,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub name: String,
    /// Always an earlier link.
    pub parent: Option<usize>,
    pub mass_kg: f64,
    pub center: Point,
    /// About the centre of mass, along the axes of the pose, in the order xx yy zz xy xz yz.
    pub inertia: [f64; 6],
    pub motion: Motion,
    pub effort: Effort,
    /// Largest speed of the joint (rad/s or m/s), where the design states one.
    pub speed: Option<f64>,
    /// Dry friction of the joint (N m or N). It holds a joint at rest and brakes one that moves.
    pub friction: f64,
    /// Brakes a joint that moves, in proportion to its speed (N m s or N s/m).
    pub damping: f64,
    /// Inertia of the motor and the gear, as the joint feels it (kg m² or kg).
    pub rotor: f64,
    /// Whether the joint rests against its lower and its upper stop in this pose. A stop pushes it back only.
    pub stops: [bool; 2],
}

/// A point of a link that can press on the floor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Support {
    pub link: usize,
    pub at: Point,
    /// Unit length, out of the ground.
    pub normal: Point,
    /// Radius of a wheel that turns about its own axis here.
    pub wheel_radius_m: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mechanism {
    pub links: Vec<Link>,
    pub supports: Vec<Support>,
    /// Pairs of links that are in the same place, as the engine finds them in an imported file. A template has
    /// none: its document refuses to compile with them.
    pub overlaps: Vec<(usize, usize)>,
}

/// Rows of a rotation or a reflection.
pub type Turn = [Point; 3];

pub fn turned(t: &Turn, p: Point) -> Point {
    t.map(|row| row[0] * p[0] + row[1] * p[1] + row[2] * p[2])
}

impl Link {
    fn turned(&self, t: &Turn) -> Self {
        let [xx, yy, zz, xy, xz, yz] = self.inertia;
        let full = [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]];
        // T I T' by columns: first I T', whose columns are I times the rows of T.
        let half = t.map(|row| turned(&full, row));
        let at = |i: usize, j: usize| turned(t, half[j])[i];
        // An axis of rotation keeps its sense in a rotation and loses it in a reflection.
        let cross = [
            t[0][1] * t[1][2] - t[0][2] * t[1][1],
            t[0][2] * t[1][0] - t[0][0] * t[1][2],
            t[0][0] * t[1][1] - t[0][1] * t[1][0],
        ];
        let hand = (0..3).map(|i| cross[i] * t[2][i]).sum::<f64>().signum();
        Self {
            center: turned(t, self.center),
            inertia: [at(0, 0), at(1, 1), at(2, 2), at(0, 1), at(0, 2), at(1, 2)],
            motion: match self.motion {
                Motion::Turn { axis, at } => Motion::Turn {
                    axis: turned(t, axis).map(|x| x * hand),
                    at: turned(t, at),
                },
                Motion::Slide { axis } => Motion::Slide {
                    axis: turned(t, axis),
                },
                still => still,
            },
            ..self.clone()
        }
    }
}

impl Mechanism {
    /// The same robot turned or mirrored about the origin, its supports included.
    pub fn turned(&self, t: &Turn) -> Self {
        Self {
            links: self.links.iter().map(|l| l.turned(t)).collect(),
            supports: self
                .supports
                .iter()
                .map(|s| Support {
                    at: turned(t, s.at),
                    normal: turned(t, s.normal),
                    ..*s
                })
                .collect(),
            overlaps: self.overlaps.clone(),
        }
    }

    pub fn mass_kg(&self) -> f64 {
        self.links.iter().map(|l| l.mass_kg).sum()
    }

    pub fn center(&self) -> Point {
        let mut sum = [0.; 3];
        for l in &self.links {
            sum = add(sum, l.center.map(|x| x * l.mass_kg));
        }
        sum.map(|x| x / self.mass_kg())
    }

    /// Whether `link` is `joint` itself or hangs from it.
    pub fn carries(&self, joint: usize, link: usize) -> bool {
        let mut at = Some(link);
        while let Some(i) = at {
            if i == joint {
                return true;
            }
            at = self.links[i].parent;
        }
        false
    }
}

/// The points of a shape that touch first when it is set down on a floor.
fn lowest_points(shape: &Shape, center: Point) -> Vec<Point> {
    let [x, y, z] = center;
    match *shape {
        Shape::Ball { radius } => vec![[x, y, z - radius]],
        // Both rims: a wheel's width also keeps the robot from rolling over.
        Shape::Wheel { radius, width } => {
            [-0.5, 0.5].map(|s| [x, y + s * width, z - radius]).to_vec()
        }
        Shape::Capsule { half_axis, radius } => [-1., 1.]
            .map(|s| {
                let end = add(center, half_axis.map(|a| s * a));
                [end[0], end[1], end[2] - radius]
            })
            .to_vec(),
        Shape::Box {
            half: [a, b, c], ..
        } => [(-1., -1.), (-1., 1.), (1., -1.), (1., 1.)]
            .map(|(s, t)| [x + s * a, y + t * b, z - c])
            .to_vec(),
    }
}

impl Robot {
    /// The robot in its rest pose, where all link frames are aligned.
    pub fn mechanism(&self) -> Mechanism {
        let mut origins: Vec<Point> = Vec::with_capacity(self.bodies.len());
        let mut links = Vec::with_capacity(self.bodies.len());
        let mut touching = Vec::new();
        for (i, b) in self.bodies.iter().enumerate() {
            let origin = add(b.parent.map_or([0.; 3], |p| origins[p]), b.position);
            origins.push(origin);
            let (motion, effort, damping, rotor) = match &b.joint {
                Joint::Free => (Motion::Free, Effort::Passive, 0., 0.),
                Joint::Rigid => (Motion::Rigid, Effort::Passive, 0., 0.),
                Joint::Hinge {
                    axis,
                    drive,
                    damping,
                } => (
                    Motion::Turn {
                        axis: *axis,
                        at: origin,
                    },
                    match drive {
                        None => Effort::Passive,
                        Some(Drive::Velocity { max_torque }) => Effort::Limit(*max_torque),
                        Some(Drive::Position) => Effort::NotStated,
                    },
                    *damping,
                    drive.as_ref().map_or(0., Drive::rotor),
                ),
            };
            links.push(Link {
                name: b.name.clone(),
                parent: b.parent,
                mass_kg: b.mass(),
                center: add(origin, b.center()),
                inertia: b.inertia,
                motion,
                effort,
                speed: None,
                friction: 0.,
                damping,
                rotor,
                stops: [false; 2],
            });
            for part in &b.parts {
                let center = add(origin, part.center);
                let wheel = match (part.shape, motion) {
                    (Shape::Wheel { radius, .. }, Motion::Turn { .. }) => Some(radius),
                    _ => None,
                };
                for at in lowest_points(&part.shape, center) {
                    touching.push(Support {
                        link: i,
                        at,
                        normal: [0., 0., 1.],
                        wheel_radius_m: wheel,
                    });
                }
            }
        }
        let lowest = touching
            .iter()
            .map(|s| s.at[2])
            .fold(f64::INFINITY, f64::min);
        touching.retain(|s| s.at[2] <= lowest + FLOOR_BAND_M);
        Mechanism {
            links,
            supports: touching,
            overlaps: Vec::new(),
        }
    }
}
