//! Closed-loop symmetry licences (INV-SENS-08). The controller receives
//! only the intersection it requested, before any runtime stabilizers.
//!
//! ```compile_fail
//! use frob_sense::symmetry::guard::Licensed;
//! use frob_algebra::group::context::MechGroup;
//! fn consume(_: Licensed<'_>) {}
//! fn reject(mechanical: MechGroup) { consume(mechanical) }
//! ```

use frob_algebra::group::context::{ObsGroup, Observation, Subgroup};
use frob_core::id::Blake3;
use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};

/// Observed robot and task, at acquisition of the scene family. The
/// exact acquired robot, calibration, sensors, payload and task are bound
/// to `group` by discovery. Within-family boundary changes are checked by
/// the instantaneous or stride stabilizer, independently of this guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    group: ObsGroup,
    family: Blake3,
}

/// Current observation tuple. The controller must supply it on every use.
#[derive(Debug, Clone, Copy)]
pub struct Current<'a> {
    pub observation: &'a Observation,
    pub family: Blake3,
}

/// An observation-level licence for a specific subgroup. Further context
/// checks are mandatory before it can drive a reduction.
#[derive(Debug)]
pub struct Licensed<'a> {
    observation: &'a Observed,
    requested: &'a Subgroup,
}

impl<'a> Licensed<'a> {
    #[must_use]
    pub const fn requested(&self) -> &'a Subgroup {
        self.requested
    }

    #[must_use]
    pub const fn observation(&self) -> &'a Observed {
        self.observation
    }
}

impl Observed {
    #[must_use]
    pub const fn new(group: ObsGroup, family: Blake3) -> Self {
        Self { group, family }
    }

    #[must_use]
    pub const fn group(&self) -> &ObsGroup {
        &self.group
    }

    #[must_use]
    pub const fn family(&self) -> Blake3 {
        self.family
    }

    /// Check the *whole* request against Γ_obs first. Otherwise a context
    /// rejection of an earlier element could mask a sensor error.
    pub fn license<'a>(
        &'a self,
        current: Current<'_>,
        requested: &'a Subgroup,
    ) -> Result<Licensed<'a>, Box<Refusal>> {
        let licensed = self.group.elements();
        let refusal = |pointer: String, observed: String, first: String| {
            Box::new(Refusal::new(
                RefusalCode::FrobRef443,
                "A symmetry consumer names a group element outside Γ_obs",
                pointer,
                observed,
                format!("current Γ_obs = {:?}", licensed.elements()),
                "group-element",
                RetryPolicy::AfterChange,
                vec![
                    Repair::new(first),
                    Repair::new("Change the sensor suite using the restoring edit"),
                    Repair::new("Restrict to open-loop mechanics"),
                ],
            ))
        };
        if self.group.key() != current.observation || self.family != current.family {
            return Err(refusal(
                "/observation".into(),
                "stale-group".into(),
                "Recompute Γ_obs for the current tuple".into(),
            ));
        }
        let permitted = format!("Use Γ_obs = {:?}", licensed.elements());
        if licensed.parent() != requested.parent() {
            return Err(refusal(
                "/group".into(),
                "different parent action".into(),
                permitted,
            ));
        }
        for &g in requested.elements() {
            if !licensed.contains(g) {
                return Err(refusal(
                    format!("/group/{g}"),
                    format!("element {g} broken by {:?}", self.group.breaker(g)),
                    permitted,
                ));
            }
        }
        Ok(Licensed {
            observation: self,
            requested,
        })
    }
}
