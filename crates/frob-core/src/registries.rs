//! Authority boundary for compute decisions. A caller-supplied root can
//! demonstrate admission but can never grant resources beyond the record.

use crate::envelope_escrow::{ComputeEnvelopePolicy, EnvelopeClass};
use crate::id::{Blake3, hash_blob};

const RECORD: &str = include_str!("../../../registries/compute_envelope.toml");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootKind {
    Embedded,
    Override,
}

impl RootKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Embedded => "embedded",
            Self::Override => "override",
        }
    }
}

/// The two policies are deliberately kept together. A scratch registry
/// cannot replace the embedded limits, even if supplied by an MCP caller.
#[derive(Clone, Debug)]
pub struct ComputeRegistries {
    record: ComputeEnvelopePolicy,
    scratch: Option<ComputeEnvelopePolicy>,
    digest: Blake3,
}

impl ComputeRegistries {
    #[must_use]
    pub fn new(override_toml: Option<&str>) -> Self {
        fn parse(input: &str) -> ComputeEnvelopePolicy {
            ComputeEnvelopePolicy::parse_toml(input).unwrap_or_else(|_| ComputeEnvelopePolicy {
                in_force: EnvelopeClass::E0,
                classes: Default::default(),
                requests: Vec::new(),
            })
        }
        Self {
            record: parse(RECORD),
            scratch: override_toml.map(parse),
            digest: hash_blob(override_toml.unwrap_or(RECORD).as_bytes()),
        }
    }

    #[must_use]
    pub fn decision(&self) -> &ComputeEnvelopePolicy {
        self.scratch.as_ref().unwrap_or(&self.record)
    }

    #[must_use]
    pub fn record(&self) -> &ComputeEnvelopePolicy {
        &self.record
    }

    #[must_use]
    pub fn kind(&self) -> RootKind {
        if self.scratch.is_some() {
            RootKind::Override
        } else {
            RootKind::Embedded
        }
    }

    #[must_use]
    pub fn digest(&self) -> Blake3 {
        self.digest
    }
}

#[must_use]
pub fn scratch_hold(
    needed: EnvelopeClass,
    record: EnvelopeClass,
    kind: RootKind,
) -> Option<&'static str> {
    (kind == RootKind::Override && needed > record).then_some("scratch-approval")
}
