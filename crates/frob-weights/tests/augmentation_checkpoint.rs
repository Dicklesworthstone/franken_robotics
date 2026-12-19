//! Train, serialize, re-admit by PolicyId, then replay on withheld scenes.
//! The archive is fed back into the executable policy with no fallback to
//! the original model. All tests share the same frozen collection.
#![cfg(feature = "offline-orbit")]

use frob_core::id::{PolicyId, hash_blob};
use frob_learn::ckpt::{Channels, Error as ContractError, PolicyManifest, head_norm};
use frob_learn::policy::augmentation::{
    ActorCritic, Tying,
    velocity::{Cohort, Control, Plan, Run, Split, evaluate, run},
};
use frob_weights::policy::{Error, export_velocity, load_velocity};
use frob_weights::safetensors::{CANONICAL_NO_AUTH_JSON, SafeTensorsArchive};
use std::io::{self, Write};
use std::sync::OnceLock;

fn training() -> &'static Run {
    static TRIAL: OnceLock<Run> = OnceLock::new();
    TRIAL.get_or_init(|| {
        run(
            5,
            Tying::Augmentation,
            &Plan {
                schedule: vec![16, 32],
                validation_episodes: 4,
                evaluation_episodes: 8,
                ..Plan::default()
            },
        )
        .unwrap()
    })
}

#[test]
fn manifest_roundtrip_bytes_and_held_out_replay() {
    let augmented = training();
    let ordinary = run(augmented.seed, Tying::None, &augmented.plan).unwrap();
    for trial in [augmented, &ordinary] {
        replay(trial);
    }
}

#[test]
fn export_independently_trained_final_models_and_replay_both_surfaces() {
    // The learner comparison and the checkpoint reader run in separate
    // crates. Repeat the frozen prefix and let the end-to-end script compare
    // both the training trajectory and model IDs before scoring the replay.
    let plan = Plan {
        schedule: vec![512],
        ..Plan::default()
    };
    for arm in [Tying::None, Tying::Augmentation] {
        let trial = run(5, arm, &plan).unwrap();
        assert_eq!(trial.train_episodes.len(), 512);
        assert_eq!(trial.checkpoints.len(), 1);
        replay(&trial);
    }
}

#[test]
fn symmetric_quad_repeats_the_same_seed_and_replays_both_surfaces() {
    // Match the learner's 512 training worlds but omit three evaluation
    // checkpoints. Its model and training trace must still match here.
    let plan = Plan {
        cohort: Cohort::Symmetric,
        schedule: vec![16, 32, 512],
        ..Plan::default()
    };
    for arm in [Tying::None, Tying::Augmentation] {
        let trial = run(5, arm, &plan).unwrap();
        assert_eq!(trial.train_episodes.len(), 512);
        assert_eq!(trial.checkpoints.len(), 3);
        replay(&trial);
    }
}

fn replay(trial: &Run) {
    let target = Channels::for_cohort(trial.plan.cohort);
    let label = if trial.plan.cohort == Cohort::Symmetric {
        "policy_replay_d2"
    } else {
        "policy_replay"
    };
    let mut previous = None;
    for (index, ck) in trial.checkpoints.iter().enumerate() {
        let export = export_velocity(trial, index).unwrap();
        assert!(export.policy_head_norm > 0.);
        assert_ne!(previous, Some(export.id));
        previous = Some(export.id);
        let archive = SafeTensorsArchive::decode_and_verify(&export.bytes).unwrap();
        assert_eq!(archive.encode_canonical().unwrap(), export.bytes);
        assert_eq!(archive.metadata.len(), 3);
        assert_eq!(archive.metadata["frob.policy/1"], export.manifest);
        assert_eq!(
            archive.metadata["frob.authorization/1"],
            CANONICAL_NO_AUTH_JSON
        );
        assert_eq!(
            archive.metadata["frob.digests/1"],
            format!(
                r#"{{"manifest":"{}","weights":"{}"}}"#,
                export.manifest_digest, export.weights_digest
            )
        );
        assert_eq!(
            export.manifest_digest,
            hash_blob(export.manifest.as_bytes())
        );
        let mut pair = export.manifest_digest.as_bytes().to_vec();
        pair.extend_from_slice(export.weights_digest.as_bytes());
        assert_eq!(PolicyId::from_digest(hash_blob(&pair)), export.id);
        let loaded = load_velocity(&export.bytes, export.id).unwrap();
        let manifest = loaded.manifest();
        assert_eq!(manifest.canonical().unwrap(), export.manifest);
        assert_eq!(manifest.cohort(), trial.plan.cohort);
        assert_eq!(manifest.tying(), trial.tying);
        assert_eq!(manifest.seed(), trial.seed);
        assert_eq!(manifest.episodes(), ck.episodes);
        assert_eq!(manifest.model_id(), ck.model_id);
        let bound = loaded.bind(&target).unwrap();
        let held = bound
            .evaluate(trial.seed, Split::Test, &trial.plan)
            .unwrap();
        assert_eq!(ck.test.episodes, held.episodes);
        let patch = bound
            .evaluate(trial.seed, Split::Patch, &trial.plan)
            .unwrap();
        let original = evaluate(
            trial.seed,
            Split::Patch,
            Control::Learned(&ck.model),
            &trial.plan,
        )
        .unwrap();
        assert_eq!(patch.episodes, original.episodes);
        writeln!(
            io::stdout().lock(),
            "{label} arm={} episodes={} id={} bytes={} head_norm={} held_out={} patch={} model={} trajectory={} crossed={}",
            trial.tying.as_str(),
            ck.episodes,
            export.id,
            export.bytes.len(),
            export.policy_head_norm,
            held.episodes.len(),
            patch.episodes.len(),
            ck.model_id,
            ck.trajectory_id,
            patch.episodes.iter().filter(|e| e.crossed).count()
        ).unwrap();
    }
}

#[test]
fn tamper_manifest_or_weights_refused() {
    let export = export_velocity(training(), 0).unwrap();
    let mut bytes = export.bytes.clone();
    let pos = bytes
        .windows(12)
        .position(|v| v == b"augmentation")
        .unwrap();
    bytes[pos] ^= 1;
    assert!(SafeTensorsArchive::decode_and_verify(&bytes).is_err());
    assert!(load_velocity(&bytes, export.id).is_err());
    let mut bytes = export.bytes.clone();
    *bytes.last_mut().unwrap() ^= 1;
    assert!(SafeTensorsArchive::decode_and_verify(&bytes).is_err());
    assert!(load_velocity(&bytes, export.id).is_err());
    let unrelated = PolicyId::from_digest(hash_blob(b"unrelated"));
    assert!(load_velocity(&export.bytes, unrelated).is_err());
    let different = export.manifest.replace("leg[0].pitch", "leg[1].pitch");
    assert_ne!(different, export.manifest);
    assert!(PolicyManifest::parse_velocity(&different).is_err());
    let mut archive = SafeTensorsArchive::decode_and_verify(&export.bytes).unwrap();
    archive.metadata.insert("extra".into(), "opaque".into());
    assert!(archive.encode_canonical().is_err());
    archive.metadata.clear();
    assert!(load_velocity(&archive.encode_canonical().unwrap(), export.id).is_err());
    archive.metadata.insert(
        "frob.policy/1".into(),
        export.manifest.replace(
            "execution_authorized\":false",
            "execution_authorized\":true",
        ),
    );
    assert!(archive.encode_canonical().is_err());
}

#[test]
fn streaming_and_in_memory_readers_enforce_the_same_policy_digests() {
    let export = export_velocity(training(), 0).unwrap();
    let archive = SafeTensorsArchive::decode_and_verify(&export.bytes).unwrap();
    let mut bytes = export.bytes;
    let dir = std::env::temp_dir();
    for case in ["original", "manifest", "payload"] {
        let position = match case {
            "manifest" => bytes.windows(12).position(|s| s == b"augmentation"),
            "payload" => Some(bytes.len() - 1),
            _ => None,
        };
        if let Some(i) = position {
            bytes[i] ^= 1;
        }
        // Use exclusive creation even when another run left a file
        // with the same process ID in the shared scratch directory.
        let (path, mut file) = (0..128)
            .find_map(|i| {
                let path = dir.join(format!(
                    "frob-velocity-{}-{case}-{i}.safetensors",
                    std::process::id()
                ));
                match std::fs::File::create_new(&path) {
                    Ok(file) => Some((path, file)),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => None,
                    Err(error) => panic!("scratch file creation failed {error}"),
                }
            })
            .expect("exclusive scratch name");
        file.write_all(&bytes).unwrap();
        drop(file);
        let observed = SafeTensorsArchive::inspect_file(path);
        if let Some(i) = position {
            assert_eq!(observed.unwrap_err().refusal_code(), "FROB-REF-503");
            bytes[i] ^= 1;
        } else {
            assert_eq!(case, "original");
            let found = observed.unwrap();
            assert_eq!(found.metadata, archive.metadata);
            assert_eq!(found.weight_id, archive.compute_weight_id());
        }
    }
}

#[test]
fn zeroed_policy_head_is_not_a_trained_export() {
    let network = &training().checkpoints[0].model;
    let mut actor = network.actor().clone();
    actor.w2.fill(0.);
    actor.b2.fill(0.);
    let zero = ActorCritic::new(actor, network.critic().clone()).unwrap();
    assert!(head_norm(&zero).is_err());
    assert!(head_norm(network).unwrap() > 0.);
}

#[test]
fn bind_reordered_joints_same_actions() {
    let export = export_velocity(training(), 0).unwrap();
    let loaded = load_velocity(&export.bytes, export.id).unwrap();
    let mut layout = Channels::velocity();
    let x: Vec<_> = (0..layout.observations.len())
        .map(|i| i as f64 / 11. - 0.7)
        .collect();
    let y = loaded.clone().bind(&layout).unwrap().latent(&x).unwrap();
    for k in 1..8 {
        let mut input = x.clone();
        let mut expected = y.clone();
        layout.observations.rotate_right(k);
        layout.actions.rotate_left(k);
        input.rotate_right(k);
        expected.rotate_left(k);
        let bound = loaded.clone().bind(&layout).unwrap();
        assert_eq!(bound.latent(&input).unwrap(), expected);
        assert_ne!(bound.latent(&x).unwrap(), expected);
        assert!(bound.evaluate(5, Split::Test, &training().plan).is_err());
        layout.observations.rotate_left(k);
        layout.actions.rotate_right(k);
    }
}

#[test]
fn bind_rejects_each_role_mismatch() {
    let export = export_velocity(training(), 0).unwrap();
    let loaded = load_velocity(&export.bytes, export.id).unwrap();
    let original = Channels::velocity();
    let mismatch = |layout: &Channels, expected| {
        let Err(Error::Contract(ContractError::Mapping { role, reason })) =
            loaded.clone().bind(layout)
        else {
            panic!("bad channel escaped or lacked role-specific diagnosis");
        };
        assert!(!role.is_empty());
        assert_eq!(reason, expected);
    };
    let mut c = original.clone();
    c.actions.pop();
    mismatch(&c, "missing role");
    let mut c = original.clone();
    c.actions[2] = c.actions[0].clone();
    mismatch(&c, "duplicate role");
    let mut c = original.clone();
    c.actions[1].unit = "rad/s";
    mismatch(&c, "unit");
    let mut c = original.clone();
    c.actions[1].sign = -1;
    mismatch(&c, "sign");
    let mut c = original.clone();
    c.actions[1].bounds = Some(["-0.1", "0.1"]);
    mismatch(&c, "bounds");
    let mut c = original.clone();
    c.observations[0].rate_hz = [10, 1];
    mismatch(&c, "sampling rate");
    c.observations[0].rate_hz = [10, 2];
    loaded.clone().bind(&c).unwrap();
    c.observations[0].offset = "1";
    mismatch(&c, "normalizer");
}

#[test]
fn untrained_or_mislabelled_prefix_cannot_be_exported() {
    let mut trial = training().clone();
    assert!(export_velocity(&trial, trial.checkpoints.len()).is_err());
    trial.seed ^= 1;
    assert!(export_velocity(&trial, 0).is_err());
    trial = training().clone();
    trial.plan.sigma *= 2.;
    assert!(export_velocity(&trial, 0).is_err());
    trial = training().clone();
    trial.train_episodes[0].world = hash_blob(b"wrong world");
    assert!(export_velocity(&trial, 0).is_err());
    trial = training().clone();
    trial.initial_model_id = hash_blob(b"wrong initial model");
    assert!(export_velocity(&trial, 0).is_err());
    trial = training().clone();
    trial.tying = Tying::None;
    assert!(export_velocity(&trial, 0).is_err());
    trial.tying = Tying::Augmentation;
    trial.checkpoints[0].work.updates = 0;
    assert!(export_velocity(&trial, 0).is_err());
    trial.train_episodes[0].trajectory = hash_blob(b"other trajectory");
    assert!(export_velocity(&trial, 1).is_err());
}
