//! Integration tests for `WorldModelController` strided multimodal RGB+feature alignment,
//! split/checkpoint replay identity, rational vision/control cadence, `ControllerId` binding,
//! and planted RGB-only permutation / missing-counter negative controls (`frob-2nq39`, `UWM-03`
//! fixture phase only — full `UWM-03` acceptance and gates remain open).

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::sync::{Arc, Mutex};

use frob_core::canon::CanonWriter;
use frob_weights::linalg::Matrix;
use frob_weights::xray::{Activation, DenseLayer};
use frob_weights::{WeightId, domain_hash_hex};
use frob_worldmodel::npy::{LatentTapBundle, NpyArray, NpyDtype};
use frob_worldmodel::{
    ControllerTickOutput, DatasetScope, FrameObservation, FrameSourceIdentity, FrameWindowInput,
    FrameWindowSpec, PadPolicy, RationalClock, RgbFrame, ShieldLimits, SyntheticMockWorldModel,
    VehicleActionCmd, WmDeterminism, WmMark, WorldModelBackend, WorldModelController,
    WorldModelError, WorldModelOutput,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct BoundaryWindowRecord {
    clip_id: String,
    width: u32,
    height: u32,
    rgb_frame_digests: Vec<String>,
    rgb_bytes: Vec<Vec<u8>>,
}

struct RecordingRgbBackend {
    weight_id: WeightId,
    spec: FrameWindowSpec,
    latent_dim: usize,
    records: Mutex<Vec<BoundaryWindowRecord>>,
}

impl RecordingRgbBackend {
    fn new(spec: FrameWindowSpec, latent_dim: usize, seed_tag: &[u8]) -> Self {
        let hex = domain_hash_hex("frob.wm.integration_backend/1", seed_tag);
        Self {
            weight_id: WeightId::from_hex_str(&hex).unwrap(),
            spec,
            latent_dim,
            records: Mutex::new(Vec::new()),
        }
    }

    fn take_records(&self) -> Vec<BoundaryWindowRecord> {
        std::mem::take(&mut *self.records.lock().unwrap())
    }
}

impl WorldModelBackend for RecordingRgbBackend {
    fn backend_id(&self) -> &str {
        "recording-rgb-boundary-backend"
    }

    fn model_weight_id(&self) -> &WeightId {
        &self.weight_id
    }

    fn window_spec(&self) -> &FrameWindowSpec {
        &self.spec
    }

    fn infer_window(
        &self,
        clip: &FrameWindowInput,
        tap_layers: &[String],
        seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError> {
        SyntheticMockWorldModel::new(self.spec.clone(), self.latent_dim)
            .infer_window(clip, tap_layers, seed)
    }

    fn infer_rgb_window(
        &self,
        clip_id: &str,
        scope: &DatasetScope,
        rgb_frames: &[Vec<u8>],
        width: u32,
        height: u32,
        tap_layers: &[String],
        _seed: u64,
    ) -> Result<(WorldModelOutput, Option<LatentTapBundle>), WorldModelError> {
        let mut rgb_frame_digests = Vec::with_capacity(rgb_frames.len());
        for raw in rgb_frames {
            let fr = RgbFrame::new(width, height, raw.clone())?;
            rgb_frame_digests.push(fr.digest_hex());
        }
        self.records.lock().unwrap().push(BoundaryWindowRecord {
            clip_id: clip_id.to_owned(),
            width,
            height,
            rgb_frame_digests,
            rgb_bytes: rgb_frames.to_vec(),
        });

        // Order-sensitive RGB pooling directly into latent taps so any RGB-only permutation
        // (with features fixed) deterministically alters proposed residuals and commands.
        let mut tap_vals = vec![0.0_f64; self.latent_dim];
        for (slot, frame) in rgb_frames.iter().enumerate() {
            let slot_weight = ((slot + 1) as f64) * 1.13;
            for (bi, &byte) in frame.iter().enumerate() {
                let idx = (bi + slot * 5) % self.latent_dim;
                tap_vals[idx] += slot_weight * (f64::from(byte) / 255.0);
            }
        }
        let denom = (rgb_frames.len().max(1) as f64) * (rgb_frames[0].len().max(1) as f64);
        for v in &mut tap_vals {
            *v /= denom;
        }
        let mut layers = BTreeMap::new();
        for name in tap_layers {
            layers.insert(
                name.clone(),
                NpyArray::new(vec![1, self.latent_dim], NpyDtype::F64, tap_vals.clone())?,
            );
        }
        let clip_digest = domain_hash_hex("frob.wm.integration_clip/1", clip_id.as_bytes());
        let out = WorldModelOutput {
            model_weight_id: self.weight_id.clone(),
            clip_digest_hex: clip_digest.clone(),
            latent_cache_key_hex: clip_digest.clone(),
            cache_hit: false,
            padded_window: false,
            heads: BTreeMap::new(),
            speed_mps: Some(4.0 + tap_vals[0]),
            speed_head_mps: None,
            speed_source: None,
            collision_risk: Some(tap_vals[1 % self.latent_dim].clamp(0.0, 1.0)),
            risk_logit: None,
            ego_path_xy: Vec::new(),
            candidate_trajectories: Vec::new(),
            trajectory_dt_s: None,
            trajectory_best_mode: None,
            trajectory_controls: Vec::new(),
            selected_control_plan: Vec::new(),
            action_cmd: None,
            wall_ms: 0,
            determinism: WmDeterminism::D0,
            synthetic_label: true,
            mark: WmMark::from_scope_and_licence(scope, Some("Synthetic-Test-Only")),
        };
        let bundle = (!tap_layers.is_empty()).then_some(LatentTapBundle {
            cache_key_hex: clip_digest,
            layers,
        });
        Ok((out, bundle))
    }
}

fn fixture_rgb(seq: u64, width: u32, height: u32) -> RgbFrame {
    let px_count = (width as usize) * (height as usize);
    let mut pixels = Vec::with_capacity(px_count * 3);
    let r_lo = (seq % 251) as u8;
    let g_hi = ((seq / 251) % 251) as u8;
    for p in 0..px_count {
        pixels.push(r_lo);
        pixels.push(g_hi);
        pixels.push(((p as u64 * 3 + seq * 11 + 17) % 251) as u8);
    }
    RgbFrame::new(width, height, pixels).unwrap()
}

fn fixture_observation(
    seq: u64,
    rgb_seq: u64,
    clock: &RationalClock,
    width: u32,
    height: u32,
    feat_dim: usize,
) -> FrameObservation {
    let features: Vec<f64> = (0..feat_dim)
        .map(|j| ((seq as f64) * 0.03 + (j as f64) * 0.2).sin() * 0.5)
        .collect();
    FrameObservation {
        source_seq: seq,
        timestamp_ns: clock.source_time_ns(seq).unwrap(),
        packet_id: format!("fixture200:f{seq:04}"),
        features,
        rgb: Some(fixture_rgb(rgb_seq, width, height)),
    }
}

fn fixture_baseline(control_tick: u64) -> VehicleActionCmd {
    // Periodically exceed shield bounds on held ticks to prove the safety filter runs every tick.
    let steer_rad = if control_tick % 17 == 3 {
        0.75
    } else {
        0.04 * ((control_tick as f64) * 0.05).sin()
    };
    VehicleActionCmd {
        steer_rad,
        throttle: 0.25,
        brake: 0.0,
    }
}

fn oracle_window_seqs(k: u64, count: usize, stride: usize) -> (Vec<u64>, bool) {
    let mut seqs = Vec::new();
    for j in 0..count {
        let off = (j as u64) * (stride as u64);
        if k >= off {
            seqs.push(k - off);
        }
    }
    seqs.reverse();
    if seqs.len() < count {
        let first = seqs[0];
        let mut padded = vec![first; count - seqs.len()];
        padded.extend(seqs);
        (padded, true)
    } else {
        (seqs, false)
    }
}

fn make_head(cols: usize) -> DenseLayer {
    let mut data = Vec::with_capacity(3 * cols);
    for r in 0..3 {
        for c in 0..cols {
            data.push(((r + 1) as f64) * 0.18 + ((c + 1) as f64) * 0.05);
        }
    }
    DenseLayer {
        name: "ackermann_head".to_owned(),
        weight: Matrix::from_vec(3, cols, data).unwrap(),
        bias: vec![0.015, -0.005, 0.002],
        activation: Activation::Linear,
    }
}

fn command_stream_digest(outputs: &[ControllerTickOutput]) -> String {
    let mut bytes = Vec::with_capacity(outputs.len() * 25);
    for out in outputs {
        bytes.extend_from_slice(&out.command.steer_rad.to_bits().to_le_bytes());
        bytes.extend_from_slice(&out.command.throttle.to_bits().to_le_bytes());
        bytes.extend_from_slice(&out.command.brake.to_bits().to_le_bytes());
        bytes.push(u8::from(out.shield_intervened));
    }
    domain_hash_hex("frob.wm.fixture_cmd_stream/1", &bytes)
}

fn first_divergence_tick(a: &[ControllerTickOutput], b: &[ControllerTickOutput]) -> Option<u64> {
    let n = a.len().min(b.len());
    for i in 0..n {
        if a[i].command != b[i].command
            || a[i].shield_intervened != b[i].shield_intervened
            || a[i].inference_ran != b[i].inference_ran
            || a[i].window_source_seqs != b[i].window_source_seqs
            || a[i].window_frame_digests != b[i].window_frame_digests
            || a[i].window_digest != b[i].window_digest
        {
            return Some(i as u64);
        }
    }
    if a.len() != b.len() {
        Some(n as u64)
    } else {
        None
    }
}

struct FixtureRunSummary {
    stride: usize,
    pad_policy: &'static str,
    frame_source: String,
    controller_id: String,
    inference_ticks: Vec<u64>,
    state_digest_at_80: String,
    final_state_digest: String,
    continuous_cmd_digest: String,
    repeat_cmd_digest: String,
    split_cmd_digest: String,
    restored_cmd_digest: String,
    permuted_cmd_digest: String,
    first_divergence_repeat: Option<u64>,
    first_divergence_split: Option<u64>,
    first_divergence_restored: Option<u64>,
    first_divergence_rgb_perm: Option<u64>,
    first_divergence_hidden_counter: Option<u64>,
    final_ordered_frame_digests: Vec<String>,
}

fn run_200_tick_fixture_for_stride(stride: usize) -> FixtureRunSummary {
    let spec = FrameWindowSpec {
        num_frames: 4,
        fps_num: 8,
        fps_den: 1,
        width: 8,
        height: 6,
        pad_policy: PadPolicy::RepeatFirst,
    };
    let source = FrameSourceIdentity::Fixture {
        clip_digest: domain_hash_hex(
            "frob.wm.fixture200_clip/1",
            format!("numbered-200-stride-{stride}").as_bytes(),
        ),
        scope: DatasetScope::Synthetic,
    };
    let shield = ShieldLimits {
        max_abs_steer_rad: 0.35,
        max_residual_steer_rad: 0.12,
        max_throttle: 0.9,
        max_brake: 0.9,
    };
    let head = make_head(6);

    let make_controller = || {
        let backend = Arc::new(RecordingRgbBackend::new(
            spec.clone(),
            6,
            b"frob-2nq39-fixture-backend-v1",
        ));
        let ctrl = WorldModelController::new(
            "wm:fixture-200".to_owned(),
            "head:fixture-200".to_owned(),
            spec.clone(),
            stride,
            head.clone(),
            shield,
        )
        .unwrap()
        .with_frame_source(source.clone())
        .unwrap()
        .with_control_clock(100, 1)
        .unwrap()
        .try_with_backend(backend.clone(), vec!["block_mid".to_owned()], 42)
        .unwrap();
        (ctrl, backend)
    };

    let run_range = |ctrl: &mut WorldModelController,
                     start_tick: u64,
                     end_tick: u64,
                     last_delivered: &mut Option<u64>,
                     swap_rgb: bool|
     -> Vec<ControllerTickOutput> {
        let mut outs = Vec::with_capacity((end_tick - start_tick) as usize);
        for c in start_tick..end_tick {
            let causal_k = ctrl.clock.latest_causal_source_index(c).unwrap();
            let mut frames = Vec::new();
            let next_start = last_delivered.map_or(0, |prev| prev + 1);
            for k in next_start..=causal_k {
                let rgb_k = if swap_rgb {
                    match k {
                        4 => 6,
                        6 => 4,
                        other => other,
                    }
                } else {
                    k
                };
                frames.push(fixture_observation(k, rgb_k, &ctrl.clock, 8, 6, 6));
                *last_delivered = Some(k);
            }
            let out = ctrl
                .step_control_tick_with_frames(&frames, fixture_baseline(c))
                .unwrap();
            outs.push(out);
        }
        outs
    };

    // 1. Continuous 200-tick run.
    let (mut ctrl_cont, be_cont) = make_controller();
    let mut last_cont = None;
    let outs_cont = run_range(&mut ctrl_cont, 0, 200, &mut last_cont, false);
    let recs_cont = be_cont.take_records();
    let final_state_digest = ctrl_cont.state_digest_hex();

    // Oracle check on every scheduled inference and every held tick!
    let mut inference_ticks = Vec::new();
    let mut rec_idx = 0usize;
    for (i, out) in outs_cont.iter().enumerate() {
        let c = i as u64;
        assert!(out.command.steer_rad.abs() <= shield.max_abs_steer_rad + 1e-12);
        if c % 17 == 3 {
            assert!(
                out.shield_intervened,
                "control filter / shield must run even on held tick {c}"
            );
        }
        if out.inference_ran {
            inference_ticks.push(c);
            let k = ctrl_cont.clock.latest_causal_source_index(c).unwrap();
            let (exp_seqs, exp_padded) = oracle_window_seqs(k, spec.num_frames, stride);
            assert_eq!(out.window_source_seqs, exp_seqs, "stride={stride} tick={c}");
            assert_eq!(out.window_padded, exp_padded, "stride={stride} tick={c}");
            let rec = &recs_cont[rec_idx];
            rec_idx += 1;
            assert_eq!((rec.width, rec.height), (8, 6));
            let expected_rgb: Vec<Vec<u8>> = exp_seqs
                .iter()
                .map(|&s| fixture_rgb(s, 8, 6).pixels)
                .collect();
            assert_eq!(
                rec.rgb_bytes, expected_rgb,
                "backend RGB bytes mismatch at stride={stride} tick={c}"
            );
        }
    }
    assert_eq!(rec_idx, recs_cont.len());
    if stride == 2 {
        assert_eq!(
            inference_ticks,
            vec![0, 25, 50, 75, 100, 125, 150, 175],
            "8 Hz stride-2 / 100 Hz control must trigger every 25 ticks"
        );
    }

    // 2. Uninterrupted fresh-key repeat (fresh controller instance, full 200 ticks).
    let (mut ctrl_repeat, be_repeat) = make_controller();
    let mut last_repeat = None;
    let outs_repeat = run_range(&mut ctrl_repeat, 0, 200, &mut last_repeat, false);
    assert_eq!(be_repeat.take_records(), recs_cont);
    let first_divergence_repeat = first_divergence_tick(&outs_cont, &outs_repeat);

    // 3. Odd split without checkpoint: 37 + 43 + 120 = 200 ticks.
    let (mut ctrl_split, be_split) = make_controller();
    let mut last_split = None;
    let mut outs_split = run_range(&mut ctrl_split, 0, 37, &mut last_split, false);
    outs_split.extend(run_range(&mut ctrl_split, 37, 80, &mut last_split, false));
    outs_split.extend(run_range(&mut ctrl_split, 80, 200, &mut last_split, false));
    assert_eq!(be_split.take_records(), recs_cont);
    let first_divergence_split = first_divergence_tick(&outs_cont, &outs_split);

    // 4. Save at tick 80, reload in fresh controller instance, run suffix ticks 80..200.
    let (mut ctrl_prefix, be_prefix) = make_controller();
    let mut last_prefix = None;
    let mut outs_restored = run_range(&mut ctrl_prefix, 0, 80, &mut last_prefix, false);
    let checkpoint_80 = ctrl_prefix.save_state();
    let ring_only_80 = ctrl_prefix.ring.save_state();
    let state_digest_at_80 = ctrl_prefix.state_digest_hex();
    let mut recs_restored = be_prefix.take_records();

    let (mut ctrl_suffix, be_suffix) = make_controller();
    ctrl_suffix.load_state(&checkpoint_80).unwrap();
    let mut last_suffix = last_prefix;
    outs_restored.extend(run_range(
        &mut ctrl_suffix,
        80,
        200,
        &mut last_suffix,
        false,
    ));
    recs_restored.extend(be_suffix.take_records());
    assert_eq!(recs_restored, recs_cont);
    assert_eq!(ctrl_suffix.state_digest_hex(), final_state_digest);
    let first_divergence_restored = first_divergence_tick(&outs_cont, &outs_restored);

    // 5. Planted RGB-only permutation with identical feature observations (swap RGB frames 4 <-> 6).
    let (mut ctrl_perm, be_perm) = make_controller();
    let mut last_perm = None;
    let outs_perm = run_range(&mut ctrl_perm, 0, 200, &mut last_perm, true);
    let recs_perm = be_perm.take_records();
    assert_ne!(
        recs_perm, recs_cont,
        "RGB-only permutation must change backend boundary inputs"
    );
    let first_divergence_rgb_perm = first_divergence_tick(&outs_cont, &outs_perm);

    // 6. Planted missing counter control: restore only the ring buffer (dropping persisted
    //    inference epoch + drifting control_tick by +5) and feed genuine unmodified frames.
    //    Also confirm that dropping control_tick all the way to 0 is rejected causally (FROB-REF-512).
    let (mut ctrl_zero_tick, _) = make_controller();
    ctrl_zero_tick.load_state(&checkpoint_80).unwrap();
    ctrl_zero_tick.control_tick = 0;
    let next_real_obs = fixture_observation(
        last_prefix.unwrap() + 1,
        last_prefix.unwrap() + 1,
        &ctrl_cont.clock,
        8,
        6,
        6,
    );
    assert_eq!(
        ctrl_zero_tick
            .step_control_tick(Some(next_real_obs), fixture_baseline(80))
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-512"
    );

    let (mut ctrl_counter_plant, _) = make_controller();
    ctrl_counter_plant.ring = frob_worldmodel::FrameRingBuffer::load_state(&ring_only_80).unwrap();
    ctrl_counter_plant.control_tick = 85; // planted missing epoch + drifted cadence counter
    let mut last_plant_c = last_prefix;
    let mut outs_counter_plant = outs_cont[..80].to_vec();
    outs_counter_plant.extend(run_range(
        &mut ctrl_counter_plant,
        80,
        200,
        &mut last_plant_c,
        false,
    ));
    let first_divergence_hidden_counter = first_divergence_tick(&outs_cont, &outs_counter_plant);

    FixtureRunSummary {
        stride,
        pad_policy: "repeat-first",
        frame_source: source.canonical_id(),
        controller_id: ctrl_cont.controller_id(),
        inference_ticks,
        state_digest_at_80,
        final_state_digest,
        continuous_cmd_digest: command_stream_digest(&outs_cont),
        repeat_cmd_digest: command_stream_digest(&outs_repeat),
        split_cmd_digest: command_stream_digest(&outs_split),
        restored_cmd_digest: command_stream_digest(&outs_restored),
        permuted_cmd_digest: command_stream_digest(&outs_perm),
        first_divergence_repeat,
        first_divergence_split,
        first_divergence_restored,
        first_divergence_rgb_perm,
        first_divergence_hidden_counter,
        final_ordered_frame_digests: outs_cont.last().unwrap().window_frame_digests.clone(),
    }
}

fn write_fixture_report_json(summaries: &[FixtureRunSummary]) -> String {
    let mut writer = CanonWriter::new();
    writer
        .value()
        .and_then(|v| {
            v.object(|o| {
                o.object("authorization", |ao| {
                    ao.bool("execution_authorized", false)?;
                    ao.bool("hardware_safety_signoff", false)?;
                    ao.bool("sim_to_real_certified", false)?;
                    Ok(())
                })?;
                o.str("bead", "frob-2nq39")?;
                o.str("phase", "fixture-only")?;
                o.str("reality", "no-claim")?;
                o.array("runs", |arr| {
                    for s in summaries {
                        arr.push_object(|ro| {
                            ro.str("command_stream_digest", &s.continuous_cmd_digest)?;
                            ro.str("controller_id", &s.controller_id)?;
                            ro.str("final_state_digest", &s.final_state_digest)?;
                            match s.first_divergence_hidden_counter {
                                Some(t) => ro.int53("first_divergence_hidden_counter", t as i64)?,
                                None => ro.null("first_divergence_hidden_counter")?,
                            }
                            match s.first_divergence_repeat {
                                Some(t) => ro.int53("first_divergence_repeat", t as i64)?,
                                None => ro.null("first_divergence_repeat")?,
                            }
                            match s.first_divergence_restored {
                                Some(t) => ro.int53("first_divergence_restored", t as i64)?,
                                None => ro.null("first_divergence_restored")?,
                            }
                            match s.first_divergence_rgb_perm {
                                Some(t) => ro.int53("first_divergence_rgb_perm", t as i64)?,
                                None => ro.null("first_divergence_rgb_perm")?,
                            }
                            match s.first_divergence_split {
                                Some(t) => ro.int53("first_divergence_split", t as i64)?,
                                None => ro.null("first_divergence_split")?,
                            }
                            ro.str("frame_source", &s.frame_source)?;
                            ro.int53("inference_count", s.inference_ticks.len() as i64)?;
                            ro.array("ordered_frame_digests", |da| {
                                for d in &s.final_ordered_frame_digests {
                                    da.push_str(d);
                                }
                                Ok(())
                            })?;
                            ro.str("pad_policy", s.pad_policy)?;
                            ro.str("permuted_command_digest", &s.permuted_cmd_digest)?;
                            ro.str("repeat_command_digest", &s.repeat_cmd_digest)?;
                            ro.str("restored_command_digest", &s.restored_cmd_digest)?;
                            ro.str("split_command_digest", &s.split_cmd_digest)?;
                            ro.str("state_digest_at_80", &s.state_digest_at_80)?;
                            ro.int53("stride", s.stride as i64)?;
                            Ok(())
                        })?;
                    }
                    Ok(())
                })?;
                o.str("schema", "frob.wm.controller_fixture_report/1")?;
                o.int53("ticks", 200)?;
                Ok(())
            })
        })
        .unwrap();
    writer.finish().unwrap().as_str().to_owned()
}

#[test]
fn controller_fixture_200_ticks_stride_1_and_2_continuous_split_restored_and_repeat() {
    let s1 = run_200_tick_fixture_for_stride(1);
    let s2 = run_200_tick_fixture_for_stride(2);

    for s in [&s1, &s2] {
        assert_eq!(s.first_divergence_repeat, None);
        assert_eq!(s.first_divergence_split, None);
        assert_eq!(s.first_divergence_restored, None);
        assert_eq!(s.continuous_cmd_digest, s.repeat_cmd_digest);
        assert_eq!(s.continuous_cmd_digest, s.split_cmd_digest);
        assert_eq!(s.continuous_cmd_digest, s.restored_cmd_digest);
        assert_ne!(
            s.continuous_cmd_digest, s.permuted_cmd_digest,
            "RGB-only permutation must change command digest for stride {}",
            s.stride
        );
        assert!(
            s.first_divergence_rgb_perm.is_some(),
            "RGB-only permutation must report first divergence tick for stride {}",
            s.stride
        );
        assert!(
            s.first_divergence_hidden_counter.is_some(),
            "missing counter negative control must report first divergence tick for stride {}",
            s.stride
        );
    }
    // For stride 2 at 8 Hz / 100 Hz: source frame 4 enters window at tick 50.
    assert_eq!(s2.first_divergence_rgb_perm, Some(50));

    let report_json = write_fixture_report_json(&[s1, s2]);
    if let Ok(path) = env::var("FROB_WM_CONTROLLER_FIXTURE_REPORT")
        && !path.trim().is_empty()
    {
        fs::write(&path, &report_json).unwrap();
    }
    assert!(report_json.contains("\"schema\":\"frob.wm.controller_fixture_report/1\""));
}

#[test]
fn controller_fixture_rgb_permutation_plant_control() {
    let summary = run_200_tick_fixture_for_stride(2);
    if env::var("FROB_E2E_PLANT_RGB_PERMUTATION").as_deref() == Ok("1") {
        // When planted, assert equality against the RGB-permuted run so the harness catches it!
        assert_eq!(
            summary.continuous_cmd_digest, summary.permuted_cmd_digest,
            "planted rgb-permutation caught at tick {:?}",
            summary.first_divergence_rgb_perm
        );
    } else {
        assert_ne!(summary.continuous_cmd_digest, summary.permuted_cmd_digest);
        assert_eq!(summary.first_divergence_rgb_perm, Some(50));
    }
}

#[test]
fn controller_fixture_hidden_counter_plant_control() {
    let summary = run_200_tick_fixture_for_stride(2);
    if env::var("FROB_E2E_PLANT_HIDDEN_COUNTER").as_deref() == Ok("1") {
        // When planted, assert zero divergence on the corrupted counter so the harness catches it!
        assert_eq!(
            summary.first_divergence_hidden_counter, None,
            "planted hidden-counter caught at tick {:?}",
            summary.first_divergence_hidden_counter
        );
    } else {
        assert!(summary.first_divergence_hidden_counter.is_some());
    }
}

#[test]
fn controller_fixture_distinct_sources_and_incompatible_manifests_cannot_reuse_state() {
    let spec = FrameWindowSpec {
        num_frames: 4,
        fps_num: 8,
        fps_den: 1,
        width: 8,
        height: 6,
        pad_policy: PadPolicy::RepeatFirst,
    };
    let head = make_head(6);
    let src1 = FrameSourceIdentity::Fixture {
        clip_digest: "clip-alpha".to_owned(),
        scope: DatasetScope::Synthetic,
    };
    let src2 = FrameSourceIdentity::Fixture {
        clip_digest: "clip-beta".to_owned(),
        scope: DatasetScope::Synthetic,
    };
    let be = Arc::new(RecordingRgbBackend::new(spec.clone(), 6, b"compat-a"));
    let mut c1 = WorldModelController::new(
        "wm:compat".to_owned(),
        "head:compat".to_owned(),
        spec.clone(),
        2,
        head.clone(),
        ShieldLimits::default(),
    )
    .unwrap()
    .with_frame_source(src1)
    .unwrap()
    .with_control_clock(100, 1)
    .unwrap()
    .try_with_backend(be.clone(), vec!["block_mid".to_owned()], 1)
    .unwrap();

    let obs = fixture_observation(0, 0, &c1.clock, 8, 6, 6);
    c1.step_control_tick(Some(obs), fixture_baseline(0))
        .unwrap();
    let blob = c1.save_state();

    // Distinct frame source refuses checkpoint restore.
    let mut c_other_src = WorldModelController::new(
        "wm:compat".to_owned(),
        "head:compat".to_owned(),
        spec.clone(),
        2,
        head.clone(),
        ShieldLimits::default(),
    )
    .unwrap()
    .with_frame_source(src2)
    .unwrap()
    .with_control_clock(100, 1)
    .unwrap()
    .try_with_backend(be, vec!["block_mid".to_owned()], 1)
    .unwrap();
    assert_ne!(c1.controller_id(), c_other_src.controller_id());
    assert_eq!(
        c_other_src.load_state(&blob).unwrap_err().refusal_code(),
        "FROB-REF-512"
    );

    // Incompatible stride refuses checkpoint restore.
    let mut c_other_stride = WorldModelController::new(
        "wm:compat".to_owned(),
        "head:compat".to_owned(),
        spec,
        1,
        head,
        ShieldLimits::default(),
    )
    .unwrap()
    .with_frame_source(c1.frame_source.clone())
    .unwrap()
    .with_control_clock(100, 1)
    .unwrap();
    assert_ne!(c1.controller_id(), c_other_stride.controller_id());
    assert_eq!(
        c_other_stride.load_state(&blob).unwrap_err().refusal_code(),
        "FROB-REF-512"
    );
}
