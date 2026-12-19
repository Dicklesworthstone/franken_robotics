//! Host keying helpers needed by the symmetry referee. The N35-23
//! allocations are stable across versions. Keep identifiers out of call
//! sites, and fail closed for domains outside this supported subset.

use crate::addr::{DrawAddr, StreamId, WorldAddr};
use crate::proof::CanonicalEncoder;

pub const SCENE_FIELD: StreamId = StreamId(3);
pub const ACTION_SAMPLING: StreamId = StreamId(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamDomainMismatch(pub StreamId);

#[must_use]
pub fn entity_of_name(family: &str, name: &str) -> u32 {
    let mut out = CanonicalEncoder::new();
    out.str("frob.stream.entity/1");
    out.str(family);
    out.str(name);
    let digest = out.finish_digest();
    let &[a, b, c, d, ..] = digest.as_bytes();
    u32::from_le_bytes([a, b, c, d])
}

pub mod key {
    use super::*;

    /// Action draws have no robot-dependent entity. The decision index
    /// enters the counter and the channel is selected by `part`.
    pub fn by_engine(
        world: WorldAddr,
        stream: StreamId,
        id: u32,
        index: u64,
    ) -> Result<DrawAddr, StreamDomainMismatch> {
        if stream != ACTION_SAMPLING || id != 0 {
            return Err(StreamDomainMismatch(stream));
        }
        Ok(DrawAddr::from_parts(world, stream, id, index, 0))
    }

    /// A stationary field is read at an anchored tile independent of
    /// how many times, in what order or by which leg the tile is visited.
    pub fn by_cell(
        world: WorldAddr,
        stream: StreamId,
        cell: u32,
        field: &str,
    ) -> Result<DrawAddr, StreamDomainMismatch> {
        if stream != SCENE_FIELD || field.is_empty() {
            return Err(StreamDomainMismatch(stream));
        }
        let component = entity_of_name("scene-field", field) << 3;
        Ok(DrawAddr::from_parts(world, stream, cell, 0, component))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addr::block;

    #[test]
    fn exposure_is_never_a_decision_index() {
        let w = WorldAddr::recorded(51, 128, 2);
        assert_eq!(
            key::by_engine(w, SCENE_FIELD, 0, 0),
            Err(StreamDomainMismatch(SCENE_FIELD))
        );
        assert!(key::by_engine(w, ACTION_SAMPLING, 1, 2).is_err());
        assert!(key::by_cell(w, ACTION_SAMPLING, 0, "friction").is_err());
        let f = key::by_cell(w, SCENE_FIELD, 7, "friction").unwrap();
        let r = key::by_cell(w, SCENE_FIELD, 7, "restitution").unwrap();
        assert_ne!(f.component(), r.component());
        assert!(f.part(7).is_some());
        assert!(f.part(8).is_none());
        let decision = key::by_engine(w, ACTION_SAMPLING, 0, 7).unwrap();
        let first = block(decision);
        assert_ne!(first, block(decision.part(1).unwrap()));
        assert_ne!(first, block(f));
        assert_eq!(first, block(decision));
    }
}
