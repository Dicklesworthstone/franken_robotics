//! Exact, bounded C-01 reference shared by the law tests and host Gauntlet.
//! Only rational fixtures enter here. Exceeding the fixture budget is a hard
//! failure even in release builds. Production input admission belongs to BD-046.
use std::array::from_fn;
use std::ops::{Add, Div, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Q(pub(crate) i128, pub(crate) i128);

pub const O: Q = Q(0, 1);
pub const I: Q = Q(1, 1);
const LIMIT: &str = "FROB-REF-215: C-01 fixture arithmetic exceeded i128";

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.checked_abs().expect(LIMIT)
}

pub fn q(a: i128, b: i128) -> Q {
    assert_ne!(b, 0, "undefined rational");
    let g = gcd(a, b) * b.signum();
    Q(
        a.checked_div(g).expect(LIMIT),
        b.checked_div(g).expect(LIMIT),
    )
}

impl Neg for Q {
    type Output = Q;
    fn neg(self) -> Self {
        Q(self.0.checked_neg().expect(LIMIT), self.1)
    }
}

impl Add for Q {
    type Output = Q;
    fn add(self, rhs: Q) -> Self {
        let g = gcd(self.1, rhs.1);
        let a = self.0.checked_mul(rhs.1 / g).expect(LIMIT);
        let b = rhs.0.checked_mul(self.1 / g).expect(LIMIT);
        q(
            a.checked_add(b).expect(LIMIT),
            self.1.checked_mul(rhs.1 / g).expect(LIMIT),
        )
    }
}

impl Sub for Q {
    type Output = Q;
    fn sub(self, rhs: Q) -> Self {
        self.add(-rhs)
    }
}

impl Q {
    fn product(self, rhs: Q) -> Self {
        let a = gcd(self.0, rhs.1);
        let b = gcd(rhs.0, self.1);
        Q(
            (self.0 / a).checked_mul(rhs.0 / b).expect(LIMIT),
            (self.1 / b).checked_mul(rhs.1 / a).expect(LIMIT),
        )
    }
}

impl Mul for Q {
    type Output = Q;
    fn mul(self, rhs: Q) -> Self {
        self.product(rhs)
    }
}

impl Div for Q {
    type Output = Q;
    fn div(self, rhs: Q) -> Self {
        self.mul(q(rhs.1, rhs.0))
    }
}

pub type V = [Q; 3];
pub type Screw = [Q; 6];
pub const ZERO: V = [O; 3];
pub const X: V = [I, O, O];
pub const Y: V = [O, I, O];
pub const Z: V = [O, O, I];

pub fn plus<const N: usize>(a: [Q; N], b: [Q; N]) -> [Q; N] {
    from_fn(|i| a[i] + b[i])
}
pub fn scale<const N: usize>(s: Q, a: [Q; N]) -> [Q; N] {
    a.map(|x| s * x)
}
pub fn dot(a: V, b: V) -> Q {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross([x, y, z]: V, [a, b, c]: V) -> V {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}
pub fn screw([a, b, c]: V, [x, y, z]: V) -> Screw {
    [a, b, c, x, y, z]
}
pub fn axis(w: V, point: V) -> Screw {
    screw(w, cross(point, w))
}
fn split([a, b, c, x, y, z]: Screw) -> (V, V) {
    ([a, b, c], [x, y, z])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pose {
    pub cols: [V; 3],
    pub p: V,
}

pub const ID: Pose = Pose {
    cols: [X, Y, Z],
    p: ZERO,
};

impl Pose {
    pub fn turn(axis: usize, t: Q) -> Self {
        // t = tan(theta/2), exact on the rational unit circle.
        let c = (I - t * t) / (I + t * t);
        let s = (t + t) / (I + t * t);
        let mut cols = ID.cols;
        let u = (axis + 1) % 3;
        let v = (axis + 2) % 3;
        cols[u][u] = c;
        cols[u][v] = s;
        cols[v][u] = -s;
        cols[v][v] = c;
        Self { cols, ..ID }
    }
    pub fn rotate(self, v: V) -> V {
        from_fn(|i| dot(self.cols.map(|col| col[i]), v))
    }
    pub fn compose(self, rhs: Self) -> Self {
        Self {
            cols: rhs.cols.map(|col| self.rotate(col)),
            p: plus(self.p, self.rotate(rhs.p)),
        }
    }
    pub fn adjoint(self, s: Screw) -> Screw {
        let (w, v) = split(s);
        let r = self.rotate(w);
        screw(r, plus(self.rotate(v), cross(self.p, r)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Identity,
    Line,
    Rotation,
    Helix,
    Plane,
    Cylinder,
    Space,
    Planar,
    Sphere,
    TranslatingScrew,
    Schonflies,
    Rigid,
}

pub fn canonical() -> [(Class, Vec<Screw>); 12] {
    use Class::*;
    let [rx, ry, rz] = ID.cols.map(|w| screw(w, ZERO));
    let [tx, ty, tz] = ID.cols.map(|v| screw(ZERO, v));
    let h = screw(Z, scale(q(2, 3), Z));
    [
        (Identity, vec![]),
        (Line, vec![tz]),
        (Rotation, vec![rz]),
        (Helix, vec![h]),
        (Plane, vec![tx, ty]),
        (Cylinder, vec![rz, tz]),
        (Space, vec![tx, ty, tz]),
        (Planar, vec![rz, tx, ty]),
        (Sphere, vec![rx, ry, rz]),
        (TranslatingScrew, vec![h, tx, ty]),
        (Schonflies, vec![rz, tx, ty, tz]),
        (Rigid, vec![rx, ry, rz, tx, ty, tz]),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defect {
    None,
    Count,
    DropLinear,
    SwapLinear,
    IgnorePitch,
    ForceLattice,
    ForgetOrder,
    BadConstant,
}

pub fn bracket(a: Screw, b: Screw, defect: Defect) -> Screw {
    let (w, v) = split(a);
    let (u, t) = split(b);
    let linear = plus(cross(w, t), cross(v, u));
    screw(
        cross(w, u),
        match defect {
            Defect::DropLinear => ZERO,
            Defect::SwapLinear => scale(-I, linear),
            _ => linear,
        },
    )
}

// Reduced row echelon form gives a canonical basis. Each pivot coordinate
// of a vector in its span is also the corresponding structure constant.
fn reduce(mut rows: Vec<Screw>) -> Vec<Screw> {
    let mut rank = 0;
    for col in 0..6 {
        let Some(i) = (rank..rows.len()).find(|&i| rows[i][col] != O) else {
            continue;
        };
        rows.swap(i, rank);
        let pivot = scale(I / rows[rank][col], rows[rank]);
        rows[rank] = pivot;
        for (j, row) in rows.iter_mut().enumerate() {
            if j != rank && row[col] != O {
                *row = plus(*row, scale(-row[col], pivot));
            }
        }
        rank += 1;
    }
    rows.truncate(rank);
    rows
}

fn closure(input: &[Screw], defect: Defect) -> Vec<Screw> {
    let mut basis = reduce(input.to_vec());
    loop {
        let mut rows = basis.clone();
        for (i, &a) in basis.iter().enumerate() {
            for &b in &basis[..i] {
                rows.push(bracket(a, b, defect));
            }
        }
        let next = reduce(rows);
        if next.len() == basis.len() {
            return basis;
        }
        basis = next;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Certificate {
    pub basis: Vec<Screw>,
    pub constants: Vec<Vec<Q>>,
    pub class: Class,
    pub angular_rank: usize,
    pub translations: usize,
    pub pitch: Option<Q>,
    // None iff the original span is closed. Product coordinates retain their order.
    pub product: Option<Vec<Screw>>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct InvalidSpan {
    pub dimensions: (usize, usize, usize),
    pub reason: &'static str,
}

pub trait Classifier {
    fn classify(&self, input: &[Screw]) -> Result<Certificate, InvalidSpan>;
}

#[derive(Clone, Copy)]
pub struct Reference(pub Defect);

type Invariants = (Class, usize, usize, Option<Q>);

// The caller supplies the reduced basis of a proposed *closed* span.
pub fn invariants(basis: &[Screw], defect: Defect) -> Result<Invariants, InvalidSpan> {
    use Class::*;
    let d = basis.len();
    let r = basis.iter().filter(|s| split(**s).0 != ZERO).count();
    let t = d - r;
    let invalid = |reason| InvalidSpan {
        dimensions: (d, r, t),
        reason,
    };
    let pitch = if r == 1 && (t == 0 || t == 2) {
        let (w, v) = split(basis[0]);
        Some(if defect == Defect::IgnorePitch {
            O
        } else {
            dot(w, v) / dot(w, w)
        })
    } else {
        None
    };
    let class = match (d, r, t) {
        (0, 0, 0) => Identity,
        (1, 0, 1) => Line,
        (1, 1, 0) if pitch == Some(O) => Rotation,
        (1, 1, 0) => Helix,
        (2, 0, 2) => Plane,
        (2, 1, 1) => {
            if defect != Defect::DropLinear && cross(split(basis[0]).0, split(basis[1]).1) != ZERO {
                return Err(invalid("cylinder translation is not axial"));
            }
            Cylinder
        }
        (3, 0, 3) => Space,
        (3, 1, 2) => {
            for row in &basis[1..] {
                if dot(split(basis[0]).0, split(*row).1) != O {
                    return Err(invalid("translation plane is not normal to the axis"));
                }
            }
            if pitch == Some(O) {
                Planar
            } else {
                TranslatingScrew
            }
        }
        (3, 3, 0) => {
            // In RREF the angular block is I. The linear block must be skew.
            for (i, a) in basis.iter().enumerate() {
                for (j, b) in basis.iter().enumerate() {
                    if a[j + 3] != -b[i + 3] {
                        return Err(invalid("spherical axes have no common point"));
                    }
                }
            }
            Sphere
        }
        (4, 1, 3) => Schonflies,
        (6, 3, 3) => Rigid,
        _ => return Err(invalid("no closed screw family has these dimensions")),
    };
    Ok((class, r, t, pitch))
}

impl Classifier for Reference {
    fn classify(&self, input: &[Screw]) -> Result<Certificate, InvalidSpan> {
        let basis = closure(input, self.0);
        let (class, angular_rank, translations, pitch) = invariants(&basis, self.0)?;
        let mut constants = Vec::new();
        for &a in &basis {
            for &b in &basis {
                let z = bracket(a, b, self.0);
                let mut row: Vec<Q> = basis
                    .iter()
                    .map(|v| {
                        let pivot = v.iter().position(|x| *x != O).expect("nonzero basis row");
                        z[pivot]
                    })
                    .collect();
                if self.0 == Defect::BadConstant && constants.is_empty() {
                    row[0] = row[0] + I;
                }
                constants.push(row);
            }
        }
        let product = (self.0 != Defect::ForgetOrder
            && basis.len() != reduce(input.to_vec()).len())
        .then(|| input.to_vec());
        Ok(Certificate {
            basis,
            constants,
            class,
            angular_rank,
            translations,
            pitch,
            product,
        })
    }
}

pub fn check(input: &[Screw], cert: &Certificate) -> bool {
    let b = &cert.basis;
    let d = b.len();
    if *b != closure(input, Defect::None)
        || cert.constants.len() != d * d
        || cert.product.as_deref() != (reduce(input.to_vec()).len() < d).then_some(input)
        || Ok((cert.class, cert.angular_rank, cert.translations, cert.pitch))
            != invariants(b, Defect::None)
    {
        return false;
    }
    for (i, &a) in b.iter().enumerate() {
        for (j, &v) in b.iter().enumerate() {
            let coeff = &cert.constants[i * d + j];
            if coeff.len() != d
                || coeff
                    .iter()
                    .zip(b)
                    .fold([O; 6], |sum, (&c, &s)| plus(sum, scale(c, s)))
                    != bracket(a, v, Defect::None)
            {
                return false;
            }
        }
    }
    true
}

pub fn universal() -> [Screw; 2] {
    [axis(X, ZERO), axis(Y, ZERO)]
}

pub fn classification_law(subject: &impl Classifier) -> bool {
    let mixed = [axis(X, ZERO), screw(ZERO, Y)];
    let Ok(cert) = subject.classify(&mixed) else {
        return false;
    };
    if cert.class != Class::Planar
        || cert.product.as_deref() != Some(&mixed[..])
        || !check(&mixed, &cert)
    {
        return false;
    }
    let u = universal();
    let Ok(c) = subject.classify(&u) else {
        return false;
    };
    c.class == Class::Sphere
        && c.product.is_some()
        && check(&u, &c)
        && canonical().iter().all(|(expected, basis)| {
            let Ok(c) = subject.classify(basis) else {
                return false;
            };
            c.class == *expected && c.product.is_none() && check(basis, &c)
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mobility {
    pub rank: usize,
    pub mobility: i32,
    pub lattice: Option<usize>,
    pub count: i32,
}

fn analyze(a: &[Screw], b: &[Screw], defect: Defect) -> Mobility {
    let n = a.len() + b.len();
    let rank = reduce([a, b].concat()).len();
    let count = n as i32 - 6; // One closed loop of n one-DOF joints.
    let left = closure(a, Defect::None);
    let right = closure(b, Defect::None);
    let da = left.len();
    let db = right.len();
    let lattice = if defect == Defect::ForceLattice {
        Some(n - rank)
    } else if da == 6 || db == 6 || da != reduce(a.to_vec()).len() || db != reduce(b.to_vec()).len()
    {
        None
    } else {
        let intersection = da + db - reduce([left, right].concat()).len();
        Some(intersection + (a.len() - da) + (b.len() - db))
    };
    let mobility = if defect == Defect::Count {
        count
    } else {
        (n - rank) as i32
    };
    Mobility {
        rank,
        mobility,
        lattice,
        count,
    }
}

pub fn sarrus(defect: Defect, reverse: bool) -> Mobility {
    // Both limbs at their zero angles have the same terminal frame.
    let mut a = [ZERO, [O, I, I], [O, O, I + I]].map(|p| axis(X, p));
    let mut b = [ZERO, [I, O, I], [O, O, I + I]].map(|p| axis(Y, p));
    if reverse {
        a.reverse();
        b.reverse();
    }
    analyze(&a, &b, defect)
}

pub const SARRUS: Mobility = Mobility {
    rank: 5,
    mobility: 1,
    count: 0,
    lattice: Some(1),
};
pub const BENNETT: Mobility = Mobility {
    rank: 3,
    mobility: 1,
    count: -2,
    lattice: None,
};
pub const SAMPLES: [i128; 5] = [-3, -1, 1, 2, 4];

pub fn bennett(u: Q, v: Q, defect: Defect, reverse: bool) -> Option<Mobility> {
    // Rz(theta) Tx(length) Rx(twist). Each axis is transported by the
    // prefix before the corresponding joint, all in the same spatial frame.
    let mut frame = ID;
    let mut axes = [[O; 6]; 4];
    let a = (u, q(3, 1), q(1, 3));
    let b = (v, q(4, 1), q(-2, 1)); // beta - pi
    for (row, (angle, length, twist)) in axes.iter_mut().zip([a, b, a, b]) {
        *row = frame.adjoint(axis(Z, ZERO));
        let link = Pose {
            p: scale(length, X),
            ..Pose::turn(0, twist)
        };
        frame = frame.compose(Pose::turn(2, angle)).compose(link);
    }
    if frame != ID {
        return None;
    }
    if reverse {
        axes.reverse();
    }
    Some(analyze(&axes[..2], &axes[2..], defect))
}
