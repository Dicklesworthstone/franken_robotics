//! C-10 subject boundary. The clock network and the physical body have
//! distinct actions. A phase relation alone says nothing about stability.

use frob_core::proof::Ratio;
use frob_gait::floquet::{self, FloquetVerdict};
use frob_gait::impact;
use std::collections::{BTreeSet, VecDeque};

pub type Mask = u16;
pub type Pair = (Mask, Mask);
pub type Matrix = [[Ratio; 2]; 2];

/// Elements are indexed by the power of the rotation, then by the
/// order-two factor. In D_n that factor reverses the rotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Body,
    Klein,
    Clock,
    D3,
    D6,
}

impl Group {
    pub fn order(self) -> u8 {
        match self {
            Self::Body => 2,
            Self::Klein => 4,
            Self::Clock => 8,
            Self::D3 => 6,
            Self::D6 => 12,
        }
    }

    pub fn all(self) -> Mask {
        (1 << self.order()) - 1
    }

    pub fn mul(self, a: u8, b: u8) -> u8 {
        let n = self.order() / 2;
        let reverse = matches!(self, Self::D3 | Self::D6) && a >= n;
        let delta = if reverse { n - b % n } else { b % n };
        (a % n + delta) % n + n * ((a / n) ^ (b / n))
    }

    fn close(self, mut set: Mask) -> Mask {
        set |= 1;
        loop {
            let before = set;
            for a in members(before) {
                for b in members(before) {
                    set |= 1 << self.mul(a, b);
                }
            }
            if set == before {
                return set;
            }
        }
    }

    fn normal(self, h: Mask, k: Mask) -> bool {
        members(h).all(|a| {
            let inv = members(h)
                .find(|&b| self.mul(a, b) == 0)
                .expect("inverse in H");
            members(k).all(|x| k & (1 << self.mul(self.mul(a, x), inv)) != 0)
        })
    }

    fn abelian_quotient(self, h: Mask, k: Mask) -> bool {
        members(h).all(|a| {
            members(h).all(|b| members(k).any(|x| self.mul(a, b) == self.mul(self.mul(b, a), x)))
        })
    }
}

pub fn members(set: Mask) -> impl Iterator<Item = u8> {
    (0..12).filter(move |&i| set & (1 << i) != 0)
}

#[derive(Debug)]
pub struct Atlas {
    pub subgroups: BTreeSet<Mask>,
    pub pairs: BTreeSet<Pair>,
}

/// Times are exact seconds. Both endpoints are admissible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Steady {
    pub period: Ratio,
    pub first: Ratio,
    pub last: Ratio,
}

pub trait Subject {
    fn enumerate(group: Group) -> Atlas;
    fn quarter_phases(kernel: Mask) -> Option<[u8; 4]>;
    fn steady(matrix: Matrix) -> Steady;
    fn advance(state: [[f64; 2]; 2], seconds: f64) -> [[f64; 2]; 2];
    fn stability(in_phase: f64, transverse: Option<f64>) -> FloquetVerdict;
    fn outgoing(speed: f64, beta: f64) -> Result<[f64; 2], &'static str>;
}

pub struct Reference;

impl Subject for Reference {
    fn enumerate(group: Group) -> Atlas {
        // Generate the lattice by adjoining one element at a time.
        let mut subgroups = BTreeSet::from([1]);
        let mut queue = VecDeque::from([1]);
        while let Some(h) = queue.pop_front() {
            for a in members(group.all() ^ h) {
                let larger = group.close(h | (1 << a));
                if subgroups.insert(larger) {
                    queue.push_back(larger);
                }
            }
        }
        let mut pairs = BTreeSet::new();
        for &h in &subgroups {
            for &k in &subgroups {
                if k & !h != 0 {
                    continue;
                }
                if !frob_core::planted!(frob_gait::planted::CATALOG, "skip-normality")
                    && !group.normal(h, k)
                {
                    continue;
                }
                let admissible = if frob_core::planted!(frob_gait::planted::CATALOG, "ka-072") {
                    group.abelian_quotient(h, k)
                } else {
                    members(h).any(|a| group.close(k | (1 << a)) == h)
                };
                if admissible {
                    pairs.insert((h, k));
                }
            }
        }
        Atlas { subgroups, pairs }
    }

    fn quarter_phases(kernel: Mask) -> Option<[u8; 4]> {
        // Select the positive quarter turn over its time reverse. The
        // mirror has order two and so can advance only zero or two ticks.
        for omega in 0..4 {
            for mirror in [0, 2] {
                let phase = |a: u8| ((a % 4) * omega + (a / 4) * mirror) % 4;
                let zero = (0..8)
                    .filter(|&a| phase(a) == 0)
                    .fold(0, |k, a| k | (1 << a));
                if zero == kernel {
                    return Some([0, 4, 1, 5].map(phase));
                }
            }
        }
        None
    }

    fn steady([[a, b], [c, d]]: Matrix) -> Steady {
        // On the two-node graph the simple circuits are both loops
        // and the round trip. Set x1=0 and intersect both row equations.
        let sum = add(b, c);
        let period = if frob_core::planted!(frob_gait::planted::CATALOG, "ka-073") {
            a.max(b).max(c).max(d)
        } else {
            a.max(d).max(q(sum.numer(), 2 * den(sum)))
        };
        let lo = sub(c, period);
        let hi = sub(period, b);
        Steady {
            period,
            first: if a < period { hi } else { lo },
            last: if d < period { lo } else { hi },
        }
    }

    fn advance(state: [[f64; 2]; 2], seconds: f64) -> [[f64; 2]; 2] {
        let (s, c) = seconds.sin_cos();
        state.map(|[x, y]| [x * c - y * s, x * s + y * c])
    }

    fn stability(in_phase: f64, transverse: Option<f64>) -> FloquetVerdict {
        if frob_core::planted!(frob_gait::planted::CATALOG, "cx-034") {
            // Judge the orbit solely on the restricted return map.
            return if in_phase < 1.0 {
                FloquetVerdict::AsymptoticallyStable
            } else {
                FloquetVerdict::Unstable
            };
        }
        floquet::monodromy(&[in_phase], transverse.as_ref().map(std::slice::from_ref)).verdict
    }

    fn outgoing(speed: f64, beta: f64) -> Result<[f64; 2], &'static str> {
        if frob_core::planted!(frob_gait::planted::CATALOG, "cx-035") {
            return Ok(ordered_impact(speed, beta, 0));
        }
        // KA-563 uses beta = m*a²/I. The endpoint solver accepts I/(m*a²).
        impact::simultaneous_solve(2.0, beta.recip(), [-speed; 2])
            .map(|v| v.post_contact_velocities)
    }
}

/// Apply isolated plastic impulses at the two supports of the same bar.
pub fn ordered_impact(speed: f64, beta: f64, first: usize) -> [f64; 2] {
    let mut velocities = [-speed; 2];
    for support in [first, 1 - first] {
        let impulse = -velocities[support].min(0.0) * 2.0 / (1.0 + beta);
        velocities[support] += impulse * (1.0 + beta) / 2.0;
        velocities[1 - support] += impulse * (1.0 - beta) / 2.0;
    }
    velocities
}

// Fixtures use small, reduced rationals so every cross product fits i128.
pub fn q(num: i128, den: i128) -> Ratio {
    Ratio::new(num, den).expect("finite C-10 fixture")
}

fn den(r: Ratio) -> i128 {
    r.denom().try_into().expect("small fixture denominator")
}

pub fn add(a: Ratio, b: Ratio) -> Ratio {
    q(a.numer() * den(b) + b.numer() * den(a), den(a) * den(b))
}

fn sub(a: Ratio, b: Ratio) -> Ratio {
    add(a, b.neg_exact().expect("small fixture numerator"))
}

/// Successor orientation A[i][j] means event j constrains event i.
/// Export both rows for the later fs-tropical orientation cross-check.
pub fn trot(ground: Ratio) -> Matrix {
    let flight = q(1, 5);
    let overlap = q(1, 20);
    let own = add(ground, flight);
    let next = add(overlap, flight);
    [[own, next], [add(own, next), own.max(add(next, next))]]
}
