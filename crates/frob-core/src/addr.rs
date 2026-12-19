//! Stateless random access to the host referee's Philox4x32-10 blocks.
//! A draw address identifies a physical world and a named consumer.
//! There is no implicit stream cursor or worker-dependent seed.

use fs_rand::{Stream, StreamKey};

/// Namespace and fork are zero for an ordinary recorded world.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorldAddr {
    pub run_seed: u64,
    pub namespace: u32,
    pub world: u32,
    pub episode: u32,
    pub fork: u32,
}

impl WorldAddr {
    #[must_use]
    pub const fn recorded(run_seed: u64, world: u32, episode: u32) -> Self {
        Self {
            run_seed,
            namespace: 0,
            world,
            episode,
            fork: 0,
        }
    }
}

impl TryFrom<crate::fork::WorldAddr> for WorldAddr {
    type Error = std::num::TryFromIntError;

    fn try_from(value: crate::fork::WorldAddr) -> Result<Self, Self::Error> {
        Ok(Self::recorded(
            value.run_seed,
            value.world.try_into()?,
            value.episode.try_into()?,
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StreamId(pub u32);

/// Only the typed helpers in [`crate::streams::key`] can issue addresses.
/// ```compile_fail,E0624
/// use frob_core::addr::{WorldAddr, DrawAddr, StreamId};
/// let _ = DrawAddr::from_parts(WorldAddr::recorded(1,0,0), StreamId(1), 0, 0, 0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DrawAddr {
    world: WorldAddr,
    stream: StreamId,
    entity: u32,
    tick: u64,
    component: u32,
}

impl DrawAddr {
    pub(crate) const fn from_parts(
        world: WorldAddr,
        stream: StreamId,
        entity: u32,
        tick: u64,
        component: u32,
    ) -> Self {
        Self {
            world,
            stream,
            entity,
            tick,
            component,
        }
    }

    #[must_use]
    pub const fn world(self) -> WorldAddr {
        self.world
    }
    #[must_use]
    pub const fn stream(self) -> StreamId {
        self.stream
    }
    #[must_use]
    pub const fn entity(self) -> u32 {
        self.entity
    }
    #[must_use]
    pub const fn tick(self) -> u64 {
        self.tick
    }
    #[must_use]
    pub const fn component(self) -> u32 {
        self.component
    }

    /// Absolute part within a draw. A scene field owns only eight blocks,
    /// so attempts never spill into a neighboring field.
    #[must_use]
    pub fn part(self, j: u32) -> Option<Self> {
        let component = if self.stream == crate::streams::SCENE_FIELD {
            if j >= 8 {
                return None;
            }
            (self.component & !7) | j
        } else {
            j
        };
        Some(Self { component, ..self })
    }
}

fn pair(lo: u32, hi: u32) -> u64 {
    u64::from(lo) | (u64::from(hi) << 32)
}

/// P([world, episode, namespace, fork], seed) followed by the independent
/// stream/entity and tick/component blocks. Preserve both high words.
#[must_use]
pub fn block(addr: DrawAddr) -> [u32; 4] {
    let w = addr.world;
    let k = Stream::at(
        StreamKey {
            seed: w.run_seed,
            kernel: w.fork,
            tile: w.namespace,
        },
        pair(w.world, w.episode),
    );
    let s = Stream::at(
        StreamKey {
            seed: pair(k[0], k[1]),
            kernel: k[3],
            tile: k[2],
        },
        pair(addr.stream.0, addr.entity),
    );
    Stream::at(
        StreamKey {
            seed: pair(s[0], s[1]),
            kernel: 0,
            tile: addr.component,
        },
        addr.tick,
    )
}

/// Exact binary fraction in [0, 1).
#[must_use]
pub fn uniform_f32(word: u32) -> f32 {
    (word >> 8) as f32 * (1. / 16_777_216.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn philox_address_vectors() {
        let zero = WorldAddr::recorded(0, 0, 0);
        let w = WorldAddr::recorded(1, 1337, 0);
        let high = WorldAddr {
            run_seed: 0x0123_4567_89ab_cdef,
            namespace: 1,
            world: u32::MAX,
            episode: 3,
            fork: 5,
        };
        for (world, stream, entity, tick, component, reference) in [
            (
                zero,
                1,
                0,
                0,
                0,
                [0x62ee17e7, 0xb09bf32a, 0xe0864da7, 0xe6a584b3],
            ),
            (
                w,
                1,
                0,
                0,
                0,
                [0xd7c0e0f6, 0x778cf726, 0x7ca82024, 0x646b8b66],
            ),
            (
                w,
                2,
                0,
                0,
                0,
                [0xd7d789b2, 0xd2b3041b, 0x0e31bf4a, 0xf3941a86],
            ),
            (
                w,
                1,
                7,
                1500,
                2,
                [0x46e70c96, 0x7fe4ac79, 0xa23d728e, 0xe75902d7],
            ),
            (
                high,
                17,
                0xdeadbeef,
                u64::MAX,
                3,
                [0x9db453a1, 0xa972fa8f, 0x723016cc, 0x9428937d],
            ),
        ] {
            let addr = DrawAddr::from_parts(world, StreamId(stream), entity, tick, component);
            assert_eq!(block(addr), reference, "{addr:?}");
        }
        assert_eq!(uniform_f32(u32::MAX).to_bits(), 0x3f7fffff);
        assert_eq!(uniform_f32(0).to_bits(), 0);
        assert!(WorldAddr::try_from(crate::fork::WorldAddr::new(0, u64::MAX, 0)).is_err());
    }
}
