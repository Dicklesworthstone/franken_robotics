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
