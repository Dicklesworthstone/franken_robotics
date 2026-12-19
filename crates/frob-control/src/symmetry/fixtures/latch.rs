//! KA-069, KA-574. Both bits use the same random outcome. Closing on
//! opposite outcomes enforces complementarity, independently of the RNG.

use super::{EquivarianceMode, Error, Fixture, Law, Recipe, latch_mirror};
use crate::symmetry::equivariance::{LawCheck, compare_law, fixed_observations, fixed_subspace};
use frob_core::addr::{DrawAddr, WorldAddr, block};
use frob_core::canon::{CanonError, Canonical, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatchEvent {
    pub world: WorldAddr,
    pub command: [bool; 2],
    /// One actual word per sharing group, in manifest order.
    pub draws: Vec<(DrawAddr, u32)>,
}

impl LatchEvent {
    #[must_use]
    pub const fn success(&self) -> bool {
        self.command[0] != self.command[1]
    }
}

fn command(bits: &[bool]) -> Result<[bool; 2], Error> {
    match bits {
        [shared] => Ok([!*shared, *shared]),
        [left, right] => Ok([!*left, *right]),
        _ => Err(Error::Invalid("expected one or two latch outcomes")),
    }
}

impl Fixture {
    pub fn latch(&self, world: WorldAddr) -> Result<LatchEvent, Error> {
        let mut draws = Vec::new();
        let command = match (&self.recipe.law, self.mode()) {
            (Law::Tied(c), EquivarianceMode::Pathwise) => [*c, *c],
            (Law::Latch, EquivarianceMode::InLaw { draw, shared_by }) => {
                let mut bits = Vec::with_capacity(shared_by.len());
                for (i, _) in shared_by.iter().enumerate() {
                    let mut stream = *draw;
                    stream.component = stream
                        .component
                        .checked_add(
                            u32::try_from(i)
                                .map_err(|_| Error::Invalid("too many channel groups"))?,
                        )
                        .ok_or(Error::Invalid("channel group address overflow"))?;
                    let address = stream.at(world)?;
                    let word = block(address)[0];
                    draws.push((address, word));
                    bits.push(word >> 31 == 1);
                }
                command(&bits)?
            }
            _ => return Err(Error::Invalid("wrong controller for two-latch")),
        };
        Ok(LatchEvent {
            world,
            command,
            draws,
        })
    }

    /// Deliberate negative control. The law stays symmetric but the
    /// task fails half the time. Independent channels have their own ID.
    pub fn independent_latches(&self) -> Result<Self, Error> {
        let mut recipe = self.recipe.clone();
        let EquivarianceMode::InLaw { shared_by, .. } = &mut recipe.mode else {
            return Err(Error::Invalid("expected in-law latch controller"));
        };
        *shared_by = vec![vec!["latch_L".into()], vec!["latch_R".into()]];
        Self::build(recipe)
    }

    /// Enumerate every equiprobable high-bit pattern of the actual
    /// controller, including the independent-draw control.
    pub fn exact_latch_law(&self) -> Result<LawCheck, Error> {
        let EquivarianceMode::InLaw { shared_by, .. } = self.mode() else {
            return Err(Error::Invalid("expected in-law latch controller"));
        };
        let mirror = latch_mirror()?;
        compare_law(
            &[vec![0, 0]],
            &mirror,
            &mirror,
            1 << shared_by.len(),
            |_, outcome| {
                let bits: Vec<_> = (0..shared_by.len())
                    .map(|k| outcome & (1 << k) != 0)
                    .collect();
                Ok(command(&bits)?.map(i64::from).to_vec())
            },
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchReport {
    pub tested: u32,
    pub conclusion: &'static str,
    pub suggestion: &'static str,
}

/// Exhaust the binary commands in the fixed space and make a statement
/// only about the tested class. There is no inference about other laws.
pub fn tied_search() -> Result<SearchReport, Error> {
    let mirror = latch_mirror()?;
    if fixed_observations(&mirror, &[vec![0, 0]])? != [0]
        || fixed_subspace(&mirror)? != [vec![(0, 1), (1, 1)]]
    {
        return Err(Error::Invalid("two-latch fixed fibre changed"));
    }
    let mut tested = 0;
    for c in [false, true] {
        let law = Fixture::build(Recipe {
            law: Law::Tied(c),
            mode: EquivarianceMode::Pathwise,
        })?;
        if law.latch(WorldAddr::recorded(0, 0, 0))?.success() {
            return Err(Error::Invalid("a tied solution exists"));
        }
        tested += 1;
    }
    Ok(SearchReport {
        tested,
        conclusion: "the tied deterministic controller class is excluded on this task",
        suggestion: "Try in-law equivariance with one draw shared by both latch commands.",
    })
}

impl Canonical for SearchReport {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.member("tested", |x| x.int53(self.tested.into()))?;
            o.member("conclusion", |x| {
                x.str(self.conclusion);
                Ok(())
            })?;
            o.member("suggestion", |x| {
                x.str(self.suggestion);
                Ok(())
            })
        })
    }
}
