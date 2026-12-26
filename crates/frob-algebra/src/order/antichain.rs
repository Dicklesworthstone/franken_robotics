//! Pareto frontiers and the sets they generate.

use super::{Bounded, OrderError, Poset};
use frob_core::id::{Blake3, BlobHasher};

pub const MAX_ANTICHAIN: usize = 65_536;

fn can_sweep(order: &impl Poset) -> bool {
    order.lexicographic_chains().is_some_and(|n| n <= 2)
}

/// Weak dominance for resource minimization. Use the opposite order for
/// maximizing functionality.
pub fn dominates<P: Poset>(order: &P, a: &P::Elem, b: &P::Elem) -> bool {
    order.leq(a, b)
}

/// Every member lies in the carrier, with no duplicates or comparable pairs.
pub fn is_antichain<P: Poset>(order: &P, items: &[P::Elem]) -> bool
where
    P::Elem: Ord,
{
    if can_sweep(order) && items.is_sorted() {
        return items.iter().all(|x| order.contains(x))
            && items
                .iter()
                .zip(items.iter().skip(1))
                .all(|(a, b)| !order.leq(a, b));
    }
    items.iter().enumerate().all(|(i, a)| {
        order.contains(a)
            && items
                .iter()
                .take(i)
                .all(|b| !order.leq(a, b) && !order.leq(b, a))
    })
}

/// Local minimality only. The caller supplies every immediate predecessor.
pub fn one_minimal<T>(
    mut pred: impl FnMut(&T) -> bool,
    elem: &T,
    lower_covers: impl IntoIterator<Item = T>,
) -> bool {
    pred(elem) && !lower_covers.into_iter().any(|x| pred(&x))
}

/// Members use `Ord` solely for canonical storage. All dominance decisions
/// use the supplied partial order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Antichain<T>(Vec<T>);

impl<T> Antichain<T> {
    pub fn members(&self) -> &[T] {
        &self.0
    }

    /// Length prefixes separate variable-size members. Use the same
    /// canonical element encoding for every call on the same domain.
    pub fn digest(&self, encode: impl Fn(&T) -> Vec<u8>) -> Blake3 {
        let mut hash = BlobHasher::new();
        hash.update(b"frob.antichain/1\0");
        hash.update(&(self.0.len() as u64).to_le_bytes());
        for member in &self.0 {
            let bytes = encode(member);
            hash.update(&(bytes.len() as u64).to_le_bytes());
            hash.update(&bytes);
        }
        hash.finalize()
    }
}

impl<T: Ord + Clone> Antichain<T> {
    pub fn minimal(
        order: &impl Poset<Elem = T>,
        items: impl IntoIterator<Item = T>,
    ) -> Result<Self, OrderError> {
        Self::reduce(order, items, true)
    }

    pub fn maximal(
        order: &impl Poset<Elem = T>,
        items: impl IntoIterator<Item = T>,
    ) -> Result<Self, OrderError> {
        Self::reduce(order, items, false)
    }

    fn reduce(
        order: &impl Poset<Elem = T>,
        items: impl IntoIterator<Item = T>,
        minimal: bool,
    ) -> Result<Self, OrderError> {
        let mut items: Vec<T> = items.into_iter().collect();
        items.sort_unstable();
        items.dedup();
        let better = |a: &T, b: &T| {
            if minimal {
                order.leq(a, b)
            } else {
                order.leq(b, a)
            }
        };
        // On two ascending chains the first coordinate is nondecreasing.
        // Each retained point strictly improves the second, so the last
        // retained point suffices to test dominance. Reverse both scans
        // for maxima. Opposite or arbitrary relations take the full path.
        let sweep = can_sweep(order);
        if sweep && !minimal {
            items.reverse();
        }
        let mut frontier = Vec::new();
        for x in items {
            if !order.contains(&x) {
                return Err(OrderError::OutsideDomain);
            }
            if sweep {
                if frontier.last().is_some_and(|y| better(y, &x)) {
                    continue;
                }
            } else {
                if frontier.iter().any(|y| better(y, &x)) {
                    continue;
                }
                frontier.retain(|y| !better(&x, y));
            }
            if frontier.len() == MAX_ANTICHAIN {
                return Err(OrderError::Capacity {
                    requested: frontier.len() + 1,
                    limit: MAX_ANTICHAIN,
                });
            }
            frontier.push(x);
        }
        if sweep && !minimal {
            frontier.reverse();
        }
        Ok(Self(frontier))
    }

    fn covers(&self, order: &impl Poset<Elem = T>, x: &T, up: bool) -> bool {
        let sufficient = |y: &T| if up { order.leq(y, x) } else { order.leq(x, y) };
        if !can_sweep(order) {
            return self.0.iter().any(sufficient);
        }
        // Of the possible generators, the lexicographic neighbour has
        // the best second coordinate. It still has to pass both tests.
        let adjacent = if up {
            self.0
                .partition_point(|y| y <= x)
                .checked_sub(1)
                .and_then(|i| self.0.get(i))
        } else {
            self.0.get(self.0.partition_point(|y| y < x))
        };
        adjacent.is_some_and(sufficient)
    }
}

/// Upward closure of a minimal antichain.
pub type UpSet<T> = GeneratedSet<T, true>;
/// Downward closure of a maximal antichain.
pub type DownSet<T> = GeneratedSet<T, false>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedSet<T, const UP: bool>(Antichain<T>);

impl<T: Ord + Clone, const UP: bool> GeneratedSet<T, UP> {
    pub fn new(
        order: &impl Poset<Elem = T>,
        items: impl IntoIterator<Item = T>,
    ) -> Result<Self, OrderError> {
        Antichain::reduce(order, items, UP).map(Self)
    }

    pub fn generators(&self) -> &Antichain<T> {
        &self.0
    }

    pub fn contains(&self, order: &impl Poset<Elem = T>, x: &T) -> bool {
        order.contains(x) && self.0.covers(order, x, UP)
    }

    pub fn union(&self, order: &impl Poset<Elem = T>, other: &Self) -> Result<Self, OrderError> {
        Self::new(
            order,
            self.0.members().iter().chain(other.0.members()).cloned(),
        )
    }

    /// Enumerate the complete finite carrier. In a general poset two
    /// elements may have several incomparable minimal common upper bounds
    /// or no common bound at all.
    pub fn intersection(
        &self,
        order: &impl Poset<Elem = T>,
        other: &Self,
        domain: impl IntoIterator<Item = T>,
    ) -> Result<Self, OrderError> {
        Self::new(
            order,
            domain
                .into_iter()
                .filter(|x| self.contains(order, x) && other.contains(order, x)),
        )
    }
}

/// Reverse inclusion of the generated up-sets. The empty frontier is top.
/// This order uses the same underlying poset to construct and compare
/// every frontier.
pub struct AntichainOrder<'a, P>(pub &'a P);

impl<P: Poset> Poset for AntichainOrder<'_, P>
where
    P::Elem: Ord,
{
    type Elem = Antichain<P::Elem>;

    fn leq(&self, a: &Self::Elem, b: &Self::Elem) -> bool {
        b.members().iter().all(|y| a.covers(self.0, y, true))
    }

    fn contains(&self, a: &Self::Elem) -> bool {
        is_antichain(self.0, a.members())
    }
}

impl<P: Bounded> Bounded for AntichainOrder<'_, P>
where
    P::Elem: Ord,
{
    fn bottom(&self) -> Self::Elem {
        Antichain(vec![self.0.bottom()])
    }
}
