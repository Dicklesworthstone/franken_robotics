//! `UWM-12` offline render-set unit tests: exact closed-form kinematics, feasibility filter,
//! single-factor minimal pairs, bounded `frob.wm.rawframe/1` reader, exact `f64` degradation
//! chain, `FROB-REF-519` ordered checks, `DatasetScope::Synthetic` + joined `WmMark` licences,
//! and dynamic-ego transcript switch-over.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_weights::domain_hash_hex;
use frob_worldmodel::{
    DatasetScope, DegradeConfig, ImportedClipInput, MAX_LATERAL_G_FRACTION,
    MAX_RAWFRAME_HEADER_BYTES, NpyArray, PairKind, RawFrame, RawFrameHeader, RenderAssetLicence,
    RenderCameraConfig, RenderFamiliesConfig, RenderSetImportRequest, RendererIdentity,
    ReproducibilityRecord, STANDARD_GRAVITY_MPS2, WorldModelError, average_subframes_rgb_f64,
    brake_stop_closed_form, brown_conrady_forward, brown_conrady_inverse, check_renderset,
    decode_rawframe_bounded, decode_rawframe_sequence, degrade_clip_to_npy, degrade_frame_f64,
    dynamic_ego_labels_from_transcript, encode_rawframe, exact_arc_length, hazard_ttc_closed_form,
    import_renderset, import_renderset_from_dir, load_assets_config, load_camera_config,
    load_degrade_config, load_families_config, parse_assets_toml, parse_camera_toml,
    parse_degrade_toml, parse_families_toml, parse_world_model_manifest_toml, plan_renderset,
    sample_circular_arc, turn_radius_ka266, validate_brown_conrady_monotone, write_plan_to_dir,
};

fn unique_tmp_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "frob-wm-renderset-test-{}-{tag}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_rawframe(
    width: u32,
    height: u32,
    frame_index: usize,
    route: &str,
    backend: &str,
    rgb: [u8; 3],
) -> RawFrame {
    let pixels = (width as usize) * (height as usize);
    let mut rgba8 = Vec::with_capacity(pixels * 4);
    for _ in 0..pixels {
        rgba8.push(rgb[0]);
        rgba8.push(rgb[1]);
        rgba8.push(rgb[2]);
        rgba8.push(255);
    }
    RawFrame {
        header: RawFrameHeader {
            width,
            height,
            frame_index,
            route: route.to_owned(),
            backend: backend.to_owned(),
        },
        rgba8,
    }
}

fn mini_plan_and_import_req() -> RenderSetImportRequest {
    let camera = RenderCameraConfig {
        width: 8,
        height: 6,
        fps_num: 8,
        fps_den: 1,
        num_frames: 4,
        ..RenderCameraConfig::default_ci()
    };
    let families = RenderFamiliesConfig {
        frames_per_clip: 4,
        cruise_speeds_mps: vec![10.0],
        turn_speeds_mps: Vec::new(),
        turn_steer_deg: Vec::new(),
        brake_v0_mps: Vec::new(),
        brake_ax_mps2: Vec::new(),
        hazard_speeds_mps: Vec::new(),
        hazard_ttcs_s: Vec::new(),
        hazard_actor_speeds_mps: Vec::new(),
        hazard_actor_radius_m: 0.5,
        static_speeds_mps: Vec::new(),
    };
    let plan = plan_renderset(&families, &camera, 42).unwrap();
    let mut clips = Vec::with_capacity(plan.clips.len());
    for (ci, clip) in plan.clips.iter().enumerate() {
        let mut frame_subframes = Vec::with_capacity(clip.frames.len());
        let mut timestamps_ms = Vec::with_capacity(clip.frames.len());
        for fr in &clip.frames {
            let v = ((ci * 17 + fr.frame_index * 23) % 256) as u8;
            frame_subframes.push(vec![make_rawframe(
                camera.width,
                camera.height,
                fr.frame_index,
                "plain",
                "three-webgl-r186",
                [v, v.wrapping_add(5), v.wrapping_add(11)],
            )]);
            timestamps_ms.push(fr.timestamp_ms);
        }
        clips.push(ImportedClipInput {
            clip_id: clip.clip_id.clone(),
            frame_subframes,
            timestamps_ms,
        });
    }
    let base_hex = domain_hash_hex("frob.wm.renderset.frame/1", b"base-frame-0");
    RenderSetImportRequest {
        plan,
        clips,
        identity: RendererIdentity {
            browser: "chromium-130.0.0".to_owned(),
            gpu_vendor: "swiftshader".to_owned(),
            shader_hash: "aa".repeat(32),
            seed: 42,
            same_host: true,
        },
        assets: vec![
            RenderAssetLicence {
                asset_id: "road_kit_v1".to_owned(),
                licence_id: "MIT".to_owned(),
                licence_admitted: true,
            },
            RenderAssetLicence {
                asset_id: "box_sedan_v1".to_owned(),
                licence_id: "CC-BY-4.0".to_owned(),
                licence_admitted: true,
            },
        ],
        degrade: DegradeConfig::identity(),
        seed: 42,
        pair_base_digests: Some((base_hex.clone(), base_hex)),
        reproducibility: ReproducibilityRecord {
            bytes_reproducible_same_host: true,
            bytes_reproducible_cross_platform: None,
            pose_identity_bytes: true,
            browser: "chromium-130.0.0".to_owned(),
            platform: std::env::consts::OS.to_owned(),
            route: "plain".to_owned(),
            f3d_revision: "none".to_owned(),
        },
    }
}

#[test]
fn renderset_plan_is_deterministic() {
    let families = RenderFamiliesConfig::ci_mini();
    let camera = RenderCameraConfig::default_ci();
    let p1 = plan_renderset(&families, &camera, 1337).unwrap();
    let p2 = plan_renderset(&families, &camera, 1337).unwrap();
    assert_eq!(p1.plan_json, p2.plan_json);
    assert_eq!(p1.plan_digest_hex, p2.plan_digest_hex);
    assert_eq!(p1.clips.len(), p2.clips.len());
    assert_eq!(p1.total_frames, p2.total_frames);
    let p3 = plan_renderset(&families, &camera, 1338).unwrap();
    assert_ne!(p1.plan_digest_hex, p3.plan_digest_hex);
}

#[test]
fn renderset_turn_radius_matches_ka266() {
    // UWM-12 AC: L = 2.70 m, delta = 5 deg -> R = 30.861141 m to 1e-9 relative.
    let expected = 2.70 / 5.0_f64.to_radians().tan();
    let r = turn_radius_ka266(2.70, 5.0).unwrap();
    let rel = (r - expected).abs() / expected;
    assert!(rel < 1e-12, "r={r}, expected={expected}, rel={rel}");
    assert!((r - 30.8611414189).abs() < 1e-6);

    let camera = RenderCameraConfig::default_ci();
    let families = RenderFamiliesConfig {
        frames_per_clip: 8,
        cruise_speeds_mps: Vec::new(),
        turn_speeds_mps: vec![10.0],
        turn_steer_deg: vec![5.0],
        brake_v0_mps: Vec::new(),
        brake_ax_mps2: Vec::new(),
        hazard_speeds_mps: Vec::new(),
        hazard_ttcs_s: Vec::new(),
        hazard_actor_speeds_mps: Vec::new(),
        hazard_actor_radius_m: 0.5,
        static_speeds_mps: Vec::new(),
    };
    let plan = plan_renderset(&families, &camera, 1).unwrap();
    let turn_clip = plan.clips.iter().find(|c| c.family == "turn").unwrap();
    let planned_r = turn_clip.turn_radius_m.unwrap();
    assert!((planned_r - expected).abs() / expected < 1e-9);
    // Check closed-form arc pose: x^2 + (R - y)^2 == R^2 for every frame!
    for fr in &turn_clip.frames {
        let rad = fr.x_m.hypot(planned_r - fr.y_m);
        assert!(
            (rad - planned_r).abs() / planned_r < 1e-12,
            "arc radius drift at k={}: {rad} vs {planned_r}",
            fr.frame_index
        );
    }
}

#[test]
fn renderset_brake_stop_closed_form() {
    // UWM-12 AC: braking from 20 m/s at -5 m/s^2 stops in 40.000000 m and 4.000000 s.
    let (d_stop, t_stop) = brake_stop_closed_form(20.0, -5.0).unwrap();
    assert!((d_stop - 40.0).abs() < 1e-12, "d_stop={d_stop}");
    assert!((t_stop - 4.0).abs() < 1e-12, "t_stop={t_stop}");

    let camera = RenderCameraConfig {
        fps_num: 10,
        fps_den: 1,
        ..RenderCameraConfig::default_ci()
    };
    let families = RenderFamiliesConfig {
        frames_per_clip: 50, // 0.0s .. 4.9s, crosses stop at 4.0s
        cruise_speeds_mps: Vec::new(),
        turn_speeds_mps: Vec::new(),
        turn_steer_deg: Vec::new(),
        brake_v0_mps: vec![20.0],
        brake_ax_mps2: vec![-5.0],
        hazard_speeds_mps: Vec::new(),
        hazard_ttcs_s: Vec::new(),
        hazard_actor_speeds_mps: Vec::new(),
        hazard_actor_radius_m: 0.5,
        static_speeds_mps: Vec::new(),
    };
    let plan = plan_renderset(&families, &camera, 1).unwrap();
    let brake_clip = plan
        .clips
        .iter()
        .find(|c| c.clip_id == "brake_00_00")
        .unwrap();
    assert!((brake_clip.stop_distance_m.unwrap() - 40.0).abs() < 1e-12);
    assert!((brake_clip.stop_time_s.unwrap() - 4.0).abs() < 1e-12);
    // Clamped at stop for t >= 4.0 s (frames 40..50).
    for fr in &brake_clip.frames[40..] {
        assert!((fr.x_m - 40.0).abs() < 1e-12);
        assert_eq!(fr.speed_mps, 0.0);
        assert_eq!(fr.ax_mps2, 0.0);
    }
}

#[test]
fn renderset_hazard_ttc_closed_form() {
    // Collinear case: actor 30 m ahead of ego at 15 m/s -> TTC = 2.000000 s.
    let w = RenderCameraConfig::default_ci().corridor_half_width_m();
    let ttc_col = hazard_ttc_closed_form(15.0, 30.0, 0.0, 0.0, w, 0.5).unwrap();
    assert!((ttc_col - 2.0).abs() < 1e-12);

    // Perpendicular crossing: (|y0| - w - r_a) / u == x0 / v == 2.0 s.
    let u = 5.0;
    let y0 = w + 0.5 + u * 2.0;
    let ttc_perp = hazard_ttc_closed_form(15.0, 30.0, y0, u, w, 0.5).unwrap();
    assert!((ttc_perp - 2.0).abs() < 1e-12);

    let camera = RenderCameraConfig::default_ci();
    let families = RenderFamiliesConfig {
        frames_per_clip: 8,
        cruise_speeds_mps: Vec::new(),
        turn_speeds_mps: Vec::new(),
        turn_steer_deg: Vec::new(),
        brake_v0_mps: Vec::new(),
        brake_ax_mps2: Vec::new(),
        hazard_speeds_mps: vec![15.0],
        hazard_ttcs_s: vec![2.0],
        hazard_actor_speeds_mps: vec![0.0, 5.0],
        hazard_actor_radius_m: 0.5,
        static_speeds_mps: Vec::new(),
    };
    let plan = plan_renderset(&families, &camera, 1).unwrap();
    let col = plan
        .clips
        .iter()
        .find(|c| c.clip_id == "hazard_00_00_00")
        .unwrap();
    assert!((col.frames[0].ttc_s.unwrap() - 2.0).abs() < 1e-12);
    assert!((col.frames[0].actors[0].x_m - 30.0).abs() < 1e-12);
    let perp = plan
        .clips
        .iter()
        .find(|c| c.clip_id == "hazard_00_00_01")
        .unwrap();
    assert!((perp.frames[0].ttc_s.unwrap() - 2.0).abs() < 1e-12);
    let a0 = &perp.frames[0].actors[0];
    let t_enter = (a0.y_m.abs() - w - a0.radius_m) / (-a0.vy_mps);
    assert!((t_enter - 2.0).abs() < 1e-12);
}

#[test]
fn renderset_infeasible_combinations_not_planned() {
    let camera = RenderCameraConfig::default_ci();
    let families = RenderFamiliesConfig::canonical_default();
    let plan = plan_renderset(&families, &camera, 1).unwrap();
    let limit = MAX_LATERAL_G_FRACTION * STANDARD_GRAVITY_MPS2;

    // 20 m/s at 15 deg on L=2.70m -> R ~ 10.0765 m -> a_y ~ 39.7 m/s^2 >> 0.9*g (8.826 m/s^2)!
    assert!(
        !plan.infeasible.is_empty(),
        "canonical grid must log infeasible high-g turn combinations"
    );
    assert!(
        plan.infeasible
            .iter()
            .any(|inf| (inf.speed_mps - 20.0).abs() < 1e-9 && (inf.steer_deg - 15.0).abs() < 1e-9)
    );
    for clip in &plan.clips {
        for fr in &clip.frames {
            assert!(
                fr.ay_mps2.abs() <= limit + 1e-9,
                "planned clip `{}` exceeded 0.9*g lateral limit: |a_y|={} > {limit}",
                clip.clip_id,
                fr.ay_mps2.abs()
            );
        }
    }
}

#[test]
fn renderset_pairs_differ_in_one_field() {
    let plan = plan_renderset(
        &RenderFamiliesConfig::ci_mini(),
        &RenderCameraConfig::default_ci(),
        7,
    )
    .unwrap();
    assert!(
        plan.pairs.len() >= 7,
        "expected 3 physics + 4 nuisance pairs, got {}",
        plan.pairs.len()
    );
    let by_id: BTreeMap<&str, _> = plan.clips.iter().map(|c| (c.clip_id.as_str(), c)).collect();
    for pair in &plan.pairs {
        let base = by_id[pair.base_clip_id.as_str()];
        let variant = by_id[pair.variant_clip_id.as_str()];
        let diffs = base.factors.diff_fields(&variant.factors);
        assert_eq!(
            diffs,
            vec![pair.changed_field.as_str()],
            "pair `{}` must differ in exactly `{}`",
            pair.pair_id,
            pair.changed_field
        );
        if pair.kind == PairKind::Nuisance {
            assert_eq!(
                base.frames, variant.frames,
                "nuisance pair `{}` must preserve bit-identical kinematics",
                pair.pair_id
            );
        }
    }
}

#[test]
fn renderset_stride_poses_equal_exactly() {
    // UWM-12: exact f64 equality (2v * k) / f == (v * 2k) / f over 20,000 random (v, f, k).
    let mut state: u64 = 0x5EED_CAFE_1234_5678;
    let mut next_u64 = || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let fps_choices: [(u32, u32); 6] = [(8, 1), (10, 1), (15, 1), (24, 1), (30, 1), (30000, 1001)];
    for _ in 0..20_000 {
        let v = 0.25 + ((next_u64() % 10_000) as f64) * 0.004;
        let (fps_num, fps_den) = fps_choices[(next_u64() as usize) % fps_choices.len()];
        let k = ((next_u64() % 500) as usize) + 1;
        let s_fast = exact_arc_length(2.0 * v, k, fps_num, fps_den);
        let s_double_k = exact_arc_length(v, 2 * k, fps_num, fps_den);
        assert_eq!(
            s_fast.to_bits(),
            s_double_k.to_bits(),
            "stride pose mismatch for v={v}, k={k}, fps={fps_num}/{fps_den}: {s_fast} vs {s_double_k}"
        );
    }
}

#[test]
fn renderset_degrade_identity_chain_is_byte_identity() {
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for idx in 0..(16 * 16) {
        rgba.push((idx & 0xFF) as u8);
        rgba.push(((idx * 3 + 7) & 0xFF) as u8);
        rgba.push(((255 - idx) & 0xFF) as u8);
        rgba.push(255);
    }
    let rf = RawFrame {
        header: RawFrameHeader {
            width: 16,
            height: 16,
            frame_index: 0,
            route: "plain".to_owned(),
            backend: "three-webgl-r186".to_owned(),
        },
        rgba8: rgba.clone(),
    };
    let degraded = degrade_frame_f64(&[&rf], &DegradeConfig::identity(), 99, "clip_0", 0).unwrap();
    for p in 0..(16 * 16) {
        assert_eq!(degraded[p * 3] as u8, rgba[p * 4]);
        assert_eq!(degraded[p * 3 + 1] as u8, rgba[p * 4 + 1]);
        assert_eq!(degraded[p * 3 + 2] as u8, rgba[p * 4 + 2]);
    }
}

#[test]
fn renderset_distortion_known_point() {
    // UWM-12 AC: k1 = -0.2, k2 = 0.05 maps r = 0.5 to 0.4765625 exactly.
    let r_d = brown_conrady_forward(0.5, -0.2, 0.05);
    assert_eq!(r_d.to_bits(), 0.4765625_f64.to_bits());
}

#[test]
fn renderset_distortion_inverse_round_trip() {
    let k1 = -0.2;
    let k2 = 0.05;
    let r_max = 1.25;
    validate_brown_conrady_monotone(k1, k2, r_max).unwrap();
    for step in 0..=250 {
        let r = r_max * (step as f64) / 250.0;
        let r_d = brown_conrady_forward(r, k1, k2);
        let r_inv = brown_conrady_inverse(r_d, k1, k2, r_max).unwrap();
        assert!(
            (r_inv - r).abs() <= 1e-9,
            "round-trip error at r={r}: r_d={r_d}, r_inv={r_inv}"
        );
    }

    // Non-monotone (k1, k2) MUST be refused with FROB-REF-802!
    let err = validate_brown_conrady_monotone(-0.8, 0.0, 1.0).unwrap_err();
    assert_eq!(err.refusal_code(), "FROB-REF-802");
    let bad_cfg = DegradeConfig {
        k1: -0.8,
        k2: 0.0,
        ..DegradeConfig::identity()
    };
    let rf = make_rawframe(8, 8, 0, "plain", "three-webgl-r186", [100, 120, 140]);
    let err_deg = degrade_frame_f64(&[&rf], &bad_cfg, 1, "c0", 0).unwrap_err();
    assert_eq!(err_deg.refusal_code(), "FROB-REF-802");
}

#[test]
fn renderset_frames_are_exact_f4_integers() {
    let rf0 = make_rawframe(4, 4, 0, "plain", "three-webgl-r186", [12, 127, 254]);
    let rf1 = make_rawframe(4, 4, 1, "plain", "three-webgl-r186", [0, 64, 255]);
    let cfg = DegradeConfig {
        subframes: 1,
        k1: -0.1,
        k2: 0.02,
        noise_shot_std: 0.25,
        noise_read_std: 1.5,
    };
    let f0 = degrade_frame_f64(&[&rf0], &cfg, 77, "clip_a", 0).unwrap();
    let f1 = degrade_frame_f64(&[&rf1], &cfg, 77, "clip_a", 1).unwrap();
    let npy = degrade_clip_to_npy(&[vec![&rf0], vec![&rf1]], &cfg, 77, "clip_a").unwrap();
    assert_eq!(npy.shape, vec![2, 4, 4, 3]);
    let encoded = npy.encode_npy().unwrap();
    let decoded = NpyArray::decode_npy(&encoded).unwrap();
    assert_eq!(decoded.shape, vec![2, 4, 4, 3]);

    let expected: Vec<u8> = f0
        .iter()
        .chain(f1.iter())
        .map(|&v| {
            assert_eq!(v, v.trunc(), "degraded value must be exact integer");
            assert!((0.0..=255.0).contains(&v));
            v as u8
        })
        .collect();
    let observed: Vec<u8> = decoded.data.iter().map(|&v| (v as f32) as u8).collect();
    assert_eq!(observed, expected);
}

#[test]
fn renderset_rawframe_reader_bounds() {
    let rf0 = make_rawframe(4, 3, 0, "plain", "three-webgl-r186", [1, 2, 3]);
    let rf1 = make_rawframe(4, 3, 1, "plain", "three-webgl-r186", [4, 5, 6]);
    let b0 = encode_rawframe(&rf0).unwrap();
    let b1 = encode_rawframe(&rf1).unwrap();
    assert_eq!(decode_rawframe_bounded(&b0).unwrap(), rf0);
    assert_eq!(decode_rawframe_sequence(&[&b0, &b1]).unwrap().len(), 2);

    // 1) Header over 4 KiB refused.
    let huge_hdr = format!(
        "{{\"schema\":\"frob.wm.rawframe/1\",\"width\":1,\"height\":1,\"frame_index\":0,\"route\":\"plain\",\"backend\":\"{}\"}}\n",
        "x".repeat(MAX_RAWFRAME_HEADER_BYTES + 32)
    );
    let mut over_4k = huge_hdr.into_bytes();
    over_4k.extend_from_slice(&[0u8; 4]);
    assert!(decode_rawframe_bounded(&over_4k).is_err());

    // 2) Byte count != width * height * 4 refused.
    let truncated = &b0[..b0.len() - 1];
    assert!(decode_rawframe_bounded(truncated).is_err());

    // 3) Out-of-order frame index refused.
    let err_order = decode_rawframe_sequence(&[&b1, &b0]).unwrap_err();
    assert_eq!(err_order.refusal_code(), "FROB-REF-519");

    // 4) `route = "f3d"` with `backend = "source-fallback"` refused.
    let fallback = make_rawframe(4, 3, 0, "f3d", "source-fallback", [1, 2, 3]);
    let fb_bytes = encode_rawframe(&fallback).unwrap();
    assert_eq!(
        decode_rawframe_bounded(&fb_bytes)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-519"
    );
}

#[test]
fn renderset_camera_copies_model_input_facts() {
    let manifest_toml = br#"
schema = "frob.worldmodel/1"
model_id = "nexar-1b"
backend_hint = "track-a"
num_frames = 16
fps_num = 8
fps_den = 1
frame_width = 256
frame_height = 144
latent_dim = 64
has_decoder = false
tap_layers = ["blocks.11"]

[authorization]
execution_authorized = false
hardware_safety_signoff = false
sim_to_real_certified = false
"#;
    let manifest = parse_world_model_manifest_toml(manifest_toml).unwrap();
    let cam_toml = br#"
wheelbase_m = "2.70"
width = 256
height = 144
fps_num = 8
fps_den = 1
num_frames = 16
frame_stride = 1
"#;
    let cam = parse_camera_toml(cam_toml).unwrap();
    cam.matches_model_manifest(&manifest).unwrap();

    // Mismatched width / fps / window must be refused.
    let mut bad_cam = cam;
    bad_cam.width = 224;
    assert_eq!(
        bad_cam
            .matches_model_manifest(&manifest)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-512"
    );
}

#[test]
fn renderset_motion_blur_average_exact() {
    // UWM-12 AC: averaging constant sub-frames {0, 4, 8, 12} gives 6 exactly.
    let s0 = make_rawframe(4, 4, 0, "plain", "three-webgl-r186", [0, 0, 0]);
    let s1 = make_rawframe(4, 4, 0, "plain", "three-webgl-r186", [4, 4, 4]);
    let s2 = make_rawframe(4, 4, 0, "plain", "three-webgl-r186", [8, 8, 8]);
    let s3 = make_rawframe(4, 4, 0, "plain", "three-webgl-r186", [12, 12, 12]);
    let avg = average_subframes_rgb_f64(&[&s0, &s1, &s2, &s3]).unwrap();
    assert!(avg.iter().all(|&v| v == 6.0));
    let cfg = DegradeConfig {
        subframes: 4,
        ..DegradeConfig::identity()
    };
    let degraded = degrade_frame_f64(&[&s0, &s1, &s2, &s3], &cfg, 1, "c0", 0).unwrap();
    assert!(degraded.iter().all(|&v| v == 6.0));
}

#[test]
fn renderset_noise_keyed_reproducible_and_key_sensitive() {
    let rf = make_rawframe(16, 16, 0, "plain", "three-webgl-r186", [128, 128, 128]);
    let cfg = DegradeConfig {
        subframes: 1,
        k1: 0.0,
        k2: 0.0,
        noise_shot_std: 0.8,
        noise_read_std: 3.0,
    };
    let a = degrade_frame_f64(&[&rf], &cfg, 7, "clip_0", 0).unwrap();
    let b = degrade_frame_f64(&[&rf], &cfg, 7, "clip_0", 0).unwrap();
    assert_eq!(a, b, "same key must reproduce bit-identically");

    let diff_seed = degrade_frame_f64(&[&rf], &cfg, 8, "clip_0", 0).unwrap();
    let diff_clip = degrade_frame_f64(&[&rf], &cfg, 7, "clip_1", 0).unwrap();
    let diff_frame = degrade_frame_f64(&[&rf], &cfg, 7, "clip_0", 1).unwrap();
    assert_ne!(a, diff_seed);
    assert_ne!(a, diff_clip);
    assert_ne!(a, diff_frame);
}

#[test]
fn renderset_import_refuses_frame_count_519() {
    let out = unique_tmp_dir("ref519-fc");
    let mut req = mini_plan_and_import_req();
    req.clips[0].frame_subframes.pop();
    req.clips[0].timestamps_ms.pop();
    let err = import_renderset(&req, &out).unwrap_err();
    assert!(matches!(
        err,
        WorldModelError::RenderSetInvalid {
            reason: "frame-count",
            ..
        }
    ));
    assert_eq!(err.refusal_code(), "FROB-REF-519");
}

#[test]
fn renderset_import_refuses_label_misaligned_519() {
    let out = unique_tmp_dir("ref519-lbl");
    let mut req = mini_plan_and_import_req();
    req.clips[0].timestamps_ms[1] += 5;
    let err = import_renderset(&req, &out).unwrap_err();
    assert!(matches!(
        err,
        WorldModelError::RenderSetInvalid {
            reason: "label-misaligned",
            ..
        }
    ));
    assert_eq!(err.refusal_code(), "FROB-REF-519");
}

#[test]
fn renderset_manifest_missing_identity_519() {
    let out = unique_tmp_dir("ref519-id");
    let mut req = mini_plan_and_import_req();
    req.identity.shader_hash.clear();
    let err = import_renderset(&req, &out).unwrap_err();
    assert!(matches!(
        err,
        WorldModelError::RenderSetInvalid {
            reason: "missing-identity",
            ..
        }
    ));
    assert_eq!(err.refusal_code(), "FROB-REF-519");
}

#[test]
fn renderset_asset_without_licence_519() {
    let out = unique_tmp_dir("ref519-lic");
    let mut req = mini_plan_and_import_req();
    req.assets[1].licence_admitted = false;
    let err = import_renderset(&req, &out).unwrap_err();
    assert!(matches!(
        err,
        WorldModelError::RenderSetInvalid {
            reason: "asset-licence",
            ..
        }
    ));
    assert_eq!(err.refusal_code(), "FROB-REF-519");
}

#[test]
fn renderset_pair_noise_floor_519() {
    let out = unique_tmp_dir("ref519-pair");
    let mut req = mini_plan_and_import_req();
    // Plant a 1-LSB jitter between two renders of the base frame.
    let base_a = domain_hash_hex("frob.wm.renderset.frame/1", &[100u8, 100, 100, 255]);
    let base_b = domain_hash_hex("frob.wm.renderset.frame/1", &[101u8, 100, 100, 255]);
    req.pair_base_digests = Some((base_a, base_b));
    let err = import_renderset(&req, &out).unwrap_err();
    assert!(matches!(
        err,
        WorldModelError::RenderSetInvalid {
            reason: "pair-noise-floor",
            ..
        }
    ));
    assert_eq!(err.refusal_code(), "FROB-REF-519");
}

#[test]
fn renderset_scope_synthetic_and_licences_join() {
    let out = unique_tmp_dir("scope-join");
    let req = mini_plan_and_import_req();
    let imported = import_renderset(&req, &out).unwrap();
    assert_eq!(imported.scope, DatasetScope::Synthetic);
    assert!(!imported.mark.is_private());
    assert!(imported.mark.licences.contains("MIT"));
    assert!(imported.mark.licences.contains("CC-BY-4.0"));
    assert!(imported.receipt.is_data_not_observation);
    assert!(out.join("renderset.json").is_file());
    assert!(out.join("renderset.mark.json").is_file());
    for npy_path in imported.clip_npy_paths.values() {
        assert!(npy_path.is_file());
        let arr = NpyArray::decode_npy(&fs::read(npy_path).unwrap()).unwrap();
        assert_eq!(arr.shape, vec![4, 6, 8, 3]);
    }

    // Re-check a synthetic record built from the receipt (digest-mismatch check sanity).
    let bad_frames = vec![frob_worldmodel::RenderFrameLabel {
        frame_index: 0,
        timestamp_ms: 0,
        frame_digest_hex: "aa".repeat(32),
    }];
    let err_dig = check_renderset(&frob_worldmodel::RenderSetRecord {
        plan_frame_count: 1,
        frames: bad_frames,
        identity: req.identity,
        assets: Vec::new(),
        declared_set_digest_hex: "ff".repeat(32),
        pair_base_digests: None,
    })
    .unwrap_err();
    assert!(matches!(
        err_dig,
        WorldModelError::RenderSetInvalid {
            reason: "digest-mismatch",
            ..
        }
    ));
}

#[test]
fn renderset_has_no_sensor_or_policy_path() {
    // Verify frob-worldmodel's Cargo.toml has zero sensing, control, simulation, image-decoding,
    // or FrankenThreeD crate dependencies (`ADR-WM-06`, `UWM-12` test plan).
    let cargo_toml =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    for forbidden in [
        "frob-sensor",
        "frob-sim",
        "frob-policy",
        "frob-control",
        "frob-shield",
        "frankensim",
        "franken_threed",
        "image =",
        "png =",
        "jpeg",
        "webp",
    ] {
        assert!(
            !cargo_toml.contains(forbidden),
            "frob-worldmodel Cargo.toml must NOT depend on `{forbidden}`"
        );
    }
}

#[test]
fn renderset_dynamic_ego_labels_from_transcript() {
    let radius = 20.0;
    let speed = 10.0;
    let pts = sample_circular_arc(radius, speed, 0.1, 21);
    let clip = dynamic_ego_labels_from_transcript("zoo_ackermann_ep0", &pts, 0.50).unwrap();
    assert_eq!(clip.family, "dynamic_ego");
    assert_eq!(clip.frames.len(), 21);
    let expected_kappa = 1.0 / radius;
    let expected_ay = speed * speed * expected_kappa;
    for fr in &clip.frames[1..20] {
        assert!(
            (fr.curvature_inv_m - expected_kappa).abs() < 1e-3,
            "kappa={} vs {expected_kappa}",
            fr.curvature_inv_m
        );
        assert!(
            (fr.ay_mps2 - expected_ay).abs() < 0.05,
            "ay={} vs {expected_ay}",
            fr.ay_mps2
        );
    }
}

#[test]
fn renderset_frozen_repo_fixtures_parse_and_plan_known_answers() {
    let fix_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/wm/renderset");
    let cam = load_camera_config(fix_dir.join("camera.toml")).unwrap();
    let fam = load_families_config(fix_dir.join("families.toml")).unwrap();
    let deg = load_degrade_config(fix_dir.join("degrade.toml")).unwrap();
    let assets = load_assets_config(fix_dir.join("assets.toml")).unwrap();

    assert_eq!((cam.width, cam.height), (256, 144));
    assert_eq!((cam.fps_num, cam.fps_den), (8, 1));
    assert_eq!((cam.num_frames, cam.frame_stride), (16, 1));
    assert!((cam.wheelbase_m - 2.70).abs() < 1e-12);

    // Monotonicity on 256x144 and exact Brown-Conrady known point r = 0.5 -> 0.4765625.
    let r_corner = (127.5_f64 / 128.0).hypot(71.5 / 128.0).max(1.0);
    deg.validate(r_corner).unwrap();
    assert!((brown_conrady_forward(0.5, deg.k1, deg.k2) - 0.4765625).abs() < 1e-15);

    assert_eq!(assets.len(), 4);
    assert!(assets.iter().all(|a| a.licence_admitted));
    assert!(assets.iter().any(|a| a.licence_id == "MIT"));
    assert!(assets.iter().any(|a| a.licence_id == "CC-BY-4.0"));

    // Plan is deterministic and hits every UWM-12 known answer & infeasible turn.
    let p1 = plan_renderset(&fam, &cam, 1).unwrap();
    let p2 = plan_renderset(&fam, &cam, 1).unwrap();
    assert_eq!(p1.plan_digest_hex, p2.plan_digest_hex);
    assert_eq!(p1.clips.len(), 17);
    assert_eq!(p1.total_frames, 17 * 16);
    assert_eq!(p1.infeasible.len(), 1);
    assert_eq!(p1.pairs.len(), 7);

    let turn_clip = p1.clips.iter().find(|c| c.clip_id == "turn_00_00").unwrap();
    let r_ka266 = turn_clip.turn_radius_m.unwrap();
    assert!((r_ka266 - 30.861141).abs() < 1e-5, "R={r_ka266}");

    let brake_clip = p1
        .clips
        .iter()
        .find(|c| c.clip_id == "brake_00_00")
        .unwrap();
    assert!((brake_clip.stop_distance_m.unwrap() - 40.0).abs() < 1e-12);
    assert!((brake_clip.stop_time_s.unwrap() - 4.0).abs() < 1e-12);

    let hazard_collinear = p1
        .clips
        .iter()
        .find(|c| c.clip_id == "hazard_00_00_00")
        .unwrap();
    assert!((hazard_collinear.frames[0].ttc_s.unwrap() - 2.0).abs() < 1e-12);
    assert!((hazard_collinear.frames[0].actors[0].x_m - 30.0).abs() < 1e-12);

    // static_000 (v=5) frame 2k == static_001 (2v=10) frame k pose equality in f64.
    let s5 = p1.clips.iter().find(|c| c.clip_id == "static_000").unwrap();
    let s10 = p1.clips.iter().find(|c| c.clip_id == "static_001").unwrap();
    for k in 0..8 {
        assert_eq!(
            s10.frames[k].arc_length_m.to_bits(),
            s5.frames[2 * k].arc_length_m.to_bits(),
            "static pose identity mismatch at k={k}"
        );
    }
}

#[test]
fn renderset_paired_import_requires_measured_replay() {
    let out = unique_tmp_dir("paired-replay");
    let mut req = mini_plan_and_import_req();
    assert!(!req.plan.pairs.is_empty());
    assert!(req.identity.same_host);
    req.reproducibility.bytes_reproducible_same_host = false;
    req.assets[0].licence_admitted = false;
    assert!(matches!(
        import_renderset(&req, &out).unwrap_err(),
        WorldModelError::RenderSetInvalid {
            reason: "asset-licence",
            ..
        }
    ));
    req.assets[0].licence_admitted = true;
    let refuse_pair = |req: &RenderSetImportRequest| {
        let err = import_renderset(req, &out).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-519");
        assert!(matches!(
            err,
            WorldModelError::RenderSetInvalid {
                reason: "pair-noise-floor",
                ..
            }
        ));
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    };
    refuse_pair(&req);
    req.reproducibility.bytes_reproducible_same_host = true;
    req.pair_base_digests = None;
    refuse_pair(&req);

    req.plan.pairs.clear();
    req.reproducibility.bytes_reproducible_same_host = false;
    let plain = import_renderset(&req, &out).unwrap();
    assert_eq!(plain.scope, DatasetScope::Synthetic);
    assert!(!plain.reproducibility.bytes_reproducible_same_host);
}

fn write_replay_fixture(req: &RenderSetImportRequest) -> (PathBuf, PathBuf, String) {
    let plan_dir = unique_tmp_dir("same-host-plan-rt");
    write_plan_to_dir(&req.plan, &plan_dir).unwrap();
    let frames_dir = unique_tmp_dir("same-host-frames-rt");
    let mut clips_json = Vec::new();
    for clip in &req.plan.clips {
        let mut fpaths = Vec::new();
        let mut ts = Vec::new();
        for fr in &clip.frames {
            let rel = format!("{}_{:02}.rawframe", clip.clip_id, fr.frame_index);
            let rf = make_rawframe(
                req.plan.camera.width,
                req.plan.camera.height,
                fr.frame_index,
                "plain",
                "three-webgl-r186",
                [80, 90, 100],
            );
            fs::write(frames_dir.join(&rel), encode_rawframe(&rf).unwrap()).unwrap();
            fpaths.push(format!("\"{rel}\""));
            ts.push(fr.timestamp_ms.to_string());
        }
        clips_json.push(format!(
            "{{\"clip_id\":\"{}\",\"timestamps_ms\":[{}],\"frames\":[{}]}}",
            clip.clip_id,
            ts.join(","),
            fpaths.join(",")
        ));
    }
    (plan_dir, frames_dir, clips_json.join(","))
}

#[test]
fn renderset_directory_import_does_not_infer_replay_from_identity() {
    let req = mini_plan_and_import_req();
    let (plan, frames, clips) = write_replay_fixture(&req);
    let out = unique_tmp_dir("dir-replay");
    let raw = make_rawframe(8, 6, 0, "plain", "three-webgl-r186", [80, 90, 100]);
    let base = domain_hash_hex("frob.wm.renderset.frame/1", &raw.rgba8);
    let evidence = format!(r#","pair_base_digests":["{base}","{base}"]"#);
    let digests = evidence.as_str();
    let unknown = r#","reproducibility":{"bytes_reproducible_same_host":null}"#;
    let failed = r#","reproducibility":{"bytes_reproducible_same_host":false}"#;
    let measured = r#","reproducibility":{"bytes_reproducible_same_host":true}"#;
    let import = |pair: &str, replay: &str| {
        let shader = "aa".repeat(32);
        let manifest = format!(
            r#"{{"identity":{{"browser":"chromium","gpu_vendor":"sw","shader_hash":"{shader}","seed":42,"same_host":true}},
            "assets":[{{"asset_id":"road","licence_id":"MIT","licence_admitted":true}}],
            "clips":[{clips}]{pair}{replay}}}"#
        );
        fs::write(frames.join("capture_manifest.json"), manifest).unwrap();
        import_renderset_from_dir(&plan, &frames, None, Some(42), &out)
    };
    for (pair, replay) in [
        (digests, ""),
        (digests, r#","reproducibility":null"#),
        (digests, r#","reproducibility":{}"#),
        (digests, unknown),
        (digests, failed),
        ("", measured),
        (r#","pair_base_digests":null"#, measured),
    ] {
        let err = import(pair, replay).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-519", "{pair} {replay}");
        assert!(matches!(
            err,
            WorldModelError::RenderSetInvalid {
                reason: "pair-noise-floor",
                ..
            }
        ));
    }
    let wrong_type = r#","reproducibility":{"bytes_reproducible_same_host":0}"#;
    assert_eq!(
        import(digests, wrong_type).unwrap_err().refusal_code(),
        "FROB-REF-802"
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    let paired = import(digests, measured).unwrap();
    assert!(paired.reproducibility.bytes_reproducible_same_host);
    assert!(out.join("renderset.mark.json").is_file());
}

#[test]
fn renderset_same_host_false_refuses_pairs_519_but_allows_plain_dataset() {
    // UWM-12 §7: same_host=false MUST refuse a set with minimal pairs (`pair-noise-floor`),
    // even when pair_base_digests is omitted, while allowing a plain dataset without pairs.
    let out_pairs = unique_tmp_dir("same-host-pairs");
    let mut req = mini_plan_and_import_req();
    assert!(!req.plan.pairs.is_empty());
    req.identity.same_host = false;
    req.pair_base_digests = None;
    let err = import_renderset(&req, &out_pairs).unwrap_err();
    assert!(matches!(
        err,
        WorldModelError::RenderSetInvalid {
            reason: "pair-noise-floor",
            ..
        }
    ));
    assert_eq!(err.refusal_code(), "FROB-REF-519");

    // Same check through write_plan_to_dir + import_renderset_from_dir (verifies parse_plan_json
    // round-trips `pairs` instead of dropping them!).
    let (plan_dir, frames_dir, clips_json) = write_replay_fixture(&req);
    fs::write(
        frames_dir.join("capture_manifest.json"),
        format!(
            "{{\"identity\":{{\"browser\":\"chromium\",\"gpu_vendor\":\"sw\",\"shader_hash\":\"{}\",\"seed\":1,\"same_host\":false}},\"assets\":[{{\"asset_id\":\"road\",\"licence_id\":\"MIT\",\"licence_admitted\":true}}],\"clips\":[{}]}}",
            "aa".repeat(32),
            clips_json
        ),
    )
    .unwrap();
    let err_dir = import_renderset_from_dir(
        &plan_dir,
        &frames_dir,
        None,
        Some(1),
        unique_tmp_dir("same-host-dir-out"),
    )
    .unwrap_err();
    assert!(matches!(
        err_dir,
        WorldModelError::RenderSetInvalid {
            reason: "pair-noise-floor",
            ..
        }
    ));

    // Plain dataset (no pairs) with same_host=false IS allowed by UWM-12 §7.
    let mut plain_req = mini_plan_and_import_req();
    plain_req.plan.pairs.clear();
    plain_req.identity.same_host = false;
    plain_req.pair_base_digests = None;
    let imported = import_renderset(&plain_req, unique_tmp_dir("same-host-plain-ok")).unwrap();
    assert_eq!(imported.scope, DatasetScope::Synthetic);
}

#[test]
fn renderset_overflow_schema_subframe_and_reproducibility_hardening() {
    // 1. Kinematic overflow guards prevent inf/NaN from leaking into plans/JSON.
    assert_eq!(
        brake_stop_closed_form(1e200, -1.0)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-802"
    );
    assert_eq!(
        turn_radius_ka266(1e308, 1e-10).unwrap_err().refusal_code(),
        "FROB-REF-802"
    );
    assert_eq!(
        hazard_ttc_closed_form(1e-300, 1e200, 0.0, 0.0, 1.0, 0.5)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-802"
    );

    // 2. Dynamic ego transcript rejects sub-millisecond duplicate timestamps and overflow.
    let dup_ts = vec![
        frob_worldmodel::TrajectoryPoint {
            x_m: 0.0,
            y_m: 0.0,
            t_s: 0.0,
        },
        frob_worldmodel::TrajectoryPoint {
            x_m: 1.0,
            y_m: 0.0,
            t_s: 0.0001,
        },
    ];
    assert_eq!(
        dynamic_ego_labels_from_transcript("ep_dup", &dup_ts, 2.7)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-802"
    );
    let huge_ts = vec![
        frob_worldmodel::TrajectoryPoint {
            x_m: 0.0,
            y_m: 0.0,
            t_s: 0.0,
        },
        frob_worldmodel::TrajectoryPoint {
            x_m: 1.0,
            y_m: 0.0,
            t_s: 1e20,
        },
    ];
    assert_eq!(
        dynamic_ego_labels_from_transcript("ep_huge", &huge_ts, 2.7)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-802"
    );

    // 3. Strict optional `schema` validation in TOML config parsers.
    assert_eq!(
        parse_camera_toml(
            b"schema = \"wrong/9\"\nwidth = 8\nheight = 6\nfps_num = 8\nnum_frames = 4\n"
        )
        .unwrap_err()
        .refusal_code(),
        "FROB-REF-802"
    );
    assert_eq!(
        parse_families_toml(b"schema = 123\nframes_per_clip = 4\ncruise_speeds_mps = [\"10\"]\n")
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-802"
    );
    assert_eq!(
        parse_degrade_toml(b"schema = \"wrong/1\"\nsubframes = 1\n")
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-802"
    );
    assert_eq!(
        parse_assets_toml(b"schema = \"wrong/1\"\n")
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-802"
    );

    // 4. Wrong subframe count classifies cleanly as FROB-REF-519 (`frame-count`).
    let mut bad_sub = mini_plan_and_import_req();
    bad_sub.degrade.subframes = 2; // input only supplies 1 subframe per frame
    let err_sub = import_renderset(&bad_sub, unique_tmp_dir("bad-sub-519")).unwrap_err();
    assert!(matches!(
        err_sub,
        WorldModelError::RenderSetInvalid {
            reason: "frame-count",
            ..
        }
    ));
    assert_eq!(err_sub.refusal_code(), "FROB-REF-519");

    // 5. Wrong-typed `reproducibility` in capture_manifest.json refuses FROB-REF-802.
    let plan_dir = unique_tmp_dir("bad-rep-plan");
    write_plan_to_dir(&bad_sub.plan, &plan_dir).unwrap();
    let frames_dir = unique_tmp_dir("bad-rep-frames");
    fs::write(
        frames_dir.join("capture_manifest.json"),
        format!(
            "{{\"identity\":{{\"browser\":\"chromium\",\"gpu_vendor\":\"sw\",\"shader_hash\":\"{}\",\"seed\":1,\"same_host\":true}},\"reproducibility\":42,\"clips\":[]}}",
            "aa".repeat(32)
        ),
    )
    .unwrap();
    let err_rep = import_renderset_from_dir(
        &plan_dir,
        &frames_dir,
        None,
        None,
        unique_tmp_dir("bad-rep-out"),
    )
    .unwrap_err();
    assert_eq!(err_rep.refusal_code(), "FROB-REF-802");
}
