//! Holonomy of one smooth connection in body coordinates.
//!
//! Reconstruction uses `g' = g ξ`, with `ξ = -A(s) s'`. The first leg
//! therefore multiplies on the left of the second. Contact transitions
//! require a separate model and must be handled before calling this code.

mod algebra;

pub use algebra::ConnectionAlgebra;

use crate::{LieError, LieGroup};
use fs_ad::{Dual64, Real};

/// One component of a connection, in the group's angular-first coordinates.
pub type AlgebraOf<G, S> = <<G as LieGroup>::Algebra as ConnectionAlgebra>::Coordinates<S>;

/// A smooth algebra-valued one-form. Column `i` maps shape velocity `s'_i`
/// to its contribution before the reconstruction minus sign. The generic
/// scalar lets the same implementation supply exact forward derivatives.
pub trait Connection<G: LieGroup>
where
    G::Algebra: ConnectionAlgebra,
{
    const SHAPE_DIM: usize;
    fn eval<S: Real>(&self, s: &[S]) -> Vec<AlgebraOf<G, S>>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ConnectionError {
    /// Shape vectors and the output of the connection have this arity.
    Dimension {
        expected: usize,
        actual: usize,
    },
    /// The two coordinates of the oriented area must be distinct and in range.
    Plane {
        i: usize,
        j: usize,
        dim: usize,
    },
    /// A closed path needs both endpoints and they must agree.
    OpenPath,
    /// A nonconstant coordinate has no representable interior sample.
    Resolution {
        axis: usize,
    },
    NonFinite,
    Group(LieError),
}

impl From<LieError> for ConnectionError {
    fn from(value: LieError) -> Self {
        Self::Group(value)
    }
}

impl core::fmt::Display for ConnectionError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Dimension { expected, actual } => write!(
                f,
                "connection expects {expected} components, received {actual}"
            ),
            Self::Plane { i, j, dim } => {
                write!(f, "invalid plane ({i}, {j}) in {dim} shape coordinates")
            }
            Self::OpenPath => f.write_str("holonomy requires an explicitly closed path"),
            Self::Resolution { axis } => write!(
                f,
                "shape coordinate {axis} cannot resolve the midpoint refinement"
            ),
            Self::NonFinite => {
                f.write_str("nonfinite shape, connection, derivative or displacement")
            }
            Self::Group(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ConnectionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Group(error) => Some(error),
            _ => None,
        }
    }
}

fn arity(expected: usize, actual: usize) -> Result<(), ConnectionError> {
    if actual == expected && expected > 0 {
        Ok(())
    } else {
        Err(ConnectionError::Dimension { expected, actual })
    }
}

fn shape(expected: usize, s: &[f64]) -> Result<(), ConnectionError> {
    arity(expected, s.len())?;
    if s.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(ConnectionError::NonFinite)
    }
}

fn finite<A: ConnectionAlgebra>(x: A) -> Result<A, ConnectionError> {
    if x.is_finite() {
        Ok(x)
    } else {
        Err(ConnectionError::NonFinite)
    }
}

/// Body-coordinate curvature on the oriented (i, j) plane.
/// The curl and bracket have opposite signs under right-ordered reconstruction.
/// Use `curvature_at` to obtain the partial derivatives from a connection.
#[must_use]
pub fn curvature_form<A: ConnectionAlgebra>(a_i: A, a_j: A, d_i_a_j: A, d_j_a_i: A) -> A {
    d_i_a_j
        .add_scaled(d_j_a_i, -1.)
        .add_scaled(a_i.bracket(a_j), -1.)
}

/// M7 reverses only the bracket term, keeping both partials unchanged.
#[cfg(feature = "testkit")]
#[must_use]
pub fn curvature_form_with_ops<A: ConnectionAlgebra>(
    a_i: A,
    a_j: A,
    d_i_a_j: A,
    d_j_a_i: A,
    ops: crate::testkit::Ops,
) -> A {
    // M6 swaps the arguments of every bracket, including the bracket
    // of two angular generators. M7 acts only on its coefficient here.
    let (a_i, a_j) = if ops.mutation() == Some(crate::testkit::MutationId::SwappedBracket) {
        (a_j, a_i)
    } else {
        (a_i, a_j)
    };
    curvature_form(
        a_i.scaled(f64::from((ops.curvature_bracket)(1))),
        a_j,
        d_i_a_j,
        d_j_a_i,
    )
}

/// Evaluate the antisymmetric table with one forward-dual sweep per
/// shape coordinate. The diagonal is exactly zero.
pub fn curvature_at<G: LieGroup>(
    conn: &impl Connection<G>,
    s: &[f64],
) -> Result<Vec<Vec<G::Algebra>>, ConnectionError>
where
    G::Algebra: ConnectionAlgebra,
{
    table(conn, s, curvature_form)
}

fn table<G: LieGroup, C: Connection<G>>(
    conn: &C,
    s: &[f64],
    form: impl Fn(G::Algebra, G::Algebra, G::Algebra, G::Algebra) -> G::Algebra,
) -> Result<Vec<Vec<G::Algebra>>, ConnectionError>
where
    G::Algebra: ConnectionAlgebra,
{
    let m = C::SHAPE_DIM;
    shape(m, s)?;
    let mut bases = Vec::with_capacity(m);
    let mut partials = Vec::with_capacity(m);
    let mut direction: Vec<_> = s.iter().map(|&x| Dual64::<1>::constant(x)).collect();
    for i in 0..m {
        direction[i].eps[0] = 1.;
        let field = conn.eval(&direction);
        direction[i].eps[0] = 0.;
        arity(m, field.len())?;
        let mut row = Vec::with_capacity(m);
        for component in &field {
            let base = finite(G::Algebra::project(component, |v: Dual64<1>| v.re))?;
            if i == 0 {
                bases.push(base);
            }
            row.push(finite(G::Algebra::project(component, |v: Dual64<1>| {
                v.eps[0]
            }))?);
        }
        partials.push(row);
    }
    // Both derivatives needed for an off-diagonal pair are read before
    // reusing the storage for the antisymmetric curvature entries.
    for i in 0..m {
        partials[i][i] = bases[i].scaled(0.);
        for j in i + 1..m {
            let value = finite(form(bases[i], bases[j], partials[i][j], partials[j][i]))?;
            partials[i][j] = value;
            partials[j][i] = value.scaled(-1.);
        }
    }
    Ok(partials)
}

fn area<G: LieGroup, C: Connection<G>>(
    conn: &C,
    s: &[f64],
    i: usize,
    j: usize,
    da: f64,
    form: impl Fn(G::Algebra, G::Algebra, G::Algebra, G::Algebra) -> G::Algebra,
) -> Result<G, ConnectionError>
where
    G::Algebra: ConnectionAlgebra,
{
    let dim = C::SHAPE_DIM;
    if i == j || i >= dim || j >= dim {
        return Err(ConnectionError::Plane { i, j, dim });
    }
    if !da.is_finite() {
        return Err(ConnectionError::NonFinite);
    }
    let k = table(conn, s, form)?[i][j];
    Ok(G::exp(finite(k.scaled(-da))?)?)
}

/// Leading displacement of a small positively oriented (i, j) loop.
/// This approximation can miss by over 10% even at unit side length.
/// For a finite cycle use the ordered product in [`holonomy`].
pub fn small_loop<G: LieGroup>(
    conn: &impl Connection<G>,
    s: &[f64],
    i: usize,
    j: usize,
    da: f64,
) -> Result<G, ConnectionError>
where
    G::Algebra: ConnectionAlgebra,
{
    area(conn, s, i, j, da, curvature_form)
}

/// Test the displacement through the same derivative and exponential paths.
#[cfg(feature = "testkit")]
pub fn small_loop_with_ops<G: LieGroup>(
    conn: &impl Connection<G>,
    s: &[f64],
    i: usize,
    j: usize,
    da: f64,
    ops: crate::testkit::Ops,
) -> Result<G, ConnectionError>
where
    G::Algebra: ConnectionAlgebra,
{
    area(conn, s, i, j, da, |a, b, c, d| {
        curvature_form_with_ops(a, b, c, d, ops)
    })
}

fn midpoint(a: &[f64], b: &[f64], out: &mut [f64]) -> Result<(), ConnectionError> {
    for (axis, ((slot, &x), &y)) in out.iter_mut().zip(a).zip(b).enumerate() {
        *slot = x.midpoint(y);
        if x != y && (*slot == x || *slot == y) {
            return Err(ConnectionError::Resolution { axis });
        }
    }
    Ok(())
}

fn advance<G: LieGroup>(
    conn: &impl Connection<G>,
    g: G,
    a: &[f64],
    b: &[f64],
    middle: &[f64],
) -> Result<G, ConnectionError>
where
    G::Algebra: ConnectionAlgebra,
{
    let field = conn.eval(middle);
    arity(a.len(), field.len())?;
    let mut velocity = G::Algebra::project(&field[0], |_: f64| 0.);
    for ((column, &from), &to) in field.iter().zip(a).zip(b) {
        let term = finite(G::Algebra::project(column, core::convert::identity::<f64>))?;
        velocity = finite(velocity.add_scaled(term, from - to))?;
    }
    Ok(g.compose_factor(G::exp(velocity)?)?)
}

/// Ordered midpoint reconstruction of a closed piecewise-linear path.
/// Returns (one exponential per segment, two exponentials per segment).
/// Later steps multiply on the right. Both evaluations sample the actual
/// connection, including for large and self-intersecting loops.
/// Recenter shape coordinates when a midpoint or quarter point would
/// round to an endpoint of a changing coordinate.
pub fn holonomy<G: LieGroup, C: Connection<G>>(
    conn: &C,
    path: &[impl AsRef<[f64]>],
) -> Result<(G, G), ConnectionError>
where
    G::Algebra: ConnectionAlgebra,
{
    for point in path {
        shape(C::SHAPE_DIM, point.as_ref())?;
    }
    if path.len() < 2 || path[0].as_ref() != path[path.len() - 1].as_ref() {
        return Err(ConnectionError::OpenPath);
    }
    let mut mid = vec![0.; C::SHAPE_DIM];
    let mut quarter = vec![0.; C::SHAPE_DIM];
    let (mut coarse, mut fine) = (G::identity(), G::identity());
    for edge in path.windows(2) {
        let (a, b) = (edge[0].as_ref(), edge[1].as_ref());
        midpoint(a, b, &mut mid)?;
        coarse = advance(conn, coarse, a, b, &mid)?;
        midpoint(a, &mid, &mut quarter)?;
        fine = advance(conn, fine, a, &mid, &quarter)?;
        midpoint(&mid, b, &mut quarter)?;
        fine = advance(conn, fine, &mid, b, &quarter)?;
    }
    Ok((coarse, fine))
}
