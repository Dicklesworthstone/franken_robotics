//! Restrict an acquired action without renumbering the evidence. The
//! factorizer expects its own group order, so retain the correspondence.

use super::{Error, use_group::UseGroup};
use frob_algebra::reynolds::{IsotypicProjector, cyclic_projectors};
use frob_algebra::{FiniteGroup, GroupAction, SignedPermOp, reynolds_projectors};
use std::borrow::Cow;

/// A controller's exact physical coordinates, never a matrix-inferred group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coordinates {
    Contact,
    Joint,
    Observation,
    Actuator,
}

impl Coordinates {
    pub(super) fn image(
        self,
        proof: &UseGroup,
        element: usize,
    ) -> Result<Cow<'_, SignedPermOp>, Error> {
        if !proof.selected().contains(element) {
            return Err(Error::Invalid("unlicensed coordinate action"));
        }
        let obs = proof.observed().group();
        Ok(match self {
            Self::Contact => {
                let map = obs.physical(element)?.0;
                Cow::Owned(SignedPermOp::new(map.to_vec(), vec![1; map.len()])?)
            }
            Self::Joint => Cow::Borrowed(obs.physical(element)?.1),
            Self::Observation => Cow::Borrowed(obs.channels(element)?.0),
            Self::Actuator => Cow::Borrowed(obs.channels(element)?.1),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullReason {
    Identity,
    RotationOnly,
}

/// A proper dihedral subgroup uses a different rotation step and possibly
/// a shifted reflection. Neither the parent's order nor its factors survive.
#[derive(Debug)]
pub(super) struct Representation {
    pub labels: Vec<usize>,
    pub action: Action,
}

#[derive(Debug)]
pub(super) enum Action {
    Identity,
    Cyclic(Vec<SignedPermOp>),
    Real(GroupAction),
}

impl Action {
    pub fn projectors(&self) -> Result<Option<Vec<IsotypicProjector>>, Error> {
        Ok(match self {
            Self::Identity => None,
            Self::Cyclic(ops) => Some(cyclic_projectors(ops)?),
            Self::Real(action) => Some(reynolds_projectors(action)?),
        })
    }
}

impl Representation {
    pub fn restrict(proof: &UseGroup, space: Coordinates) -> Result<Self, Error> {
        let selected = proof.selected();
        let elements = selected.elements();
        let collect = |labels: &[usize]| {
            labels
                .iter()
                .map(|&g| space.image(proof, g).map(Cow::into_owned))
                .collect::<Result<Vec<_>, _>>()
        };
        let (group, labels) = match (elements.len(), selected.parent()) {
            (1, _) => {
                return Ok(Self {
                    labels: elements.to_vec(),
                    action: Action::Identity,
                });
            }
            (2, _) => (FiniteGroup::C2, elements.to_vec()),
            (4, FiniteGroup::D2) => (FiniteGroup::D2, elements.to_vec()),
            (_, FiniteGroup::Dn(n)) => {
                let rotations = elements.partition_point(|&g| g < n);
                let Some(&s) = elements.get(rotations) else {
                    // C_m, m>2 has conjugate pairs. It cannot use the
                    // real-type dihedral Schur factorization.
                    return Ok(Self {
                        labels: elements.to_vec(),
                        action: Action::Cyclic(collect(elements)?),
                    });
                };
                if elements.len() != 2 * rotations || !n.is_multiple_of(rotations) {
                    return Err(Error::Invalid("invalid dihedral subgroup"));
                }
                let step = n / rotations;
                let mut labels = Vec::with_capacity(elements.len());
                for j in 0..rotations {
                    labels.push(j * step);
                }
                for j in 0..rotations {
                    labels.push(selected.compose(j * step, s)?);
                }
                (FiniteGroup::Dn(rotations), labels)
            }
            _ => return Err(Error::Invalid("unsupported subgroup shape")),
        };
        let ops = collect(&labels)?;
        let dim = ops[0].perm.len();
        let action = GroupAction::new(group, dim, ops)?;
        Ok(Self {
            labels,
            action: Action::Real(action),
        })
    }
}
