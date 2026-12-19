//! Cross-check the first real kitchen demonstration against the independent
//! steering_policy.ts trainer. Platform tanh may differ by a few ULPs.

use frob_weights::project::ackermann::{CONTEXT, PairedHead, mirror_defect};
use frob_weights::safetensors::SafeTensorsArchive;
use frob_weights::steering::{Arm, CLIP_LENGTH, Example, SteeringFit};

// steering_study.ts demonstrations(await native(), 11)[0].samples at 93ae76d8.
// The recorded speed is the chassis observation, not the teacher's throttle.
fn clip() -> [Example; CLIP_LENGTH] {
    [
        (
            -0.6112600096649694,
            0.783736630761996,
            -0.4465946522001623,
            0.7283109985502545,
        ),
        (
            -0.5904659722188315,
            0.7283109985502546,
            -0.43325940395366136,
            0.7314301041671752,
        ),
        (
            -0.561095627769186,
            0.7314301041671754,
            -0.4141408114922503,
            0.7358356558346221,
        ),
        (
            -0.53213368071004,
            0.7358356558346221,
            -0.394968029813327,
            0.740179947893494,
        ),
        (
            -0.5036494497194736,
            0.7401799478934938,
            -0.37580769824101373,
            0.7444525825420789,
        ),
        (
            -0.4757046371479626,
            0.7444525825420789,
            -0.35672435682138454,
            0.7486443044278056,
        ),
        (
            -0.4483533172385175,
            0.7486443044278056,
            -0.3377796441739682,
            0.7527470024142223,
        ),
        (
            -0.42164204430337116,
            0.7527470024142224,
            -0.3190315951929269,
            0.7567536933544943,
        ),
        (
            -0.39561006527190595,
            0.7567536933544943,
            -0.30053405560052593,
            0.760658490209214,
        ),
        (
            -0.3702896200618684,
            0.7606584902092139,
            -0.2823362240287709,
            0.7644565569907197,
        ),
        (
            -0.3457063129781163,
            0.7644565569907197,
            -0.2644823259043807,
            0.7681440530532825,
        ),
        (
            -0.32187953871228914,
            0.7681440530532826,
            -0.24701141740878269,
            0.7717180691931566,
        ),
    ]
    .map(|(lateral_m, forward_mps, steer, throttle)| Example {
        lateral_m,
        forward_mps,
        action: [steer, throttle, 0.],
    })
}

#[test]
fn kitchen_prefix_matches_three_learners_and_counts_real_experience_once() {
    let mut fit = SteeringFit::new(11);
    for arm in [Arm::Raw, Arm::Augment] {
        assert_eq!(
            fit.checkpoint(arm).unwrap().compute_weight_id().as_str(),
            "w:c59d2f31ec7da1e51521a4d342d123477b8928f493b3eebd5f76646201028a5d"
        );
    }
    assert_eq!(
        fit.checkpoint(Arm::Tied)
            .unwrap()
            .compute_weight_id()
            .as_str(),
        "w:eb4de57d6899c46b107b3d690a499e5fa0fa30b6b86b0797e0d119657812b93b"
    );
    let costs = fit.train(Some(CONTEXT), &clip()).unwrap();
    assert_eq!(fit.transitions(), 12);
    assert_eq!(costs.map(|c| c.mirrored_examples), [0, 12, 0]);
    assert_eq!(costs.map(|c| c.forwards), [144, 288, 144]);
    assert_eq!(costs.map(|c| c.backwards), [144, 288, 144]);
    for (arm, expected) in [
        (
            Arm::Raw,
            [
                [
                    -0.18209111349527596,
                    0.48343563880664486,
                    0.2363827192375259,
                ],
                [-0.2978366299277905, 0.8218337337754931, 0.02117324350755342],
            ],
        ),
        (
            Arm::Augment,
            [
                [
                    -0.06741059755001505,
                    0.5733910374413543,
                    -0.0017670254821256053,
                ],
                [
                    -0.15203936789252911,
                    0.8014636449046295,
                    -0.07080002107697919,
                ],
            ],
        ),
        (
            Arm::Tied,
            [
                [
                    0.03152165850972185,
                    0.5648718709349569,
                    -0.01942539128092094,
                ],
                [
                    -0.07870649058367149,
                    0.8003483275399316,
                    0.0021909867242094812,
                ],
            ],
        ),
    ] {
        let archive = fit.checkpoint(arm).unwrap();
        let loaded =
            SafeTensorsArchive::decode_and_verify(&archive.encode_canonical().unwrap()).unwrap();
        assert_eq!(loaded.compute_weight_id(), archive.compute_weight_id());
        let (selected, head) = fit.policy(arm, Some(CONTEXT));
        assert_eq!(selected, arm);
        for (x, reference) in [[0.2, 0.4], [-0.5, 0.9]].into_iter().zip(expected) {
            let actual = head.forward(&x).unwrap();
            assert_eq!(actual.len(), 3);
            for (a, b) in actual.into_iter().zip(reference) {
                assert!((a - b).abs() < 1e-13, "{arm:?} {x:?} {a} versus {b}");
            }
        }
        let paired = PairedHead::new(
            head,
            CONTEXT,
            &[
                "lateral_error_m",
                "speed_mps",
                "steer_rad",
                "throttle",
                "brake",
            ],
            &[-1., 1., -1., 1., 1.],
        )
        .unwrap();
        let result = paired.evaluate([0.2, 0.4]).unwrap();
        assert!(mirror_defect(&result.projected) < 1e-14);
        if arm == Arm::Tied {
            assert!(mirror_defect(&result.raw) < 1e-14);
            assert!(result.raw[0][0] > 0.03);
        } else if arm == Arm::Raw {
            assert!(mirror_defect(&result.raw) > 0.1);
        }
    }
}

#[test]
fn broken_context_uses_matching_raw_and_bad_clips_never_advance_any_arm() {
    let mut fit = SteeringFit::new(47);
    fit.train(Some(CONTEXT), &clip()).unwrap();
    let snapshot = fit.clone();
    for context in [None, Some("one-sided spill")] {
        assert_eq!(
            fit.policy(Arm::Tied, context),
            fit.policy(Arm::Raw, context)
        );
        assert!(fit.train(context, &clip()).is_err());
    }
    let mut bad = clip();
    bad[11].action[1] = f64::NAN;
    assert!(fit.train(Some(CONTEXT), &bad).is_err());
    bad.fill(Example {
        action: [f64::MAX; 3],
        ..clip()[0]
    });
    assert!(fit.train(Some(CONTEXT), &bad).is_err());
    for arm in [Arm::Raw, Arm::Augment, Arm::Tied] {
        assert_eq!(
            fit.policy(arm, Some(CONTEXT)),
            snapshot.policy(arm, Some(CONTEXT))
        );
    }
    assert_eq!(fit.transitions(), 12);
}

#[cfg(feature = "offline-orbit")]
fn label(lateral_m: f64, forward_mps: f64) -> Example {
    use frob_weights::steering::orbit::WHEELBASE_M;
    Example {
        lateral_m,
        forward_mps,
        action: [
            ((2.0 * WHEELBASE_M / 1.15_f64.powi(2)) * lateral_m)
                .atan()
                .clamp(-0.52, 0.52),
            0.82 - 0.15 * lateral_m.abs().min(1.0),
            0.4 * (forward_mps - 0.82).max(0.0),
        ],
    }
}
#[cfg(feature = "offline-orbit")]
fn source_tick(tick: usize, example: Example) -> frob_weights::steering::orbit::SourceTick {
    use frob_weights::steering::orbit::{SourceTick, WHEELBASE_M};
    SourceTick {
        tick,
        example,
        wheelbase_m: WHEELBASE_M,
        sensor_y_m: 0.0,
        payload_y_m: 0.0,
        goal_y_m: 0.0,
        dry: true,
        bumper_peak_n: 0.0,
        friction_split: 0.0,
        signs: [-1, 1, -1, 1, 1],
    }
}

// An independent full 17 by 17 normal system on both actual views and
// partial-pivoting elimination. It shares neither feature extraction,
// moment averaging nor block reduction with the candidate.
#[cfg(feature = "offline-orbit")]
fn two_view(
    head: &frob_weights::xray::MlpHead,
    examples: &[Example],
    penalize_bias: bool,
) -> Vec<Vec<f64>> {
    let mut g = vec![vec![0.0; 20]; 17];
    for e in examples {
        for sign in [-1.0, 1.0] {
            let mut x = head.layers[0]
                .forward(&[sign * e.lateral_m, e.forward_mps])
                .unwrap();
            x.push(1.0);
            x.extend([sign * e.action[0], e.action[1], e.action[2]]);
            for i in 0..17 {
                for j in 0..20 {
                    g[i][j] += x[i] * x[j];
                }
            }
        }
    }
    for (i, row) in g
        .iter_mut()
        .take(if penalize_bias { 17 } else { 16 })
        .enumerate()
    {
        row[i] += 2.0 * examples.len() as f64 * 0.001;
    }
    for i in 0..17 {
        let pivot = (i..17)
            .max_by(|&a, &b| g[a][i].abs().total_cmp(&g[b][i].abs()))
            .unwrap();
        g.swap(i, pivot);
        let diagonal = g[i][i];
        assert!(diagonal.abs() > 1e-10);
        for v in &mut g[i] {
            *v /= diagonal;
        }
        let reference = g[i].clone();
        for (j, row) in g.iter_mut().enumerate() {
            if j == i {
                continue;
            }
            let k = row[i];
            for (a, b) in row.iter_mut().zip(&reference) {
                *a -= k * b;
            }
        }
    }
    g
}

#[cfg(feature = "offline-orbit")]
#[test]
fn native_frozen_fit_matches_both_views_and_independent_backup_at_seven_prefixes() {
    use frob_learn::policy::orbit::BlockPolicy;
    use frob_weights::steering::orbit::{Fit, FrozenSteering, PREFIXES};
    let frozen = FrozenSteering::new(11, [label(-0.222, 1.08), label(0.222, 1.08)]).unwrap();
    let hidden = SteeringFit::new(11)
        .policy(Arm::Tied, Some(CONTEXT))
        .1
        .layers[0]
        .clone();
    let mut raw = SteeringFit::new(11);
    let mut streams = [Fit::Schur, Fit::Literal, Fit::Analytic, Fit::Ordinary]
        .map(|arm| frozen.stream(arm).unwrap());
    let mut examples = Vec::new();
    let mut tested = 0;
    for c in 0..64 {
        let rows = if c == 0 {
            clip()
        } else {
            std::array::from_fn(|j| {
                let i = c * CLIP_LENGTH + j;
                label(
                    (i as f64 * 0.071).sin() * 1.2,
                    0.85 + 0.35 * (i as f64 * 0.57).cos(),
                )
            })
        };
        let ticks = std::array::from_fn(|j| source_tick(examples.len() + j, rows[j]));
        examples.extend(rows);
        raw.train(Some(CONTEXT), &rows).unwrap();
        for (i, stream) in streams.iter_mut().enumerate() {
            let cost = stream.train(&ticks).unwrap();
            assert_eq!(cost.main.feature_calls, if i == 1 { 24 } else { 12 });
            assert_eq!((cost.backup_forwards, cost.backup_backwards), (144, 144));
        }
        if !PREFIXES.contains(&examples.len()) {
            continue;
        }
        tested += 1;
        let models = streams
            .each_ref()
            .map(|s| s.snapshot(BlockPolicy::Checked).unwrap());
        let block = &models[0];
        assert_eq!(block.steps, examples.len());
        assert_eq!(block.seed, 11);
        assert_eq!(block.readout.factor_dims, [9, 8]);
        assert!(block.readout.dense_fallback.is_none());
        let [primary, backup] = block.archives().unwrap();
        let encoded = primary.encode_canonical().unwrap();
        let decoded = SafeTensorsArchive::decode_and_verify(&encoded).unwrap();
        assert_eq!(decoded.compute_weight_id(), primary.compute_weight_id());
        assert_eq!(
            decoded
                .tensors
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            [
                "hidden.bias",
                "hidden.weight",
                "output.bias",
                "output.weight"
            ]
        );
        assert_eq!(
            decoded.tensors["output.weight"].to_f64_vec().unwrap(),
            block.primary().layers[1].weight.data
        );
        assert_eq!(
            decoded.tensors["output.bias"].to_f64_vec().unwrap(),
            block.primary().layers[1].bias
        );
        let mut wrong = decoded;
        let a = wrong.tensors["output.weight"].clone();
        let b = wrong.tensors["hidden.weight"].clone();
        wrong.tensors.insert("hidden.weight".into(), a);
        wrong.tensors.insert("output.weight".into(), b);
        assert_ne!(wrong.compute_weight_id(), primary.compute_weight_id());
        assert_eq!(
            backup.compute_weight_id(),
            raw.checkpoint(Arm::Raw).unwrap().compute_weight_id()
        );
        for model in &models {
            assert_eq!(model.primary().layers[0], hidden);
            assert_eq!(model.backup(), raw.policy(Arm::Raw, None).1);
        }
        let expected = two_view(block.primary(), &examples, false);
        let penalized = two_view(block.primary(), &examples, true);
        assert!((penalized[16][18] - expected[16][18]).abs() > 1e-6);
        for x in [
            [-1.25, 1.13],
            [1.25, 1.13],
            [0.0, 0.0],
            [-0.45, 0.6],
            [0.45, 0.6],
        ] {
            let mut h = hidden.forward(&x).unwrap();
            h.push(1.0);
            for model in &models[..3] {
                let got = model.primary().forward(&x).unwrap();
                for (j, a) in got.iter().enumerate() {
                    let reference = h
                        .iter()
                        .zip(&expected)
                        .map(|(&v, row)| v * row[17 + j])
                        .sum::<f64>();
                    assert!(
                        (a - reference).abs() <= 1e-10,
                        "n={} output={j} got={a} want={reference}",
                        examples.len()
                    );
                }
            }
        }
    }
    assert_eq!(tested, 7);
    assert!(
        examples
            .iter()
            .any(|r| r.action[2] > 0.0 && r.action[0].abs() == 0.52)
    );
}

#[cfg(feature = "offline-orbit")]
#[test]
fn every_source_tick_is_checked_before_publishing_either_update() {
    use frob_learn::policy::orbit::BlockPolicy;
    use frob_weights::steering::orbit::{Fit, FrozenSteering, SourceTick};
    let a = label(0.222, 1.08);
    assert!(FrozenSteering::new(11, [a, a]).is_err());
    let fit = FrozenSteering::new(11, [label(-0.222, 1.08), a]).unwrap();
    let mut live = fit.stream(Fit::Schur).unwrap();
    let mut control = fit.stream(Fit::Schur).unwrap();
    let initial = std::array::from_fn(|i| source_tick(i, clip()[i]));
    let next = std::array::from_fn(|i| source_tick(i + 12, label(1.0 - i as f64 / 7.0, 0.92)));
    live.train(&initial).unwrap();
    assert!(live.train(&initial).is_err());
    let invalid: [fn(&mut SourceTick); 12] = [
        |t| t.tick += 1,
        |t| t.sensor_y_m = 0.01,
        |t| t.goal_y_m = 0.1,
        |t| t.payload_y_m = f64::NAN,
        |t| t.dry = false,
        |t| t.bumper_peak_n = 0.1,
        |t| t.friction_split = 1e-9,
        |t| t.signs[2] = 1,
        |t| t.wheelbase_m += 0.1,
        |t| t.example.action[1] = f64::NAN,
        |t| t.example.action[0] *= -1.0,
        |t| t.example.action = [0.0; 3],
    ];
    for mutate in invalid {
        let mut bad = next;
        mutate(&mut bad[11]);
        assert!(live.train(&bad).is_err());
        assert_eq!(live.originals(), 12);
    }
    live.train(&next).unwrap();
    control.train(&initial).unwrap();
    control.train(&next).unwrap();
    let ids = |s: &frob_weights::steering::orbit::Stream<'_>| {
        s.snapshot(BlockPolicy::Checked)
            .unwrap()
            .archives()
            .unwrap()
            .map(|a| a.compute_weight_id())
    };
    assert_eq!(ids(&live), ids(&control));
}
