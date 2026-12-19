//! Signed finite-group orbit averages for the final affine layer only.
//! The raw inputs and the targets must each have an independently
//! observed action on source validation orbits. An exact identity or
//! intertwining frozen tanh map licenses transforming sufficient statistics.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use frob_algebra::{AlgebraError, DEFAULT_SYMMETRY_TOL, DenseMatrix, PreparedAction};
pub use frob_algebra::{BlockPolicy, DenseReason, FiniteGroup, GroupAction, SignedPermOp};

use super::{LinearPolicy, PolicyError};

#[derive(Debug, Clone, PartialEq)]
pub enum FitError {
    Algebra(AlgebraError),
    Policy(PolicyError),
    Layout,
    Context,
    Witness,
    Validation,
    Split,
    Empty,
    Penalty,
    NonFinite,
    NotPositiveDefinite,
    Equivariance,
}

impl From<AlgebraError> for FitError {
    fn from(err: AlgebraError) -> Self {
        Self::Algebra(err)
    }
}
impl From<PolicyError> for FitError {
    fn from(err: PolicyError) -> Self {
        Self::Policy(err)
    }
}

impl std::fmt::Display for FitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "orbit readout: {self:?}")
    }
}
impl std::error::Error for FitError {}

/// Samples have already been expressed in the declared channel units.
/// Permutations must preserve each channel's conversion to base units.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    pub name: String,
    pub unit: String,
    pub scale: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Channels {
    pub layout: Vec<Channel>,
    /// Identity first, then the same named elements in GroupAction order
    /// for the observations, features, validation views and labels.
    pub elements: Vec<String>,
    pub action: GroupAction,
}

fn distinct<'a>(mut names: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = BTreeSet::new();
    names.all(|n| !n.trim().is_empty() && seen.insert(n))
}

impl Channels {
    fn validate(&self) -> Result<(), FitError> {
        let a = &self.action;
        a.validate()?;
        if a.dim == 0
            || a.dim != self.layout.len()
            || self.elements.len() != a.ops.len()
            || self.elements[0] != "e"
            || !distinct(self.elements.iter().map(String::as_str))
            || !distinct(self.layout.iter().map(|c| c.name.as_str()))
        {
            return Err(FitError::Layout);
        }
        for (i, c) in self.layout.iter().enumerate() {
            if c.unit.trim().is_empty()
                || !c.scale.is_finite()
                || c.scale <= 0.0
                || a.ops.iter().any(|op| {
                    let other = &self.layout[op.perm[i]];
                    other.unit != c.unit || other.scale != c.scale
                })
            {
                return Err(FitError::Layout);
            }
        }
        Ok(())
    }
}

/// No arbitrary callback: an affine intertwiner and coordinatewise odd
/// nonlinearity commute with signed permutations, including fixed points.
#[derive(Debug, Clone, PartialEq)]
pub enum Features {
    Identity,
    FrozenTanh(LinearPolicy),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Context {
    pub source: String,
    pub observations: Channels,
    pub features: Channels,
    pub targets: Channels,
    pub map: Features,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub input: Vec<f64>,
    pub target: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceOrbit {
    pub context: String,
    /// All views in declared order, including the original. These come
    /// from the source supervisor, independently of the proposed maps.
    pub views: Vec<(String, Sample)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intercept {
    None,
    Penalized,
    Free,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Ordinary,
    Analytic,
    Schur,
}

fn transform(op: &SignedPermOp, x: &[f64]) -> Vec<f64> {
    let mut y = vec![0.0; x.len()];
    for (i, &j) in op.perm.iter().enumerate() {
        y[j] = f64::from(op.signs[i]) * x[i];
    }
    y
}

fn finite(x: &[f64], d: usize) -> Result<(), FitError> {
    if x.len() != d {
        return Err(FitError::Layout);
    }
    if x.iter().any(|v| !v.is_finite()) {
        return Err(FitError::NonFinite);
    }
    Ok(())
}

fn check_pair(x: &[f64], y: &[f64]) -> Result<(), FitError> {
    if x.len() != y.len()
        || x.iter().zip(y).any(|(a, b)| {
            !(a - b).is_finite() || (a - b).abs() > 1e-12 * (1.0 + a.abs().max(b.abs()))
        })
    {
        return Err(FitError::Validation);
    }
    Ok(())
}

fn intertwining(p: &LinearPolicy, r: &GroupAction, s: &GroupAction) -> Result<f64, FitError> {
    if p.in_dim != r.dim || p.out_dim != s.dim {
        return Err(FitError::Layout);
    }
    finite(&p.weights, r.dim * s.dim)?;
    finite(&p.bias, s.dim)?;
    let mut defect = 0.0_f64;
    for (a, b) in r.ops.iter().zip(&s.ops) {
        for (i, &dst) in b.perm.iter().enumerate() {
            defect = defect.max((p.bias[dst] - f64::from(b.signs[i]) * p.bias[i]).abs());
            for (j, &col) in a.perm.iter().enumerate() {
                let expected = f64::from(b.signs[i] * a.signs[j]) * p.weights[i * r.dim + j];
                defect = defect.max((p.weights[dst * r.dim + col] - expected).abs());
            }
        }
    }
    Ok(defect)
}

impl Context {
    fn validate(&self) -> Result<(), FitError> {
        if self.source.trim().is_empty() {
            return Err(FitError::Context);
        }
        for channels in [&self.observations, &self.features, &self.targets] {
            channels.validate()?;
            if channels.action.group != self.observations.action.group
                || channels.elements != self.observations.elements
            {
                return Err(FitError::Layout);
            }
        }
        match &self.map {
            Features::Identity if self.observations != self.features => Err(FitError::Witness),
            Features::FrozenTanh(p)
                if intertwining(p, &self.observations.action, &self.features.action)? != 0.0 =>
            {
                Err(FitError::Witness)
            }
            _ => Ok(()),
        }
    }

    fn extract(&self, x: &[f64]) -> Result<Vec<f64>, FitError> {
        finite(x, self.observations.action.dim)?;
        match &self.map {
            Features::Identity => Ok(x.to_vec()),
            Features::FrozenTanh(p) => {
                let mut y = p.forward(x)?;
                y.iter_mut().for_each(|v| *v = v.tanh());
                Ok(y)
            }
        }
    }
}

fn key(x: &[f64]) -> Vec<u64> {
    x.iter()
        .map(|v| if *v == 0.0 { 0 } else { v.to_bits() })
        .collect()
}

// The minimum is identical under every group element, even if the
// observed mirror differs slightly from its predicted value. Hold out
// each observed orbit in full, including inverses of rounded views.
fn orbit_key(action: &GroupAction, x: &[f64]) -> Vec<u64> {
    action
        .ops
        .iter()
        .skip(1)
        .fold(key(x), |least, op| least.min(key(&transform(op, x))))
}

fn verify_source(
    context: &Context,
    validation: &[SourceOrbit],
) -> Result<BTreeSet<Vec<u64>>, FitError> {
    let order = context.observations.elements.len();
    if validation.is_empty() {
        return Err(FitError::Validation);
    }
    let mut held = BTreeSet::new();
    for orbit in validation {
        if orbit.context != context.source || orbit.views.len() != order {
            return Err(FitError::Validation);
        }
        let x = &orbit.views[0].1;
        let features = context.extract(&x.input)?;
        finite(&x.target, context.targets.action.dim)?;
        for (g, (name, y)) in orbit.views.iter().enumerate() {
            if *name != context.observations.elements[g] {
                return Err(FitError::Validation);
            }
            finite(&y.target, context.targets.action.dim)?;
            let hidden = if g == 0 {
                features.clone()
            } else {
                context.extract(&y.input)?
            };
            let expected = transform(&context.observations.action.ops[g], &x.input);
            check_pair(&expected, &y.input)?;
            check_pair(
                &transform(&context.features.action.ops[g], &features),
                &hidden,
            )?;
            check_pair(
                &transform(&context.targets.action.ops[g], &x.target),
                &y.target,
            )?;
            if g == 0 || y.input != expected {
                held.insert(orbit_key(&context.observations.action, &y.input));
            }
        }
    }
    separating(&context.observations, validation, false)?;
    separating(&context.targets, validation, true)?;
    Ok(held)
}

fn extend(r: &GroupAction, intercept: Intercept) -> Result<GroupAction, FitError> {
    if intercept == Intercept::None {
        return Ok(r.clone());
    }
    let mut ops = r.ops.clone();
    for op in &mut ops {
        op.perm.push(r.dim);
        op.signs.push(1);
    }
    Ok(GroupAction::new(r.group, r.dim + 1, ops)?)
}

fn check_penalty(r: &GroupAction, weights: &[f64]) -> Result<(), FitError> {
    if weights.len() != r.dim
        || weights.iter().enumerate().any(|(i, &v)| {
            !v.is_finite() || v < 0.0 || r.ops.iter().any(|op| weights[op.perm[i]] != v)
        })
    {
        return Err(FitError::Penalty);
    }
    Ok(())
}

// Calibration must distinguish all admissible signed permutations.
// Require a strict margin above the pair error budget. Merely comparing
// the bit patterns would let rounding noise license a swapped action.
fn separating(channels: &Channels, rows: &[SourceOrbit], targets: bool) -> Result<(), FitError> {
    let value = |row: &SourceOrbit, i: usize| {
        let first = &row.views[0].1;
        if targets {
            first.target[i]
        } else {
            first.input[i]
        }
    };
    for (i, c) in channels.layout.iter().enumerate() {
        for (j, other) in channels.layout[..=i].iter().enumerate() {
            if c.unit != other.unit || c.scale != other.scale {
                continue;
            }
            for sign in [-1.0, 1.0] {
                if i == j && sign == 1.0 {
                    continue;
                }
                if !rows.iter().any(|row| {
                    let a = value(row, i);
                    let b = value(row, j);
                    (a - sign * b).abs() > 4e-12 * (1.0 + a.abs().max(b.abs()))
                }) {
                    return Err(FitError::Validation);
                }
            }
        }
    }
    Ok(())
}

/// A fixed source contract and penalty survive prefix snapshots. The
/// validation set is held out of training in every allowed orientation.
#[derive(Debug)]
pub struct VerifiedReadout {
    context: Context,
    augmented: GroupAction,
    intercept: Intercept,
    penalty: Vec<f64>,
    held: BTreeSet<Vec<u64>>,
    validation_calls: usize,
    verification: Duration,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UpdateCost {
    pub originals: usize,
    pub feature_calls: usize,
    pub extraction: Duration,
    pub accumulation: Duration,
}

#[derive(Debug, Clone)]
pub struct Readout {
    pub policy: LinearPolicy,
    pub method: Method,
    pub originals: usize,
    pub virtual_examples: usize,
    pub feature_calls: usize,
    pub isotypic_ranks: Vec<usize>,
    pub factor_dims: Vec<usize>,
    pub dense_fallback: Option<DenseReason>,
    pub defect: f64,
    pub averaging: Duration,
    pub preparation: Duration,
    pub solve: Duration,
}

impl VerifiedReadout {
    pub fn new(
        context: Context,
        lambda: f64,
        intercept: Intercept,
        source_validation: &[SourceOrbit],
    ) -> Result<Self, FitError> {
        let start = Instant::now();
        if !lambda.is_finite() || lambda <= 0.0 {
            return Err(FitError::Penalty);
        }
        context.validate()?;
        let held = verify_source(&context, source_validation)?;
        let validation_calls = source_validation
            .len()
            .checked_mul(context.observations.elements.len())
            .ok_or(FitError::Layout)?;
        let augmented = extend(&context.features.action, intercept)?;
        // Bound both the Gram and the rectangular cross moment before
        // allocating the original, atomic update and prefix workspaces.
        let n = augmented.dim;
        if n.checked_mul(n + context.targets.action.dim)
            .is_none_or(|count| count > 1 << 20)
        {
            return Err(FitError::Layout);
        }
        let mut penalty = vec![lambda; n];
        if intercept == Intercept::Free {
            penalty[n - 1] = 0.0;
        }
        check_penalty(&augmented, &penalty)?;
        Ok(Self {
            context,
            augmented,
            intercept,
            penalty,
            held,
            validation_calls,
            verification: start.elapsed(),
        })
    }

    pub fn verification_cost(&self) -> (usize, Duration) {
        (self.validation_calls, self.verification)
    }

    pub fn stream(&self) -> Result<ReadoutStream<'_>, FitError> {
        let n = self.augmented.dim;
        Ok(ReadoutStream {
            verified: self,
            basis: PreparedAction::new(&self.augmented)?,
            gram: DenseMatrix::zeros(n, n),
            cross: DenseMatrix::zeros(n, self.context.targets.action.dim),
            count: 0,
        })
    }

    /// Access the very same frozen feature map at inference.
    pub fn features(&self, input: &[f64]) -> Result<Vec<f64>, FitError> {
        self.context.extract(input)
    }
    pub fn context(&self) -> &Context {
        &self.context
    }
}

#[derive(Debug)]
pub struct ReadoutStream<'v> {
    verified: &'v VerifiedReadout,
    basis: PreparedAction<'v>,
    gram: DenseMatrix,
    cross: DenseMatrix,
    count: usize,
}

fn accumulate(m: &mut DenseMatrix, i: usize, j: usize, value: f64) -> Result<(), FitError> {
    let v = m.get(i, j) + value;
    if !v.is_finite() {
        return Err(FitError::NonFinite);
    }
    m.set(i, j, v);
    Ok(())
}

impl ReadoutStream<'_> {
    pub fn count(&self) -> usize {
        self.count
    }

    /// The caller supplies the complete live channel binding once for an
    /// ordered clip. Fail atomically on a changed binding or a bad row.
    pub fn update(
        &mut self,
        context: &Context,
        first: usize,
        clip: &[Sample],
    ) -> Result<UpdateCost, FitError> {
        let start = Instant::now();
        if context != &self.verified.context {
            return Err(FitError::Context);
        }
        if first != self.count {
            return Err(FitError::Split);
        }
        if clip.is_empty() {
            return Err(FitError::Empty);
        }
        let next = self
            .count
            .checked_add(clip.len())
            .filter(|&k| k as u128 <= 1u128 << 53)
            .ok_or(FitError::NonFinite)?;
        let mut g = self.gram.clone();
        let mut b = self.cross.clone();
        let mut extraction = Duration::ZERO;
        for sample in clip {
            finite(&sample.target, b.cols())?;
            if sample.input.len() != context.observations.action.dim {
                return Err(FitError::Layout);
            }
            if self
                .verified
                .held
                .contains(&orbit_key(&context.observations.action, &sample.input))
            {
                return Err(FitError::Split);
            }
            let stamp = Instant::now();
            let mut x = context.extract(&sample.input)?;
            if self.verified.intercept != Intercept::None {
                x.push(1.0);
            }
            extraction += stamp.elapsed();
            for (i, &v) in x.iter().enumerate() {
                for (j, &u) in x[..=i].iter().enumerate() {
                    accumulate(&mut g, i, j, v * u)?;
                }
                for (j, &target) in sample.target.iter().enumerate() {
                    accumulate(&mut b, i, j, v * target)?;
                }
            }
        }
        self.gram = g;
        self.cross = b;
        self.count = next;
        Ok(UpdateCost {
            originals: clip.len(),
            feature_calls: clip.len(),
            extraction,
            accumulation: start.elapsed().saturating_sub(extraction),
        })
    }

    fn moments(&self, method: Method) -> Result<(DenseMatrix, DenseMatrix), FitError> {
        let n = self.gram.rows();
        let s = &self.verified.context.targets.action;
        let r = &self.verified.augmented;
        let (mut g, b) = if method == Method::Ordinary {
            (self.gram.clone(), self.cross.clone())
        } else {
            let mut g = DenseMatrix::zeros(n, n);
            let mut b = DenseMatrix::zeros(n, s.dim);
            let inv = 1.0 / r.ops.len() as f64;
            for (a, t) in r.ops.iter().zip(&s.ops) {
                for (i, &dst) in a.perm.iter().enumerate() {
                    // A permutation bijects unordered coordinate pairs.
                    // Accumulate just one triangle of R G R^T.
                    for (j, &col) in a.perm[..=i].iter().enumerate() {
                        let v = inv * f64::from(a.signs[i] * a.signs[j]) * self.gram.get(i, j);
                        accumulate(&mut g, dst.max(col), dst.min(col), v)?;
                    }
                    for (j, &col) in t.perm.iter().enumerate() {
                        let v = inv * f64::from(a.signs[i] * t.signs[j]) * self.cross.get(i, j);
                        accumulate(&mut b, dst, col, v)?;
                    }
                }
            }
            (g, b)
        };
        for i in 0..n {
            for j in 0..i {
                g.set(j, i, g.get(i, j));
            }
            accumulate(&mut g, i, i, self.count as f64 * self.verified.penalty[i])?;
        }
        Ok((g, b))
    }

    /// Mean squared loss over physical observations and the uniform orbit.
    /// Normalize the penalty by physical count, independent of group order.
    pub fn snapshot(&self, method: Method, policy: BlockPolicy) -> Result<Readout, FitError> {
        if self.count == 0 {
            return Err(FitError::Empty);
        }
        let start = Instant::now();
        let (g, b) = self.moments(method)?;
        let averaging = start.elapsed();
        let start = Instant::now();
        let spec = self.verified;
        let input = spec.context.features.action.dim;
        let output = spec.context.targets.action.dim;
        let virtual_examples = if method == Method::Ordinary {
            0
        } else {
            self.count
                .checked_mul(spec.augmented.ops.len() - 1)
                .ok_or(FitError::NonFinite)?
        };
        let use_blocks = method == Method::Schur && policy == BlockPolicy::Checked;
        let mut fallback = None;
        let mut ranks = Vec::new();
        let mut weights = Vec::with_capacity(input * output);
        let mut bias = Vec::with_capacity(output);
        let mut emit = |x: &[f64]| {
            weights.extend_from_slice(&x[..input]);
            bias.push(x.get(input).copied().unwrap_or(0.0));
        };
        let (preparation, clock, dims) = if use_blocks {
            if spec.intercept == Intercept::Free {
                // A positive count grounds the last (constant) coordinate.
                // Also check actual rounded pivots before accepting it.
                positive_factor(&g)?;
            }
            let solve = self.basis.prepare(&g, DEFAULT_SYMMETRY_TOL)?;
            let preparation = start.elapsed();
            let clock = Instant::now();
            for j in 0..output {
                let rhs: Vec<_> = (0..b.rows()).map(|i| b.get(i, j)).collect();
                let answer = solve.solve(&rhs)?;
                if ranks.is_empty() && answer.fallback.is_none() {
                    ranks = answer.solution.block_dims.clone();
                }
                fallback = fallback.or(answer.fallback);
                emit(&answer.solution.x);
            }
            (preparation, clock, solve.factor_dims())
        } else {
            if method == Method::Schur {
                fallback = Some(DenseReason::ReferenceOnly);
            }
            let lower = positive_factor(&g)?;
            let preparation = start.elapsed();
            let clock = Instant::now();
            let mut x = vec![0.0; g.rows()];
            for j in 0..output {
                for (i, v) in x.iter_mut().enumerate() {
                    *v = b.get(i, j);
                }
                solve_positive(&lower, &mut x)?;
                emit(&x);
            }
            (preparation, clock, vec![g.rows()])
        };
        let fitted = LinearPolicy::new(input, output, weights, bias)?;
        let defect = intertwining(
            &fitted,
            &spec.context.features.action,
            &spec.context.targets.action,
        )?;
        if !defect.is_finite() || (method != Method::Ordinary && defect > 1e-10) {
            return Err(FitError::Equivariance);
        }
        Ok(Readout {
            policy: fitted,
            method,
            originals: self.count,
            virtual_examples,
            feature_calls: self.count,
            isotypic_ranks: ranks,
            factor_dims: dims,
            dense_fallback: fallback,
            defect,
            averaging,
            preparation,
            solve: clock.elapsed(),
        })
    }
}

// Full-size analytic reference. One Cholesky factorization for all
// outputs, using the same original statistics and ridge scaling.
fn positive_factor(g: &DenseMatrix) -> Result<DenseMatrix, FitError> {
    let mut l = DenseMatrix::zeros(g.rows(), g.cols());
    for i in 0..g.rows() {
        for j in 0..=i {
            let mut v = g.get(i, j);
            for k in 0..j {
                v -= l.get(i, k) * l.get(j, k);
            }
            if !v.is_finite() || (i == j && v <= 0.0) {
                return Err(FitError::NotPositiveDefinite);
            }
            l.set(i, j, if i == j { v.sqrt() } else { v / l.get(j, j) });
        }
    }
    Ok(l)
}

fn solve_positive(l: &DenseMatrix, x: &mut [f64]) -> Result<(), FitError> {
    for i in 0..x.len() {
        let mut v = x[i];
        for (j, y) in x[..i].iter().enumerate() {
            v -= l.get(i, j) * y;
        }
        x[i] = v / l.get(i, i);
    }
    for i in (0..x.len()).rev() {
        let mut v = x[i];
        for (j, y) in x.iter().enumerate().skip(i + 1) {
            v -= l.get(j, i) * y;
        }
        x[i] = v / l.get(i, i);
    }
    finite(x, l.rows())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_penalty_cannot_distinguish_swapped_coordinates() {
        let r = GroupAction::bilateral_c2(2).unwrap();
        assert_eq!(check_penalty(&r, &[1., 1., 0., 1.]), Err(FitError::Penalty));
        check_penalty(&r, &[1., 2., 1., 2.]).unwrap();
    }
}
