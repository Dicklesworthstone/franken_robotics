#![forbid(unsafe_code)]

//! C-09.R1 to C-09.R8: representations, projectors and the Reynolds operator, in exact arithmetic.
//! Each law runs on the reference model of `support/c09_reps.rs` and on `frob_algebra::irreps`.
#[path = "support/c09_reps.rs"]
mod reps;

use frob_algebra::{
    SignedPermOp,
    irreps::{Characters, Group, RationalMatrix, RootSum},
};
use frob_core::json::{Limits, admit};
use frob_core::testkit::prop::{Gen, base_seed};
use reps::*;
use std::{array::from_fn, io::Write};

type Law = Result<(), String>;

macro_rules! ensure {
    ($ok:expr, $($why:tt)+) => {
        if !$ok {
            return Err(format!($($why)+));
        }
    };
}

/// `frob_algebra::irreps` behind the trait of the laws. Its elements have their own order.
struct Production<'g> {
    model: &'g Model,
    table: &'g Characters<'g>,
    group: &'g Group,
    /// The element of the model for each element of the group.
    names: Vec<usize>,
}

impl Production<'_> {
    fn action(&self, x: &Action) -> Action {
        self.names.iter().map(|k| x[*k].clone()).collect()
    }
    fn root(&self, x: &RootSum) -> Root {
        self.model.ring.sum(x.coefficients(), x.order())
    }
}

impl Representations for Production<'_> {
    fn model(&self) -> &Model {
        self.model
    }
    fn rows(&self) -> Vec<Row> {
        let place = |g: usize| self.names.iter().position(|k| *k == g).unwrap();
        let class: Vec<_> = (0..self.names.len())
            .map(|g| self.group.class_map()[place(g)])
            .collect();
        let rows = self.table.rows().iter();
        rows.map(|r| Row {
            degree: r.degree,
            values: class.iter().map(|k| self.root(&r.values[*k])).collect(),
            indicator: r.indicator.into(),
        })
        .collect()
    }
    fn projector(&self, action: &Action, row: usize) -> Matrix {
        let p = self.table.projector(&self.action(action), row).unwrap();
        let scale = (self.model.order() / p.denominator()) as i64;
        Matrix::new(p.dimension(), p.dimension(), |i, j| {
            let entry = p.numerator(i, j).map(|x| self.root(x));
            entry.unwrap_or_else(|| self.model.ring.int(0))
        })
        .scaled(scale)
    }
    fn reynolds(&self, input: &Action, output: &Action, w: &Map) -> Map {
        let w = RationalMatrix::new(w.rows, w.cols, w.num.clone(), w.den).unwrap();
        let (input, output) = (self.action(input), self.action(output));
        let mean = self.group.reynolds(&input, &output, &w).unwrap();
        let (rows, cols) = mean.shape();
        Map {
            rows,
            cols,
            num: mean.numerators().to_vec(),
            den: mean.denominator(),
        }
    }
    fn parameters(&self, input: &Action, output: &Action) -> Result<usize, String> {
        let count = self.table.count(&self.action(input), &self.action(output));
        let count = count.map_err(|e| e.to_string())?;
        // `reynolds_rank` counts orbits of channel pairs, so it does not repeat the character formula.
        assert_eq!(count.reynolds_rank, count.free_parameters);
        Ok(count.free_parameters)
    }
}

/// The trace of R on all matrices. R is idempotent (R4), so this is its rank.
fn rank(m: &Model, input: &Action, output: &Action) -> usize {
    let sum: i64 = input
        .iter()
        .zip(output)
        .map(|(a, b)| character(a) * character(b))
        .sum();
    assert_eq!(sum % m.order() as i64, 0);
    sum as usize / m.order()
}

/// Runs a law on the reference and on the production code. Returns the number of runs.
fn holds(m: &Model, law: impl Fn(&dyn Representations) -> Law) -> usize {
    law(&Reference(m)).unwrap_or_else(|e| panic!("reference, {:?}: {e}", m.family));
    let gens: Vec<_> = m.generators.iter().map(|g| m.natural[*g].clone()).collect();
    let group = Group::generated(&gens).unwrap();
    let names = group.elements().iter();
    let names = names.map(|x| m.natural.iter().position(|y| x == y).unwrap());
    let production = Production {
        model: m,
        table: &group.characters().unwrap(),
        names: names.collect(),
        group: &group,
    };
    assert_eq!(group.order(), m.order());
    law(&production).unwrap_or_else(|e| panic!("frob_algebra::irreps, {:?}: {e}", m.family));
    2
}

fn samples(name: &str, case: u64) -> Gen {
    let seed = std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().expect("decimal seed"));
    Gen::new(base_seed("frob-algebra", name, seed), case)
}

fn report(law: &str, text: &str) {
    writeln!(std::io::stdout().lock(), "c09_reps law={law} {text}").unwrap();
}

fn random_map(rng: &mut Gen, input: &Action, output: &Action) -> Map {
    let (rows, cols) = (output[0].perm.len(), input[0].perm.len());
    Map {
        rows,
        cols,
        num: (0..rows * cols)
            .map(|_| rng.i64_range(900, -99, 99))
            .collect(),
        den: rng.i64_range(901, 1, 60),
    }
}

/// Mirrors and turns of a robot on the joints of its legs: joint 0 of a leg is lateral, the others lift.
fn joints(
    m: &Model,
    legs: usize,
    flips: &[[i8; 2]],
    leg: impl Fn(usize, usize) -> usize,
) -> Action {
    assert_eq!(flips.len(), m.order());
    (0..m.order())
        .map(|g| {
            let perm = (0..3 * legs).map(|k| 3 * leg(g, k / 3) + k % 3).collect();
            let signs = (0..3 * legs)
                .map(|k| flips[g][usize::from(k % 3 != 0)])
                .collect();
            SignedPermOp { perm, signs }
        })
        .collect()
}

/// The joint channels of a tri-wheel cluster (C₃), a radial hexapod (D₆) and a quadruped (C₂ × C₂).
fn robots() -> Vec<(Model, Action)> {
    let cluster = Model::new(Family::cyclic(3));
    let hexapod = Model::new(Family::dihedral(6));
    let quadruped = Model::new(Family::Rotations {
        n: 2,
        mirror: false,
        product: true,
    });
    let turning = joints(&cluster, 3, &[[1, 1]; 3], |g, leg| (g + leg) % 3);
    let mirrored: Vec<_> = (0..12).map(|g| [if g < 6 { 1 } else { -1 }, 1]).collect();
    let radial = joints(&hexapod, 6, &mirrored, |g, leg| {
        hexapod.natural[g].perm[leg]
    });
    // Element 1 exchanges left and right, element 2 front and rear. Legs are 2·rear + right.
    let flips: [[i8; 2]; 4] = from_fn(|g| [1 - 2 * (g & 1) as i8, 1 - (g & 2) as i8]);
    let four = joints(&quadruped, 4, &flips, |g, leg| g ^ leg);
    vec![(cluster, turning), (hexapod, radial), (quadruped, four)]
}

fn r1(m: &Model, action: &Action) -> Law {
    for (g, row) in m.table.iter().enumerate() {
        for (h, gh) in row.iter().enumerate() {
            let product = compose(&action[g], &action[h]);
            ensure!(product == action[*gh], "ρ({g})·ρ({h}) is not ρ({gh})");
        }
    }
    Ok(())
}

#[test]
fn r1_homomorphism() {
    for (m, action) in robots() {
        r1(&m, &action).unwrap();
        let gens: Vec<_> = m.generators.iter().map(|g| m.natural[*g].clone()).collect();
        let group = Group::generated(&gens).unwrap();
        let named = |x: &Action| -> Action {
            let of = |op| m.natural.iter().position(|y| *y == op).unwrap();
            group
                .elements()
                .iter()
                .map(|op| x[of(op.clone())].clone())
                .collect()
        };
        assert_eq!(
            group.validate_action(&named(&action)).unwrap(),
            action[0].perm.len()
        );
        // One wrong sign anywhere breaks the law, and the production code refuses the action.
        for g in 0..m.order() {
            for channel in 0..action[0].perm.len() {
                let mut bad = action.clone();
                bad[g].signs[channel] *= -1;
                assert!(r1(&m, &bad).is_err());
                assert!(group.validate_action(&named(&bad)).is_err());
            }
        }
    }
}

fn r2(s: &dyn Representations) -> Law {
    let m = s.model();
    let rows = s.rows();
    let order = m.order();
    ensure!(
        rows.iter().map(|r| r.degree * r.degree).sum::<usize>() == order,
        "the squares of the degrees do not add up to {order}"
    );
    for (i, a) in rows.iter().enumerate() {
        ensure!(
            a.values[0] == m.ring.int(a.degree as i64),
            "χ{i}(1) is not the degree"
        );
        for (j, b) in rows.iter().enumerate() {
            let mut sum = m.ring.int(0);
            for (x, y) in a.values.iter().zip(&b.values) {
                m.ring.add(&mut sum, &m.ring.mul(x, &m.ring.conj(y)), 1);
            }
            let want = m.ring.int(if i == j { order as i64 } else { 0 });
            ensure!(
                sum == want,
                "characters {i} and {j} have the product {sum:?}/{order}"
            );
        }
    }
    Ok(())
}

#[test]
fn r2_character_orthonormality() {
    let mut runs = 0;
    let families = Family::gate_set();
    assert_eq!(families.len(), 49);
    for family in families {
        let m = Model::new(family);
        // The matrices are representations, so their traces are characters.
        for d in &m.irreps {
            for g in &m.generators {
                for h in 0..m.order() {
                    assert_eq!(d[*g].times(&m.ring, &d[h]), d[m.table[*g][h]]);
                }
            }
        }
        let sorted = |mut rows: Vec<Row>| {
            rows.sort_by(|a, b| a.values.cmp(&b.values));
            rows
        };
        runs += holds(&m, |s| {
            ensure!(
                sorted(s.rows()) == sorted(Reference(&m).rows()),
                "the table differs from the traces of the matrices"
            );
            r2(s)
        });
    }
    report("R2", &format!("groups=49 runs={runs}"));
    // Frobenius-Schur indicators of the fixtures: C₃ has one conjugate pair, D₃ is of real type.
    for (family, want) in [
        (Family::cyclic(3), [0, 0, 1]),
        (Family::dihedral(3), [1; 3]),
    ] {
        holds(&Model::new(family), |s| {
            let mut got: Vec<_> = s.rows().iter().map(|r| r.indicator).collect();
            got.sort_unstable();
            ensure!(got == want, "indicators {got:?}");
            Ok(())
        });
    }
}

fn r3(s: &dyn Representations, action: &Action) -> Law {
    let m = s.model();
    let order = m.order() as i64;
    let dim = action[0].perm.len();
    let all: Vec<_> = (0..s.rows().len())
        .map(|k| s.projector(action, k))
        .collect();
    let mut sum = all[0].scaled(0);
    for (i, p) in all.iter().enumerate() {
        ensure!(p.times(&m.ring, p) == p.scaled(order), "P{i}² is not P{i}");
        for (j, q) in all.iter().enumerate().filter(|(j, _)| *j != i) {
            ensure!(p.times(&m.ring, q).is_zero(), "P{i}·P{j} is not zero");
        }
        for (g, op) in action.iter().enumerate() {
            let moved = Matrix::new(dim, dim, |a, b| {
                let sign = i64::from(op.signs[a] * op.signs[b]);
                m.ring.mul(p.get(op.perm[a], op.perm[b]), &m.ring.int(sign))
            });
            ensure!(moved == *p, "P{i} does not commute with element {g}");
        }
        sum = sum.plus(&m.ring, p);
    }
    let whole = Matrix::new(dim, dim, |a, b| m.ring.int(if a == b { order } else { 0 }));
    ensure!(sum == whole, "the projectors do not add up to the identity");
    Ok(())
}

#[test]
fn r3_projectors() {
    let mut runs = 0;
    for family in Family::gate_set() {
        let m = Model::new(family);
        runs += holds(&m, |s| r3(s, &m.natural));
        if m.order() <= 12 {
            runs += holds(&m, |s| r3(s, &m.regular(1)));
        }
    }
    report("R3", &format!("groups=49 runs={runs}"));
}

/// tr(ρ(g)·P_χ) = m_χ·χ(g)
fn r3_trace(s: &dyn Representations, action: &Action) -> Law {
    let m = s.model();
    for (k, row) in s.rows().iter().enumerate() {
        let p = s.projector(action, k);
        let copies = (multiplicity(m, row, action) * m.order()) as i64;
        for (g, op) in action.iter().enumerate() {
            let mut trace = m.ring.int(0);
            for (i, (j, sign)) in op.perm.iter().zip(&op.signs).enumerate() {
                m.ring.add(&mut trace, p.get(i, *j), i64::from(*sign));
            }
            ensure!(
                trace == m.ring.mul(&row.values[g], &m.ring.int(copies)),
                "tr(ρ({g})·P{k}) is {trace:?}/{}, not {copies}/{}·{:?}",
                m.order(),
                m.order(),
                row.values[g]
            );
        }
    }
    Ok(())
}

#[test]
fn r3_restriction_character() {
    for n in [3, 5, 7] {
        let m = Model::new(Family::cyclic(n));
        holds(&m, |s| {
            let regular = m.regular(1);
            for row in s.rows() {
                ensure!(
                    multiplicity(&m, &row, &regular) == 1,
                    "not multiplicity free"
                );
            }
            r3_trace(s, &regular)
        });
    }
    let six = Model::new(Family::cyclic(6));
    holds(&six, |s| r3_trace(s, &six.natural));
    for (m, action) in robots() {
        holds(&m, |s| r3_trace(s, &action));
    }
}

/// v_j with ρ(r)·v_j = ζʲ·v_j is a fixed point of the projector that is labelled with χ(r) = ζʲ.
fn r3_modes(s: &dyn Representations) -> Law {
    let m = s.model();
    let n = m.order();
    let rows = s.rows();
    for j in 0..n {
        // ρ(r) sends site i to site i + 1, so the entry of site i is ζ^(−j·i).
        let mode = Matrix::new(n, 1, |i, _| m.ring.root((n - j) * i, n));
        let label = |r: &Row| r.values[1] == m.ring.root(j, n);
        let k = rows.iter().position(label).ok_or("a label is missing")?;
        let image = s.projector(&m.natural, k).times(&m.ring, &mode);
        ensure!(
            image == mode.scaled(n as i64),
            "P{k} does not keep the mode {j} of C{n}{}",
            if image.is_zero() {
                ", it returns 0"
            } else {
                ""
            }
        );
    }
    Ok(())
}

#[test]
fn r3_eigenvector() {
    for n in [3, 5, 7] {
        holds(&Model::new(Family::cyclic(n)), r3_modes);
    }
}

/// The independently generated table on file, in the notation of `RootSum`: "-1-z", "z^2".
fn on_file(n: usize) -> Vec<Vec<String>> {
    let name = format!("../../tests/fixtures/oracle/characters/C{n}.json");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    let doc = admit(&bytes, &Limits::default()).unwrap();
    let payload = doc.value().get("payload").unwrap();
    let list = |x: &frob_core::json::Spanned<'_>, key: &str| -> Vec<String> {
        let values = x.get(key).unwrap().as_array().unwrap();
        values
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect()
    };
    // Class k of the file is the k-th power of the generator.
    let classes = payload.get("classes").unwrap().as_array().unwrap();
    for (k, class) in classes.iter().enumerate() {
        assert_eq!(class.get("word").unwrap().as_array().unwrap().len(), k);
    }
    let rows = payload.get("rows").unwrap().as_array().unwrap();
    rows.iter().map(|r| list(r, "values")).collect()
}

fn text(x: &Root) -> String {
    let mut out = String::new();
    for (k, c) in x.iter().enumerate().filter(|(_, c)| **c != 0) {
        out += if *c < 0 {
            "-"
        } else if out.is_empty() {
            ""
        } else {
            "+"
        };
        if k == 0 || c.abs() != 1 {
            out += &c.abs().to_string();
        }
        out += &match k {
            0 => String::new(),
            1 => "z".to_owned(),
            _ => format!("z^{k}"),
        };
    }
    if out.is_empty() { "0".to_owned() } else { out }
}

/// Entry (r^k·e₀, e₀) of |Γ|·P_χ is χ(r^k)*, which is χ(r^(n−k)) in the table on file.
fn r3_table(s: &dyn Representations) -> Law {
    let m = s.model();
    let n = m.order();
    let rows = s.rows();
    for values in on_file(n) {
        let label = |r: &Row| r.values.iter().map(text).collect::<Vec<_>>() == values;
        let k = rows
            .iter()
            .position(label)
            .ok_or(format!("no character {values:?}"))?;
        let p = s.projector(&m.natural, k);
        for g in 0..n {
            let (got, want) = (text(p.get(g, 0)), &values[(n - g) % n]);
            ensure!(
                got == *want,
                "P{k} of C{n} has {got} at ({g}, 0), the table says {want}"
            );
        }
    }
    Ok(())
}

#[test]
fn r3_oracle_table() {
    for n in [3, 5, 7] {
        holds(&Model::new(Family::cyclic(n)), r3_table);
    }
}

/// R(R(W)) = R(W), and ρ_out(g)·R(W) = R(W)·ρ_in(g) for every g.
fn r4(s: &dyn Representations, input: &Action, output: &Action, w: &Map) -> Law {
    let mean = s.reynolds(input, output, w);
    ensure!(
        s.reynolds(input, output, &mean) == mean,
        "a second average moves R(W)"
    );
    for (g, (a, b)) in input.iter().zip(output).enumerate() {
        for i in 0..w.rows {
            for j in 0..w.cols {
                let sign = i64::from(a.signs[j] * b.signs[i]);
                ensure!(
                    mean.num[b.perm[i] * w.cols + a.perm[j]] == sign * mean.num[i * w.cols + j],
                    "element {g} moves entry ({i}, {j}) of R(W)"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn r4_reynolds_projection() {
    let mut runs = 0;
    for (case, family) in Family::gate_set().into_iter().enumerate() {
        let m = Model::new(family);
        let mut rng = samples("r4_reynolds_projection", case as u64);
        let (input, output) = (m.channels(&mut rng, 0), m.natural.clone());
        let maps: Vec<_> = (0..100)
            .map(|_| random_map(&mut rng, &input, &output))
            .collect();
        runs += 100
            * holds(&m, |s| {
                maps.iter().try_for_each(|w| r4(s, &input, &output, w))
            });
    }
    report("R4", &format!("groups=49 averages={runs}"));
}

/// The formula against the exact rank, and every equivariant map is its own average.
fn r5(s: &dyn Representations, input: &Action, output: &Action) -> Law {
    let maps = orbit_maps(input, output);
    let found = s.parameters(input, output)?;
    ensure!(
        found == maps.len(),
        "{found} parameters for a commutant of dimension {}",
        maps.len()
    );
    for w in &maps {
        ensure!(
            s.reynolds(input, output, w) == *w,
            "an equivariant map changes under R"
        );
    }
    Ok(())
}

/// E_pq = (d/|Γ|)·Σ D_pq(g)*·ρ(g), scaled by |Γ|: moves coordinate q of every copy of D to coordinate p.
fn transfer(m: &Model, d: &[Matrix], p: usize, q: usize, action: &Action) -> Matrix {
    let dim = action[0].perm.len();
    let mut out = Matrix::new(dim, dim, |_, _| m.ring.int(0));
    for (op, x) in action.iter().zip(d) {
        let w = m.ring.conj(x.get(p, q));
        for (i, (j, s)) in op.perm.iter().zip(&op.signs).enumerate() {
            m.ring.add(
                &mut out.at[j * dim + i],
                &w,
                i64::from(*s) * d[0].rows as i64,
            );
        }
    }
    out
}

/// The maps with one free block per constituent, Σ_χ Σ_p E_p1·Θ_χ·E_p1*, are the image of R. Any blocks
/// give an equivariant map, and R(W) is the map with the blocks Θ_χ = d⁻¹·Σ_q E_1q·W·E_1q*.
fn r5_blocks(m: &Model, input: &Action, output: &Action, w: &Map) -> Law {
    let ring = &m.ring;
    let dense = Matrix::new(w.rows, w.cols, |i, j| ring.int(w.num[i * w.cols + j]));
    let order = m.order() as i64;
    let mut sum = dense.scaled(0);
    for d in &m.irreps {
        let size = d[0].rows;
        let sides = |p, q| [output, input].map(|x| transfer(m, d, p, q, x));
        let mut theta = dense.scaled(0);
        for q in 0..size {
            let [l, r] = sides(0, q);
            let part = l.times(ring, &dense).times(ring, &r.star(ring));
            theta = theta.plus(ring, &part);
        }
        let mut image = dense.scaled(0);
        for p in 0..size {
            let [l, r] = sides(p, 0);
            let part = l.times(ring, &theta).times(ring, &r.star(ring));
            image = image.plus(ring, &part);
        }
        for (g, (a, b)) in input.iter().zip(output).enumerate() {
            for i in 0..w.rows {
                for j in 0..w.cols {
                    let sign = ring.int(i64::from(a.signs[j] * b.signs[i]));
                    ensure!(
                        *image.get(b.perm[i], a.perm[j]) == ring.mul(&sign, image.get(i, j)),
                        "a block map does not commute with element {g}"
                    );
                }
            }
        }
        // Common denominator of all constituents: |Γ|⁴·12, as every degree divides 12.
        sum = sum.plus(ring, &image.scaled(12 / size as i64));
    }
    let mean = Reference(m).reynolds(input, output, w);
    for (x, y) in sum.at.iter().zip(&mean.num) {
        // `mean` has the denominator |Γ|·w.den and `sum` the denominator 12·|Γ|⁴·w.den.
        ensure!(
            *x == ring.int(y * 12 * order.pow(3)),
            "R(W) is not the map with the blocks of W"
        );
    }
    Ok(())
}

#[test]
fn r5_commutant_dimension() {
    let (mut runs, mut widest, mut empty, mut blocks) = (0, 0, 0, 0);
    for (case, family) in Family::gate_set().into_iter().enumerate() {
        let m = Model::new(family);
        let mut rng = samples("r5_commutant_dimension", case as u64);
        let pairs: Vec<_> = (0..100)
            .map(|k| {
                (
                    m.channels(&mut rng, 1000 * k),
                    m.channels(&mut rng, 1000 * k + 500),
                )
            })
            .collect();
        for (input, output) in &pairs {
            r1(&m, input).unwrap();
            let maps = orbit_maps(input, output).len();
            assert_eq!(rank(&m, input, output), maps);
            widest = widest.max(maps);
            empty += usize::from(maps == 0);
            let w = random_map(&mut rng, input, output);
            r5_blocks(&m, input, output, &w).unwrap();
            blocks += 1;
        }
        runs += 100 * holds(&m, |s| pairs.iter().try_for_each(|(a, b)| r5(s, a, b)));
    }
    assert!(widest > 9 && empty > 0, "widest={widest} empty={empty}");
    report(
        "R5",
        &format!("groups=49 counts={runs} widest={widest} empty={empty} block_maps={blocks}"),
    );
}

/// ⅔·[u v]·B·[u v]ᵀ with u = (cos 2πk/3) and v = (sin 2πk/3), scaled by 6 into Z[ζ₁₂].
fn plane(ring: &Ring, block: &Matrix) -> Matrix {
    // 2·cos = 2, −1, −1 and 2·sin = 0, √3, −√3 with √3 = ζ + ζ⁻¹.
    let root3 = ring.sum(&[0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1], 12);
    let basis = Matrix::new(3, 2, |k, c| match (k, c) {
        (0, 0) => ring.int(2),
        (_, 0) => ring.int(-1),
        (0, _) => ring.int(0),
        _ => ring.mul(&root3, &ring.int(if k == 1 { 1 } else { -1 })),
    });
    basis.times(ring, block).times(ring, &basis.star(ring))
}

/// Σ_g ρ(g)·W·ρ(g)⁻¹ for the turn of three legs, which is three times the average.
fn turned(ring: &Ring, w: &Matrix) -> Matrix {
    let mut sum = w.scaled(0);
    for g in 0..3 {
        let moved = Matrix::new(3, 3, |i, j| w.get((i + g) % 3, (j + g) % 3).clone());
        sum = sum.plus(ring, &moved);
    }
    sum
}

fn r6(s: &dyn Representations) -> Law {
    let ring = Ring::new(12);
    let root3 = ring.sum(&[0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1], 12);
    let mut rng = samples("r6_complex_block_equals_average", 0);
    for case in 0..1000 {
        // Coefficients in Z[√3], so that the block reaches every rational circulant.
        let [a, b] = from_fn(|_| {
            let mut x = ring.int(rng.i64_range(0, -40, 40));
            ring.add(&mut x, &root3, rng.i64_range(1, -40, 40));
            x
        });
        let dense = plane(&ring, &s.complex_block(&ring, &a, &b));
        ensure!(
            turned(&ring, &dense) == dense.scaled(3),
            "block {case} is not its average"
        );
        // A circulant with the first column c is t·J/3 plus the block a = c₀ − (c₁+c₂)/2, b = √3·(c₁−c₂)/2.
        let c: [i64; 3] = from_fn(|_| rng.i64_range(2, -40, 40));
        let two_a = ring.int(2 * c[0] - c[1] - c[2]);
        let two_b = ring.mul(&root3, &ring.int(c[1] - c[2]));
        let part = plane(&ring, &s.complex_block(&ring, &two_a, &two_b));
        let all = Matrix::new(3, 3, |_, _| ring.int(4 * c.iter().sum::<i64>()));
        let want = Matrix::new(3, 3, |i, j| ring.int(12 * c[(i + 3 - j) % 3]));
        ensure!(
            part.plus(&ring, &all) == want,
            "the circulant of {c:?} is not reached"
        );
    }
    Ok(())
}

/// x ↦ (x₂ − x₃, x₃ − x₁, x₁ − x₂) turns with the legs but has no mirror image.
fn antisymmetric(s: &dyn Representations) -> Law {
    let ring = Ring::new(12);
    let root3 = ring.sum(&[0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1], 12);
    let want = Matrix::new(3, 3, |i, j| ring.int([0, 6, -6][(j + 3 - i) % 3]));
    let b = ring.mul(&root3, &ring.int(-1));
    let got = plane(&ring, &s.complex_block(&ring, &ring.int(0), &b));
    ensure!(
        got == want,
        "the antisymmetric circulant is not representable"
    );
    Ok(())
}

#[test]
fn r6_complex_block_equals_average() {
    let m = Model::new(Family::cyclic(3));
    for law in [r6, antisymmetric] {
        law(&Reference(&m)).unwrap();
        law(&RealBlock(&m)).unwrap_err();
    }
    // The map is equivariant under C₃ and not under D₃.
    let map = Map {
        rows: 3,
        cols: 3,
        num: vec![0, 1, -1, -1, 0, 1, 1, -1, 0],
        den: 1,
    };
    holds(&m, |s| {
        ensure!(
            s.reynolds(&m.natural, &m.natural, &map) == map,
            "C₃ moves the map"
        );
        Ok(())
    });
    let d3 = Model::new(Family::dihedral(3));
    let legs: Action = d3
        .natural
        .iter()
        .map(|op| SignedPermOp {
            perm: op.perm[..3].to_vec(),
            signs: vec![1; 3],
        })
        .collect();
    holds(&d3, |s| {
        let mean = s.reynolds(&legs, &legs, &map);
        ensure!(mean.num == [0; 9], "D₃ keeps a part of the map");
        ensure!(
            s.parameters(&legs, &legs)? == 2,
            "D₃ has two parameters on three legs"
        );
        Ok(())
    });
}

fn r7(s: &dyn Representations) -> Law {
    let m = s.model();
    let rows = s.rows();
    let k = rows.iter().position(|r| r.degree == 2).ok_or("no plane")?;
    ensure!(rows[k].indicator == -1, "ι is {}", rows[k].indicator);
    match s.parameters(&m.natural, &m.natural) {
        Ok(n) => Err(format!("a quaternionic constituent got {n} parameters")),
        Err(e) => {
            let want = [
                "FROB-REF-214",
                "order 8",
                &format!("character {k} "),
                "indicator -1",
            ];
            ensure!(want.iter().all(|w| e.contains(w)), "{e}");
            Ok(())
        }
    }
}

#[test]
fn r7_quaternionic_refused() {
    let m = Model::new(Family::Q8);
    holds(&m, r2);
    holds(&m, r7);
}

/// P_χ·R(W)·P_ψ = 0 between different constituents.
fn r8(s: &dyn Representations, input: &Action, output: &Action, w: &Map) -> Law {
    let m = s.model();
    let mean = s.reynolds(input, output, w);
    let dense = Matrix::new(w.rows, w.cols, |i, j| m.ring.int(mean.num[i * w.cols + j]));
    let rows = s.rows().len();
    let sides = [output, input].map(|x| (0..rows).map(|k| s.projector(x, k)).collect::<Vec<_>>());
    for (i, l) in sides[0].iter().enumerate() {
        let left = l.times(&m.ring, &dense);
        for (j, r) in sides[1].iter().enumerate().filter(|(j, _)| *j != i) {
            ensure!(
                left.times(&m.ring, r).is_zero(),
                "R(W) mixes the constituents {j} and {i}"
            );
        }
    }
    Ok(())
}

#[test]
fn r8_block_diagonal() {
    for (case, (m, action)) in robots().into_iter().enumerate() {
        let mut rng = samples("r8_block_diagonal", case as u64);
        let maps: Vec<_> = (0..20)
            .map(|_| random_map(&mut rng, &action, &action))
            .collect();
        holds(&m, |s| {
            maps.iter().try_for_each(|w| r8(s, &action, &action, w))
        });
        // Without the average a random map does mix them.
        let raw = |s: &dyn Representations| {
            struct Raw<'m>(&'m Model);
            impl Representations for Raw<'_> {
                fn model(&self) -> &Model {
                    self.0
                }
                fn reynolds(&self, _: &Action, _: &Action, w: &Map) -> Map {
                    w.clone()
                }
            }
            r8(&Raw(s.model()), &action, &action, &maps[0])
        };
        raw(&Reference(&m)).unwrap_err();
    }
}

/// The hand pilot: a group, copies of a channel space, and the parameters of its square maps.
fn pilots() -> [(&'static str, Model, usize, usize); 4] {
    let product = Family::Rotations {
        n: 2,
        mirror: false,
        product: true,
    };
    [
        ("C3 on three legs", Model::new(Family::cyclic(3)), 0, 3),
        (
            "C2 x C2 regular, 64 copies",
            Model::new(product),
            64,
            16_384,
        ),
        ("D6 on six legs", Model::new(Family::dihedral(6)), 0, 4),
        ("C2 on two legs", Model::new(Family::cyclic(2)), 0, 2),
    ]
}

fn pilot_space(m: &Model, copies: usize) -> Action {
    if copies > 0 {
        return m.regular(copies);
    }
    let Family::Rotations { n, .. } = m.family else {
        unreachable!()
    };
    let legs = m.natural.iter();
    legs.map(|op| SignedPermOp {
        perm: op.perm[..n].to_vec(),
        signs: vec![1; n],
    })
    .collect()
}

#[test]
fn hand_pilot() {
    for (name, m, copies, want) in pilots() {
        let space = pilot_space(&m, copies);
        assert_eq!(orbit_maps(&space, &space).len(), want, "{name}");
        assert_eq!(rank(&m, &space, &space), want, "{name}");
        holds(&m, |s| {
            let got = s.parameters(&space, &space)?;
            ensure!(got == want, "{name}: {got} parameters, not {want}");
            Ok(())
        });
        let width = space[0].perm.len();
        report(
            "hand_pilot",
            &format!("dimension={want} of={} case=\"{name}\"", width * width),
        );
    }
}

/// Idempotence, orthogonality and the sum say nothing about the label of a projector, so a missing conjugate
/// passes them. Three other checks catch it, on every cyclic group with a character that is not real.
#[test]
fn missing_conjugate_is_caught_by_three_fixtures() {
    for n in [3, 5, 7] {
        let m = Model::new(Family::cyclic(n));
        let bad = NoConjugate(&m);
        r3(&bad, &m.natural).unwrap();
        r3(&bad, &m.regular(1)).unwrap();
        let caught = [
            r3_trace(&bad, &m.regular(1)),
            r3_modes(&bad),
            r3_table(&bad),
        ];
        for (fixture, result) in ["trace", "mode", "table"].iter().zip(caught) {
            let why = result.expect_err(fixture);
            report(
                "control",
                &format!("missing_conjugate C{n} {fixture}: {why}"),
            );
        }
        assert!(r3_modes(&bad).unwrap_err().ends_with("it returns 0"));
    }
    // It does no harm to real characters, so no group of this kind can show it.
    for family in [Family::dihedral(6), Family::S4] {
        let m = Model::new(family);
        r3_trace(&NoConjugate(&m), &m.natural).unwrap();
    }
}

#[test]
fn other_controls_are_caught() {
    let [c3, quad, d6, c2] = pilots().map(|(_, m, copies, _)| {
        let space = pilot_space(&m, copies);
        (m, space)
    });
    let map = |m: &Model, space: &Action| {
        random_map(
            &mut samples("other_controls_are_caught", m.order() as u64),
            space,
            space,
        )
    };
    for (m, _) in [&c3, &quad, &d6, &c2] {
        r2(&WrongSign(m)).unwrap_err();
    }
    // A conjugate pair with one scalar: two parameters instead of three. Real characters hide it.
    assert_eq!(RealBlock(&c3.0).parameters(&c3.1, &c3.1), Ok(2));
    r5(&RealBlock(&c3.0), &c3.1, &c3.1).unwrap_err();
    r5(&RealBlock(&d6.0), &d6.1, &d6.1).unwrap();
    // One parameter per copy: 256 instead of 16,384 for 64 regular copies.
    assert_eq!(CopyCount(&quad.0).parameters(&quad.1, &quad.1), Ok(256));
    // ρ_in(g) in place of its inverse shows only where an element is not its own inverse.
    for (m, space) in [&c3, &d6] {
        r4(&NoInverse(m), space, space, &map(m, space)).unwrap_err();
    }
    r4(&NoInverse(&c2.0), &c2.1, &c2.1, &map(&c2.0, &c2.1)).unwrap();
}
