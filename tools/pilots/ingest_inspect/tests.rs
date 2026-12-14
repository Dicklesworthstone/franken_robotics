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
