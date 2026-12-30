//! The floor as stretches along x, what lies on it, and the solid bodies that make it up.

use super::rough::{CELL, Field, cosine};

/// How far the floor goes on behind the start, beyond the end and to both sides.
const BEYOND: i64 = 5_000_000;
/// Ground this far below the lowest point catches what leaves the floor, where the floor is not that ground itself.
const DROP_M: f64 = 0.3;
/// Of the slab under a slope.
const SLAB_M: f64 = 0.1;
/// How far a block reaches into the floor.
const SUNK_M: f64 = 0.01;

pub fn metres(micrometres: i64) -> f64 {
    micrometres as f64 / 1e6
}

/// A solid body, in metres.
#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    /// Everything below this height.
    Below(f64),
    Box {
        centre: [f64; 3],
        /// Unit quaternion, scalar first.
        turn: [f64; 4],
        half: [f64; 3],
    },
    /// Everything within `radius` of the straight line between two points.
    Rod { ends: [[f64; 3]; 2], radius: f64 },
    /// Heights over `centre` on an even grid, row after row; a row runs along x. Solid from `depth` below `centre`.
    Grid {
        centre: [f64; 3],
        half: [f64; 2],
        columns: usize,
        heights: Vec<f64>,
        depth: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Solid {
    pub geometry: Geometry,
    /// Coulomb friction.
    pub friction: f64,
}

/// A stretch of floor between two x. Its heights at both ends differ on a slope.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    from: i64,
    to: i64,
    start: i64,
    end: i64,
    friction: i64,
    /// Radius of the edge where it meets the stretch before it.
    edge: i64,
    field: Option<Field>,
}

impl Piece {
    fn rise(&self) -> i64 {
        self.end - self.start
    }
}

/// A block with rounded edges that stands on the floor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// The middle of its base.
    pub x: i64,
    pub y: i64,
    /// Half its length and width.
    pub half: [i64; 2],
    pub height: i64,
    /// About the vertical, in millionths of a degree.
    pub turn: i64,
    pub edge: i64,
}

/// Lengths in micrometres, friction in millionths. Steps join level stretches only, slopes join level ones without a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Floor {
    x: i64,
    height: i64,
    width: i64,
    friction: i64,
    /// For the next stretch.
    edge: i64,
    pieces: Vec<Piece>,
    /// Each with the height of the floor under it.
    blocks: Vec<(i64, Block)>,
}

/// How a level stretch ends: what the rounding of its edge takes from its length, and the radius if there is an upright
/// face below that edge.
#[derive(Clone, Copy, Default)]
struct End {
    cut: f64,
    face: Option<f64>,
}

impl Floor {
    /// The start of the robot is at x = 0, `approach` before the end of this first stretch.
    pub fn new(approach: i64, width: i64, friction: i64) -> Self {
        let mut floor = Self {
            x: -BEYOND,
            height: 0,
            width,
            friction,
            edge: 0,
            pieces: Vec::new(),
            blocks: Vec::new(),
        };
        floor.level(BEYOND + approach);
        floor
    }

    /// Where the next stretch begins.
    pub const fn x(&self) -> i64 {
        self.x
    }

    /// Of the part that carries blocks or a rough field. The floor itself is wider.
    pub const fn width(&self) -> i64 {
        self.width
    }

    fn push(&mut self, length: i64, rise: i64, friction: i64, field: Option<Field>) {
        let from = self.x;
        let start = self.height;
        self.x += length;
        self.height += rise;
        self.pieces.push(Piece {
            from,
            to: self.x,
            start,
            end: self.height,
            friction,
            edge: std::mem::take(&mut self.edge),
            field,
        });
    }

    pub fn level(&mut self, length: i64) {
        self.patch(length, self.friction);
    }

    /// A level stretch with its own friction.
    pub fn patch(&mut self, length: i64, friction: i64) {
        if let Some(last) = self.pieces.last_mut()
            && last.rise() == 0
            && last.end == self.height
            && last.friction == friction
            && last.field.is_none()
        {
            // One body without a joint that a wheel could feel.
            self.x += length;
            last.to = self.x;
        } else if length > 0 {
            self.push(length, 0, friction, None);
        }
    }

    /// An upright face, up or down.
    pub const fn step(&mut self, by: i64, edge: i64) {
        self.height += by;
        self.edge = edge;
    }

    pub fn slope(&mut self, length: i64, rise: i64, edge: i64) {
        self.edge = edge;
        self.push(length, rise, self.friction, None);
        self.edge = edge;
    }

    pub fn field(&mut self, length: i64, field: Field) {
        let covered = (field.columns as i64 - 1) * CELL;
        self.push(covered, 0, self.friction, Some(field));
        self.level(length - covered);
    }

    /// On the level floor at the present height. The caller lays the stretch that carries it.
    pub fn block(&mut self, block: Block) {
        self.blocks.push((self.height, block));
    }

    /// The number of blocks, and of points of rough fields.
    pub fn size(&self) -> (usize, usize) {
        let fields = self.pieces.iter().filter_map(|p| p.field.as_ref());
        (self.blocks.len(), fields.map(|f| f.heights.len()).sum())
    }

    /// The floor goes on level for `runout`, and then as far as on the other sides.
    pub fn finish(&mut self, runout: i64) {
        self.level(runout + BEYOND);
        for i in 0..self.pieces.len() {
            if i == 0 || !self.convex(i) {
                self.pieces[i].edge = 0;
            }
        }
    }

    /// Whether the floor bends down where stretch `i` begins, or steps up or down there.
    fn convex(&self, i: usize) -> bool {
        let (before, after) = (&self.pieces[i - 1], &self.pieces[i]);
        before.end != after.start || before.rise() > 0 || after.rise() < 0
    }

    /// The smallest and the greatest radius of an edge that a robot can meet.
    pub fn edges(&self) -> Option<[i64; 2]> {
        let joints = (1..self.pieces.len())
            .filter(|&i| self.convex(i))
            .map(|i| self.pieces[i].edge);
        let radii = joints.chain(self.blocks.iter().map(|(_, b)| b.edge));
        radii.fold(None, |found, r| {
            let [least, most] = found.unwrap_or([r, r]);
            Some([least.min(r), most.max(r)])
        })
    }

    /// Where the first stretch ends and where the last one begins, without the rounding of an edge that they have there.
    pub fn free(&self) -> [i64; 2] {
        let last = self.pieces.len() - 1;
        let mut free = [self.pieces[0].to, self.pieces[last].from];
        if last > 0 {
            if self.pieces[1].start < self.pieces[0].end {
                free[0] -= self.pieces[1].edge;
            }
            if self.pieces[last - 1].end < self.pieces[last].start {
                free[1] += self.pieces[last].edge;
            }
        }
        free
    }

    /// Everything that decides the world, as whole numbers.
    pub fn bytes(&self) -> Vec<u8> {
        let mut list = vec![self.friction, self.pieces.len() as i64];
        for p in &self.pieces {
            list.extend([p.from, p.to, p.start, p.end, p.friction, p.edge]);
            if let Some(f) = &p.field {
                list.extend([self.width, f.columns as i64, f.rows as i64]);
                list.extend(&f.heights);
            }
        }
        list.push(self.blocks.len() as i64);
        for (floor, b) in &self.blocks {
            list.extend([*floor, b.x, b.y, b.half[0], b.half[1]]);
            list.extend([b.height, b.turn, b.edge]);
        }
        list.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    pub fn steps(&self) -> Option<Vec<(f64, f64)>> {
        let level = |p: &Piece| p.rise() == 0 && p.field.is_none();
        if !self.blocks.is_empty() || !self.pieces.iter().all(level) {
            return None;
        }
        let changes = self.pieces.windows(2).filter(|w| w[0].end != w[1].start);
        Some(
            changes
                .map(|w| (metres(w[1].from), metres(w[1].start)))
                .collect(),
        )
    }

    /// The two ends of the first slope from `x` on that goes up, each as its place along x and its height.
    pub fn rise_from(&self, x: i64) -> Option<[[f64; 2]; 2]> {
        let up = |p: &&Piece| p.from >= x && p.rise() > 0 && p.field.is_none();
        let p = self.pieces.iter().find(up)?;
        Some([[p.from, p.start], [p.to, p.end]].map(|end| end.map(metres)))
    }

    pub fn solids(&self) -> Vec<Solid> {
        let lowest = |p: &Piece| {
            let field = p.field.iter().flat_map(|f| &f.heights).min();
            p.start.min(p.end) + field.copied().unwrap_or(0)
        };
        let bottom = self.pieces.iter().map(lowest).min().unwrap_or(0);
        // The lowest level stretches are the ground itself, if nothing there differs from it.
        let plain = |p: &Piece| {
            (p.start, p.end, p.friction) == (bottom, bottom, self.friction) && p.field.is_none()
        };
        let at_bottom = |p: &&Piece| p.rise() == 0 && lowest(p) == bottom;
        let shared =
            self.pieces.iter().any(plain) && self.pieces.iter().filter(at_bottom).all(plain);
        let ground = metres(bottom) - if shared { 0. } else { DROP_M };

        let mut out = Solids {
            list: Vec::new(),
            friction: metres(self.friction),
        };
        out.push(Geometry::Below(ground));
        for (i, p) in self.pieces.iter().enumerate() {
            out.friction = metres(p.friction);
            if p.rise() != 0 {
                // A falling slope begins with an edge, and a rising one ends with it.
                out.slab(p, self.radius(if p.rise() < 0 { i } else { i + 1 }));
            } else if !(shared && plain(p)) {
                out.level(p, self.end(i, false), self.end(i, true), ground);
            }
        }
        out.friction = metres(self.friction);
        for i in 1..self.pieces.len() {
            out.edge(&self.pieces[i - 1], &self.pieces[i], self.radius(i));
        }
        for (floor, b) in &self.blocks {
            out.block(*floor, b);
        }
        out.list
    }

    /// Of the edge where stretch `i` begins; 0 without an edge.
    fn radius(&self, i: usize) -> f64 {
        let first = || (1..self.pieces.len()).find(|&i| self.convex(i));
        if frob_core::planted!(crate::planted::CATALOG, "nc-2896") && first() == Some(i) {
            return 0.;
        }
        self.pieces.get(i).map_or(0., |p| metres(p.edge))
    }

    /// How level stretch `i` begins, or how it ends.
    fn end(&self, i: usize, far: bool) -> End {
        let p = &self.pieces[i];
        let (other, joint) = if far {
            (i + 1, i + 1)
        } else {
            (i.wrapping_sub(1), i)
        };
        let Some(other) = self.pieces.get(other) else {
            return End::default();
        };
        let radius = self.radius(joint);
        let (its_height, falls) = if far {
            (other.start, other.rise() < 0)
        } else {
            (other.end, other.rise() > 0)
        };
        if its_height < p.start {
            End {
                cut: radius,
                face: Some(radius),
            }
        } else if its_height == p.start && falls {
            End {
                cut: radius * half_tangent(other),
                face: None,
            }
        } else {
            End::default()
        }
    }
}

/// Unit vector along a slope.
fn direction(p: &Piece) -> (f64, f64) {
    let (dx, dz) = (metres(p.to - p.from), metres(p.rise()));
    let length = (dx * dx + dz * dz).sqrt();
    (dx / length, dz / length)
}

/// The tangent of half the angle of a slope.
fn half_tangent(p: &Piece) -> f64 {
    let (c, s) = direction(p);
    s.abs() / (1. + c)
}

struct Solids {
    list: Vec<Solid>,
    friction: f64,
}

impl Solids {
    fn push(&mut self, geometry: Geometry) {
        self.list.push(Solid {
            geometry,
            friction: self.friction,
        });
    }

    /// An upright box between two x, two y and two z.
    fn upright(&mut self, x: [f64; 2], y: [f64; 2], z: [f64; 2]) {
        let sides = [x, y, z];
        self.push(Geometry::Box {
            centre: sides.map(|[low, high]| (low + high) / 2.),
            turn: [1., 0., 0., 0.],
            half: sides.map(|[low, high]| (high - low) / 2.),
        });
    }

    fn level(&mut self, p: &Piece, near: End, far: End, ground: f64) {
        let (from, to, top) = (metres(p.from), metres(p.to), metres(p.start));
        let side = metres(BEYOND);
        if let Some(f) = &p.field {
            let half = metres((f.rows as i64 - 1) * CELL / 2);
            self.upright([from, to], [half, side], [ground, top]);
            self.upright([from, to], [-side, -half], [ground, top]);
            self.push(Geometry::Grid {
                centre: [(from + to) / 2., 0., top],
                half: [(to - from) / 2., half],
                columns: f.columns,
                heights: f.heights.iter().map(|&z| metres(z)).collect(),
                depth: top - ground,
            });
            return;
        }
        let y = [-side, side];
        // One body up to the top between the rounded edges, unless they meet, and one under each of them.
        let level = [from + near.cut, to - far.cut];
        if level[1] - level[0] > 1e-9 {
            self.upright(level, y, [ground, top]);
        }
        match (near.face, far.face) {
            (Some(a), Some(b)) if a == b => self.upright([from, to], y, [ground, top - a]),
            (a, b) => {
                if let Some(a) = a {
                    self.upright([from, to - far.cut], y, [ground, top - a]);
                }
                if let Some(b) = b {
                    self.upright([from + near.cut, to], y, [ground, top - b]);
                }
            }
        }
    }

    /// `radius` is that of the edge at its upper end.
    fn slab(&mut self, p: &Piece, radius: f64) {
        let (c, s) = direction(p);
        let cut = radius * half_tangent(p);
        let (dx, dz) = (metres(p.to - p.from), metres(p.rise()));
        let length = (dx * dx + dz * dz).sqrt();
        let middle = (length + if s < 0. { cut } else { -cut }) / 2.;
        let half = SLAB_M / 2.;
        let cos = f64::midpoint(1., c).sqrt();
        self.push(Geometry::Box {
            centre: [
                metres(p.from) + middle * c + half * s,
                0.,
                metres(p.start) + middle * s - half * c,
            ],
            turn: [cos, 0., -s / (2. * cos), 0.],
            half: [(length - cut) / 2., metres(BEYOND), half],
        });
    }

    /// The rounding of the edge between two stretches, if there is one.
    fn edge(&mut self, before: &Piece, after: &Piece, radius: f64) {
        if radius == 0. {
            return;
        }
        let x = metres(after.from);
        let (x, z) = if after.start > before.end {
            (x + radius, metres(after.start) - radius)
        } else if after.start < before.end {
            (x - radius, metres(before.end) - radius)
        } else {
            // Between a slope and the level: its middle is straight below the end of the level part.
            let slope = if after.rise() < 0 { after } else { before };
            let cut = radius * half_tangent(slope);
            let x = if after.rise() < 0 { x - cut } else { x + cut };
            (x, metres(after.start) - radius)
        };
        let side = metres(BEYOND);
        self.push(Geometry::Rod {
            ends: [[x, -side, z], [x, side, z]],
            radius,
        });
    }

    /// Three boxes, and rods along the edges: a box whose edges a ball of that radius has rolled over.
    fn block(&mut self, floor: i64, b: &Block) {
        let (x, y, radius) = (metres(b.x), metres(b.y), metres(b.edge));
        let [a, w] = b.half.map(metres);
        let (low, top) = (metres(floor) - SUNK_M, metres(floor + b.height));
        let turns = metres(b.turn) / 360.;
        let [(c, s), (half_c, half_s)] = [turns, turns / 2.].map(|t| (cosine(t), cosine(t - 0.25)));
        let turn = [half_c, 0., 0., half_s];
        for (a, w, top) in [
            (a - radius, w - radius, top),
            (a, w - radius, top - radius),
            (a - radius, w, top - radius),
        ] {
            self.push(Geometry::Box {
                centre: [x, y, f64::midpoint(low, top)],
                turn,
                half: [a, w, (top - low) / 2.],
            });
        }
        if radius == 0. {
            return;
        }
        let corner = |i: usize, z: f64| {
            let (u, v) = [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)][i % 4];
            let (u, v) = (u * (a - radius), v * (w - radius));
            [x + c * u - s * v, y + s * u + c * v, z]
        };
        for i in 0..4 {
            let above = corner(i, top - radius);
            for other in [corner(i, low), corner(i + 1, top - radius)] {
                self.push(Geometry::Rod {
                    ends: [above, other],
                    radius,
                });
            }
        }
    }
}
