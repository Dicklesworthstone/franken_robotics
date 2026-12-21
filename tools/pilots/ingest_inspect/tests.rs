use super::*;

fn synthetic_complete_meta() -> TwinPackageMeta {
    TwinPackageMeta {
        version: "house-digital-twin-index/1-synthetic".to_owned(),
        synthetic: true,
        geometry_path: Some("meshes/room.glb".to_owned()),
        geometry_has_stable_ids: true,
        geometry_units: Some("m".to_owned()),
        geometry_triangles: Some(4200),
        landmarks_path: Some("DIGITAL_TWIN_INDEX.json#/landmarks".to_owned()),
        landmarks_frame: Some("room_world_m".to_owned()),
        landmarks: vec![
            Landmark {
                id: "A".to_owned(),
                xyz_m: [0.0, 0.0, 0.0],
            },
            Landmark {
                id: "B".to_owned(),
                xyz_m: [1.0, 0.0, 0.0],
            },
            Landmark {
                id: "C".to_owned(),
                xyz_m: [0.0, 1.0, 0.0],
            },
            Landmark {
                id: "D".to_owned(),
                xyz_m: [0.0, 0.0, 1.0],
            },
        ],
        scale_witness_path: Some("DIGITAL_TWIN_INDEX.json#/scale_witness".to_owned()),
        scale_witness: Some(ScaleWitness {
            object: "counter_width".to_owned(),
            true_size_m: 0.800,
            measured_size_m: 0.796,
            uncertainty_m: 0.004,
            surveyed: false,
        }),
        coverage_path: Some("coverage/surface_confidence.bin".to_owned()),
        coverage_distinguishes_unknown: true,
        axis_path: Some("DIGITAL_TWIN_INDEX.json#/coordinate_contract".to_owned()),
        handedness: Some("right-handed".to_owned()),
        up_axis: Some("+Z".to_owned()),
        articulation_path: Some("DIGITAL_TWIN_INDEX.json#/articulation".to_owned()),
        articulation_count: 2,
        privacy_path: Some("DIGITAL_TWIN_INDEX.json#/privacy".to_owned()),
        marked_private: true,
    }
}

#[test]
fn tetra_ratio_unit() {
    let chk = tetra_ratio(
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    );
    assert!((chk.volume_m3 - (1.0 / 6.0)).abs() < 1.0e-12);
    assert!((chk.max_separation_m - 2.0_f64.sqrt()).abs() < 1.0e-12);
    assert!((chk.ratio - 0.058_925_565_098).abs() < 1.0e-6);
    assert!(chk.passes);
}

const COMPLETE: &str = include_str!("fixtures/complete.json");

fn inspect_variant(field: &str, replacement: &str) -> InspectionReport {
    assert_eq!(COMPLETE.matches(field).count(), 1);
    inspect_manifest(COMPLETE.replace(field, replacement).as_bytes(), None).expect("valid variant")
}

#[test]
fn only_distinct_labelled_points_in_a_stated_frame_count() {
    let good = inspect_manifest(COMPLETE.as_bytes(), None).expect("complete");
    assert_eq!(good.recommendation, "importer-first");
    assert_eq!(good.items[1].verdict, ItemVerdict::Present);
    assert_eq!(good.package_version, "house-digital-twin-index/1-synthetic");

    for replacement in ["", r#""id": "  ","#] {
        let report = inspect_variant(r#""id": "LM-A","#, replacement);
        assert_eq!(report.items[1].verdict, ItemVerdict::Absent);
        assert_eq!(report.landmark_status, "fewer than four landmarks");
        assert_eq!(report.tetra_ratio, None);
        assert_eq!(report.recommendation, "upstream-first");
    }
    let duplicate = inspect_variant("LM-D", " LM-A ");
    assert_eq!(duplicate.items[1].verdict, ItemVerdict::Ambiguous);
    assert_eq!(duplicate.recommendation, "upstream-first");
    assert!(!report_to_canonical_json(&duplicate).contains("LM-A"));

    let mut meta = synthetic_complete_meta();
    meta.landmarks_frame = Some("  ".to_owned());
    let missing_frame = inspect_meta(&meta, good.package_digest, None).expect("blank frame");
    assert_eq!(missing_frame.items[1].verdict, ItemVerdict::Partial);
    assert_eq!(missing_frame.recommendation, "upstream-first");
}

#[test]
fn unnamed_witness_cannot_support_metric_scale() {
    for replacement in ["", r#""object": " ","#] {
        let report = inspect_variant(r#""object": "synthetic_doorway_width","#, replacement);
        assert_eq!(report.scale_label, ScaleLabel::Estimated);
        assert_eq!(report.items[2].verdict, ItemVerdict::Partial);
        assert_eq!(report.recommendation, "upstream-first");
    }
    let named = inspect_variant("synthetic_doorway_width", "baseline");
    assert_eq!(named.scale_label, ScaleLabel::Witnessed);
    assert_eq!(named.recommendation, "importer-first");
    let mut meta = synthetic_complete_meta();
    let witness = meta.scale_witness.as_mut().expect("witness");
    witness.object.clear();
    witness.surveyed = true;
    assert_eq!(
        super::scale_label_from_witness(Some(witness), false),
        ScaleLabel::RelativeOnly
    );
}

#[test]
fn duplicate_keys_and_invalid_values_are_refused_without_echoing_input() {
    let duplicate = COMPLETE.replace(
        r#""distinguishes_unknown": true"#,
        r#""distinguishes_unknown": true, "distinguishes_\u0075nknown": false"#,
    );
    let err = inspect_manifest(duplicate.as_bytes(), None).expect_err("conflicting coverage");
    assert!(err.contains("duplicate JSON key"));
    for manifest in [
        r#"{"PRIVATE": 1, "PRIVATE": 2}"#,
        r#"{"x": 45291873e999}"#,
        r#"{"x": 45291873e}"#,
        r#"{"x": "\uHIDE"}"#,
    ] {
        let err = inspect_manifest(manifest.as_bytes(), None).expect_err("invalid manifest");
        assert!(!err.contains("PRIVATE") && !err.contains("45291873") && !err.contains("HIDE"));
    }
}

#[test]
fn malformed_numbers_cannot_fund_an_import() {
    for invalid in ["00.800", "0.800e", "1.", "-.8", "0.800e+"] {
        let manifest = COMPLETE.replace("0.800", invalid);
        assert!(inspect_manifest(manifest.as_bytes(), None).is_err());
    }
    let valid = inspect_variant("0.800", "8.0E-1");
    assert_eq!(valid.recommendation, "importer-first");
    let nested = format!(r#"{{"unused":{}0{}}}"#, "[".repeat(256), "]".repeat(256));
    let err = inspect_manifest(nested.as_bytes(), None).expect_err("excessive nesting");
    assert!(err.contains("nesting"));
}

#[test]
fn only_package_relative_manifest_keys_reach_the_report() {
    for path in [
        "/PRIVATE/home.glb",
        "../PRIVATE",
        "mesh/../../PRIVATE",
        "file:///PRIVATE",
        r"C:\PRIVATE",
        r"\\host\PRIVATE",
        "manifest.json#/../PRIVATE",
        "mesh/\nPRIVATE",
    ] {
        for verdict in [ItemVerdict::Present, ItemVerdict::Partial] {
            let err = ChecklistItem::try_new("coverage", true, verdict, Some(path.to_owned()), "")
                .expect_err("unsafe path");
            assert!(!err.contains("PRIVATE"));
        }
    }
    let unsafe_key = COMPLETE.replace("meshes/synthetic_kitchen.glb", "/PRIVATE/home.glb");
    let err = inspect_manifest(unsafe_key.as_bytes(), None).expect_err("unsafe geometry key");
    assert!(!err.contains("PRIVATE"));
    let mut meta = synthetic_complete_meta();
    meta.version = "/PRIVATE/capture".to_owned();
    meta.geometry_units = Some("../PRIVATE".to_owned());
    meta.handedness = Some(r"C:\PRIVATE".to_owned());
    meta.up_axis = Some("/PRIVATE".to_owned());
    let report = inspect_meta(&meta, "blake3:synthetic".to_owned(), None).expect("redact");
    let json = report_to_canonical_json(&report);
    assert!(!json.contains("PRIVATE"));
    assert!(json.contains("DIGITAL_TWIN_INDEX.json#/landmarks"));
    assert!(json.contains("meshes/room.glb"));
}

#[test]
fn filesystem_diagnostics_hide_package_and_checklist_paths() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let missing = fixtures.join("PRIVATE_missing.json");
    let good = fixtures.join("complete.json");
    let report = inspect_package_path(&good, None).expect("fixture");
    assert_eq!(report.recommendation, "importer-first");
    for result in [
        inspect_package_path(&missing, None),
        inspect_package_path(&fixtures, None),
        inspect_package_path(&good, Some(&missing)),
    ] {
        let err = result.expect_err("missing input");
        assert!(!err.contains("PRIVATE") && !err.contains("fixtures"));
    }
}

#[test]
fn overflowing_tetrahedron_cannot_emit_nonfinite_json() {
    let mut meta = synthetic_complete_meta();
    for point in &mut meta.landmarks {
        point.xyz_m = point.xyz_m.map(|v| v * 1e150);
    }
    let report = inspect_meta(&meta, "blake3:synthetic".to_owned(), None).expect("inspect");
    assert_eq!(report.recommendation, "upstream-first");
    assert_eq!(report.tetra_ratio, None);
    let json = report_to_canonical_json(&report);
    JsonParser::new(&json)
        .parse_val()
        .expect("parseable report");
}

#[test]
fn tetra_ratio_nearly_coplanar() {
    let chk = tetra_ratio(
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 0.01],
    );
    assert!((chk.volume_m3 - (0.01 / 6.0)).abs() < 1.0e-12);
    assert!((chk.max_separation_m - 2.0_f64.sqrt()).abs() < 1.0e-12);
    assert!(chk.ratio < 0.0006 && chk.ratio > 0.00058);
    assert!(!chk.passes);
}

#[test]
fn three_landmarks_is_absent() {
    let mut meta = synthetic_complete_meta();
    meta.landmarks.truncate(3);
    let rep = inspect_meta(&meta, "blake3:synthetic".to_owned(), None).expect("inspect");
    let lm = rep
        .items
        .iter()
        .find(|i| i.name == "landmarks")
        .expect("landmarks row");
    assert_eq!(lm.verdict, ItemVerdict::Absent);
    assert_eq!(rep.landmark_status, "fewer than four landmarks");
    assert_eq!(rep.verdict, "falsifier-holds");
    assert_eq!(rep.recommendation, "upstream-first");
}

#[test]
fn scale_label_from_witness() {
    let w = ScaleWitness {
        object: "doorway_width".to_owned(),
        true_size_m: 0.800,
        measured_size_m: 0.796,
        uncertainty_m: 0.004,
        surveyed: false,
    };
    assert_eq!(
        super::scale_label_from_witness(Some(&w), true),
        ScaleLabel::Witnessed
    );
    assert_eq!(
        super::scale_label_from_witness(None, true),
        ScaleLabel::Estimated
    );
    assert_eq!(
        super::scale_label_from_witness(None, false),
        ScaleLabel::RelativeOnly
    );
    // Vacuous uncertainty (>5% relative) must NOT earn `Witnessed`.
    let vacuous = ScaleWitness {
        object: "doorway_width".to_owned(),
        true_size_m: 0.800,
        measured_size_m: 0.800,
        uncertainty_m: 10.0,
        surveyed: false,
    };
    assert_eq!(
        super::scale_label_from_witness(Some(&vacuous), true),
        ScaleLabel::Estimated
    );
}

#[test]
fn blake3_matches_standard_vectors() {
    assert_eq!(
        blake3_hex(b""),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
    assert_eq!(
        blake3_hex(b"hello"),
        "ea8f163db38682925e4491c5e58d4bb3506ef8c14eb78a86e908c5624a67200f"
    );
    let big: Vec<u8> = (0..2500u32).map(|i| (i % 251) as u8).collect();
    assert_eq!(
        blake3_hex(&big),
        "95e809954ebdd862debeb347d5715c09e73d150cd0704d4bbd834993a730e2ff"
    );
    let big3000: Vec<u8> = (0..3000u32).map(|i| ((i * 37) & 0xff) as u8).collect();
    assert_eq!(
        blake3_hex(&big3000),
        "12a60f5e52eac348d1fbe78facb45add11e8b58942ae1f189cf92ec74b5cc6dd"
    );
}

#[test]
fn checklist_requires_paths() {
    let err = ChecklistItem::try_new("coverage", true, ItemVerdict::Present, None, "missing path");
    assert!(err.is_err());
    let err_empty = ChecklistItem::try_new(
        "coverage",
        true,
        ItemVerdict::Present,
        Some("   ".to_owned()),
        "blank path",
    );
    assert!(err_empty.is_err());
}

#[test]
fn handedness_unstated_is_ambiguous() {
    let mut meta = synthetic_complete_meta();
    meta.handedness = None;
    meta.up_axis = None;
    let rep = inspect_meta(&meta, "blake3:synthetic".to_owned(), None).expect("inspect");
    let axis = rep
        .items
        .iter()
        .find(|i| i.name == "handedness_and_up_axis")
        .expect("axis row");
    assert_eq!(axis.verdict, ItemVerdict::Ambiguous);
    assert_ne!(axis.verdict, ItemVerdict::Present);
}

#[test]
fn verdict_follows_items() {
    assert_eq!(
        decide_from_required_items(
            ItemVerdict::Present,
            ItemVerdict::Present,
            ItemVerdict::Present
        ),
        ("falsifier-rejected", "importer-first")
    );
    for bad in [
        ItemVerdict::Absent,
        ItemVerdict::Partial,
        ItemVerdict::Ambiguous,
    ] {
        assert_eq!(
            decide_from_required_items(bad, ItemVerdict::Present, ItemVerdict::Present),
            ("falsifier-holds", "upstream-first")
        );
        assert_eq!(
            decide_from_required_items(ItemVerdict::Present, bad, ItemVerdict::Present),
            ("falsifier-holds", "upstream-first")
        );
        assert_eq!(
            decide_from_required_items(ItemVerdict::Present, ItemVerdict::Present, bad),
            ("falsifier-holds", "upstream-first")
        );
    }
}
