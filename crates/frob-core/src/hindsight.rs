#![deny(unsafe_code)]

//! Zero-allocation fixed-capacity ring buffer (`HindsightRing`) and persistent
//! rollbackable union-find (`PersistentUnionFind`) promoted from `AU-03` into
//! Layer-0 `frob-core` (`RCB-12`, `$alien-graveyard` §3.10 & §7.13).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (rule L-7); no heap
//! allocations on `HindsightRing::push` hot path (<15 ns/tick).

/// Zero-allocation fixed-capacity ring buffer storing the last `N` telemetry records
/// in O(1) time per tick with monotonic sequence numbering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HindsightRing<T: Copy, const N: usize> {
    slots: [Option<T>; N],
    head: usize,
    len: usize,
    total_pushed: u64,
}

impl<T: Copy, const N: usize> Default for HindsightRing<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy, const N: usize> HindsightRing<T, N> {
    /// Construct an empty ring with fixed capacity `N`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: [None; N],
            head: 0,
            len: 0,
            total_pushed: 0,
        }
    }

    /// Fixed ring capacity.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        N
    }

    /// Number of retained entries (`<= N`).
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Whether no entries have been retained.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Total monotonic number of pushes (including overwritten older items).
    #[must_use]
    pub const fn total_pushed(&self) -> u64 {
        self.total_pushed
    }

    /// Push one record in O(1) without heap allocation, overwriting the oldest entry when full.
    #[inline]
    pub fn push(&mut self, value: T) {
        if N == 0 {
            self.total_pushed = self.total_pushed.saturating_add(1);
            return;
        }
        let write_idx = if self.len < N {
            let idx = (self.head + self.len) % N;
            self.len += 1;
            idx
        } else {
            let idx = self.head;
            self.head = (self.head + 1) % N;
            idx
        };
        if let Some(slot) = self.slots.get_mut(write_idx) {
            *slot = Some(value);
        }
        self.total_pushed = self.total_pushed.saturating_add(1);
    }

    /// Return the `offset`-th oldest retained entry (`0` = oldest, `len - 1` = newest).
    #[must_use]
    pub fn get(&self, offset: usize) -> Option<T> {
        if offset >= self.len || N == 0 {
            return None;
        }
        let idx = (self.head + offset) % N;
        self.slots.get(idx).copied().flatten()
    }

    /// Return the most recently pushed entry.
    #[must_use]
    pub fn latest(&self) -> Option<T> {
        if self.len == 0 {
            None
        } else {
            self.get(self.len - 1)
        }
    }

    /// Snapshot retained entries in chronological order (oldest to newest) on a trigger event.
    #[must_use]
    pub fn snapshot_chronological(&self) -> Vec<T> {
        let mut out = Vec::with_capacity(self.len);
        for offset in 0..self.len {
            if let Some(v) = self.get(offset) {
                out.push(v);
            }
        }
        out
    }

    /// Clear all retained entries while preserving `total_pushed` monotonicity.
    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            *slot = None;
        }
        self.head = 0;
        self.len = 0;
    }
}

/// Undo-log rollbackable union-find (`$alien-graveyard` §7.13) supporting O(log n)
/// deterministic fork snapshots and exact rollback for counterfactual replay forks
/// (`KILL-FARFIELD` full-replay fork compatibility and contact-island partitioning).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistentUnionFind {
    parent: Vec<usize>,
    rank: Vec<u8>,
    components: usize,
    history: Vec<UndoEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UndoEntry {
    child: usize,
    prev_parent: usize,
    root: usize,
    prev_root_rank: u8,
}

/// Opaque snapshot checkpoint token for [`PersistentUnionFind::rollback`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnionFindCheckpoint(usize);

impl PersistentUnionFind {
    /// Construct a disjoint-set forest with `n` singleton elements `0..n`.
    #[must_use]
    pub fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            rank: vec![0; n],
            components: n,
            history: Vec::new(),
        }
    }

    /// Number of elements in the universe.
    #[must_use]
    pub fn len(&self) -> usize {
        self.parent.len()
    }

    /// Whether the universe is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parent.is_empty()
    }

    /// Current count of disjoint connected components.
    #[must_use]
    pub const fn components(&self) -> usize {
        self.components
    }

    /// Record an O(1) snapshot checkpoint to restore later via [`Self::rollback`].
    #[must_use]
    pub fn snapshot(&self) -> UnionFindCheckpoint {
        UnionFindCheckpoint(self.history.len())
    }

    /// Find the canonical representative of `x` without path compression (preserves O(log n) exact undo).
    #[must_use]
    pub fn find(&self, mut x: usize) -> Option<usize> {
        if x >= self.parent.len() {
            return None;
        }
        while let Some(&p) = self.parent.get(x) {
            if p == x {
                return Some(x);
            }
            x = p;
        }
        None
    }

    /// Whether `a` and `b` currently lie in the same connected component.
    #[must_use]
    pub fn connected(&self, a: usize, b: usize) -> bool {
        matches!((self.find(a), self.find(b)), (Some(ra), Some(rb)) if ra == rb)
    }

    /// Union the sets containing `a` and `b`, returning `Some(true)` if two distinct components merged,
    /// `Some(false)` if already connected, or `None` if either index is out of range.
    pub fn union(&mut self, a: usize, b: usize) -> Option<bool> {
        let ra = self.find(a)?;
        let rb = self.find(b)?;
        if ra == rb {
            return Some(false);
        }
        let rank_a = self.rank.get(ra).copied()?;
        let rank_b = self.rank.get(rb).copied()?;
        let (root, child) = if rank_a < rank_b { (rb, ra) } else { (ra, rb) };
        let prev_parent = self.parent.get(child).copied()?;
        let prev_root_rank = self.rank.get(root).copied()?;

        self.history.push(UndoEntry {
            child,
            prev_parent,
            root,
            prev_root_rank,
        });
        if let Some(slot) = self.parent.get_mut(child) {
            *slot = root;
        }
        if rank_a == rank_b
            && let Some(rslot) = self.rank.get_mut(root)
        {
            *rslot = rslot.saturating_add(1);
        }
        self.components = self.components.saturating_sub(1);
        Some(true)
    }

    /// Roll back all unions performed after `checkpoint` in exact LIFO order.
    pub fn rollback(&mut self, checkpoint: UnionFindCheckpoint) {
        while self.history.len() > checkpoint.0 {
            if let Some(entry) = self.history.pop() {
                if let Some(pslot) = self.parent.get_mut(entry.child) {
                    *pslot = entry.prev_parent;
                }
                if let Some(rslot) = self.rank.get_mut(entry.root) {
                    *rslot = entry.prev_root_rank;
                }
                self.components = self.components.saturating_add(1);
            }
        }
    }
}
