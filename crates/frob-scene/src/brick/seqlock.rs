//! Strictly safe, data-race-free atomic-word seqlock snapshot reader (`AU-06b`).
//!
//! Pure safe Rust (`#![forbid(unsafe_code)]`), zero external crates, prints nothing (`L-7`).
//!
//! Follows Hans Boehm (2012, *"Can Seqlocks Get Along with Programming Language Memory
//! Models?"*): every payload word is an [`AtomicU64`] accessed with `Relaxed` ordering,
//! bracketed by an odd/even [`AtomicU64`] sequence counter with `Acquire`/`Release`
//! synchronization and explicit `Release`/`Acquire` fences:
//! - Writer claims an even sequence `2k -> 2k + 1` via CAS (`Acquire`), executes
//!   `fence(Ordering::Release)`, stores all `N` payload words (`Relaxed`), and publishes
//!   `2k + 2` (`Release`).
//! - Reader loads `s1 = seq.load(Acquire)`; if even, reads all `N` payload words
//!   (`Relaxed`), executes `fence(Ordering::Acquire)`, and reloads `s2 = seq.load(Relaxed)`.
//!   If `s1 == s2`, the snapshot is guaranteed 100% consistent and tear-free without
//!   blocking writers or holding a mutex.
//! - Readers always use a bounded spin budget (`max_spins`), returning
//!   [`ReadOutcome::ContendedFallback`] rather than livelocking under writer starvation.

use std::hint;
use std::sync::atomic::{AtomicU64, Ordering, fence};

use crate::brick::bound::BrickMeta;

/// Result of a bounded lock-free seqlock snapshot read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOutcome<T> {
    /// Tear-free snapshot observed at even `sequence` after `retries` spin attempts.
    Consistent {
        value: T,
        sequence: u64,
        retries: usize,
    },
    /// Writer remained continuously active across all `attempts` spin iterations;
    /// caller should fall back cleanly rather than livelocking.
    ContendedFallback { attempts: usize },
}

impl<T> ReadOutcome<T> {
    #[must_use]
    pub const fn is_consistent(&self) -> bool {
        matches!(self, Self::Consistent { .. })
    }

    #[must_use]
    pub fn into_value(self) -> Option<T> {
        match self {
            Self::Consistent { value, .. } => Some(value),
            Self::ContendedFallback { .. } => None,
        }
    }
}

/// Strictly safe (`#![forbid(unsafe_code)]`) atomic-word seqlock holding `N` 64-bit words.
///
/// Supports arbitrary concurrent readers and serialized atomic writers via CAS on the
/// even/odd sequence counter.
#[derive(Debug)]
pub struct AtomicWordSeqlock<const N: usize> {
    seq: AtomicU64,
    words: [AtomicU64; N],
}

/// Scoped write guard holding the odd sequence number while an in-progress multi-word
/// update is staged. Calling [`SeqWriteGuard::commit`] writes the payload and publishes
/// the next even sequence; dropping without committing also advances cleanly to the next
/// even sequence so readers are never wedged permanently in an odd state.
#[derive(Debug)]
pub struct SeqWriteGuard<'a, const N: usize> {
    lock: &'a AtomicWordSeqlock<N>,
    odd_seq: u64,
    committed: bool,
}

impl<const N: usize> SeqWriteGuard<'_, N> {
    /// Write `value` into the atomic payload words and publish the next even sequence.
    pub fn commit(mut self, value: [u64; N]) -> u64 {
        for (slot, word) in self.lock.words.iter().zip(value) {
            slot.store(word, Ordering::Relaxed);
        }
        let next_even = self.odd_seq.wrapping_add(1);
        self.lock.seq.store(next_even, Ordering::Release);
        self.committed = true;
        next_even
    }
}

impl<const N: usize> Drop for SeqWriteGuard<'_, N> {
    fn drop(&mut self) {
        if !self.committed {
            let next_even = self.odd_seq.wrapping_add(1);
            self.lock.seq.store(next_even, Ordering::Release);
        }
    }
}

impl<const N: usize> AtomicWordSeqlock<N> {
    /// Construct a new seqlock initialized to `initial` at even sequence `0`.
    #[must_use]
    pub fn new(initial: [u64; N]) -> Self {
        Self {
            seq: AtomicU64::new(0),
            words: std::array::from_fn(|i| AtomicU64::new(initial[i])),
        }
    }

    /// Observe the current raw sequence counter (even = stable, odd = write in progress).
    #[must_use]
    pub fn sequence(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

    /// Acquire exclusive writer ownership (transitioning `seq` from even `2k` to odd `2k+1`)
    /// and return a scoped [`SeqWriteGuard`].
    pub fn begin_write(&self) -> SeqWriteGuard<'_, N> {
        let mut s = self.seq.load(Ordering::Relaxed);
        loop {
            if s & 1 != 0 {
                hint::spin_loop();
                s = self.seq.load(Ordering::Relaxed);
                continue;
            }
            let odd = s.wrapping_add(1);
            match self
                .seq
                .compare_exchange_weak(s, odd, Ordering::Acquire, Ordering::Relaxed)
            {
                Ok(_) => {
                    // Boehm 2012: Release fence orders the odd sequence store before any
                    // subsequent Relaxed payload word stores.
                    fence(Ordering::Release);
                    return SeqWriteGuard {
                        lock: self,
                        odd_seq: odd,
                        committed: false,
                    };
                }
                Err(observed) => s = observed,
            }
        }
    }

    /// Atomically publish a new `N`-word snapshot and return the published even sequence.
    pub fn write(&self, value: [u64; N]) -> u64 {
        self.begin_write().commit(value)
    }

    /// Attempt a tear-free lock-free snapshot read with at most `max_spins` iterations.
    ///
    /// Returns [`ReadOutcome::ContendedFallback`] immediately if `max_spins == 0` or if
    /// concurrent writes prevent a consistent observation across all `max_spins` attempts.
    #[must_use]
    pub fn try_read_bounded(&self, max_spins: usize) -> ReadOutcome<[u64; N]> {
        for attempt in 0..max_spins {
            let s1 = self.seq.load(Ordering::Acquire);
            if s1 & 1 != 0 {
                hint::spin_loop();
                continue;
            }
            let mut buf = [0u64; N];
            for (dst, src) in buf.iter_mut().zip(self.words.iter()) {
                *dst = src.load(Ordering::Relaxed);
            }
            // Boehm 2012: Acquire fence guarantees all Relaxed payload loads complete
            // before reloading the sequence counter.
            fence(Ordering::Acquire);
            let s2 = self.seq.load(Ordering::Relaxed);
            if s1 == s2 {
                return ReadOutcome::Consistent {
                    value: buf,
                    sequence: s1,
                    retries: attempt,
                };
            }
            hint::spin_loop();
        }
        ReadOutcome::ContendedFallback {
            attempts: max_spins,
        }
    }
}

/// Multi-word immutable brick/scene metadata snapshot published atomically through
/// [`BrickSnapshotSeqlock`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BrickMetaSnapshot {
    pub generation: u64,
    pub coarse_origin: [i32; 3],
    pub slot: u32,
    pub meta: BrickMeta,
    pub content_tag: u64,
}

impl BrickMetaSnapshot {
    #[inline]
    #[must_use]
    pub const fn to_words(self) -> [u64; 5] {
        let w1 = (((self.coarse_origin[0] as u32) as u64) << 32)
            | ((self.coarse_origin[1] as u32) as u64);
        let w2 = (((self.coarse_origin[2] as u32) as u64) << 32) | (self.slot as u64);
        let w3 = ((self.meta.bound_um as u64) << 16) | (self.meta.flags as u64);
        [self.generation, w1, w2, w3, self.content_tag]
    }

    #[inline]
    #[must_use]
    pub const fn from_words(words: [u64; 5]) -> Self {
        let cx = ((words[1] >> 32) as u32) as i32;
        let cy = (words[1] as u32) as i32;
        let cz = ((words[2] >> 32) as u32) as i32;
        let slot = words[2] as u32;
        let bound_um = ((words[3] >> 16) & 0xffff) as u16;
        let flags = (words[3] & 0xffff) as u16;
        Self {
            generation: words[0],
            coarse_origin: [cx, cy, cz],
            slot,
            meta: BrickMeta { bound_um, flags },
            content_tag: words[4],
        }
    }
}

/// Typed lock-free seqlock publishing [`BrickMetaSnapshot`] updates for concurrent
/// terrain/habitat samplers without reader mutex contention.
#[derive(Debug)]
pub struct BrickSnapshotSeqlock {
    inner: AtomicWordSeqlock<5>,
}

impl BrickSnapshotSeqlock {
    #[must_use]
    pub fn new(initial: BrickMetaSnapshot) -> Self {
        Self {
            inner: AtomicWordSeqlock::new(initial.to_words()),
        }
    }

    /// Publish a new brick/scene metadata snapshot and return the new even sequence number.
    pub fn publish(&self, snapshot: BrickMetaSnapshot) -> u64 {
        self.inner.write(snapshot.to_words())
    }

    /// Perform a tear-free lock-free snapshot read bounded by `max_spins`.
    #[must_use]
    pub fn try_read_bounded(&self, max_spins: usize) -> ReadOutcome<BrickMetaSnapshot> {
        match self.inner.try_read_bounded(max_spins) {
            ReadOutcome::Consistent {
                value,
                sequence,
                retries,
            } => ReadOutcome::Consistent {
                value: BrickMetaSnapshot::from_words(value),
                sequence,
                retries,
            },
            ReadOutcome::ContendedFallback { attempts } => {
                ReadOutcome::ContendedFallback { attempts }
            }
        }
    }

    #[must_use]
    pub fn sequence(&self) -> u64 {
        self.inner.sequence()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::thread;

    use super::*;

    #[test]
    fn brick_meta_snapshot_roundtrips_all_signed_and_unsigned_fields_losslessly() {
        let snap = BrickMetaSnapshot {
            generation: 0x1234_5678_9abc_def0,
            coarse_origin: [-42, i32::MIN, i32::MAX],
            slot: 0xdead_beef,
            meta: BrickMeta {
                bound_um: 65_535,
                flags: 1,
            },
            content_tag: 0xfedc_ba98_7654_3210,
        };
        let words = snap.to_words();
        assert_eq!(BrickMetaSnapshot::from_words(words), snap);
    }

    #[test]
    fn bounded_spin_returns_contended_fallback_when_writer_holds_odd_sequence() {
        let lock = AtomicWordSeqlock::<4>::new([10, 11, 12, 13]);
        assert_eq!(lock.sequence(), 0);
        assert_eq!(
            lock.try_read_bounded(0),
            ReadOutcome::ContendedFallback { attempts: 0 }
        );

        let guard = lock.begin_write();
        assert_eq!(
            lock.sequence() & 1,
            1,
            "active writer must hold odd sequence"
        );
        let outcome = lock.try_read_bounded(16);
        assert_eq!(outcome, ReadOutcome::ContendedFallback { attempts: 16 });

        let published_seq = guard.commit([20, 21, 22, 23]);
        assert_eq!(published_seq, 2);
        assert_eq!(
            lock.try_read_bounded(4),
            ReadOutcome::Consistent {
                value: [20, 21, 22, 23],
                sequence: 2,
                retries: 0,
            }
        );
    }

    #[test]
    fn multithreaded_seqlock_stress_observes_zero_torn_snapshots() {
        let lock = Arc::new(AtomicWordSeqlock::<6>::new([0, 1, 2, 3, 4, 5]));
        let stop = Arc::new(AtomicBool::new(false));
        let consistent_reads = Arc::new(AtomicUsize::new(0));
        let torn_reads = Arc::new(AtomicUsize::new(0));

        // 1 writer continuously publishing correlated multi-word snapshots `word[i] == base + i`.
        let writer_lock = Arc::clone(&lock);
        let writer_stop = Arc::clone(&stop);
        let writer = thread::spawn(move || {
            let mut base = 1_u64;
            while !writer_stop.load(Ordering::Relaxed) {
                writer_lock.write([
                    base,
                    base.wrapping_add(1),
                    base.wrapping_add(2),
                    base.wrapping_add(3),
                    base.wrapping_add(4),
                    base.wrapping_add(5),
                ]);
                if base & 0xff == 0 {
                    thread::yield_now();
                }
                base = base.wrapping_add(1);
            }
        });

        // 4 concurrent readers each verifying 15,000 consistent tear-free reads (60,000 total).
        let mut readers = Vec::new();
        for _ in 0..4 {
            let r_lock = Arc::clone(&lock);
            let r_ok = Arc::clone(&consistent_reads);
            let r_torn = Arc::clone(&torn_reads);
            readers.push(thread::spawn(move || {
                let mut observed = 0usize;
                while observed < 15_000 {
                    match r_lock.try_read_bounded(256) {
                        ReadOutcome::Consistent {
                            value, sequence, ..
                        } => {
                            assert_eq!(
                                sequence & 1,
                                0,
                                "consistent read must observe even sequence"
                            );
                            let base = value[0];
                            let ok = value
                                .iter()
                                .enumerate()
                                .all(|(i, &w)| w == base.wrapping_add(i as u64));
                            if ok {
                                r_ok.fetch_add(1, Ordering::Relaxed);
                            } else {
                                r_torn.fetch_add(1, Ordering::Relaxed);
                            }
                            observed += 1;
                        }
                        ReadOutcome::ContendedFallback { .. } => {
                            thread::yield_now();
                        }
                    }
                }
            }));
        }

        for r in readers {
            r.join().expect("reader thread joined cleanly");
        }
        stop.store(true, Ordering::Relaxed);
        writer.join().expect("writer thread joined cleanly");

        assert_eq!(
            torn_reads.load(Ordering::Relaxed),
            0,
            "seqlock must NEVER expose a torn multi-word snapshot"
        );
        assert_eq!(
            consistent_reads.load(Ordering::Relaxed),
            60_000,
            "all 60,000 consistent snapshots must be tear-free"
        );
    }

    #[test]
    fn typed_brick_snapshot_seqlock_publishes_and_reads_consistently() {
        let initial = BrickMetaSnapshot {
            generation: 1,
            coarse_origin: [0, 0, 0],
            slot: 7,
            meta: BrickMeta {
                bound_um: 1200,
                flags: 0,
            },
            content_tag: 0x1111_2222_3333_4444,
        };
        let lock = BrickSnapshotSeqlock::new(initial);
        assert_eq!(lock.try_read_bounded(8).into_value(), Some(initial));

        let updated = BrickMetaSnapshot {
            generation: 2,
            coarse_origin: [-3, 5, -9],
            slot: 42,
            meta: BrickMeta {
                bound_um: 3400,
                flags: 1,
            },
            content_tag: 0xaaaa_bbbb_cccc_dddd,
        };
        assert_eq!(lock.publish(updated), 2);
        assert_eq!(lock.try_read_bounded(8).into_value(), Some(updated));
    }
}
