//! Offline inference checkpoint bridge for frob-learn's CPU velocity
//! task. Loading requires the expected PolicyId, both embedded digests,
//! a supported manifest, exact tensor layout and an explicit role bind.
use crate::safetensors::{SafeTensorsArchive, TensorData, policy_weight_digest};
use crate::{TensorDtype, WeightsError};
use frob_core::id::{Blake3, BlobHasher, PolicyId, hash_blob};
use frob_learn::MlpPolicy;
use frob_learn::ckpt::{BoundPolicy, Channels, Error as ContractError, PolicyManifest, head_norm};
use frob_learn::policy::augmentation::{
    ActorCritic,
    velocity::{ACTIONS, INPUTS, Run},
};
use std::collections::BTreeMap;
use std::fmt;

const MANIFEST: &str = "frob.policy/1";
// Two networks with at most 1,024 hidden units and 15 inputs use less
// than 340 KiB of F64 values. Bound the whole input before decoding.
const MAX_BYTES: usize = 512 * 1024;

#[derive(Debug)]
pub enum Error {
    Weights(WeightsError),
    Contract(ContractError),
    Invalid(&'static str),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Weights(e) => e.fmt(f),
            Self::Contract(e) => e.fmt(f),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for Error {}
impl From<WeightsError> for Error {
    fn from(value: WeightsError) -> Self {
        Self::Weights(value)
    }
}
impl From<ContractError> for Error {
    fn from(value: ContractError) -> Self {
        Self::Contract(value)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Export {
    pub id: PolicyId,
    pub bytes: Vec<u8>,
    pub manifest: String,
    pub manifest_digest: Blake3,
    pub weights_digest: Blake3,
    pub policy_head_norm: f64,
}

fn policy_id(manifest: Blake3, weights: Blake3) -> PolicyId {
    let mut hash = BlobHasher::new();
    hash.update(manifest.as_bytes());
    hash.update(weights.as_bytes());
    PolicyId::from_digest(hash.finalize())
}

fn shape(input: usize, hidden: usize, output: usize) -> [(&'static str, Vec<usize>); 4] {
    [
        ("w1", vec![hidden, input]),
        ("b1", vec![hidden]),
        ("w2", vec![output, hidden]),
        ("b2", vec![output]),
    ]
}

/// Emit the actor and scalar value network from a completed training
/// checkpoint. Neither optimizer state nor authorization travels here.
pub fn export_velocity(run: &Run, index: usize) -> Result<Export, Error> {
    let manifest = PolicyManifest::velocity(run, index)?.canonical()?;
    let model = &run.checkpoints[index].model;
    let mut tensors = BTreeMap::new();
    for (prefix, net) in [("actor", model.actor()), ("critic", model.critic())] {
        for ((name, dims), values) in shape(net.in_dim, net.hidden_dim, net.out_dim)
            .into_iter()
            .zip([&net.w1, &net.b1, &net.w2, &net.b2])
        {
            let data = TensorData::from_f64(dims, values, TensorDtype::F64)?;
            tensors.insert(format!("{prefix}.{name}"), data);
        }
    }
    let archive = SafeTensorsArchive {
        tensors,
        metadata: BTreeMap::from([(MANIFEST.into(), manifest.clone())]),
    };
    let manifest_digest = hash_blob(manifest.as_bytes());
    let weights_digest = policy_weight_digest(&archive.compute_weight_id())?;
    let id = policy_id(manifest_digest, weights_digest);
    let bytes = archive.encode_canonical()?;
    // Use the same admission and role matcher as a subsequent consumer.
    load_velocity(&bytes, id)?.bind(&Channels::for_cohort(run.plan.cohort))?;
    Ok(Export {
        id,
        bytes,
        manifest,
        manifest_digest,
        weights_digest,
        policy_head_norm: head_norm(model)?,
    })
}

#[derive(Clone, Debug)]
pub struct Loaded {
    manifest: PolicyManifest,
    model: ActorCritic,
}

impl Loaded {
    #[must_use]
    pub const fn manifest(&self) -> &PolicyManifest {
        &self.manifest
    }
    pub fn bind(self, target: &Channels) -> Result<BoundPolicy, Error> {
        Ok(self.manifest.bind(self.model, target)?)
    }
}

fn network(
    archive: &SafeTensorsArchive,
    prefix: &str,
    hidden: usize,
    output: usize,
) -> Result<MlpPolicy, Error> {
    let read = |(name, dims): (&str, Vec<usize>)| -> Result<Vec<f64>, Error> {
        let tensor = archive
            .tensors
            .get(&format!("{prefix}.{name}"))
            .ok_or(Error::Invalid("missing policy tensor"))?;
        if tensor.dtype != TensorDtype::F64 || tensor.shape != dims {
            return Err(Error::Invalid("unexpected policy tensor shape or dtype"));
        }
        Ok(tensor.to_f64_vec()?)
    };
    let [w1, b1, w2, b2] = shape(INPUTS, hidden, output).map(read);
    MlpPolicy::new(INPUTS, hidden, output, w1?, b1?, w2?, b2?, 1., false)
        .map_err(|_| Error::Invalid("invalid policy weights"))
}

pub fn load_velocity(bytes: &[u8], expected: PolicyId) -> Result<Loaded, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Invalid("oversized native policy"));
    }
    let archive = SafeTensorsArchive::decode_and_verify(bytes)?;
    let text = archive
        .metadata
        .get(MANIFEST)
        .ok_or(Error::Invalid("missing policy manifest"))?;
    if archive.tensors.len() != 8 || archive.encode_canonical()? != bytes {
        return Err(Error::Invalid("unsupported policy archive layout"));
    }
    let weights = policy_weight_digest(&archive.compute_weight_id())?;
    if expected != policy_id(hash_blob(text.as_bytes()), weights) {
        return Err(Error::Invalid("unexpected policy ID"));
    }
    let manifest = PolicyManifest::parse_velocity(text)?;
    let actor = network(&archive, "actor", manifest.hidden(), ACTIONS)?;
    let critic = network(&archive, "critic", manifest.hidden(), 1)?;
    let model = ActorCritic::new(actor, critic).map_err(ContractError::from)?;
    let loaded = Loaded { manifest, model };
    loaded.manifest.bind(
        loaded.model.clone(),
        &Channels::for_cohort(loaded.manifest.cohort()),
    )?;
    Ok(loaded)
}
