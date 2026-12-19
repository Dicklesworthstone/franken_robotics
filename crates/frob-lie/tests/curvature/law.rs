//! KA-254 compares the displacement with its local area approximation.
//! A relative error needs a nonzero leading term. Sample a neighbourhood
//! of two transverse generators and independent affine derivatives. The
//! generators have independent signs and magnitudes in [7/8,9/8], all
//! perturbations are bounded by 1/32, |s_i| <= 1/2, and 1/2 <= a,b <= 1.
//! Thus both the bracket and the leading displacement stay away from zero.
//! No draw is discarded and the relative bound is fixed before sampling.

use super::*;
use frob_lie::{
    LieError,
    connection::ConnectionAlgebra,
    testkit::{Case, Group, LawId, LawSpec, Residual, Scalar, run_law},
};
use std::sync::atomic::{AtomicU64, Ordering};

const MULTIPLIER: f64 = 8.;
type Triple = [f64; 3];

#[derive(Clone, Copy, Debug)]
struct Field([[[f64; 3]; 3]; 2]);
impl Field {
    fn columns<S: Real>(&self, s: &[S]) -> Vec<[S; 3]> {
        self.0
            .iter()
            .map(|[a, x, y]| {
                core::array::from_fn(|i| {
                    S::from_f64(a[i]) + S::from_f64(x[i]) * s[0] + S::from_f64(y[i]) * s[1]
                })
            })
            .collect()
    }
    fn bound(&self) -> f64 {
        MULTIPLIER
            * self
                .0
                .iter()
                .flatten()
                .flatten()
                .map(|v| v.abs())
                .fold(0., f64::max)
    }
}

impl Connection<So3> for Field {
    const SHAPE_DIM: usize = 2;
    fn eval<S: Real>(&self, s: &[S]) -> Vec<[S; 3]> {
        self.columns(s)
    }
}
impl Connection<Se2> for Field {
    const SHAPE_DIM: usize = 2;
    fn eval<S: Real>(&self, s: &[S]) -> Vec<[S; 3]> {
        self.columns(s)
    }
}

#[derive(Clone, Copy, Debug)]
struct Input {
    field: Field,
    base: [f64; 2],
    sides: [f64; 2],
}
impl Input {
    fn draw(case: Case) -> Self {
        let mut rng = case.stream(0, 31);
        let mut coefficients: [[[f64; 3]; 3]; 2] = core::array::from_fn(|_| {
            core::array::from_fn(|_| core::array::from_fn(|_| (rng.next_f64() - 0.5) / 16.))
        });
        for (i, column) in coefficients.iter_mut().enumerate() {
            let sign = if rng.next_f64() < 0.5 { -1. } else { 1. };
            column[0][i] = sign * (0.875 + 0.25 * rng.next_f64());
        }
        Self {
            field: Field(coefficients),
            base: core::array::from_fn(|_| rng.next_f64() - 0.5),
            sides: core::array::from_fn(|_| 0.5 + 0.5 * rng.next_f64()),
        }
    }
    fn path(&self, h: f64) -> [[f64; 2]; 5] {
        rectangle(h * self.sides[0], h * self.sides[1])
            .map(|[x, y]| [x + self.base[0], y + self.base[1]])
    }
}

trait Recorded: LieGroup {
    const GROUP: Group;
    fn coordinates(x: Self::Algebra) -> Triple;
    fn words(self) -> [f64; 4];
}
impl Recorded for So3 {
    const GROUP: Group = Group::So3;
    fn coordinates(x: Self::Algebra) -> Triple {
        [x.angular.x, x.angular.y, x.angular.z]
    }
    fn words(self) -> [f64; 4] {
        let q = self.as_quat();
        [q.w, q.x, q.y, q.z]
    }
}
impl Recorded for Se2 {
    const GROUP: Group = Group::Se2;
    fn coordinates(x: Self::Algebra) -> Triple {
        [x.angular, x.linear[0], x.linear[1]]
    }
    fn words(self) -> [f64; 4] {
        let [x, y] = self.translation();
        let [c, s] = self.unit_complex();
        [c, s, x, y]
    }
}

fn norm(x: Triple) -> f64 {
    (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt()
}

struct Trial {
    observed: [f64; 4],
    predicted: [f64; 4],
    relative: f64,
}

fn measure<G: Recorded>(input: &Input, h: f64) -> Result<Trial, ConnectionError>
where
    Field: Connection<G>,
    G::Algebra: ConnectionAlgebra,
{
    let path = input.path(h);
    let da = h * h * input.sides[0] * input.sides[1];
    let (g, _) = holonomy::<G, _>(&input.field, &path)?;
    let k = curvature_at::<G>(&input.field, &input.base)?[0][1];
    let expected = k.scaled(-da);
    let actual = G::log(g)?;
    let error = actual.add_scaled(expected, -1.);
    let relative = norm(G::coordinates(error)) / norm(G::coordinates(expected));
    if !relative.is_finite() {
        return Err(ConnectionError::NonFinite);
    }
    Ok(Trial {
        observed: g.words(),
        predicted: G::exp(expected)?.words(),
        relative,
    })
}

fn hex(values: impl IntoIterator<Item = f64>) -> String {
    let words = values
        .into_iter()
        .map(|v| format!(r#""{:016x}""#, v.to_bits()))
        .collect::<Vec<_>>()
        .join(",");
    format!("[{words}]")
}

fn witness<G: Recorded>(case: Case) -> String
where
    Field: Connection<G>,
    G::Algebra: ConnectionAlgebra,
{
    let input = Input::draw(case);
    let trial = |h| match measure::<G>(&input, h) {
        Ok(t) => format!(
            r#"{{"actual":{},"predicted":{},"relative":{}}}"#,
            hex(t.observed),
            hex(t.predicted),
            t.relative
        ),
        Err(e) => format!(r#"{{"error":"{e}"}}"#),
    };
    format!(
        r#"{{"index":{},"coefficients":{},"base":{},"sides":{},"loop":{},"half_loop":{},"full":{},"half":{}}}"#,
        case.index,
        hex(input.field.0.into_iter().flatten().flatten()),
        hex(input.base),
        hex(input.sides),
        hex(input.path(SIDE).into_iter().flatten()),
        hex(input.path(SIDE / 2.).into_iter().flatten()),
        trial(SIDE),
        trial(SIDE / 2.)
    )
}

fn campaign<G: Recorded>(complete: bool) -> bool
where
    Field: Connection<G>,
    G::Algebra: ConnectionAlgebra,
{
    let mut spec = LawSpec::new(LawId::CurvatureSign, G::GROUP, Scalar::F64);
    // run_law checks the exact Boolean predicate below. The separate,
    // dimensionless metrics use the named curvature bound, never ULPs.
    spec.tol_ulp = 0;
    if complete {
        spec.threads = 8;
        spec = spec.configured().unwrap();
    } else {
        spec.cases = 1024;
    }
    let worst = [const { AtomicU64::new(0) }; 5];
    let report = run_law(spec, |case| {
        let input = Input::draw(case);
        let run = |h| measure::<G>(&input, h);
        let (full, half) = match (run(SIDE), run(SIDE * 0.5)) {
            (Ok(a), Ok(b)) => (a.relative, b.relative),
            (Err(ConnectionError::Group(e)), _) | (_, Err(ConnectionError::Group(e))) => {
                return Err(e);
            }
            _ => return Ok(Residual::exact(0, 1)),
        };
        let constant = input.field.bound();
        let limit = constant * SIDE;
        let halving = (half / full - 0.5).abs();
        if !halving.is_finite() {
            return Ok(Residual::exact(0, 1));
        }
        let tests = [
            constant,
            full,
            half,
            halving,
            (full / limit).max(2. * half / limit).max(halving / limit),
        ];
        for (counter, x) in worst.iter().zip(tests) {
            counter.fetch_max(x.to_bits(), Ordering::Relaxed);
        }
        let ok = full < limit && half < limit * 0.5 && halving < limit;
        Ok::<Residual, LieError>(Residual::exact(u64::from(ok), 1))
    })
    .expect("valid curvature law configuration");
    let [constant, full, half, halving, scaled] = worst.map(|x| f64::from_bits(x.into_inner()));
    let bad = report
        .first_failure
        .map_or_else(|| "null".into(), |(i, _)| witness::<G>(Case::at(spec, i)));
    writeln!(std::io::stdout().lock(),
        r#"curvature_law {{"law":"CurvatureSign","known_answer":{},"group":"{:?}","cases":{},"partial":{},"seed":{},"thread_limit":{},"epsilon":{},"multiplier":{},"max_constant":{},"worst_relative":{},"half_relative":{},"halving_error":{},"worst_scaled":{},"passed":{},"first_failure":{},"wall_ns":{}}}"#,
        spec.id.known_answer(),G::GROUP,report.cases,report.partial(),spec.seed,spec.threads,SIDE,MULTIPLIER,
        constant,full,half,halving,scaled,report.passed(),bad,report.wall.as_nanos()).expect("record curvature measurements");
    report.passed()
}

#[test]
fn affine_curvature_and_halving() {
    let spatial = campaign::<So3>(false);
    let planar = campaign::<Se2>(false);
    assert!(spatial && planar);
}

#[test]
#[ignore = "full E0 budget via scripts/e2e/marrow_laws.sh --milestone m1 --suite curvature"]
fn curvature_law_1e6() {
    let spatial = campaign::<So3>(true);
    let planar = campaign::<Se2>(true);
    assert!(spatial && planar);
}
