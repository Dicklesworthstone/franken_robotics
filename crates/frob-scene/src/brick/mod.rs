//! Band-brick codec, four-entry region palette, per-brick error bound metadata
//! word, `BrickDirectory` trait, and deterministic fixed-order CPU reference
//! sampler (bead `N19b-01`, §19.4, ADR-HAB-01, ADR-HAB-02, KA-426..428, CX-188).

pub mod bound;
pub mod cache;
pub mod codec;
pub mod palette;
pub mod sample;
pub mod seqlock;

pub use bound::{
    BRICK_META_BYTES, BrickBoundComponents, BrickMeta, FLAG_PALETTE_OVERFLOW, MAX_BOUND_UM,
    REFUSAL_RANGED_FIELD_BOUND, lipschitz_worst_case_m,
};
pub use cache::{BrickCache, CacheStats, CachedBrickPool, MAX_FREQ, S3FifoBrickCache};
pub use codec::{
    BRICK_DIM, BRICK_POOLED_BYTES, BRICK_RECORD_BYTES, BRICK_SAMPLES, BRICK_SAMPLES_BYTES,
    BrickError, BrickRecord, FieldParams, QUANT_LEVELS, decode, decode_f32, encode,
    half_quant_step, linear_index, quant_step, truncate,
};
pub use palette::{
    BRICK_PALETTE_BYTES, BRICK_PALETTE_ENTRIES, BRICK_SELECTORS_BYTES, PALETTE_UNUSED,
    RegionPalette, get_selector, pack_regions, set_selector,
};
pub use sample::{
    BrickDirectory, BrickPool, CpuReferenceSampler, FieldSample, Saturation, SliceBrickPool, Slot,
};
pub use seqlock::{
    AtomicWordSeqlock, BrickMetaSnapshot, BrickSnapshotSeqlock, ReadOutcome, SeqWriteGuard,
};
