//! Fixed fibres and conditional command laws. Testing symmetry after
//! averaging observations together would conceal broken conditional laws.

use super::Error;
use frob_algebra::SignedPermOp;
use frob_core::addr::{DrawAddr, StreamId, WorldAddr};
use frob_core::canon::{CanonError, Canonical, Value};
use frob_core::streams::key;
use std::collections::BTreeMap;

pub type ChannelGroup = Vec<String>;

/// The world is supplied by the referee. The remaining words belong to
/// the controller and are committed by its canonical manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamAddress {
    pub stream: StreamId,
    pub entity: u32,
    pub decision: u64,
    pub component: u32,
}

impl StreamAddress {
    pub fn at(self, world: WorldAddr) -> Result<DrawAddr, Error> {
        key::by_engine(world, self.stream, self.entity, self.decision)
            .ok()
            .and_then(|addr| addr.part(self.component))
            .ok_or(Error::Invalid("invalid stochastic action address"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EquivarianceMode {
    None,
    Pathwise,
    InLaw {
        draw: StreamAddress,
        shared_by: Vec<ChannelGroup>,
    },
}

impl Canonical for EquivarianceMode {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            let mode = match self {
                Self::None => "none",
                Self::Pathwise => "pathwise",
                Self::InLaw { draw, shared_by } => {
                    o.member("draw", |v| {
                        v.object(|d| {
                            d.member("stream", |x| x.int53(draw.stream.0.into()))?;
                            d.member("entity", |x| x.int53(draw.entity.into()))?;
                            d.member("decision", |x| {
                                x.u64str(draw.decision);
                                Ok(())
                            })?;
                            d.member("component", |x| x.int53(draw.component.into()))
                        })
                    })?;
                    o.member("shared_by", |v| {
                        v.array(|groups| {
                            for group in shared_by {
                                groups.push_array(|channels| {
                                    for name in group {
                                        channels.push_str(name);
                                    }
                                    Ok(())
                                })?;
                            }
                            Ok(())
                        })
                    })?;
                    "in-law"
                }
            };
            o.member("mode", |v| {
                v.str(mode);
                Ok(())
            })
        })
    }
}

/// One sparse basis vector per positive signed cycle. On a negative
/// cycle the coordinate equals its own negative and is forced to zero.
pub fn fixed_subspace(op: &SignedPermOp) -> Result<Vec<Vec<(usize, i8)>>, Error> {
    SignedPermOp::new(op.perm.clone(), op.signs.clone())?;
    let mut seen = vec![false; op.perm.len()];
    let mut basis = Vec::new();
    for start in 0..op.perm.len() {
        if seen[start] {
            continue;
        }
        let mut cycle = Vec::new();
        let mut i = start;
        let mut sign = 1;
        while !seen[i] {
            seen[i] = true;
            cycle.push((i, sign));
            sign *= op.signs[i];
            i = op.perm[i];
        }
        if sign > 0 {
            basis.push(cycle);
        }
    }
    Ok(basis)
}

/// Signed permutations in the following two helpers have already been
/// validated at the boundary. Use wide signed integers for finite outcomes
/// and reject the one integer whose negative cannot be represented.
fn image(op: &SignedPermOp, x: &[i64]) -> Result<Vec<i64>, Error> {
    if x.len() != op.perm.len() {
        return Err(Error::Invalid("wrong law dimension"));
    }
    let mut y = vec![0; x.len()];
    for ((&j, &s), &v) in op.perm.iter().zip(&op.signs).zip(x) {
        y[j] = v
            .checked_mul(i64::from(s))
            .ok_or(Error::Invalid("signed command overflow"))?;
    }
    Ok(y)
}

/// Indices of the declared observations at which an equivariant
/// deterministic controller must lie in the fixed command subspace.
pub fn fixed_observations(
    op: &SignedPermOp,
    observations: &[Vec<i64>],
) -> Result<Vec<usize>, Error> {
    SignedPermOp::new(op.perm.clone(), op.signs.clone())?;
    let mut fixed = Vec::new();
    for (index, x) in observations.iter().enumerate() {
        if image(op, x)? == *x {
            fixed.push(index);
        }
    }
    Ok(fixed)
}

/// Maximum mass moved between the two command histograms at a single
/// observation. Zero is an exact test only for exhaustive equally probable
/// outcomes. For sampled draws `moved / count` is empirical total variation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LawCheck {
    pub count: u32,
    pub moved: u32,
    pub first_difference: Option<usize>,
}

/// Compare the push-forward of commands at o to the commands at g·o
/// separately for this generator. The supplied policy can enumerate a
/// finite draw support or use the draw index to replay addressed samples.
pub fn compare_law(
    observations: &[Vec<i64>],
    input: &SignedPermOp,
    output: &SignedPermOp,
    count: u32,
    policy: impl Fn(&[i64], u32) -> Result<Vec<i64>, Error>,
) -> Result<LawCheck, Error> {
    if count == 0 || observations.is_empty() || input.perm.is_empty() || output.perm.is_empty() {
        return Err(Error::Invalid("empty law check"));
    }
    SignedPermOp::new(input.perm.clone(), input.signs.clone())?;
    SignedPermOp::new(output.perm.clone(), output.signs.clone())?;
    let mut result = LawCheck {
        count,
        moved: 0,
        first_difference: None,
    };
    for (i, o) in observations.iter().enumerate() {
        let go = image(input, o)?;
        let mut delta = BTreeMap::<Vec<i64>, i64>::new();
        for j in 0..count {
            let pushed = image(output, &policy(o, j)?)?;
            let actual = policy(&go, j)?;
            if actual.len() != output.perm.len() {
                return Err(Error::Invalid("wrong command dimension"));
            }
            *delta.entry(pushed).or_default() += 1;
            *delta.entry(actual).or_default() -= 1;
        }
        let moved = delta.values().filter(|&&d| d > 0).sum::<i64>();
        if moved > 0 {
            result.first_difference.get_or_insert(i);
            result.moved = result
                .moved
                .max(u32::try_from(moved).map_err(|_| Error::Invalid("invalid histogram"))?);
        }
    }
    Ok(result)
}
