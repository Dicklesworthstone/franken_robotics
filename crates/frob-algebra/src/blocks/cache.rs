//! Caller-owned decomposition cache. The model id only identifies a body.
//! Sensor order, mounts, task and subgroup can still differ on that body.

use std::sync::Arc;

use super::{EquivariantLinear, ObsGroup, Result, SignedPermOp};
use crate::group::context::{Observation, Subgroup};

/// Holds the last admitted layer. A failed replacement leaves the previous
/// entry intact but never returns it for another model or channel list.
#[derive(Default, Debug)]
pub struct LayerCache {
    last: Option<(Observation, Subgroup, Arc<EquivariantLinear>)>,
}

impl LayerCache {
    pub fn get_or_build(
        &mut self,
        obs: &ObsGroup,
        input: &[SignedPermOp],
        output: &[SignedPermOp],
    ) -> Result<Arc<EquivariantLinear>> {
        if let Some((key, group, layer)) = &self.last
            && key == obs.key()
            && group == obs.elements()
            && layer.input == input
            && layer.output == output
        {
            return Ok(Arc::clone(layer));
        }
        let layer = Arc::new(EquivariantLinear::new(obs, input, output)?);
        self.last = Some((
            obs.key().clone(),
            obs.elements().clone(),
            Arc::clone(&layer),
        ));
        Ok(layer)
    }
}
