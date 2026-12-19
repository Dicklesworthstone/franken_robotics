//! Minimal real coordinates for observation-equivariant linear maps.
//!
//! Pair actions in the order of `ObsGroup::elements().elements()`. The
//! constructor checks the complete action on each side. The learned
//! coordinates are Frobenius-orthonormal: in a d-dimensional irrep a
//! parameter multiplies I/sqrt(d), and for complex type the next parameter
//! multiplies J/sqrt(d). Biases have their own fixed-space coordinates.
//!
//! The exact character table and parameter counts are available without
//! the opt-in learning layer. Only the latter constructs aligned bases.

mod action;
#[cfg(feature = "frontier-blocks")]
mod basis;
#[cfg(feature = "frontier-blocks")]
mod cache;
#[cfg(feature = "frontier-blocks")]
mod character;
#[cfg(feature = "frontier-blocks")]
mod containment;
mod exact;
pub mod irreps;
mod orbit;
#[cfg(feature = "testkit")]
pub mod testkit;

#[cfg(feature = "frontier-blocks")]
use crate::group::check_workspace;
use crate::{AlgebraError, DenseMatrix, SignedPermOp, group::context::ObsGroup};
use action::Table;
#[cfg(feature = "frontier-blocks")]
use basis::{Circle, CopyBasis, copies};
#[cfg(feature = "frontier-blocks")]
use character::Irrep;
#[cfg(feature = "frontier-blocks")]
use exact::Field;

pub use action::{Presentation, regular};
#[cfg(feature = "frontier-blocks")]
pub use cache::LayerCache;
#[cfg(feature = "frontier-blocks")]
pub use character::SchurType;
pub use exact::COEFFICIENT_BITS;

type Result<T> = std::result::Result<T, AlgebraError>;

fn invalid(reason: &str) -> AlgebraError {
    AlgebraError::InvalidRepresentation(reason.to_owned())
}

#[cfg(feature = "frontier-blocks")]
fn values(x: &[f64], size: usize) -> Result<()> {
    if x.len() != size {
        return Err(AlgebraError::DimensionMismatch {
            expected: size,
            observed: x.len(),
        });
    }
    if x.iter().any(|v| !v.is_finite()) {
        return Err(invalid("non-finite layer coordinate"));
    }
    Ok(())
}

#[cfg(feature = "frontier-blocks")]
#[derive(Default, Clone, Copy)]
struct Sum {
    main: f64,
    tail: f64,
}

#[cfg(feature = "frontier-blocks")]
impl Sum {
    fn add(&mut self, x: f64) {
        let next = self.main + x;
        self.tail += if self.main.abs() >= x.abs() {
            (self.main - next) + x
        } else {
            (x - next) + self.main
        };
        self.main = next;
    }

    fn value(self) -> f64 {
        self.main + self.tail
    }
}

#[cfg(feature = "frontier-blocks")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockInfo {
    pub name: String,
    pub kind: SchurType,
    pub dimension: usize,
    pub input_copies: usize,
    pub output_copies: usize,
    pub first_weight: usize,
    pub weight_count: usize,
}

#[cfg(feature = "frontier-blocks")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerAudit {
    pub presentation: Presentation,
    pub blocks: Vec<BlockInfo>,
    pub weight_count: usize,
    pub bias_count: usize,
    pub reynolds_rank: usize,
    pub peak_coefficient_bits: u32,
}

#[cfg(feature = "frontier-blocks")]
#[derive(Debug, Clone)]
struct Block {
    input: Vec<CopyBasis>,
    output: Vec<CopyBasis>,
    dimension: usize,
    complex: bool,
}

#[cfg(feature = "frontier-blocks")]
impl Block {
    fn visit(
        &self,
        circle: &Circle,
        mut offset: usize,
        mut emit: impl FnMut(usize, usize, usize, f64),
    ) {
        for b in &self.output {
            for a in &self.input {
                let scale = a.scale * b.scale / (self.dimension as f64).sqrt();
                for &(i, u) in &b.rows {
                    for &(j, v) in &a.rows {
                        emit(offset, i, j, scale * u.pairing(v, false, circle));
                        if self.complex {
                            emit(offset + 1, i, j, scale * u.pairing(v, true, circle));
                        }
                    }
                }
                offset += 1 + usize::from(self.complex);
            }
        }
    }

    fn apply(&self, circle: &Circle, theta: &[f64], x: &[f64], y: &mut [Sum]) {
        let inner: Vec<_> = self
            .input
            .iter()
            .map(|a| {
                let mut z = [Sum::default(); 3];
                for &(j, v) in &a.rows {
                    for (s, c) in z.iter_mut().zip(v.coordinates(circle)) {
                        s.add(c * x[j]);
                    }
                }
                z.map(|s| s.value() * a.scale)
            })
            .collect();
        let mut offset = 0;
        for b in &self.output {
            let mut z = [Sum::default(); 3];
            for &v in &inner {
                for k in 0..self.dimension {
                    z[k].add(v[k] * theta[offset]);
                }
                offset += 1;
                if self.complex {
                    z[0].add(-v[1] * theta[offset]);
                    z[1].add(v[0] * theta[offset]);
                    offset += 1;
                }
            }
            let scale = b.scale / (self.dimension as f64).sqrt();
            for &(i, u) in &b.rows {
                for (s, c) in z.iter().zip(u.coordinates(circle)) {
                    y[i].add(c * scale * s.value());
                }
            }
        }
    }
}

/// A checked map between ordered, signed channel spaces. The first
/// block is always the trivial irrep, even when its multiplicity is zero.
///
/// ```compile_fail,E0308
/// use frob_algebra::{EquivariantLinear, group::context::MechGroup};
/// fn bypass(g: &MechGroup) {
///     let _ = EquivariantLinear::new(g, &[], &[]);
/// }
/// ```
#[cfg(feature = "frontier-blocks")]
#[derive(Clone, Debug)]
pub struct EquivariantLinear {
    input: Vec<SignedPermOp>,
    output: Vec<SignedPermOp>,
    circle: Circle,
    blocks: Vec<Block>,
    audit: LayerAudit,
}

#[cfg(feature = "frontier-blocks")]
impl EquivariantLinear {
    pub fn new(group: &ObsGroup, input: &[SignedPermOp], output: &[SignedPermOp]) -> Result<Self> {
        Self::build(&Table::observed(group)?, input, output)
    }

    fn build(t: &Table, input: &[SignedPermOp], output: &[SignedPermOp]) -> Result<Self> {
        let cols = t.validate(input)?;
        let rows = t.validate(output)?;
        check_workspace(rows, cols, 5)?;
        let n = t.shape.period();
        let mut field = Field::new(4 * n)?;
        let irreps = Irrep::list(t.shape);
        let mut blocks = Vec::with_capacity(irreps.len());
        let mut info = Vec::with_capacity(irreps.len());
        let (mut in_dim, mut out_dim, mut weights) = (0, 0, 0);
        let mut regular_dim = 0;
        for (index, &ir) in irreps.iter().enumerate() {
            for &other in &irreps[..=index] {
                if !ir.orthogonal_to(other, t, &mut field)? {
                    return Err(invalid("nonorthogonal characters"));
                }
            }
            let kind = ir.indicator(t, &mut field)?;
            let d = ir.dimension();
            let c = 1 + usize::from(kind == SchurType::Complex);
            let m = ir.multiplicity(t, input, &mut field)?;
            let l = ir.multiplicity(t, output, &mut field)?;
            let a = copies(ir, t, input)?;
            let b = copies(ir, t, output)?;
            if a.len() != m || b.len() != l {
                return Err(invalid("stabilizer and character multiplicities differ"));
            }
            in_dim += d * m;
            out_dim += d * l;
            regular_dim += d * d / c;
            info.push(BlockInfo {
                name: ir.name(),
                kind,
                dimension: d,
                input_copies: m,
                output_copies: l,
                first_weight: weights,
                weight_count: c * m * l,
            });
            weights += c * m * l;
            blocks.push(Block {
                input: a,
                output: b,
                dimension: d,
                complex: c == 2,
            });
        }
        let rank = orbit::rank(input, output);
        if in_dim != cols || out_dim != rows || regular_dim != t.elements.len() || weights != rank {
            return Err(invalid(
                "incomplete basis or disagreement with exact Reynolds rank",
            ));
        }
        let audit = LayerAudit {
            presentation: t.shape,
            weight_count: weights,
            bias_count: blocks[0].output.len(),
            blocks: info,
            reynolds_rank: rank,
            peak_coefficient_bits: field.arithmetic.peak(),
        };
        Ok(Self {
            input: input.to_vec(),
            output: output.to_vec(),
            circle: Circle::new(n),
            blocks,
            audit,
        })
    }

    #[must_use]
    pub const fn audit(&self) -> &LayerAudit {
        &self.audit
    }
    /// Weights only, in output-copy, input-copy, real, imaginary order within each block.
    #[must_use]
    pub const fn parameter_count(&self) -> usize {
        self.audit.weight_count
    }
    #[must_use]
    pub const fn bias_count(&self) -> usize {
        self.audit.bias_count
    }
    #[must_use]
    pub const fn num_params(&self) -> usize {
        self.parameter_count() + self.bias_count()
    }
    #[must_use]
    pub fn input_dim(&self) -> usize {
        self.input[0].perm.len()
    }
    #[must_use]
    pub fn output_dim(&self) -> usize {
        self.output[0].perm.len()
    }

    fn visit(&self, mut emit: impl FnMut(usize, usize, usize, f64)) {
        for (b, info) in self.blocks.iter().zip(&self.audit.blocks) {
            b.visit(&self.circle, info.first_weight, &mut emit);
        }
    }

    pub fn expand(&self, theta: &[f64]) -> Result<DenseMatrix> {
        values(theta, self.parameter_count())?;
        let cols = self.input_dim();
        let rows = self.output_dim();
        let mut sums = vec![Sum::default(); rows * cols];
        self.visit(|k, i, j, v| sums[i * cols + j].add(v * theta[k]));
        let w =
            DenseMatrix::from_row_major(rows, cols, sums.into_iter().map(Sum::value).collect())?;
        orbit::check_matrix(&w, rows, cols)?;
        Ok(w)
    }

    /// Adjoint under the Frobenius pairing. With orthonormal coordinates
    /// this also returns the coefficients of a dense map's projection.
    pub fn transpose(&self, gradient: &DenseMatrix) -> Result<Vec<f64>> {
        orbit::check_matrix(gradient, self.output_dim(), self.input_dim())?;
        let mut sums = vec![Sum::default(); self.parameter_count()];
        self.visit(|k, i, j, v| sums[k].add(v * gradient.get(i, j)));
        let result: Vec<_> = sums.into_iter().map(Sum::value).collect();
        values(&result, self.parameter_count())?;
        Ok(result)
    }

    pub fn apply_blocks(&self, theta: &[f64], x: &[f64]) -> Result<Vec<f64>> {
        values(theta, self.parameter_count())?;
        values(x, self.input_dim())?;
        let mut sums = vec![Sum::default(); self.output_dim()];
        for (block, info) in self.blocks.iter().zip(&self.audit.blocks) {
            if info.weight_count > 0 {
                block.apply(
                    &self.circle,
                    &theta[info.first_weight..][..info.weight_count],
                    x,
                    &mut sums,
                );
            }
        }
        let y: Vec<_> = sums.into_iter().map(Sum::value).collect();
        values(&y, self.output_dim())?;
        Ok(y)
    }

    pub fn expand_bias(&self, bias: &[f64]) -> Result<Vec<f64>> {
        values(bias, self.bias_count())?;
        let mut v = vec![0.; self.output_dim()];
        for (b, &x) in self.blocks[0].output.iter().zip(bias) {
            for &(i, u) in &b.rows {
                v[i] = x * b.scale * u.coordinates(&self.circle)[0];
            }
        }
        values(&v, self.output_dim())?;
        Ok(v)
    }

    pub fn transpose_bias(&self, grad: &[f64]) -> Result<Vec<f64>> {
        values(grad, self.output_dim())?;
        let v: Vec<_> = self.blocks[0]
            .output
            .iter()
            .map(|b| {
                let mut sum = Sum::default();
                for &(i, u) in &b.rows {
                    sum.add(grad[i] * b.scale * u.coordinates(&self.circle)[0]);
                }
                sum.value()
            })
            .collect();
        values(&v, self.bias_count())?;
        Ok(v)
    }

    pub fn reynolds(&self, w: &DenseMatrix) -> Result<DenseMatrix> {
        checked_projection(&self.input, &self.output, w)
    }
}

fn checked_projection(
    input: &[SignedPermOp],
    output: &[SignedPermOp],
    w: &DenseMatrix,
) -> Result<DenseMatrix> {
    let once = orbit::project(input, output, w)?;
    if orbit::project(input, output, &once)? != once {
        return Err(invalid("Reynolds projection is not idempotent"));
    }
    Ok(once)
}

/// Independent f64 fallback. No change-of-basis construction is needed.
pub fn reynolds_layer(
    group: &ObsGroup,
    input: &[SignedPermOp],
    output: &[SignedPermOp],
    w: &DenseMatrix,
) -> Result<DenseMatrix> {
    let t = Table::observed(group)?;
    t.validate(input)?;
    t.validate(output)?;
    checked_projection(input, output, w)
}

impl Presentation {
    /// Canonical left action used to construct offline test cases.
    pub fn regular_action(self, copies: usize) -> Result<Vec<SignedPermOp>> {
        Table::canonical(self)?.regular(copies)
    }

    /// Audit a presentation without minting authority to use it as a
    /// policy symmetry. Only an ObsGroup can construct a public layer.
    #[cfg(feature = "frontier-blocks")]
    pub fn audit(self, input: &[SignedPermOp], output: &[SignedPermOp]) -> Result<LayerAudit> {
        let table = Table::canonical(self)?;
        let layer = EquivariantLinear::build(&table, input, output)?;
        let peak = containment::verify(&layer, &table)?;
        let mut result = layer.audit;
        result.peak_coefficient_bits = result.peak_coefficient_bits.max(peak);
        Ok(result)
    }
}
