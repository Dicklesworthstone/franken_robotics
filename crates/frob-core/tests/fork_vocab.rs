//! Unit and property tests for `frob_core::fork` (`N27a-01`, §27.3–§27.5, §34.3).
//!
//! Covers every named test in the N27a-01 test plan plus determinism vectors and
//! negative controls:
//! - `five_classes_exactly`
//! - `class_order`
//! - `set_class_is_max`
//! - `child_addr_encoding`
//! - `child_key_ignores_siblings`
//! - `fork_path_injective`
//! - `json_round_trip`
//! - `wire_names`
//! - `child_spec_rekey_is_one_fact`
//! - `fork_service_object_safe`
//! - `perturbation_sizes`

use std::collections::{BTreeMap, BTreeSet};

use frob_core::fork::{
    ChildAddr, ChildBatch, ChildKey, ChildOutcome, ChildSpec, ChildVerdict, Classified, CoordId,
    FactorPath, FieldPath, Fork, ForkAt, ForkClass, ForkError, ForkId, ForkLabel, ForkPath,
    ForkPoint, ForkRequest, ForkService, ForkStep, Horizon, Intervention, MechanismId, NullReplay,
    Perturbation, SeriesTag, Sign, StageId, StreamId, StreamMode, Value, WorldAddr,
    placebo_epsilon, replicate_epsilon, scaled_perturbation_size,
};
use frob_core::id::{Blake3, EpisodeId, hash_blob};
use frob_core::ports::null::FixedJob;
use frob_core::ports::{BudgetView, JobContext, Tick};
use frob_core::proof::num::Ratio;
use frob_core::qty::Time;
use frob_core::refusal::{Refusal, RefusalCode, RetryPolicy};

fn sample_intervention(tag: &str, value: Value) -> Intervention {
    Intervention::new(
        FactorPath::new(format!("scene./floor/patch[{tag}]/film")).expect("factor"),
        value,
        MechanismId::new("contact.friction").expect("mechanism"),
        hash_blob(format!("diff:{tag}").as_bytes()),
    )
}

fn sample_child_spec(
    changes: Vec<Intervention>,
    perturbation: Perturbation,
    series: SeriesTag,
    index: u32,
    streams: StreamMode,
    horizon: Horizon,
) -> ChildSpec {
    ChildSpec::new(changes, perturbation, series, index, streams, horizon)
        .expect("valid child spec")
}

// ---------------------------------------------------------------------------
// 1. five_classes_exactly
// ---------------------------------------------------------------------------

#[test]
fn five_classes_exactly() {
    // Exhaustive match over every variant: adding a sixth variant fails compilation here
    // and fails the variant-count assertion below.
    let mut counted = 0usize;
    let mut seen = BTreeSet::new();
    for class in ForkClass::ALL {
        let idx = match class {
            ForkClass::Continuation => 0u8,
            ForkClass::Exogenous => 1u8,
            ForkClass::Information => 2u8,
            ForkClass::ContactAffecting => 3u8,
            ForkClass::Structural => 4u8,
        };
        assert!(seen.insert(idx), "duplicate ForkClass variant in ALL");
        counted += 1;
    }
    assert_eq!(ForkClass::COUNT, 5);
    assert_eq!(ForkClass::ALL.len(), 5);
    assert_eq!(counted, 5);
    assert_eq!(seen.len(), 5);
}

// ---------------------------------------------------------------------------
// 2. class_order
// ---------------------------------------------------------------------------

#[test]
fn class_order() {
    assert!(ForkClass::Continuation < ForkClass::Exogenous);
    assert!(ForkClass::Exogenous < ForkClass::Information);
    assert!(ForkClass::Information < ForkClass::ContactAffecting);
    assert!(ForkClass::ContactAffecting < ForkClass::Structural);

    // Total strict ordering across all pairs (i < j => ALL[i] < ALL[j]).
    for i in 0..ForkClass::ALL.len() {
        for j in (i + 1)..ForkClass::ALL.len() {
            assert!(ForkClass::ALL[i] < ForkClass::ALL[j]);
            assert!(ForkClass::ALL[j] > ForkClass::ALL[i]);
        }
    }
}

// ---------------------------------------------------------------------------
// 3. set_class_is_max
// ---------------------------------------------------------------------------

#[test]
fn set_class_is_max() {
    // Empty set is refused by classify_set and returns None from of_set.
    assert_eq!(ForkClass::classify_set(&[]), Err(ForkError::EmptyChangeSet));
    assert_eq!(ForkClass::of_set([]), None);

    // Explicit examples from the N27a-01 test plan.
    assert_eq!(
        ForkClass::classify_set(&[ForkClass::Exogenous, ForkClass::Information]).unwrap(),
        ForkClass::Information
    );
    assert_eq!(
        ForkClass::classify_set(&[ForkClass::ContactAffecting, ForkClass::Structural]).unwrap(),
        ForkClass::Structural
    );

    // Exhaustively check all 2^5 - 1 = 31 non-empty subsets (both forward and reversed order).
    let mut subsets_checked = 0usize;
    for mask in 1u8..(1u8 << ForkClass::COUNT) {
        let mut subset = Vec::new();
        let mut expected_max = ForkClass::Continuation;
        for (bit, &cls) in ForkClass::ALL.iter().enumerate() {
            if (mask & (1u8 << bit)) != 0 {
                subset.push(cls);
                expected_max = cls; // ALL is strictly ascending, so last set bit is max.
            }
        }
        assert_eq!(ForkClass::classify_set(&subset).unwrap(), expected_max);
        assert_eq!(
            ForkClass::of_set(subset.iter().copied()),
            Some(expected_max)
        );

        let mut reversed = subset.clone();
        reversed.reverse();
        assert_eq!(ForkClass::classify_set(&reversed).unwrap(), expected_max);
        subsets_checked += 1;
    }
    assert_eq!(subsets_checked, 31);
}

// ---------------------------------------------------------------------------
// 4. child_addr_encoding (+ committed cross-platform determinism vector)
// ---------------------------------------------------------------------------

#[test]
fn child_addr_encoding() {
    let base = WorldAddr::new(901, 5120, 3);
    let base_bytes = base.canonical_bytes();

    // Committed D0 cross-platform vector: little-endian 901 (0x0385), 5120 (0x1400), 3 (0x0003).
    const EXPECTED_BASE_BYTES: [u8; 24] = [
        0x85, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // run_seed = 901
        0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // world    = 5120
        0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // episode  = 3
    ];
    assert_eq!(base_bytes.as_slice(), &EXPECTED_BASE_BYTES);

    // Empty path encodes to the exact canonical bytes of WorldAddr.
    let ordinary = ChildAddr::ordinary(base);
    assert_eq!(ordinary.canonical_bytes(), base_bytes);
    assert_eq!(
        ChildAddr::decode_canonical_bytes(&ordinary.canonical_bytes()).unwrap(),
        ordinary
    );

    // Two distinct child keys at depth 1 produce distinct encodings.
    let f = ForkId::from_digest(hash_blob(b"fork-0"));
    let k0 = ChildKey::from_digest(hash_blob(b"child-key-0"));
    let k1 = ChildKey::from_digest(hash_blob(b"child-key-1"));
    let addr_k0 = ChildAddr::new(base, ForkPath::new(vec![ForkStep::new(f, k0)]));
    let addr_k1 = ChildAddr::new(base, ForkPath::new(vec![ForkStep::new(f, k1)]));

    assert_ne!(addr_k0.canonical_bytes(), ordinary.canonical_bytes());
    assert_ne!(addr_k0.canonical_bytes(), addr_k1.canonical_bytes());
    assert_eq!(
        ChildAddr::decode_canonical_bytes(&addr_k0.canonical_bytes()).unwrap(),
        addr_k0
    );

    // Nested depth-2 path differs from depth-1 path and from ordinary world.
    let f2 = ForkId::from_digest(hash_blob(b"fork-1"));
    let depth2 = addr_k0.child(ForkStep::new(f2, k1));
    assert_ne!(depth2.canonical_bytes(), addr_k0.canonical_bytes());
    assert_ne!(depth2.canonical_bytes(), addr_k1.canonical_bytes());
    assert_ne!(depth2.canonical_bytes(), ordinary.canonical_bytes());
    assert_eq!(
        ChildAddr::decode_canonical_bytes(&depth2.canonical_bytes()).unwrap(),
        depth2
    );

    // Exact byte-for-byte cross-platform layout verification:
    // 24-byte WorldAddr || 8-byte LE step count (1) || 32-byte ForkId || 32-byte ChildKey.
    let mut expected_addr_k0 = Vec::with_capacity(24 + 8 + 64);
    expected_addr_k0.extend_from_slice(&EXPECTED_BASE_BYTES);
    expected_addr_k0.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0]);
    expected_addr_k0.extend_from_slice(f.digest().as_bytes());
    expected_addr_k0.extend_from_slice(k0.digest().as_bytes());
    assert_eq!(addr_k0.canonical_bytes(), expected_addr_k0);

    // Exact byte length invariant: 24 + 8 + 64 * depth.
    assert_eq!(ordinary.canonical_bytes().len(), 24);
    assert_eq!(addr_k0.canonical_bytes().len(), 24 + 8 + 64);
    assert_eq!(depth2.canonical_bytes().len(), 24 + 8 + 128);
}

// ---------------------------------------------------------------------------
// 5. child_key_ignores_siblings (+ perturbation sensitivity + horizon invariance)
// ---------------------------------------------------------------------------

#[test]
fn child_key_ignores_siblings() {
    let target = sample_child_spec(
        vec![sample_intervention("galley-2", Value::float(0.35).unwrap())],
        Perturbation::state(
            CoordId::new("state.q[0]").unwrap(),
            replicate_epsilon(),
            Sign::Plus,
        )
        .unwrap(),
        SeriesTag::Replicate,
        7,
        StreamMode::Shared,
        Horizon::Steps(500),
    );
    let key_alone = target.child_key().expect("key alone");

    // Build a 512-child batch containing `target` at slot 0, slot 255, and slot 511 alongside
    // 511 distinct siblings.
    let mut siblings: Vec<ChildSpec> = (0u32..511)
        .map(|i| {
            sample_child_spec(
                vec![sample_intervention("galley-2", Value::float(0.35).unwrap())],
                Perturbation::state(
                    CoordId::new(format!("state.q[{}]", i % 16)).unwrap(),
                    replicate_epsilon(),
                    if i % 2 == 0 { Sign::Plus } else { Sign::Minus },
                )
                .unwrap(),
                SeriesTag::Replicate,
                i + 100,
                StreamMode::Shared,
                Horizon::Steps(500 + u64::from(i)),
            )
        })
        .collect();

    for insert_pos in [0usize, 255, 511] {
        let mut batch = siblings.clone();
        batch.insert(insert_pos, target.clone());
        assert_eq!(batch.len(), 512);
        let key_in_batch = batch[insert_pos].child_key().expect("key in 512-batch");
        assert_eq!(key_in_batch, key_alone);
    }

    // Reversing sibling order still leaves target's key unchanged.
    siblings.reverse();
    siblings.insert(17, target.clone());
    assert_eq!(siblings[17].child_key().unwrap(), key_alone);

    // Acceptance criterion: two child specs differing ONLY in perturbation record (same
    // series tag and replicate index) MUST get different ChildKeys.
    let diff_sign = sample_child_spec(
        target.changes.clone(),
        Perturbation::state(
            CoordId::new("state.q[0]").unwrap(),
            replicate_epsilon(),
            Sign::Minus,
        )
        .unwrap(),
        target.series,
        target.index,
        target.streams.clone(),
        target.horizon,
    );
    assert_ne!(diff_sign.child_key().unwrap(), key_alone);

    let diff_size = sample_child_spec(
        target.changes.clone(),
        Perturbation::state(
            CoordId::new("state.q[0]").unwrap(),
            scaled_perturbation_size(Ratio::new(3, 2).unwrap(), replicate_epsilon()).unwrap(),
            Sign::Plus,
        )
        .unwrap(),
        target.series,
        target.index,
        target.streams.clone(),
        target.horizon,
    );
    assert_ne!(diff_size.child_key().unwrap(), key_alone);

    let diff_coord = sample_child_spec(
        target.changes.clone(),
        Perturbation::state(
            CoordId::new("state.q[1]").unwrap(),
            replicate_epsilon(),
            Sign::Plus,
        )
        .unwrap(),
        target.series,
        target.index,
        target.streams.clone(),
        target.horizon,
    );
    assert_ne!(diff_coord.child_key().unwrap(), key_alone);

    // Rule 9: ChildKey hashes ONLY the five spec fields, NOT horizon.
    let diff_horizon = sample_child_spec(
        target.changes.clone(),
        target.perturbation.clone(),
        target.series,
        target.index,
        target.streams.clone(),
        Horizon::EndOfEpisode,
    );
    assert_eq!(diff_horizon.child_key().unwrap(), key_alone);
}

// ---------------------------------------------------------------------------
// 6. fork_path_injective (property test over 10^4 random paths)
// ---------------------------------------------------------------------------

struct SplitMix64(u64);

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_blake3(&mut self) -> Blake3 {
        let mut bytes = [0u8; 32];
        for chunk in bytes.as_chunks_mut::<8>().0 {
            chunk.copy_from_slice(&self.next_u64().to_le_bytes());
        }
        Blake3::from_bytes(bytes)
    }
}

#[test]
fn fork_path_injective() {
    let mut rng = SplitMix64::new(0x0027_A001_2026_1203);
    // Pool of small step alphabets to maximize collision pressure across depths 0..=4.
    let forks: Vec<ForkId> = (0..6)
        .map(|_| ForkId::from_digest(rng.next_blake3()))
        .collect();
    let keys: Vec<ChildKey> = (0..6)
        .map(|_| ChildKey::from_digest(rng.next_blake3()))
        .collect();

    let mut seen: BTreeMap<Vec<u8>, ForkPath> = BTreeMap::new();
    let base = WorldAddr::new(901, 5120, 3);

    for i in 0..10_000usize {
        let depth = if i == 0 {
            0
        } else {
            (rng.next_u64() as usize) % 5
        };
        let mut steps = Vec::with_capacity(depth);
        for _ in 0..depth {
            let fork = if (rng.next_u64() & 1) == 0 {
                forks[(rng.next_u64() as usize) % forks.len()]
            } else {
                ForkId::from_digest(rng.next_blake3())
            };
            let child = if (rng.next_u64() & 1) == 0 {
                keys[(rng.next_u64() as usize) % keys.len()]
            } else {
                ChildKey::from_digest(rng.next_blake3())
            };
            steps.push(ForkStep::new(fork, child));
        }
        let path = ForkPath::new(steps);
        let enc = path.canonical_bytes();

        // Exact round-trip decoding on both ForkPath and ChildAddr.
        assert_eq!(ForkPath::decode_canonical_bytes(&enc).unwrap(), path);
        let addr = ChildAddr::new(base, path.clone());
        let addr_enc = addr.canonical_bytes();
        assert_eq!(ChildAddr::decode_canonical_bytes(&addr_enc).unwrap(), addr);

        if let Some(prev) = seen.get(&enc) {
            assert_eq!(
                prev, &path,
                "injectivity violated: two distinct ForkPaths produced identical encodings"
            );
        } else {
            seen.insert(enc, path);
        }
    }
    // Sanity: we exercised thousands of distinct paths across depths 0..=4.
    assert!(seen.len() > 5_000);

    // Negative control: a defective encoder that drops trailing steps after depth 1 MUST be
    // caught as a collision by the same injectivity check.
    let broken_encode = |path: &ForkPath| -> Vec<u8> {
        let truncated = ForkPath::new(path.steps().iter().take(1).copied().collect());
        truncated.canonical_bytes()
    };
    let p1 = ForkPath::new(vec![ForkStep::new(forks[0], keys[0])]);
    let p2 = ForkPath::new(vec![
        ForkStep::new(forks[0], keys[0]),
        ForkStep::new(forks[1], keys[1]),
    ]);
    assert_ne!(p1, p2);
    assert_eq!(
        broken_encode(&p1),
        broken_encode(&p2),
        "broken encoder control must collide"
    );
    assert_ne!(
        p1.canonical_bytes(),
        p2.canonical_bytes(),
        "real encoder must distinguish p1 and p2"
    );
}

// ---------------------------------------------------------------------------
// 7. json_round_trip
// ---------------------------------------------------------------------------

#[test]
fn json_round_trip() {
    let mut obj = BTreeMap::new();
    obj.insert("mu".to_owned(), Value::float(0.35).unwrap());
    obj.insert("layers".to_owned(), Value::int(2).unwrap());
    obj.insert("enabled".to_owned(), Value::bool(true));
    obj.insert("note".to_owned(), Value::str("wet-deck"));
    obj.insert("extra".to_owned(), Value::null());
    obj.insert(
        "vec".to_owned(),
        Value::array(vec![
            Value::int(-3).unwrap(),
            Value::float(1.25).unwrap(),
            Value::float(9_007_199_254_740_992.0).unwrap(), // 2^53: plain decimal > int53
            Value::float(1e18).unwrap(),                    // plain decimal 10^18 < 10^21
            Value::float(-1e20).unwrap(),                   // negative plain decimal > i64::MAX
            Value::float(1e21).unwrap(),                    // scientific notation 1e+21
            Value::float(-0.0).unwrap(),                    // normalizes to Int(0)
            Value::int(9_007_199_254_740_991).unwrap(),     // INT53_MAX
            Value::int(-9_007_199_254_740_991).unwrap(),    // INT53_MIN
        ]),
    );

    let intervention = sample_intervention("galley-2", Value::object(obj));
    let int_bytes = intervention.to_canonical_json().unwrap();
    assert_eq!(
        Intervention::from_canonical_json(int_bytes.as_bytes()).unwrap(),
        intervention
    );

    let classified = Classified {
        change: intervention.clone(),
        class: ForkClass::ContactAffecting,
        earliest_valid_tick: Tick::new(420),
        exogenous_until: Some(Tick::new(415)),
        forced_by: vec![FieldPath::new("checkpoint.contact.memory").unwrap()],
        labels: vec![
            ForkLabel::ContactMemoryDiscarded,
            ForkLabel::ColdFirstSolve { iteration_cap: 120 },
            ForkLabel::InterventionFromTick,
            ForkLabel::Diagnostic,
            ForkLabel::ForcedFork,
        ],
    };
    let cls_bytes = classified.to_canonical_json().unwrap();
    assert_eq!(
        Classified::from_canonical_json(cls_bytes.as_bytes()).unwrap(),
        classified
    );

    // Classified with exogenous_until = None and empty forced_by still emits forced_by key.
    let classified_min = Classified {
        change: intervention.clone(),
        class: ForkClass::Continuation,
        earliest_valid_tick: Tick::new(0),
        exogenous_until: None,
        forced_by: Vec::new(),
        labels: Vec::new(),
    };
    let cls_min_bytes = classified_min.to_canonical_json().unwrap();
    assert!(cls_min_bytes.as_str().contains("\"earliest_valid_tick\""));
    assert!(cls_min_bytes.as_str().contains("\"forced_by\":[]"));
    assert_eq!(
        Classified::from_canonical_json(cls_min_bytes.as_bytes()).unwrap(),
        classified_min
    );

    // Perturbation: all 3 variants.
    let perturbations = [
        Perturbation::None,
        Perturbation::state(
            CoordId::new("body.base.vx").unwrap(),
            scaled_perturbation_size(Ratio::new(5, 4).unwrap(), placebo_epsilon()).unwrap(),
            Sign::Minus,
        )
        .unwrap(),
        Perturbation::rekey(StreamId::new("disturbance.push").unwrap()),
    ];
    for p in &perturbations {
        let bytes = p.to_canonical_json().unwrap();
        assert_eq!(
            Perturbation::from_canonical_json(bytes.as_bytes()).unwrap(),
            *p
        );
    }

    // NullReplay: all 3 variants (Mismatch with Some and None stage).
    let replays = [
        NullReplay::Bitwise,
        NullReplay::Mismatch {
            first_tick: Tick::new(88),
            stage: Some(StageId::new("contact.solve").unwrap()),
        },
        NullReplay::Mismatch {
            first_tick: Tick::new(89),
            stage: None,
        },
        NullReplay::NotRun,
    ];
    for r in &replays {
        let bytes = r.to_canonical_json().unwrap();
        assert_eq!(
            NullReplay::from_canonical_json(bytes.as_bytes()).unwrap(),
            *r
        );
    }

    // ChildSpec: one per SeriesTag (Null, Placebo, Replicate) and per StreamMode (Shared, Rekey, RekeyDisturbances).
    let stream = StreamId::new("disturbance.push").unwrap();
    let specs = [
        sample_child_spec(
            Vec::new(),
            Perturbation::None,
            SeriesTag::Null,
            0,
            StreamMode::Shared,
            Horizon::EndOfEpisode,
        ),
        sample_child_spec(
            vec![intervention.clone()],
            Perturbation::state(
                CoordId::new("state.q[0]").unwrap(),
                placebo_epsilon(),
                Sign::Plus,
            )
            .unwrap(),
            SeriesTag::Placebo,
            1,
            StreamMode::RekeyDisturbances,
            Horizon::UntilTick(Tick::new(900)),
        ),
        sample_child_spec(
            vec![intervention.clone()],
            Perturbation::rekey(stream.clone()),
            SeriesTag::Replicate,
            2,
            StreamMode::Rekey { stream },
            Horizon::Steps(250),
        ),
    ];
    for spec in &specs {
        let bytes = spec.to_canonical_json().unwrap();
        assert_eq!(
            ChildSpec::from_canonical_json(bytes.as_bytes()).unwrap(),
            *spec
        );
    }

    // Fork, ForkRequest, ForkPoint, ChildBatch, ChildOutcome.
    let base = WorldAddr::new(901, 5120, 3);
    let fork_id = ForkId::from_digest(hash_blob(b"fork-rt"));
    let child_key = specs[2].child_key().unwrap();
    let child_addr = ChildAddr::new(base, ForkPath::new(vec![ForkStep::new(fork_id, child_key)]));
    let parent_ep = EpisodeId::from_digest(hash_blob(b"episode-rt"));

    let fork = Fork {
        parent: parent_ep,
        tick: Tick::new(420),
        changes: vec![intervention.clone()],
        class: ForkClass::ContactAffecting,
        earliest_valid_tick: Tick::new(420),
        forced_by: vec![FieldPath::new("checkpoint.contact.memory").unwrap()],
        addr: child_addr.clone(),
        null_replay: NullReplay::Bitwise,
    };
    let fork_bytes = fork.to_canonical_json().unwrap();
    assert_eq!(
        Fork::from_canonical_json(fork_bytes.as_bytes()).unwrap(),
        fork
    );

    let req = ForkRequest {
        parent: parent_ep,
        world: base,
        at: ForkAt::BeforeFailure { lead: 50 },
        changes: vec![intervention],
        classify_only: false,
        reuse: vec![FieldPath::new("checkpoint.filter.bias").unwrap()],
    };
    let req_bytes = req.to_canonical_json().unwrap();
    assert_eq!(
        ForkRequest::from_canonical_json(req_bytes.as_bytes()).unwrap(),
        req
    );

    let point = ForkPoint {
        fork: fork_id,
        parent: parent_ep,
        parent_world: base,
        tick: Tick::new(420),
        class: ForkClass::ContactAffecting,
        earliest_valid_tick: Tick::new(420),
        forced_by: vec![FieldPath::new("checkpoint.contact.memory").unwrap()],
        labels: vec![ForkLabel::ContactMemoryDiscarded],
        null_replay: NullReplay::Bitwise,
        snapshot_digest: hash_blob(b"snap-420"),
    };
    let pt_bytes = point.to_canonical_json().unwrap();
    assert_eq!(
        ForkPoint::from_canonical_json(pt_bytes.as_bytes()).unwrap(),
        point
    );

    let batch = ChildBatch {
        fork: fork_id,
        children: vec![child_addr.clone()],
    };
    let batch_bytes = batch.to_canonical_json().unwrap();
    assert_eq!(
        ChildBatch::from_canonical_json(batch_bytes.as_bytes()).unwrap(),
        batch
    );

    let outcome = ChildOutcome {
        addr: child_addr,
        key: child_key,
        verdict: ChildVerdict::Fail,
        failure_class: Some("slip-out".to_owned()),
        binding_atom: Some("foot.fr.slip".to_owned()),
        failure_tick: Some(Tick::new(488)),
        state_digest: hash_blob(b"child-state-488"),
    };
    let out_bytes = outcome.to_canonical_json().unwrap();
    assert_eq!(
        ChildOutcome::from_canonical_json(out_bytes.as_bytes()).unwrap(),
        outcome
    );
}

// ---------------------------------------------------------------------------
// 8. wire_names (the exact nineteen fixed strings)
// ---------------------------------------------------------------------------

#[test]
fn wire_names() {
    let classes: Vec<&str> = ForkClass::ALL.iter().map(|c| c.wire_name()).collect();
    assert_eq!(
        classes,
        vec![
            "continuation",
            "exogenous",
            "information",
            "contact-affecting",
            "structural",
        ]
    );

    let replays = [
        NullReplay::Bitwise.wire_name(),
        NullReplay::Mismatch {
            first_tick: Tick::new(1),
            stage: None,
        }
        .wire_name(),
        NullReplay::NotRun.wire_name(),
    ];
    assert_eq!(replays, ["bitwise", "mismatch", "not-run"]);

    let labels = [
        ForkLabel::ContactMemoryDiscarded.wire_name(),
        ForkLabel::ColdFirstSolve { iteration_cap: 64 }.wire_name(),
        ForkLabel::InterventionFromTick.wire_name(),
        ForkLabel::Diagnostic.wire_name(),
        ForkLabel::ForcedFork.wire_name(),
    ];
    assert_eq!(
        labels,
        [
            "contact-memory-discarded",
            "cold-first-solve",
            "intervention-from-tick",
            "diagnostic",
            "forced-fork",
        ]
    );

    let series = [
        SeriesTag::Null.wire_name(),
        SeriesTag::Placebo.wire_name(),
        SeriesTag::Replicate.wire_name(),
    ];
    assert_eq!(series, ["null", "placebo", "replicate"]);

    let streams = [
        StreamMode::Shared.wire_name(),
        StreamMode::Rekey {
            stream: StreamId::new("disturbance.push").unwrap(),
        }
        .wire_name(),
        StreamMode::RekeyDisturbances.wire_name(),
    ];
    assert_eq!(streams, ["shared", "rekey", "rekey-disturbances"]);

    let total = classes.len() + replays.len() + labels.len() + series.len() + streams.len();
    assert_eq!(total, 19);

    // Confirm canonical JSON actually serializes those exact wire tokens.
    assert_eq!(
        ForkClass::ContactAffecting
            .to_canonical_json()
            .unwrap()
            .as_str(),
        "\"contact-affecting\""
    );
    assert_eq!(
        NullReplay::NotRun.to_canonical_json().unwrap().as_str(),
        "{\"status\":\"not-run\"}"
    );
    assert_eq!(
        ForkLabel::ContactMemoryDiscarded
            .to_canonical_json()
            .unwrap()
            .as_str(),
        "{\"kind\":\"contact-memory-discarded\"}"
    );
    assert_eq!(
        StreamMode::RekeyDisturbances
            .to_canonical_json()
            .unwrap()
            .as_str(),
        "{\"mode\":\"rekey-disturbances\"}"
    );
}

// ---------------------------------------------------------------------------
// 9. child_spec_rekey_is_one_fact
// ---------------------------------------------------------------------------

#[test]
fn child_spec_rekey_is_one_fact() {
    let push = StreamId::new("disturbance.push").unwrap();
    let sensor = StreamId::new("sensor.imu").unwrap();

    // Valid: Perturbation::Rekey + StreamMode::Rekey on the exact same stream.
    let valid_rekey = ChildSpec::new(
        Vec::new(),
        Perturbation::rekey(push.clone()),
        SeriesTag::Replicate,
        0,
        StreamMode::Rekey {
            stream: push.clone(),
        },
        Horizon::Steps(100),
    );
    assert!(valid_rekey.is_ok());

    // Rejected: Perturbation::Rekey with StreamMode::Shared.
    let rekey_with_shared = ChildSpec::new(
        Vec::new(),
        Perturbation::rekey(push.clone()),
        SeriesTag::Replicate,
        0,
        StreamMode::Shared,
        Horizon::Steps(100),
    );
    assert!(matches!(
        rekey_with_shared,
        Err(ForkError::RekeyStreamMismatch { .. })
    ));

    // Rejected: Perturbation::Rekey with StreamMode::Rekey of another stream.
    let rekey_other_stream = ChildSpec::new(
        Vec::new(),
        Perturbation::rekey(push.clone()),
        SeriesTag::Replicate,
        0,
        StreamMode::Rekey {
            stream: sensor.clone(),
        },
        Horizon::Steps(100),
    );
    assert!(matches!(
        rekey_other_stream,
        Err(ForkError::RekeyStreamMismatch { .. })
    ));

    // Rejected: Perturbation::Rekey with StreamMode::RekeyDisturbances.
    let rekey_with_disturbances = ChildSpec::new(
        Vec::new(),
        Perturbation::rekey(push.clone()),
        SeriesTag::Replicate,
        0,
        StreamMode::RekeyDisturbances,
        Horizon::Steps(100),
    );
    assert!(matches!(
        rekey_with_disturbances,
        Err(ForkError::RekeyStreamMismatch { .. })
    ));

    // Rejected: StreamMode::Rekey beside Perturbation::None.
    let stream_rekey_with_none = ChildSpec::new(
        Vec::new(),
        Perturbation::None,
        SeriesTag::Replicate,
        0,
        StreamMode::Rekey {
            stream: push.clone(),
        },
        Horizon::Steps(100),
    );
    assert!(matches!(
        stream_rekey_with_none,
        Err(ForkError::RekeyStreamMismatch { .. })
    ));

    // Rejected: StreamMode::Rekey beside Perturbation::State.
    let stream_rekey_with_state = ChildSpec::new(
        Vec::new(),
        Perturbation::state(
            CoordId::new("state.q[0]").unwrap(),
            replicate_epsilon(),
            Sign::Plus,
        )
        .unwrap(),
        SeriesTag::Replicate,
        0,
        StreamMode::Rekey { stream: push },
        Horizon::Steps(100),
    );
    assert!(matches!(
        stream_rekey_with_state,
        Err(ForkError::RekeyStreamMismatch { .. })
    ));

    // Valid: RekeyDisturbances with None and with State.
    assert!(
        ChildSpec::new(
            Vec::new(),
            Perturbation::None,
            SeriesTag::Replicate,
            1,
            StreamMode::RekeyDisturbances,
            Horizon::Steps(100),
        )
        .is_ok()
    );
    assert!(
        ChildSpec::new(
            Vec::new(),
            Perturbation::state(
                CoordId::new("state.q[0]").unwrap(),
                replicate_epsilon(),
                Sign::Minus,
            )
            .unwrap(),
            SeriesTag::Replicate,
            2,
            StreamMode::RekeyDisturbances,
            Horizon::Steps(100),
        )
        .is_ok()
    );

    // JSON decode also rejects mismatched rekey combinations fail-closed.
    let bad_json = br#"{"changes":[],"horizon":{"kind":"end-of-episode"},"index":0,"perturbation":{"kind":"none"},"series":"replicate","streams":{"mode":"rekey","stream":"disturbance.push"}}"#;
    assert!(matches!(
        ChildSpec::from_canonical_json(bad_json),
        Err(ForkError::RekeyStreamMismatch { .. })
    ));
}

// ---------------------------------------------------------------------------
// 10. fork_service_object_safe (uses FixedJob::new(budget, on_exhausted) per Round-4 note #1)
// ---------------------------------------------------------------------------

struct RefusingForkService {
    refusal: Refusal,
}

impl ForkService for RefusingForkService {
    fn classify(&self, _req: &ForkRequest) -> Result<Vec<Classified>, Refusal> {
        Err(self.refusal.clone())
    }

    fn open(&self, _req: &ForkRequest, cx: &dyn JobContext) -> Result<ForkPoint, Refusal> {
        let _ = cx.budget();
        Err(self.refusal.clone())
    }

    fn spawn(
        &self,
        _point: &ForkPoint,
        _children: &[ChildSpec],
        cx: &dyn JobContext,
    ) -> Result<ChildBatch, Refusal> {
        let _ = cx.trace_id();
        Err(self.refusal.clone())
    }

    fn outcomes(
        &self,
        _batch: &ChildBatch,
        cx: &dyn JobContext,
    ) -> Result<Vec<ChildOutcome>, Refusal> {
        let _ = cx.checkpoint();
        Err(self.refusal.clone())
    }
}

#[allow(clippy::result_large_err)]
fn call_via_dyn(
    svc: &dyn ForkService,
    req: &ForkRequest,
    cx: &dyn JobContext,
) -> Result<ForkPoint, Refusal> {
    let _ = svc.classify(req)?;
    svc.open(req, cx)
}

#[test]
fn fork_service_object_safe() {
    let on_exhausted = Refusal::new(
        RefusalCode::FrobRef802,
        "budget exhausted in fork-service object-safety test",
        "/budget/wall",
        "10.0",
        "10.0",
        "s",
        RetryPolicy::AfterChange,
        Vec::new(),
    );
    let job = FixedJob::new(BudgetView::uniform(Time::new(10.0)), on_exhausted.clone());
    let svc = RefusingForkService {
        refusal: on_exhausted.clone(),
    };

    let req = ForkRequest {
        parent: EpisodeId::from_digest(hash_blob(b"ep-obj-safe")),
        world: WorldAddr::new(1, 2, 3),
        at: ForkAt::Tick(Tick::new(10)),
        changes: Vec::new(),
        classify_only: true,
        reuse: Vec::new(),
    };

    let svc_dyn: &dyn ForkService = &svc;
    let cx_dyn: &dyn JobContext = &job;
    let err = call_via_dyn(svc_dyn, &req, cx_dyn).expect_err("refusing test service");
    assert_eq!(err, on_exhausted);
}

// ---------------------------------------------------------------------------
// 11. perturbation_sizes (exact rationals 1/10^12, 1/10^7, and u * eps with u in [1, 2))
// ---------------------------------------------------------------------------

#[test]
fn perturbation_sizes() {
    let coord = CoordId::new("state.q[3]").unwrap();

    let eps_12 = Ratio::new(1, 1_000_000_000_000).unwrap();
    let eps_7 = Ratio::new(1, 10_000_000).unwrap();
    assert_eq!(placebo_epsilon(), eps_12);
    assert_eq!(replicate_epsilon(), eps_7);

    // Direct 1/10^12 and 1/10^7 exact rational sizes accepted and round-trip cleanly.
    for eps in [eps_12, eps_7] {
        let p = Perturbation::state(coord.clone(), eps, Sign::Plus).unwrap();
        let bytes = p.to_canonical_json().unwrap();
        assert_eq!(
            Perturbation::from_canonical_json(bytes.as_bytes()).unwrap(),
            p
        );
    }

    // u * eps for exact rationals u in [1, 2).
    let u_samples = [
        Ratio::one(),                              // u = 1
        Ratio::new(1_000_001, 1_000_000).unwrap(), // u = 1.000001
        Ratio::new(3, 2).unwrap(),                 // u = 1.5
        Ratio::new(1_999_999, 1_000_000).unwrap(), // u = 1.999999
    ];
    for u in u_samples {
        for eps in [eps_12, eps_7] {
            let rel = scaled_perturbation_size(u, eps).expect("u in [1, 2) accepted");
            assert!(rel >= eps);
            assert!(rel < Ratio::new(eps.numer() * 2, eps.denom() as i128).unwrap());
            let p = Perturbation::state(coord.clone(), rel, Sign::Minus).unwrap();
            let bytes = p.to_canonical_json().unwrap();
            assert_eq!(
                Perturbation::from_canonical_json(bytes.as_bytes()).unwrap(),
                p
            );
        }
    }

    // Out-of-range u (< 1 or >= 2) and non-positive relative sizes are refused.
    assert!(scaled_perturbation_size(Ratio::new(999, 1000).unwrap(), eps_7).is_err());
    assert!(scaled_perturbation_size(Ratio::from_int(2), eps_7).is_err());
    assert!(scaled_perturbation_size(Ratio::new(5, 2).unwrap(), eps_12).is_err());
    assert!(Perturbation::state(coord.clone(), Ratio::zero(), Sign::Plus).is_err());
    assert!(Perturbation::state(coord, Ratio::new(-1, 10_000_000).unwrap(), Sign::Plus).is_err());
}
