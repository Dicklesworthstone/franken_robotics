//! Reference model of C-09.R1 to C-09.R8. Every irreducible representation is written down as unitary
//! matrices over Z[ζ], so characters, projectors and block maps follow from their definitions. Nothing
//! here uses the class calculus of `frob_algebra::irreps`, which the same laws check.
use frob_algebra::SignedPermOp;
use frob_core::testkit::prop::Gen;
use std::collections::BTreeMap;

pub type Action = Vec<SignedPermOp>;
/// Coefficients of ζ⁰, ζ¹, … below the degree of the cyclotomic polynomial, so equal numbers have equal lists.
pub type Root = Vec<i64>;

/// Z[ζ] for a primitive N-th root of unity.
pub struct Ring {
    pub order: usize,
    powers: Vec<Root>,
}

impl Ring {
    pub fn new(order: usize) -> Self {
        // xᴺ − 1 divided by the cyclotomic polynomial of every proper divisor of N.
        let mut factors: BTreeMap<usize, Vec<i64>> = BTreeMap::new();
        for n in (1..=order).filter(|n| order.is_multiple_of(*n)) {
            let mut left = vec![0; n + 1];
            (left[0], left[n]) = (-1, 1);
            for (_, f) in factors.iter().filter(|(d, _)| n.is_multiple_of(**d)) {
                let mut quotient = vec![0; left.len() + 1 - f.len()];
                for k in (0..quotient.len()).rev() {
                    quotient[k] = left[k + f.len() - 1];
                    for (i, c) in f.iter().enumerate() {
                        left[k + i] -= quotient[k] * c;
                    }
                }
                assert!(left.iter().all(|c| *c == 0), "Φ divides xᴺ − 1");
                left = quotient;
            }
            factors.insert(n, left);
        }
        let phi = &factors[&order];
        let degree = phi.len() - 1;
        let mut powers = vec![vec![0; degree]];
        powers[0][0] = 1;
        for k in 1..order {
            let mut next = powers[k - 1].clone();
            next.rotate_right(1);
            let top = std::mem::replace(&mut next[0], 0);
            for (c, f) in next.iter_mut().zip(phi) {
                *c -= top * f;
            }
            powers.push(next);
        }
        Self { order, powers }
    }

    pub fn int(&self, value: i64) -> Root {
        let mut out = vec![0; self.powers[0].len()];
        out[0] = value;
        out
    }

    /// e^(2πi·k/n) for a divisor n of N.
    pub fn root(&self, k: usize, n: usize) -> Root {
        assert!(self.order.is_multiple_of(n));
        self.powers[k * (self.order / n) % self.order].clone()
    }

    /// Σ cₖ·e^(2πi·k/n) for any list of coefficients.
    pub fn sum(&self, coefficients: &[i64], n: usize) -> Root {
        let mut out = self.int(0);
        for (k, c) in coefficients.iter().enumerate().filter(|(_, c)| **c != 0) {
            self.add(&mut out, &self.root(k, n), *c);
        }
        out
    }

    pub fn add(&self, to: &mut Root, x: &Root, times: i64) {
        for (a, b) in to.iter_mut().zip(x) {
            *a += times * b;
        }
    }

    pub fn mul(&self, a: &Root, b: &Root) -> Root {
        let mut out = self.int(0);
        for (i, x) in a.iter().enumerate().filter(|(_, x)| **x != 0) {
            for (j, y) in b.iter().enumerate().filter(|(_, y)| **y != 0) {
                self.add(&mut out, &self.powers[(i + j) % self.order], x * y);
            }
        }
        out
    }

    pub fn conj(&self, a: &Root) -> Root {
        let mut out = self.int(0);
        for (k, c) in a.iter().enumerate() {
            self.add(&mut out, &self.powers[(self.order - k) % self.order], *c);
        }
        out
    }
}

pub fn is_zero(x: &Root) -> bool {
    x.iter().all(|c| *c == 0)
}

fn divided(x: &Root, by: i64) -> Root {
    x.iter()
        .map(|c| {
            assert_eq!(c % by, 0, "{x:?} is not a multiple of {by}");
            c / by
        })
        .collect()
}

/// A dense matrix over Z[ζ], row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matrix {
    pub rows: usize,
    pub cols: usize,
    pub at: Vec<Root>,
}

impl Matrix {
    pub fn new(rows: usize, cols: usize, mut f: impl FnMut(usize, usize) -> Root) -> Self {
        let at = (0..rows * cols).map(|k| f(k / cols, k % cols)).collect();
        Self { rows, cols, at }
    }
    pub fn get(&self, i: usize, j: usize) -> &Root {
        &self.at[i * self.cols + j]
    }
    pub fn times(&self, ring: &Ring, b: &Self) -> Self {
        assert_eq!(self.cols, b.rows);
        Self::new(self.rows, b.cols, |i, j| {
            let mut sum = ring.int(0);
            for k in 0..self.cols {
                let (x, y) = (self.get(i, k), b.get(k, j));
                if !is_zero(x) && !is_zero(y) {
                    ring.add(&mut sum, &ring.mul(x, y), 1);
                }
            }
            sum
        })
    }
    pub fn scaled(&self, by: i64) -> Self {
        let at = self.at.iter().map(|x| x.iter().map(|c| c * by).collect());
        Self {
            at: at.collect(),
            ..*self
        }
    }
    pub fn plus(&self, ring: &Ring, b: &Self) -> Self {
        Self::new(self.rows, self.cols, |i, j| {
            let mut sum = self.get(i, j).clone();
            ring.add(&mut sum, b.get(i, j), 1);
            sum
        })
    }
    /// The conjugate transpose.
    pub fn star(&self, ring: &Ring) -> Self {
        Self::new(self.cols, self.rows, |i, j| ring.conj(self.get(j, i)))
    }
    pub fn trace(&self, ring: &Ring) -> Root {
        let mut sum = ring.int(0);
        for i in 0..self.rows {
            ring.add(&mut sum, self.get(i, i), 1);
        }
        sum
    }
    pub fn is_zero(&self) -> bool {
        self.at.iter().all(is_zero)
    }
}

/// ρ(g)·ρ(h), where ρ(g) sends channel i to channel perm[i] with a sign.
pub fn compose(g: &SignedPermOp, h: &SignedPermOp) -> SignedPermOp {
    let (perm, signs) = h
        .perm
        .iter()
        .zip(&h.signs)
        .map(|(&j, s)| (g.perm[j], g.signs[j] * s))
        .unzip();
    SignedPermOp { perm, signs }
}

pub fn direct_sum(parts: &[Action]) -> Action {
    (0..parts[0].len())
        .map(|g| {
            let mut out = SignedPermOp {
                perm: vec![],
                signs: vec![],
            };
            for part in parts {
                let base = out.perm.len();
                out.perm.extend(part[g].perm.iter().map(|p| p + base));
                out.signs.extend(&part[g].signs);
            }
            out
        })
        .collect()
}

pub fn character(op: &SignedPermOp) -> i64 {
    let fixed = op.perm.iter().enumerate().filter(|(i, p)| i == *p);
    fixed.map(|(i, _)| i64::from(op.signs[i])).sum()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// rʲ, with an optional mirror s where s·r·s = r⁻¹, and an optional commuting involution c.
    Rotations {
        n: usize,
        mirror: bool,
        product: bool,
    },
    S4,
    Q8,
}

impl Family {
    pub const fn cyclic(n: usize) -> Self {
        Self::Rotations {
            n,
            mirror: false,
            product: false,
        }
    }
    pub const fn dihedral(n: usize) -> Self {
        Self::Rotations {
            n,
            mirror: true,
            product: false,
        }
    }
    /// The groups of GATE-MARROW-02: Cₙ and Dₙ up to n = 12, their products with C₂, and S₄.
    pub fn gate_set() -> Vec<Self> {
        let mut out = vec![Self::S4];
        for n in 1..=12 {
            for (mirror, product) in [(false, false), (true, false), (false, true), (true, true)] {
                out.push(Self::Rotations { n, mirror, product });
            }
        }
        out
    }
}

pub struct Model {
    pub family: Family,
    pub ring: Ring,
    /// A faithful action. Element 0 is the identity.
    pub natural: Action,
    pub generators: Vec<usize>,
    pub table: Vec<Vec<usize>>,
    /// irreps[χ][g], one unitary matrix per element.
    pub irreps: Vec<Vec<Matrix>>,
}

fn signed(perm: Vec<usize>, signs: Vec<i8>) -> SignedPermOp {
    SignedPermOp { perm, signs }
}

impl Model {
    pub fn new(family: Family) -> Self {
        let (natural, generators) = match family {
            Family::Rotations { n, mirror, product } => {
                let mut ops = vec![];
                for c in 0..=usize::from(product) {
                    for s in 0..=usize::from(mirror) {
                        for j in 0..n {
                            // The sites of a polygon, then one signed channel per involution: a mirror
                            // fixes every site of a polygon with one or two.
                            let mut perm: Vec<_> = (0..n)
                                .map(|i| if s == 1 { (j + n - i) % n } else { (j + i) % n })
                                .collect();
                            let mut signs = vec![1; n];
                            for (present, flip) in [(mirror, s), (product, c)] {
                                if present {
                                    perm.push(perm.len());
                                    signs.push(1 - 2 * flip as i8);
                                }
                            }
                            ops.push(signed(perm, signs));
                        }
                    }
                }
                let mut generators = vec![1 % n];
                generators.extend(mirror.then_some(n));
                generators.extend(product.then_some(ops.len() / 2));
                (ops, generators)
            }
            Family::S4 => {
                let mut ops = vec![];
                for code in 0..256 {
                    let perm: Vec<_> = (0..4).map(|k| (code >> (6 - 2 * k)) & 3).collect();
                    if (0..4).all(|v| perm.contains(&v)) {
                        ops.push(signed(perm, vec![1; 4]));
                    }
                }
                let find = |p: [usize; 4]| ops.iter().position(|op| op.perm == p).unwrap();
                let generators = vec![find([1, 0, 2, 3]), find([1, 2, 3, 0])];
                (ops, generators)
            }
            Family::Q8 => {
                // ±1, ±i, ±j, ±k on the left of themselves: unit u, sign s is element 2u + s.
                let unit = [[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];
                let minus = [[0, 0, 0, 0], [0, 1, 0, 1], [0, 1, 1, 0], [0, 0, 1, 1]];
                let ops = (0..8)
                    .map(|a| {
                        let image =
                            |b: usize| 2 * unit[a / 2][b / 2] + (a + b + minus[a / 2][b / 2]) % 2;
                        signed((0..8).map(image).collect(), vec![1; 8])
                    })
                    .collect();
                (ops, vec![2, 4])
            }
        };
        let find = |op: &SignedPermOp| natural.iter().position(|x| x == op).expect("closed");
        let table: Vec<Vec<_>> = natural
            .iter()
            .map(|g| natural.iter().map(|h| find(&compose(g, h))).collect())
            .collect();
        let period = |g: usize| {
            std::iter::successors(Some(g), |x| Some(table[*x][g]))
                .position(|x| x == 0)
                .unwrap()
                + 1
        };
        let periods: Vec<usize> = (0..natural.len()).map(period).collect();
        let exponent = (1..)
            .find(|e: &usize| periods.iter().all(|p| e.is_multiple_of(*p)))
            .unwrap();
        let ring = Ring::new(exponent);
        let irreps = irreps(family, &ring, &natural);
        Self {
            family,
            ring,
            natural,
            generators,
            table,
            irreps,
        }
    }

    pub fn order(&self) -> usize {
        self.natural.len()
    }

    pub fn inverse(&self, g: usize) -> usize {
        self.table[g].iter().position(|x| *x == 0).unwrap()
    }

    /// Copies of Γ acting on itself from the left.
    pub fn regular(&self, copies: usize) -> Action {
        let one = |g: &Vec<usize>| signed(g.clone(), vec![1; g.len()]);
        direct_sum(&vec![self.table.iter().map(one).collect(); copies])
    }

    /// Γ on the cosets of a random subgroup H, with a random sign character of H.
    fn induced(&self, rng: &mut Gen, stream: u64) -> Action {
        let n = self.order();
        let mut subgroup: Vec<Option<i8>> = vec![None; n];
        for attempt in 0.. {
            // The last attempt takes the whole group with the trivial sign.
            let count = 1 + attempt % 3;
            let picks: Vec<(usize, i8)> = (0..count)
                .map(|k| {
                    let s = stream + 8 * attempt + 2 * k;
                    let g = rng.u64_range(s, 0, n as u64 - 1) as usize;
                    (g, if rng.bool(s + 1) { -1 } else { 1 })
                })
                .collect();
            let picks = if attempt == 9 {
                self.generators.iter().map(|g| (*g, 1)).collect()
            } else {
                picks
            };
            subgroup = vec![None; n];
            subgroup[0] = Some(1);
            let mut queue = vec![0];
            let mut consistent = true;
            while let Some(x) = queue.pop() {
                for (g, s) in &picks {
                    let (y, sign) = (self.table[x][*g], subgroup[x].unwrap() * s);
                    match subgroup[y] {
                        None => {
                            subgroup[y] = Some(sign);
                            queue.push(y);
                        }
                        Some(old) => consistent &= old == sign,
                    }
                }
            }
            if consistent && n / queue_len(&subgroup) <= 6 {
                break;
            }
        }
        let mut cosets: Vec<usize> = vec![];
        for g in 0..n {
            if !cosets
                .iter()
                .any(|t| self.shift(*t, g, &subgroup).is_some())
            {
                cosets.push(g);
            }
        }
        (0..n)
            .map(|g| {
                let image = |t: &usize| {
                    let to = self.table[g][*t];
                    let found = cosets.iter().enumerate();
                    found
                        .filter_map(|(j, u)| Some((j, self.shift(*u, to, &subgroup)?)))
                        .next()
                        .unwrap()
                };
                let (perm, signs) = cosets.iter().map(image).unzip();
                signed(perm, signs)
            })
            .collect()
    }

    /// The sign of t⁻¹·g if it lies in H.
    fn shift(&self, t: usize, g: usize, subgroup: &[Option<i8>]) -> Option<i8> {
        subgroup[self.table[self.inverse(t)][g]]
    }

    /// A channel space of one or two random induced representations.
    pub fn channels(&self, rng: &mut Gen, stream: u64) -> Action {
        let parts: Vec<_> = (0..=u64::from(rng.bool(stream)))
            .map(|k| self.induced(rng, stream + 1 + 200 * k))
            .collect();
        direct_sum(&parts)
    }
}

fn queue_len(subgroup: &[Option<i8>]) -> usize {
    subgroup.iter().flatten().count()
}

/// A complete list of irreducible representations.
fn irreps(family: Family, ring: &Ring, natural: &Action) -> Vec<Vec<Matrix>> {
    let line = |f: &dyn Fn(usize) -> Root| -> Vec<Matrix> {
        (0..natural.len())
            .map(|g| Matrix::new(1, 1, |_, _| f(g)))
            .collect()
    };
    let sign = |odd: bool| ring.int(if odd { -1 } else { 1 });
    match family {
        Family::Rotations { n, mirror, product } => {
            let parts = |g: usize| {
                let half = if mirror { 2 * n } else { n };
                (g % n, g % half >= n, g >= half)
            };
            let mut out = vec![];
            for twist in 0..=usize::from(product) {
                let c = |g: usize| sign(twist == 1 && parts(g).2);
                if mirror {
                    // One line per sign of s, and of r when n is even. One plane per frequency below n/2.
                    for flip in 0..2 {
                        for k in (0..n).filter(|k| 2 * k % n == 0) {
                            out.push(line(&|g| {
                                let (j, s, _) = parts(g);
                                let x = ring.mul(&ring.root(k * j, n), &sign(flip == 1 && s));
                                ring.mul(&x, &c(g))
                            }));
                        }
                    }
                    for k in (1..n).filter(|k| 2 * k < n) {
                        // r is diag(ζᵏ, ζ⁻ᵏ) and s exchanges the two coordinates.
                        let plane = |g: usize| {
                            let (j, s, _) = parts(g);
                            Matrix::new(2, 2, |a, b| {
                                if (a == b) == s {
                                    ring.int(0)
                                } else {
                                    let phase = if a == 0 { k * j } else { (n - k) * j };
                                    ring.mul(&ring.root(phase, n), &c(g))
                                }
                            })
                        };
                        out.push((0..natural.len()).map(plane).collect());
                    }
                } else {
                    for k in 0..n {
                        out.push(line(&|g| ring.mul(&ring.root(k * parts(g).0, n), &c(g))));
                    }
                }
            }
            out
        }
        Family::S4 => {
            let odd = |g: usize| {
                let p = &natural[g].perm;
                (0..4)
                    .flat_map(|i| (0..i).map(move |j| p[j] > p[i]))
                    .filter(|x| *x)
                    .count()
                    % 2
                    == 1
            };
            // The permutation action on functions, restricted to an orthogonal family that it preserves.
            let part = |basis: &[Vec<Root>],
                        sites: &dyn Fn(usize, usize) -> usize,
                        twist: bool|
             -> Vec<Matrix> {
                let size = basis[0].len();
                (0..24)
                    .map(|g| {
                        Matrix::new(basis.len(), basis.len(), |a, b| {
                            let mut sum = ring.int(0);
                            for i in 0..size {
                                let x = ring.conj(&basis[a][sites(g, i)]);
                                ring.add(&mut sum, &ring.mul(&x, &basis[b][i]), 1);
                            }
                            ring.mul(&divided(&sum, size as i64), &sign(twist && odd(g)))
                        })
                    })
                    .collect()
            };
            let points = |g: usize, i: usize| natural[g].perm[i];
            // The three ways to split four points into pairs, named by the partner of point 0.
            let splits = |g: usize, i: usize| {
                let p = &natural[g].perm;
                let zero = p.iter().position(|x| *x == 0).unwrap();
                let partner = |x: usize| {
                    if x == 0 {
                        i + 1
                    } else if x == i + 1 {
                        0
                    } else {
                        6 - (i + 1) - x
                    }
                };
                p[partner(zero)] - 1
            };
            let axes: Vec<Vec<Root>> = [[1, 1, -1, -1], [1, -1, 1, -1], [1, -1, -1, 1]]
                .iter()
                .map(|v| v.iter().map(|x| ring.int(*x)).collect())
                .collect();
            let waves: Vec<Vec<Root>> = (1..3)
                .map(|k| (0..3).map(|i| ring.root(k * i, 3)).collect())
                .collect();
            vec![
                line(&|_| ring.int(1)),
                line(&|g| sign(odd(g))),
                part(&waves, &splits, false),
                part(&axes, &points, false),
                part(&axes, &points, true),
            ]
        }
        Family::Q8 => {
            let mut out: Vec<_> = (0..4)
                .map(|k| {
                    // The kernel holds ±1 and one more unit, or everything.
                    line(&|g| sign(k != 0 && g / 2 != 0 && g / 2 != k))
                })
                .collect();
            out.push(
                (0..8)
                    .map(|g| {
                        let i = ring.root(1, 4);
                        let (o, l) = (ring.int(0), ring.int(1));
                        let minus = |x: &Root| ring.mul(x, &ring.int(-1));
                        let unit = match g / 2 {
                            0 => [l.clone(), o.clone(), o, l],
                            1 => [i.clone(), o.clone(), o, minus(&i)],
                            2 => [o.clone(), l.clone(), minus(&l), o],
                            _ => [o.clone(), i.clone(), i, o],
                        };
                        Matrix::new(2, 2, |a, b| ring.mul(&unit[2 * a + b], &sign(g % 2 == 1)))
                    })
                    .collect(),
            );
            out
        }
    }
}

/// A rational matrix, row by row.
#[derive(Clone, Debug)]
pub struct Map {
    pub rows: usize,
    pub cols: usize,
    pub num: Vec<i64>,
    pub den: i64,
}

impl PartialEq for Map {
    fn eq(&self, b: &Self) -> bool {
        (self.rows, self.cols) == (b.rows, b.cols)
            && self
                .num
                .iter()
                .zip(&b.num)
                .all(|(x, y)| x * b.den == y * self.den)
    }
}

/// One row of a character table. `values` follows the elements of the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub degree: usize,
    pub values: Vec<Root>,
    pub indicator: i64,
}

/// What C-09.R1 to R8 are about. The default bodies are the definitions. A mutant overrides one.
pub trait Representations {
    fn model(&self) -> &Model;

    fn rows(&self) -> Vec<Row> {
        let m = self.model();
        m.irreps
            .iter()
            .map(|d| {
                let values: Vec<_> = d.iter().map(|x| x.trace(&m.ring)).collect();
                // ι(χ) = |Γ|⁻¹·Σ χ(g²)
                let mut sum = m.ring.int(0);
                for g in 0..m.order() {
                    m.ring.add(&mut sum, &values[m.table[g][g]], 1);
                }
                Row {
                    degree: d[0].rows,
                    values,
                    indicator: divided(&sum, m.order() as i64)[0],
                }
            })
            .collect()
    }

    /// The conjugate that the projector formula puts on the character.
    fn weight(&self, value: &Root) -> Root {
        self.model().ring.conj(value)
    }

    /// |Γ|·P for P = (d/|Γ|)·Σ χ(g)*·ρ(g).
    fn projector(&self, action: &Action, row: usize) -> Matrix {
        let m = self.model();
        let row = &self.rows()[row];
        let dim = action[0].perm.len();
        let mut out = Matrix::new(dim, dim, |_, _| m.ring.int(0));
        for (op, value) in action.iter().zip(&row.values) {
            let w = self.weight(value);
            for (i, (j, s)) in op.perm.iter().zip(&op.signs).enumerate() {
                m.ring.add(
                    &mut out.at[j * dim + i],
                    &w,
                    i64::from(*s) * row.degree as i64,
                );
            }
        }
        out
    }

    /// The element whose input matrix goes on the right of W: the inverse.
    fn partner(&self, g: usize) -> usize {
        self.model().inverse(g)
    }

    /// |Γ|⁻¹·Σ ρ_out(g)·W·ρ_in(g)⁻¹
    fn reynolds(&self, input: &Action, output: &Action, w: &Map) -> Map {
        let m = self.model();
        let mut num = vec![0; w.num.len()];
        for (g, out) in output.iter().enumerate() {
            let right = &input[self.partner(g)];
            for (i, (to, s)) in out.perm.iter().zip(&out.signs).enumerate() {
                for (j, (from, t)) in right.perm.iter().zip(&right.signs).enumerate() {
                    num[to * w.cols + j] += i64::from(s * t) * w.num[i * w.cols + from];
                }
            }
        }
        Map {
            num,
            den: w.den * m.order() as i64,
            ..*w
        }
    }

    /// Free parameters of one constituent of real type or of one conjugate pair, for multiplicities a and b.
    fn block_size(&self, complex: bool, a: usize, b: usize) -> usize {
        if complex { 2 * a * b } else { a * b }
    }

    /// Σ cᵢ·mᵢ^out·mᵢ^in, or the refusal.
    fn parameters(&self, input: &Action, output: &Action) -> Result<usize, String> {
        let m = self.model();
        let rows = self.rows();
        let mut total = 0;
        for (k, row) in rows.iter().enumerate() {
            let [a, b] = [input, output].map(|x| multiplicity(m, row, x));
            if row.indicator < 0 && a + b > 0 {
                return Err(format!(
                    "FROB-REF-214: group of order {}, character {k} of degree {} has indicator {}",
                    m.order(),
                    row.degree,
                    row.indicator
                ));
            }
            let conjugate: Vec<_> = row.values.iter().map(|v| m.ring.conj(v)).collect();
            let partner = rows.iter().position(|r| r.values == conjugate).unwrap();
            if partner >= k {
                total += self.block_size(partner != k, a, b);
            }
        }
        Ok(total)
    }

    /// The block of one conjugate pair in the orthonormal basis (√⅔·cos, √⅔·sin) of its plane.
    fn complex_block(&self, ring: &Ring, a: &Root, b: &Root) -> Matrix {
        let minus = ring.mul(b, &ring.int(-1));
        let at = vec![a.clone(), minus, b.clone(), a.clone()];
        Matrix {
            rows: 2,
            cols: 2,
            at,
        }
    }
}

/// |Γ|⁻¹·Σ χ_ρ(g)·χ(g)*
pub fn multiplicity(m: &Model, row: &Row, action: &Action) -> usize {
    let mut sum = m.ring.int(0);
    for (op, value) in action.iter().zip(&row.values) {
        m.ring.add(&mut sum, &m.ring.conj(value), character(op));
    }
    let out = divided(&sum, m.order() as i64);
    assert!(out[1..].iter().all(|c| *c == 0));
    usize::try_from(out[0]).expect("a multiplicity is not negative")
}

/// Orbits of Γ on pairs of channels, as signed indicator matrices. An orbit that some element maps to its
/// own negative carries no equivariant map. The others have disjoint supports, so they are independent.
pub fn orbit_maps(input: &Action, output: &Action) -> Vec<Map> {
    let (rows, cols) = (output[0].perm.len(), input[0].perm.len());
    let mut seen = vec![false; rows * cols];
    let mut out = vec![];
    for start in 0..rows * cols {
        if seen[start] {
            continue;
        }
        let mut num = vec![0; rows * cols];
        let mut consistent = true;
        for (a, b) in input.iter().zip(output) {
            let (i, j) = (start / cols, start % cols);
            let k = b.perm[i] * cols + a.perm[j];
            let sign = i64::from(b.signs[i] * a.signs[j]);
            consistent &= num[k] != -sign;
            num[k] = sign;
            seen[k] = true;
        }
        if consistent {
            out.push(Map {
                rows,
                cols,
                num,
                den: 1,
            });
        }
    }
    out
}

pub struct Reference<'m>(pub &'m Model);
impl Representations for Reference<'_> {
    fn model(&self) -> &Model {
        self.0
    }
}

/// The projector without its conjugate.
pub struct NoConjugate<'m>(pub &'m Model);
impl Representations for NoConjugate<'_> {
    fn model(&self) -> &Model {
        self.0
    }
    fn weight(&self, value: &Root) -> Root {
        value.clone()
    }
}

/// Reynolds averaging with ρ_in(g) where ρ_in(g)⁻¹ belongs.
pub struct NoInverse<'m>(pub &'m Model);
impl Representations for NoInverse<'_> {
    fn model(&self) -> &Model {
        self.0
    }
    fn partner(&self, g: usize) -> usize {
        g
    }
}

/// A conjugate pair treated like a representation of real type: one scalar per pair of copies.
pub struct RealBlock<'m>(pub &'m Model);
impl Representations for RealBlock<'_> {
    fn model(&self) -> &Model {
        self.0
    }
    fn block_size(&self, _: bool, a: usize, b: usize) -> usize {
        a * b
    }
    fn complex_block(&self, ring: &Ring, a: &Root, _: &Root) -> Matrix {
        Matrix::new(2, 2, |i, j| if i == j { a.clone() } else { ring.int(0) })
    }
}

/// One parameter per copy instead of one per pair of copies.
pub struct CopyCount<'m>(pub &'m Model);
impl Representations for CopyCount<'_> {
    fn model(&self) -> &Model {
        self.0
    }
    fn block_size(&self, complex: bool, a: usize, _: usize) -> usize {
        if complex { 2 * a } else { a }
    }
}

/// A character table with one wrong sign.
pub struct WrongSign<'m>(pub &'m Model);
impl Representations for WrongSign<'_> {
    fn model(&self) -> &Model {
        self.0
    }
    fn rows(&self) -> Vec<Row> {
        let mut rows = Reference(self.0).rows();
        let value = &mut rows[0].values[1];
        *value = self.0.ring.mul(value, &self.0.ring.int(-1));
        rows
    }
}
