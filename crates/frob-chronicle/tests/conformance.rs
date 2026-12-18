use frob_chronicle::m0::{
    DEFAULT_STEPS, Manifest, execution_row, execution_row_with_stack, new_trace, request_key,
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
