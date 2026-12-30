use frob_chronicle::m0::{
    DEFAULT_STEPS, Manifest, SceneManifest, execution_row, execution_row_with_stack, new_trace,
    request_key,
};
use frob_core::stack::{BUILT_UNDER, StackIdentity, StackLockDigest, StackReceiptHash};
use frob_core::{canon::to_canonical, id::hash_blob};

#[test]
fn manifest_canonical_and_stable() {
    let mut manifest = Manifest {
        model_id: "m:fixture",
        foundation_pin: "fixture",
        steps: DEFAULT_STEPS,
        seed: u64::MAX,
        perturbed: false,
        stack: BUILT_UNDER,
    };
    let bytes = to_canonical(&manifest).unwrap();
    let digest = manifest.digest().unwrap();
    assert_eq!(to_canonical(&manifest).unwrap(), bytes);
    assert_eq!(hash_blob(bytes.as_bytes()), digest);
    assert!(bytes.as_str().contains(r#""seed":"18446744073709551615""#));
    assert!(!bytes.as_str().contains("perturb_ulp"));
    let first = new_trace(1_700_000_000_000).unwrap();
    let second = new_trace(1_700_000_000_000).unwrap();
    assert_ne!(first, second);
    assert_eq!(first.timestamp_ms(), second.timestamp_ms());
    assert_ne!(
        execution_row("r:fixture", first, 10).unwrap(),
        execution_row("r:fixture", second, 10).unwrap()
    );
    assert_eq!(manifest.digest().unwrap(), digest);
    manifest.perturbed = true;
    assert_ne!(manifest.digest().unwrap(), digest);
    manifest.perturbed = false;
    manifest.seed -= 1;
    assert_ne!(manifest.digest().unwrap(), digest);
    assert_ne!(
        request_key("ab", "c").unwrap(),
        request_key("a", "bc").unwrap()
    );
}

/// Everything that decides the motion of a run with contact changes its identity.
#[test]
fn scene_manifest_separates_every_field() {
    let control = [("knee".to_owned(), 0.25)];
    let other = [("knee".to_owned(), 0.25_f64.next_up())];
    let base = || SceneManifest {
        design: "g1",
        model_id: "m:fixture",
        foundation_pin: "fixture",
        step: (1, 500),
        steps: 1000,
        seed: 0,
        cone: "elliptic",
        contact_profile: ("round-newton", "profile-digest"),
        ground: Some((-0.8, 0.8, 1)),
        world: None,
        start_digest: "start",
        control: &control,
        controller: None,
        servo: Some((0.3, 0.03)),
        motors: None,
        stack: BUILT_UNDER,
    };
    let changed = [
        base(),
        SceneManifest {
            design: "file:0",
            ..base()
        },
        SceneManifest {
            model_id: "m:other",
            ..base()
        },
        SceneManifest {
            foundation_pin: "other",
            ..base()
        },
        SceneManifest {
            step: (1, 1000),
            ..base()
        },
        SceneManifest {
            steps: 1001,
            ..base()
        },
        SceneManifest { seed: 1, ..base() },
        SceneManifest {
            cone: "pyramidal",
            ..base()
        },
        SceneManifest {
            contact_profile: ("round-pgs-noslip-stiff", "profile-digest"),
            ..base()
        },
        SceneManifest {
            contact_profile: ("round-newton", "other-digest"),
            ..base()
        },
        SceneManifest {
            ground: None,
            ..base()
        },
        SceneManifest {
            ground: Some((-0.8, 0.7, 1)),
            ..base()
        },
        SceneManifest {
            ground: Some((-0.8, 0.8, 0)),
            ..base()
        },
        SceneManifest {
            start_digest: "other",
            ..base()
        },
        SceneManifest {
            control: &other,
            ..base()
        },
        SceneManifest {
            servo: None,
            ..base()
        },
        SceneManifest {
            controller: Some(("c:one", "ahead")),
            ..base()
        },
        SceneManifest {
            controller: Some(("c:two", "ahead")),
            ..base()
        },
        SceneManifest {
            controller: Some(("c:one", "back")),
            ..base()
        },
        SceneManifest {
            world: Some("one"),
            ..base()
        },
        SceneManifest {
            world: Some("two"),
            ..base()
        },
        SceneManifest {
            motors: Some("one"),
            ..base()
        },
        SceneManifest {
            motors: Some("two"),
            ..base()
        },
    ];
    let digests: std::collections::BTreeSet<_> = changed
        .iter()
        .map(|m| m.digest().unwrap().to_hex().to_string())
        .collect();
    assert_eq!(digests.len(), changed.len());
    assert_eq!(base().digest().unwrap(), base().digest().unwrap());
    let flat = to_canonical(&base()).unwrap();
    assert!(
        flat.as_str()
            .contains(r#""kernel":"frob-fsim/referee:scene-flat-v2""#)
    );
    assert!(flat.as_str().contains(r#""priority":1"#));
    // Runs from before there were controllers and motors keep their identity.
    assert!(!flat.as_str().contains("controller"));
    assert!(!flat.as_str().contains("motors"));
    let own_floor = to_canonical(&SceneManifest {
        ground: None,
        ..base()
    })
    .unwrap();
    assert!(
        own_floor
            .as_str()
            .contains(r#""kernel":"frob-fsim/referee:scene""#)
    );
    assert!(!own_floor.as_str().contains(r#""ground":"#));
    let terrain = to_canonical(&SceneManifest {
        world: Some("recipe"),
        ..base()
    })
    .unwrap();
    assert!(
        terrain
            .as_str()
            .contains(r#""kernel":"frob-fsim/referee:scene-terrain""#)
    );
    assert!(terrain.as_str().contains(r#""world":"recipe""#));
    let row = base().run_row("r:fixture", "completed").unwrap();
    let digest = base().digest().unwrap().to_hex().to_string();
    assert!(row.as_str().contains(&digest));
    assert!(row.as_str().contains(r#""sim_to_real_certified":false"#));
}

#[test]
fn manifest_and_rows_bind_canonical_stack_identity_and_dev_flag() {
    let receipt_a = StackReceiptHash::parse(
        "sr:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    )
    .unwrap();
    let receipt_b = StackReceiptHash::parse(
        "sr:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    )
    .unwrap();
    let lock_a = StackLockDigest::parse(
        "sl:1111111111111111111111111111111111111111111111111111111111111111",
    )
    .unwrap();
    let lock_b = StackLockDigest::parse(
        "sl:2222222222222222222222222222222222222222222222222222222222222222",
    )
    .unwrap();

    let clean = StackIdentity::new(receipt_a, lock_a, false);
    let dev_same_hashes = StackIdentity::new(receipt_a, lock_a, true);
    let other_receipt_same_lock = StackIdentity::new(receipt_b, lock_a, false);
    let other_lock_same_receipt = StackIdentity::new(receipt_a, lock_b, false);

    let make = |stack| Manifest {
        model_id: "m:fixture",
        foundation_pin: "fixture",
        steps: DEFAULT_STEPS,
        seed: 0,
        perturbed: false,
        stack,
    };

    let m_clean = make(clean);
    let m_dev = make(dev_same_hashes);
    let m_other_receipt = make(other_receipt_same_lock);
    let m_other_lock = make(other_lock_same_receipt);

    assert_ne!(m_clean.digest().unwrap(), m_dev.digest().unwrap());
    assert_ne!(m_clean.digest().unwrap(), m_other_receipt.digest().unwrap());
    assert_ne!(m_clean.digest().unwrap(), m_other_lock.digest().unwrap());

    let run_clean = m_clean.run_row("r:clean", "completed").unwrap();
    let run_dev = m_dev.run_row("r:dev", "completed").unwrap();
    let clean_stack_json = clean.to_canonical_json().unwrap();
    let dev_stack_json = dev_same_hashes.to_canonical_json().unwrap();
    assert!(
        run_clean
            .as_str()
            .contains(&format!(r#""stack":{}"#, clean_stack_json.as_str()))
    );
    assert!(
        run_dev
            .as_str()
            .contains(&format!(r#""stack":{}"#, dev_stack_json.as_str()))
    );

    let trace = new_trace(1_700_000_000_000).unwrap();
    let exec_clean = execution_row_with_stack("r:clean", trace, 1_700_000_000_010, clean).unwrap();
    let exec_dev =
        execution_row_with_stack("r:dev", trace, 1_700_000_000_010, dev_same_hashes).unwrap();
    assert!(
        exec_clean
            .as_str()
            .contains(&format!(r#""stack":{}"#, clean_stack_json.as_str()))
    );
    assert!(
        exec_dev
            .as_str()
            .contains(&format!(r#""stack":{}"#, dev_stack_json.as_str()))
    );
    assert_ne!(exec_clean, exec_dev);
}
