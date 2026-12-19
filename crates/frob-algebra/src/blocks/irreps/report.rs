//! Real-parameter counts derived from the lifted complex characters.
use super::super::action::Table;
use super::{Characters, Error, Group, Result, SignedPermOp, orbit};
use crate::group::context::ObsGroup;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Space {
    Natural,
    Permutation(usize),
    Regular(usize),
    Generators(Vec<SignedPermOp>),
}

impl std::str::FromStr for Space {
    type Err = Error;
    fn from_str(name: &str) -> Result<Self> {
        fn number(s: &str) -> Result<usize> {
            s.parse()
                .ok()
                .filter(|&x| x != 0)
                .ok_or_else(|| Error::Invalid("expected positive copy or slot count".into()))
        }
        match name {
            "natural" => Ok(Self::Natural),
            "regular" => Ok(Self::Regular(1)),
            _ if name.starts_with("regular*") => Ok(Self::Regular(number(&name[8..])?)),
            _ if name.starts_with("permutation:") => Ok(Self::Permutation(number(&name[12..])?)),
            _ => Err(Error::Invalid(format!("unknown channel space {name}"))),
        }
    }
}

impl Space {
    pub fn resolve(&self, group: &Group) -> Result<Vec<SignedPermOp>> {
        match self {
            Self::Natural => Ok(group.ops.clone()),
            Self::Permutation(n) if *n == group.ops[0].perm.len() => Ok(group.ops.clone()),
            Self::Permutation(n) if *n == group.order() => group.regular(1),
            Self::Permutation(_) => Err(Error::Invalid("wrong slot count for this action".into())),
            Self::Regular(k) => group.regular(*k),
            Self::Generators(ops) => group.extend(ops),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Constituent {
    pub character: usize,
    pub conjugate: usize,
    pub degree: usize,
    pub multiplicity: usize,
    /// Dimension of one real copy.
    pub real_dimension: usize,
}

impl Constituent {
    pub fn complex_pair(self) -> bool {
        self.character != self.conjugate
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Count {
    pub input: Vec<Constituent>,
    pub output: Vec<Constituent>,
    pub free_parameters: usize,
    pub unconstrained_parameters: usize,
    pub bias_parameters: usize,
    pub reynolds_rank: usize,
}

impl Group {
    /// Derive a faithful defining action from the actual subgroup and
    /// lift the recorded tensor channels by the same generator words.
    pub fn observations(obs: &ObsGroup) -> Result<(Self, Vec<SignedPermOp>, Vec<SignedPermOp>)> {
        let t = Table::observed(obs)?;
        let regular = t.regular(1)?;
        let ids = obs.elements().elements();
        let mut generators = t.generators.clone();
        if generators.is_empty() {
            generators.push(0);
        }
        let group = Self::generated(
            &generators
                .iter()
                .map(|&i| regular[i].clone())
                .collect::<Vec<_>>(),
        )?;
        let mut input = Vec::new();
        let mut output = Vec::new();
        for j in generators {
            let (a, b) = obs.channels(ids[j])?;
            input.push(a.clone());
            output.push(b.clone());
        }
        let a = group.extend(&input)?;
        let b = group.extend(&output)?;
        // The image of the identity under left multiplication identifies
        // the parent element even when the subgroup is non-contiguous.
        for ((op, x), y) in group.ops.iter().zip(&a).zip(&b) {
            let pair = obs.channels(ids[op.perm[0]])?;
            if pair != (x, y) {
                return Err(Error::Inconsistent("bound channel ordering"));
            }
        }
        Ok((group, a, b))
    }
}

impl Characters<'_> {
    fn constituents(&self, action: &[SignedPermOp]) -> Result<Vec<Constituent>> {
        let multiplicities = self.multiplicities(action)?;
        let mut real = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            let count = multiplicities[i];
            if count != multiplicities[row.conjugate] {
                return Err(Error::Inconsistent("unpaired conjugate multiplicities"));
            }
            if count == 0 || row.conjugate < i {
                continue;
            }
            if row.indicator < 0 {
                return Err(Error::Quaternionic {
                    order: self.group.order(),
                    row: i,
                    degree: row.degree,
                    indicator: row.indicator,
                });
            }
            real.push(Constituent {
                character: i,
                conjugate: row.conjugate,
                degree: row.degree,
                multiplicity: count,
                real_dimension: row.degree * (1 + usize::from(row.indicator == 0)),
            });
        }
        Ok(real)
    }

    pub fn count(&self, input: &[SignedPermOp], output: &[SignedPermOp]) -> Result<Count> {
        let a = self.constituents(input)?;
        let b = self.constituents(output)?;
        let mut free = 0;
        for x in &a {
            if let Some(y) = b.iter().find(|y| y.character == x.character) {
                free += (1 + usize::from(x.complex_pair())) * x.multiplicity * y.multiplicity;
            }
        }
        let rank = orbit::rank(input, output);
        if rank != free {
            return Err(Error::Inconsistent(
                "count differs from signed Reynolds rank",
            ));
        }
        let trivial = self
            .rows
            .iter()
            .position(|r| r.values.iter().all(|v| v.integer() == Some(1)))
            .ok_or(Error::Inconsistent("missing trivial character"))?;
        let bias = b
            .iter()
            .find(|v| v.character == trivial)
            .map_or(0, |x| x.multiplicity);
        let fixed = self.group.fixed_subspace(output, self.group.generators())?;
        if fixed.len() != bias {
            return Err(Error::Inconsistent("wrong fixed-space dimension"));
        }
        Ok(Count {
            input: a,
            output: b,
            free_parameters: free,
            unconstrained_parameters: input[0].perm.len() * output[0].perm.len(),
            bias_parameters: bias,
            reynolds_rank: rank,
        })
    }
}
