//! `NWM-REF` refusal-registry tests (`FROB-REF-511`..`FROB-REF-519`, §48.2).

use std::fs;
use std::path::PathBuf;

use frob_core::json::{Limits, admit};
use frob_core::refusal::{RefusalCode, RetryPolicy};
use frob_core::registry::refusal_allocations::{AllocationInput, AllocationLedger, allocate_round};
use frob_core::registry::refusals::{
    EMBEDDED_REFUSALS_TOML, RefusalRegistry, RefusalRegistryError,
};
use frob_core::registry::toml::{self, Fields};

const WM_CODES: &[(&str, RefusalCode, &str, RetryPolicy)] = &[
    (
        "FROB-REF-511",
        RefusalCode::FrobRef511,
        "wm-license-unverified",
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-512",
        RefusalCode::FrobRef512,
        "wm-manifest-corrupt",
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-513",
        RefusalCode::FrobRef513,
        "wm-worker-fault",
        RetryPolicy::Backoff,
    ),
    (
        "FROB-REF-514",
        RefusalCode::FrobRef514,
        "wm-determinism-drift",
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-515",
        RefusalCode::FrobRef515,
        "wm-frame-window-short",
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-516",
        RefusalCode::FrobRef516,
        "wm-decoder-absent",
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-517",
        RefusalCode::FrobRef517,
        "wm-parity-exceeded",
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-518",
        RefusalCode::FrobRef518,
        "wm-privacy-frame-leak",
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-519",
        RefusalCode::FrobRef519,
        "wm-renderset-invalid",
        RetryPolicy::AfterChange,
    ),
];

const ROW_519_REASONS_ORDERED: &[&str] = &[
    "frame-count",
    "label-misaligned",
    "missing-identity",
    "asset-licence",
    "digest-mismatch",
    "pair-noise-floor",
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-core sits two levels below repo root")
        .to_path_buf()
}

fn wm_fixtures_dir() -> PathBuf {
    repo_root().join("fixtures/refusals/wm")
}

#[test]
fn rows_511_to_519_present_and_sorted() {
    let reg = RefusalRegistry::load().expect("embedded registries/refusals.toml loads");
    let mut prev_num = 510u16;
    for &(code_str, variant, _slug, retry) in WM_CODES {
        let row = reg.lookup(code_str, "NWM-REF").expect(code_str);
        assert_eq!(row.code, code_str);
        assert_eq!(row.defined_in, "§48.2");
        assert_eq!(row.exit, 3, "{code_str} is family 5xx and must exit 3");
        assert_eq!(reg.exit_for(variant).unwrap(), 3);
        assert_eq!(row.retry, retry);
        assert_eq!(RefusalCode::parse(code_str), Some(variant));
        assert!(
            row.number > prev_num,
            "codes must be strictly sorted after 510"
        );
        prev_num = row.number;
    }
}

#[test]
fn wm_allocations_roundtrip_deterministic() {
    let reg = RefusalRegistry::load().expect("embedded refusals loads");
    let ledger = AllocationLedger::load().expect("embedded refusal_allocations loads");
    let input = AllocationInput::from_plan_and_ledger(&reg, &ledger);
    let r1 = allocate_round(&input).expect("first allocate_round passes");
    let r2 = allocate_round(&input).expect("second allocate_round passes");
    assert_eq!(r1, r2, "allocate_round must be deterministic D0");

    for &(code_str, _variant, slug, _retry) in WM_CODES {
        let req = r1
            .by_slug(slug)
            .unwrap_or_else(|| panic!("missing allocation request `{slug}`"));
        assert_eq!(req.requested_by, "NWM-REF");
        assert_eq!(req.assigned.as_deref(), Some(code_str));
    }
}

#[test]
fn wm_repairs_ranked_and_privacy_safe() {
    let reg = RefusalRegistry::load().expect("embedded registry loads");
    reg.validate_row_metadata()
        .expect("all rows carry non-empty repairs and raised_by");
    for &(code_str, variant, _slug, _retry) in WM_CODES {
        let row = reg.row(variant).expect(code_str);
        assert!(
            row.repairs.len() >= 2,
            "{code_str} needs >= 2 ranked repairs"
        );
        assert!(row.repairs.iter().all(|r| !r.trim().is_empty()));
        assert!(!row.raised_by.is_empty());
    }
    let r518 = reg.row(RefusalCode::FrobRef518).unwrap();
    assert!(
        r518.meaning.contains("private")
            && r518.meaning.contains("EXIF/GPS")
            && r518.meaning.contains("private-derived-tensor"),
        "FROB-REF-518 must explicitly guard private frames, EXIF/GPS PII, and derived tensors"
    );
    assert!(
        r518.repairs.iter().any(|r| r.contains("--redact-private")),
        "FROB-REF-518 repairs must guide caller to --redact-private"
    );

    // Negative control (AC6): planted empty `repairs = []` on FROB-REF-513 fails validation.
    let r513 = reg.row(RefusalCode::FrobRef513).unwrap();
    let old_rep = format!(
        "repairs = [{:?}, {:?}, {:?}]",
        r513.repairs[0], r513.repairs[1], r513.repairs[2]
    );
    let empty_rep = EMBEDDED_REFUSALS_TOML.replace(&old_rep, "repairs = []");
    assert_ne!(empty_rep, EMBEDDED_REFUSALS_TOML);
    let bad = RefusalRegistry::from_bytes(empty_rep.as_bytes()).expect("parses syntactically");
    assert!(matches!(
        bad.validate_row_metadata(),
        Err(RefusalRegistryError::EmptyRepairs { ref code }) if code == "FROB-REF-513"
    ));
}

#[test]
fn row_519_reasons_in_check_order() {
    let reg = RefusalRegistry::load().expect("embedded registry loads");
    let r519 = reg.row(RefusalCode::FrobRef519).unwrap();
    let mut last_idx = 0usize;
    for reason in ROW_519_REASONS_ORDERED {
        let pos = r519
            .meaning
            .find(reason)
            .unwrap_or_else(|| panic!("FROB-REF-519 meaning missing reason `{reason}`"));
        assert!(
            pos >= last_idx,
            "FROB-REF-519 reason `{reason}` appears out of check order"
        );
        last_idx = pos + reason.len();
    }
    assert_eq!(r519.raised_by, vec!["UWM-12".to_owned()]);
}

#[test]
fn wm_widened_rows_cover_release_facts_and_derived_tensors() {
    let reg = RefusalRegistry::load().expect("embedded registry loads");

    let r512 = reg.row(RefusalCode::FrobRef512).unwrap();
    assert!(r512.meaning.contains("absent"));
    assert!(r512.meaning.contains("[source]"));
    assert!(r512.meaning.contains("describe"));
    assert!(r512.raised_by.iter().any(|s| s == "UWM-03"));
    assert!(r512.raised_by.iter().any(|s| s == "UWM-10"));
    assert!(!r512.raised_by.iter().any(|s| s == "UWM-06"));

    let r514 = reg.row(RefusalCode::FrobRef514).unwrap();
    assert!(r514.raised_by.iter().any(|s| s == "UWM-10"));

    let r515 = reg.row(RefusalCode::FrobRef515).unwrap();
    assert!(r515.raised_by.iter().any(|s| s == "UWM-10"));
    let has_literal_frame_count = |meaning: &str| meaning.contains("16 frames");
    assert!(
        !has_literal_frame_count(&r515.meaning),
        "FROB-REF-515 must not hardcode a literal frame count"
    );
    // Negative control: planted literal `16 frames` in 515 meaning trips the guard.
    let planted_515 = EMBEDDED_REFUSALS_TOML.replacen("manifest input.num_frames", "16 frames", 1);
    assert_ne!(planted_515, EMBEDDED_REFUSALS_TOML);
    let planted_reg =
        RefusalRegistry::from_bytes(planted_515.as_bytes()).expect("planted 515 loads");
    let planted_r515 = planted_reg.row(RefusalCode::FrobRef515).unwrap();
    assert!(
        has_literal_frame_count(&planted_r515.meaning),
        "negative control: planted `16 frames` in 515 meaning must be detected"
    );

    let r518 = reg.row(RefusalCode::FrobRef518).unwrap();
    assert!(r518.meaning.contains("derived tensor"));
}

#[test]
fn wm_family_exit_rule_rejects_wrong_exit() {
    // Negative control: planted FROB-REF-513 with exit = 6 violates 5xx -> exit 3.
    let marker = "code = \"FROB-REF-513\"";
    let start = EMBEDDED_REFUSALS_TOML
        .find(marker)
        .expect("FROB-REF-513 must exist");
    let tail = &EMBEDDED_REFUSALS_TOML[start..];
    let mutated_tail = tail.replacen("exit = 3", "exit = 6", 1);
    let planted = format!("{}{}", &EMBEDDED_REFUSALS_TOML[..start], mutated_tail);
    assert_ne!(planted, EMBEDDED_REFUSALS_TOML);
    assert!(matches!(
        RefusalRegistry::from_bytes(planted.as_bytes()),
        Err(RefusalRegistryError::ExitMismatch { ref row, observed: 6, .. }) if row == "FROB-REF-513"
    ));

    // Negative control: planted duplicate code FROB-REF-511 fails load.
    let dup = format!(
        "{EMBEDDED_REFUSALS_TOML}\n[[refusal]]\ncode = \"FROB-REF-511\"\nmeaning = \"dup\"\ndefined_in = \"§48.2\"\nexit = 3\nretry = \"after-change\"\nrepairs = [\"r1\", \"r2\"]\nraised_by = [\"UWM-01\"]\n"
    );
    assert!(matches!(
        RefusalRegistry::from_bytes(dup.as_bytes()),
        Err(RefusalRegistryError::DuplicateRefusalCode { ref code, .. }) if code == "FROB-REF-511"
    ));
}

#[test]
fn wm_fixtures_exist_and_admit() {
    let dir = wm_fixtures_dir();
    let reg = RefusalRegistry::load().expect("embedded registry loads");
    for &(code_str, _variant, slug, _retry) in WM_CODES {
        let num = code_str.trim_start_matches("FROB-REF-");
        let sidecar_path = dir.join(format!("ref_{num}.sidecar.toml"));
        let sidecar_bytes = fs::read(&sidecar_path)
            .unwrap_or_else(|e| panic!("missing sidecar {}: {e}", sidecar_path.display()));
        let tbl = toml::parse(&sidecar_bytes).expect("sidecar parses");
        let mut f = Fields::new(tbl, "wm-sidecar");
        let sc_code = f.require_str("code").unwrap();
        let sc_slug = f.require_str("slug").unwrap();
        let sc_reason = f.opt_str("reason").unwrap();
        let sc_fix = f.require_str("fixture").unwrap();
        let sc_ptr = f.require_str("pointer").unwrap();
        let sc_obs = f.require_str("observed").unwrap();
        let sc_req = f.require_str("required").unwrap();
        f.finish().unwrap();

        assert_eq!(sc_code, code_str);
        assert_eq!(sc_slug, slug);
        if num == "519" {
            assert_eq!(sc_reason.as_deref(), Some("frame-count"));
        }
        assert!(sc_ptr.starts_with('/'));
        assert!(!sc_obs.trim().is_empty());
        assert!(!sc_req.trim().is_empty());
        assert!(reg.lookup(&sc_code, "wm-fixture").is_ok());

        let fix_bytes =
            fs::read(dir.join(&sc_fix)).unwrap_or_else(|e| panic!("missing fixture {sc_fix}: {e}"));
        admit(&fix_bytes, &Limits::default())
            .unwrap_or_else(|e| panic!("fixture {sc_fix} failed JSON admission: {e}"));
    }

    // Negative control: an unknown refusal code is rejected by registry lookup. FROB-REF-730 is
    // retired in registries/refusal_allocations.toml and never reused, so it stays unknown;
    // FROB-REF-598 served here until N23a-31/32 registered it.
    assert!(matches!(
        reg.lookup("FROB-REF-730", "negative-control"),
        Err(RefusalRegistryError::UnknownRefusalCode { ref code, .. }) if code == "FROB-REF-730"
    ));
}

#[test]
fn wm_case_fixtures_admit() {
    let dir = wm_fixtures_dir();
    let reg = RefusalRegistry::load().expect("embedded registry loads");
    for (stem, exp_code, exp_ptr, exp_obs) in [
        (
            "ref_512_absent_fact",
            "FROB-REF-512",
            "/manifest/input.num_frames",
            "absent",
        ),
        (
            "ref_518_derived_tensor",
            "FROB-REF-518",
            "/export/redaction",
            "private-derived-tensor",
        ),
    ] {
        let sidecar_bytes = fs::read(dir.join(format!("{stem}.sidecar.toml"))).unwrap();
        let tbl = toml::parse(&sidecar_bytes).expect("case sidecar parses");
        let mut f = Fields::new(tbl, "wm-case-sidecar");
        assert_eq!(f.require_str("code").unwrap(), exp_code);
        let _ = f.require_str("slug").unwrap();
        let fix = f.require_str("fixture").unwrap();
        assert_eq!(f.require_str("pointer").unwrap(), exp_ptr);
        assert_eq!(f.require_str("observed").unwrap(), exp_obs);
        assert!(!f.require_str("required").unwrap().trim().is_empty());
        f.finish().unwrap();

        assert!(reg.lookup(exp_code, "wm-case-fixture").is_ok());
        let fix_bytes = fs::read(dir.join(&fix)).unwrap();
        admit(&fix_bytes, &Limits::default()).unwrap();
    }
}
