//! Scan-resistant S3-FIFO brick cache (`AU-06b`, Yang et al. SOSP 2023).
//!
//! Pure safe Rust (`#![forbid(unsafe_code)]`), deterministic eviction order, zero
//! external dependencies, prints nothing (`L-7`).
//!
//! Terrain/habitat SDF sampling interleaves hot contact working-set bricks with
//! one-shot broadphase scans and spatial raycasts. Standard LRU suffers full
//! hot-set eviction during a sequential scan larger than cache capacity. S3-FIFO
//! separates admission into three bounded FIFO queues:
//! - `small` (~10% of capacity, min 1): filters out one-hit wonders; cold entries
//!   (`freq == 0`) are evicted straight to `ghost` without touching `main`.
//! - `main` (~90% of capacity): holds promoted working-set bricks with a 2-bit
//!   saturated frequency counter (`0..=3`, incremented in place on hit with zero
//!   queue mutation).
//! - `ghost` (key-only FIFO sized to `main` capacity): remembers recently evicted
//!   `small` keys so returning entries bypass `small` straight into `main`.

use std::collections::{BTreeMap, VecDeque};

use crate::brick::bound::BrickMeta;
use crate::brick::codec::{BrickError, BrickRecord};
use crate::brick::sample::BrickPool;

/// Maximum value of the 2-bit saturated per-entry hit frequency counter (`0..=3`).
pub const MAX_FREQ: u8 = 3;

/// Deterministic telemetry counters recorded by [`S3FifoBrickCache`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub inserts: u64,
    pub small_to_main_promotions: u64,
    pub ghost_promotions: u64,
    pub scan_evictions: u64,
    pub main_reinsertions: u64,
    pub main_evictions: u64,
}

impl CacheStats {
    /// Total lookups (`hits + misses`).
    #[must_use]
    pub const fn lookups(&self) -> u64 {
        self.hits + self.misses
    }

    /// Hit rate in `[0.0, 1.0]` (`0.0` if no lookups have occurred).
    #[must_use]
    pub fn hit_rate(&self) -> f64 {
        let total = self.lookups();
        if total == 0 {
            0.0
        } else {
            (self.hits as f64) / (total as f64)
        }
    }
}

#[derive(Debug, Clone)]
struct CacheEntry<V> {
    value: V,
    freq: u8,
}

/// Generic bounded scan-resistant S3-FIFO cache (`Yang et al., SOSP 2023`).
///
/// Uses `BTreeMap`/`BTreeSet` + `VecDeque` for 100% deterministic eviction and
/// lookup behavior independent of hash randomization.
#[derive(Debug, Clone)]
pub struct S3FifoBrickCache<K, V> {
    capacity: usize,
    small_cap: usize,
    main_cap: usize,
    ghost_cap: usize,
    entries: BTreeMap<K, CacheEntry<V>>,
    small_queue: VecDeque<K>,
    main_queue: VecDeque<K>,
    ghost_queue: VecDeque<(u64, K)>,
    ghost_tickets: BTreeMap<K, u64>,
    ghost_seq: u64,
    stats: CacheStats,
}

impl<K, V> S3FifoBrickCache<K, V>
where
    K: Ord + Clone,
{
    /// Create a new bounded S3-FIFO cache with total live capacity `capacity >= 1`.
    ///
    /// For `capacity >= 2`, allocates `small_cap = (capacity / 10).max(1)` (at most
    /// `capacity - 1`), `main_cap = capacity - small_cap`, and `ghost_cap = main_cap`.
    /// For `capacity == 1`, `small_cap = 1`, `main_cap = 0`, `ghost_cap = 1`.
    pub fn new(capacity: usize) -> Result<Self, BrickError> {
        if capacity == 0 {
            return Err(BrickError::InvalidParams {
                detail: "S3-FIFO cache capacity must be >= 1",
            });
        }
        let (small_cap, main_cap, ghost_cap) = if capacity == 1 {
            (1, 0, 1)
        } else {
            let s = (capacity / 10).max(1).min(capacity - 1);
            let m = capacity - s;
            (s, m, m)
        };
        Ok(Self {
            capacity,
            small_cap,
            main_cap,
            ghost_cap,
            entries: BTreeMap::new(),
            small_queue: VecDeque::with_capacity(small_cap),
            main_queue: VecDeque::with_capacity(main_cap),
            ghost_queue: VecDeque::with_capacity(ghost_cap),
            ghost_tickets: BTreeMap::new(),
            ghost_seq: 0,
            stats: CacheStats::default(),
        })
    }

    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    #[must_use]
    pub const fn small_capacity(&self) -> usize {
        self.small_cap
    }

    #[must_use]
    pub const fn main_capacity(&self) -> usize {
        self.main_cap
    }

    #[must_use]
    pub const fn ghost_capacity(&self) -> usize {
        self.ghost_cap
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn small_len(&self) -> usize {
        self.small_queue.len()
    }

    #[must_use]
    pub fn main_len(&self) -> usize {
        self.main_queue.len()
    }

    #[must_use]
    pub fn ghost_len(&self) -> usize {
        self.ghost_tickets.len()
    }

    #[must_use]
    pub const fn stats(&self) -> CacheStats {
        self.stats
    }

    /// Reset telemetry counters without clearing cached entries.
    pub fn reset_stats(&mut self) {
        self.stats = CacheStats::default();
    }

    /// Clear all live entries, ghost keys, and telemetry counters.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.small_queue.clear();
        self.main_queue.clear();
        self.ghost_queue.clear();
        self.ghost_tickets.clear();
        self.ghost_seq = 0;
        self.stats = CacheStats::default();
    }

    /// Check whether `key` is currently resident in `small` or `main` without mutating counters.
    #[must_use]
    pub fn contains_key(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    /// Non-mutating lookup without incrementing frequency or hit/miss stats.
    #[must_use]
    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|e| &e.value)
    }

    /// Look up `key`, incrementing its saturated 2-bit frequency counter on hit
    /// with zero queue mutation.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        if let Some(entry) = self.entries.get_mut(key) {
            entry.freq = entry.freq.saturating_add(1).min(MAX_FREQ);
            self.stats.hits += 1;
            Some(&entry.value)
        } else {
            self.stats.misses += 1;
            None
        }
    }

    /// Insert `(key, value)` following the S3-FIFO admission and eviction policy.
    ///
    /// Returns the evicted `(K, V)` pair if an eviction occurred, or `None` if the
    /// key updated an existing resident entry or fit within free capacity.
    pub fn insert(&mut self, key: K, value: V) -> Option<(K, V)> {
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.value = value;
            entry.freq = entry.freq.saturating_add(1).min(MAX_FREQ);
            return None;
        }

        self.stats.inserts += 1;
        let in_ghost = self.ghost_tickets.remove(&key).is_some();
        let evicted = if in_ghost && self.main_cap > 0 {
            let ev = if self.main_queue.len() >= self.main_cap {
                self.evict_main()
            } else {
                None
            };
            self.entries
                .insert(key.clone(), CacheEntry { value, freq: 0 });
            self.main_queue.push_back(key);
            self.stats.ghost_promotions += 1;
            ev
        } else {
            let ev = if self.small_queue.len() >= self.small_cap {
                self.evict_small_one()
            } else {
                None
            };
            self.entries
                .insert(key.clone(), CacheEntry { value, freq: 0 });
            self.small_queue.push_back(key);
            ev
        };

        debug_assert!(self.entries.len() <= self.capacity);
        debug_assert!(self.small_queue.len() <= self.small_cap);
        debug_assert!(self.main_queue.len() <= self.main_cap);
        debug_assert!(self.ghost_tickets.len() <= self.ghost_cap);
        evicted
    }

    /// Return a reference to the cached value for `key`, loading and inserting it on miss.
    pub fn get_or_insert_with<F>(&mut self, key: K, loader: F) -> &V
    where
        F: FnOnce(&K) -> V,
    {
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.freq = entry.freq.saturating_add(1).min(MAX_FREQ);
            self.stats.hits += 1;
        } else {
            self.stats.misses += 1;
            let value = loader(&key);
            let _ = self.insert(key.clone(), value);
        }
        &self.entries[&key].value
    }

    fn evict_small_one(&mut self) -> Option<(K, V)> {
        let head = self.small_queue.pop_front()?;
        let freq = self.entries.get(&head).map(|e| e.freq).unwrap_or(0);
        if freq > 0 && self.main_cap > 0 {
            let evicted = if self.main_queue.len() >= self.main_cap {
                self.evict_main()
            } else {
                None
            };
            if let Some(entry) = self.entries.get_mut(&head) {
                entry.freq = 0;
            }
            self.main_queue.push_back(head);
            self.stats.small_to_main_promotions += 1;
            evicted
        } else {
            let removed = self.entries.remove(&head)?;
            self.push_ghost(head.clone());
            self.stats.scan_evictions += 1;
            Some((head, removed.value))
        }
    }

    fn evict_main(&mut self) -> Option<(K, V)> {
        while let Some(head) = self.main_queue.pop_front() {
            let freq = self.entries.get(&head).map(|e| e.freq).unwrap_or(0);
            if freq > 0 {
                if let Some(entry) = self.entries.get_mut(&head) {
                    entry.freq = freq - 1;
                }
                self.main_queue.push_back(head);
                self.stats.main_reinsertions += 1;
            } else {
                let removed = self.entries.remove(&head)?;
                self.stats.main_evictions += 1;
                return Some((head, removed.value));
            }
        }
        None
    }

    fn push_ghost(&mut self, key: K) {
        if self.ghost_cap == 0 || self.ghost_tickets.contains_key(&key) {
            return;
        }
        while self.ghost_tickets.len() >= self.ghost_cap {
            let Some((ticket, oldest)) = self.ghost_queue.pop_front() else {
                self.ghost_tickets.clear();
                break;
            };
            if self.ghost_tickets.get(&oldest) == Some(&ticket) {
                self.ghost_tickets.remove(&oldest);
                break;
            }
        }
        self.ghost_seq = self.ghost_seq.wrapping_add(1);
        let ticket = self.ghost_seq;
        self.ghost_tickets.insert(key.clone(), ticket);
        self.ghost_queue.push_back((ticket, key));
        if self.ghost_queue.len() > self.ghost_cap.saturating_mul(2).max(4) {
            self.ghost_queue
                .retain(|(t, k)| self.ghost_tickets.get(k) == Some(t));
        }
    }
}

/// Specialized S3-FIFO cache storing `(BrickRecord, BrickMeta)` keyed by coarse
/// cell coordinate `[cx, cy, cz]` (or any custom `Ord + Clone` key such as a slot or hash).
pub type BrickCache<K = [i32; 3]> = S3FifoBrickCache<K, (BrickRecord, BrickMeta)>;

/// Scan-resistant cached adapter wrapping any read-only [`BrickPool`].
#[derive(Debug)]
pub struct CachedBrickPool<'a, P: BrickPool> {
    pool: &'a P,
    cache: S3FifoBrickCache<u32, (BrickRecord, BrickMeta)>,
}

impl<'a, P: BrickPool> CachedBrickPool<'a, P> {
    /// Wrap `pool` with a bounded S3-FIFO brick cache of `capacity` slots.
    pub fn new(pool: &'a P, capacity: usize) -> Result<Self, BrickError> {
        Ok(Self {
            pool,
            cache: S3FifoBrickCache::new(capacity)?,
        })
    }

    /// Fetch `(BrickRecord, BrickMeta)` for `slot`, serving from S3-FIFO on hit
    /// or populating from the underlying [`BrickPool`] on miss.
    pub fn fetch(&mut self, slot: u32) -> Option<&(BrickRecord, BrickMeta)> {
        if self.cache.contains_key(&slot) {
            return self.cache.get(&slot);
        }
        self.cache.stats.misses += 1;
        let (rec, meta) = self.pool.get(slot)?;
        let _ = self.cache.insert(slot, (rec.clone(), meta));
        self.cache.peek(&slot)
    }

    #[must_use]
    pub const fn stats(&self) -> CacheStats {
        self.cache.stats()
    }

    #[must_use]
    pub fn cache(&self) -> &S3FifoBrickCache<u32, (BrickRecord, BrickMeta)> {
        &self.cache
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brick::codec::FieldParams;
    use crate::brick::sample::SliceBrickPool;

    /// Minimal reference LRU cache used solely as the baseline in the scan-resistance test.
    struct ReferenceLru<K> {
        cap: usize,
        order: VecDeque<K>,
        hits: u64,
        misses: u64,
    }

    impl<K: PartialEq + Clone> ReferenceLru<K> {
        fn new(cap: usize) -> Self {
            Self {
                cap,
                order: VecDeque::with_capacity(cap),
                hits: 0,
                misses: 0,
            }
        }

        fn access(&mut self, key: K) -> bool {
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
                self.order.push_back(key);
                self.hits += 1;
                true
            } else {
                self.misses += 1;
                if self.order.len() >= self.cap {
                    self.order.pop_front();
                }
                self.order.push_back(key);
                false
            }
        }
    }

    #[test]
    fn s3fifo_resists_one_shot_sequential_scan_while_lru_thrashes() {
        const CAP: usize = 64;
        const HOT_COUNT: u32 = 32;
        const SCAN_COUNT: u32 = 500;

        let mut s3 = S3FifoBrickCache::<u32, u64>::new(CAP).unwrap();
        let mut lru = ReferenceLru::<u32>::new(CAP);

        // Phase 1: Warm up the 32 hot working-set contact bricks (repeated accesses promote
        // them cleanly from `small` into `main` with positive frequency).
        for _ in 0..4 {
            for k in 0..HOT_COUNT {
                if s3.get(&k).is_none() {
                    let _ = s3.insert(k, u64::from(k) * 10);
                }
                lru.access(k);
            }
        }
        // Push the remaining 6 warm entries sitting in `small` into `main` by touching 6 extra
        // warmup bricks once so all 32 hot bricks live safely in `main`.
        for k in 10_000..10_006 {
            let _ = s3.insert(k, u64::from(k));
            lru.access(k);
        }
        // Re-touch hot set once to give every hot entry freq >= 1 in `main`.
        for k in 0..HOT_COUNT {
            assert_eq!(s3.get(&k).copied(), Some(u64::from(k) * 10));
            assert!(lru.access(k));
        }

        // Phase 2: Interleave a 500-brick one-shot sequential broadphase/raycast scan!
        for scan_k in 1_000..(1_000 + SCAN_COUNT) {
            assert!(s3.get(&scan_k).is_none());
            let _ = s3.insert(scan_k, u64::from(scan_k));
            lru.access(scan_k);
        }

        // Phase 3: Re-query the 32 hot working-set bricks right after the scan!
        let mut s3_hot_hits = 0usize;
        let mut lru_hot_hits = 0usize;
        for k in 0..HOT_COUNT {
            if let Some(&val) = s3.get(&k) {
                assert_eq!(val, u64::from(k) * 10);
                s3_hot_hits += 1;
            }
            if lru.access(k) {
                lru_hot_hits += 1;
            }
        }

        let s3_rate = (s3_hot_hits as f64) / (HOT_COUNT as f64);
        let lru_rate = (lru_hot_hits as f64) / (HOT_COUNT as f64);
        assert!(
            s3_rate >= 0.90,
            "S3-FIFO must retain >= 90% of hot set after 500-brick scan, got {:.1}% ({s3_hot_hits}/{HOT_COUNT})",
            s3_rate * 100.0
        );
        assert_eq!(
            lru_hot_hits,
            0,
            "baseline LRU should suffer 0% hot-set retention after 500-brick scan, got {:.1}%",
            lru_rate * 100.0
        );
        assert!(s3.stats().scan_evictions >= u64::from(SCAN_COUNT - 10));
    }

    #[test]
    fn capacity_ghost_and_determinism_invariants_hold_under_mixed_workload() {
        assert!(S3FifoBrickCache::<u32, u32>::new(0).is_err());

        let run_trace = || {
            let mut cache = S3FifoBrickCache::<[i32; 3], u64>::new(32).unwrap();
            let mut trace = Vec::new();
            let mut state = 0x9e37_79b9_7f4a_7c15_u64;
            for step in 0..1_200_u64 {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                let key = if step % 5 < 3 {
                    // Skewed hot cluster (0..18)
                    let idx = ((state >> 32) % 18) as i32;
                    [idx, idx % 3, 0]
                } else {
                    // Cold one-shot scan
                    [1000 + (step as i32), 0, 0]
                };
                let hit = cache.get(&key).is_some();
                if !hit {
                    let val = (key[0] as u64).wrapping_mul(31) ^ (key[1] as u64);
                    let _ = cache.insert(key, val);
                } else {
                    let expected = (key[0] as u64).wrapping_mul(31) ^ (key[1] as u64);
                    assert_eq!(cache.peek(&key).copied(), Some(expected));
                }
                assert!(cache.len() <= cache.capacity());
                assert!(cache.small_len() <= cache.small_capacity());
                assert!(cache.main_len() <= cache.main_capacity());
                assert!(cache.ghost_len() <= cache.ghost_capacity());
                assert_eq!(cache.small_len() + cache.main_len(), cache.len());
                trace.push(hit);
            }
            (trace, cache.stats())
        };

        let (t1, s1) = run_trace();
        let (t2, s2) = run_trace();
        assert_eq!(t1, t2, "S3-FIFO hit/miss trace must be bit-identical");
        assert_eq!(s1, s2, "S3-FIFO stats must be deterministic");
        assert!(
            s1.ghost_promotions > 0,
            "ghost queue should promote returning keys"
        );
    }

    #[test]
    fn ghost_hit_promotes_returning_brick_directly_into_main() {
        let mut cache = S3FifoBrickCache::<u32, u32>::new(10).unwrap();
        assert_eq!(cache.small_capacity(), 1);
        assert_eq!(cache.main_capacity(), 9);

        // Insert key 42 once -> goes to small; insert key 99 -> evicts 42 to ghost.
        assert!(cache.insert(42, 420).is_none());
        let evicted = cache.insert(99, 990);
        assert_eq!(evicted, Some((42, 420)));
        assert_eq!(cache.ghost_len(), 1);

        // Re-inserting 42 hits ghost -> admitted directly into main!
        assert!(cache.insert(42, 421).is_none());
        assert_eq!(cache.stats().ghost_promotions, 1);
        assert_eq!(cache.main_len(), 1);
        assert_eq!(cache.get(&42), Some(&421));
    }

    #[test]
    fn cached_brick_pool_serves_real_brick_records_accurately() {
        let params = FieldParams::new(0.02, 0.25).unwrap();
        let mut records = Vec::new();
        let mut metas = Vec::new();
        for i in 0..8_u16 {
            let d = [0.01 * f64::from(i); crate::brick::BRICK_SAMPLES];
            let r = [i; crate::brick::BRICK_SAMPLES];
            let (rec, ovf) = BrickRecord::encode_from_fields(&d, &r, params.truncation_m).unwrap();
            let meta = BrickMeta::from_bound_m(0.005, ovf).unwrap();
            records.push(rec);
            metas.push(meta);
        }
        let backing = SliceBrickPool::new(&records, &metas).unwrap();
        let mut cached = CachedBrickPool::new(&backing, 4).unwrap();

        let (r0, m0) = cached.fetch(0).unwrap();
        assert_eq!(r0, &records[0]);
        assert_eq!(*m0, metas[0]);
        assert_eq!(cached.stats().misses, 1);
        assert_eq!(cached.stats().hits, 0);

        let (r0_again, m0_again) = cached.fetch(0).unwrap();
        assert_eq!(r0_again, &records[0]);
        assert_eq!(*m0_again, metas[0]);
        assert_eq!(cached.stats().hits, 1);
        assert!(cached.fetch(99).is_none());
    }

    #[test]
    fn aba_ghost_reentry_preserves_fifo_eviction_order() {
        // capacity=3 -> small_cap=1, main_cap=2, ghost_cap=2.
        let mut cache = S3FifoBrickCache::<u32, u32>::new(3).unwrap();
        assert_eq!(cache.small_capacity(), 1);
        assert_eq!(cache.main_capacity(), 2);
        assert_eq!(cache.ghost_capacity(), 2);

        // 1 enters small, then 2 evicts 1 into ghost.
        assert!(cache.insert(1, 10).is_none());
        assert_eq!(cache.insert(2, 20), Some((1, 10)));
        assert_eq!(cache.ghost_len(), 1);

        // Re-inserting 1 hits ghost and promotes 1 into main, leaving a stale ghost_queue entry for 1.
        assert!(cache.insert(1, 11).is_none());
        assert_eq!(cache.stats().ghost_promotions, 1);
        assert_eq!(cache.ghost_len(), 0);

        // 3 evicts 2 into ghost (ghost live: {2}; queue has stale 1 before live 2).
        assert_eq!(cache.insert(3, 30), Some((2, 20)));
        assert_eq!(cache.ghost_len(), 1);

        // Promote 3 and 4 into main so 1 is evicted from main without touching ghost.
        assert_eq!(cache.get(&3), Some(&30));
        assert!(cache.insert(4, 40).is_none()); // 3 -> main=[1,3], small=[4]
        assert_eq!(cache.get(&4), Some(&40));
        assert_eq!(cache.insert(5, 50), Some((1, 11))); // 4 -> main=[3,4], evicts 1 from main

        // Promote 5 into main and admit 1 fresh into small (main=[4,5], small=[1]).
        assert_eq!(cache.get(&5), Some(&50));
        assert_eq!(cache.insert(1, 12), Some((3, 30)));

        // Evict cold 1 from small back into ghost (ghost live: {2, 1} at capacity; 2 is older than 1).
        assert_eq!(cache.insert(6, 60), Some((1, 12)));
        assert_eq!(cache.ghost_len(), 2);

        // Evict cold 6 from small into ghost -> must evict oldest live ghost key (2), NOT brand-new 1.
        assert_eq!(cache.insert(7, 70), Some((6, 60)));
        assert_eq!(cache.ghost_len(), 2);

        // Re-inserting 1 must still hit ghost and promote into main.
        let _ = cache.insert(1, 13);
        assert_eq!(
            cache.stats().ghost_promotions,
            2,
            "stale ghost tombstone must not evict freshly re-entered key 1 ahead of older key 2"
        );
        // Re-inserting 2 must NOT hit ghost (2 was the oldest and should have been evicted).
        let _ = cache.insert(2, 21);
        assert_eq!(cache.stats().ghost_promotions, 2);
    }
}
