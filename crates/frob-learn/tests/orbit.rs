#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::time::Instant;

use frob_learn::LinearPolicy;
use frob_learn::policy::orbit::{
    BlockPolicy, Channel, Channels, Context, DenseReason, Features, FiniteGroup, FitError,
    GroupAction, Intercept, Method, Sample, SignedPermOp, SourceOrbit, VerifiedReadout,
};

const LAMBDA: f64 = 0.003;
const SEED: u64 = 0x6a11_e933;

fn draw(seed: &mut u64) -> f64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    (*seed >> 11) as f64 / (1u64 << 52) as f64 - 1.0
}

fn names(group: FiniteGroup) -> Vec<String> {
    match group {
        FiniteGroup::C2 => vec!["e".into(), "mirror".into()],
        FiniteGroup::D2 => ["e", "lr", "fb", "diag"].map(str::to_string).to_vec(),
        FiniteGroup::Dn(n) => (0..n * 2)
            .map(|g| match g {
                0 => "e".into(),
                j if j < n => format!("r{j}"),
                j => format!("r{}s", j - n),
            })
            .collect(),
    }
}

fn channels(action: GroupAction, kind: &str) -> Channels {
    Channels {
        layout: (0..action.dim)
            .map(|i| Channel {
                name: format!("{kind}-{i}"),
                unit: "1".into(),
                scale: 1.0,
            })
            .collect(),
        elements: names(action.group),
        action,
    }
}

fn ring(width: usize) -> GroupAction {
    let mut ops = Vec::new();
    for g in 0..12 {
        let mut perm = Vec::new();
        let mut sign = Vec::new();
        for site in 0..6 {
            for j in 0..width {
                let dst = if g < 6 {
                    (site + g) % 6
                } else {
                    (6 + g - site) % 6
                };
                perm.push(dst * width + j);
                sign.push(if j == 1 && g >= 6 { -1 } else { 1 });
            }
        }
        ops.push(SignedPermOp::new(perm, sign).unwrap());
    }
    GroupAction::new(FiniteGroup::Dn(6), width * 6, ops).unwrap()
}

fn fixture(group: FiniteGroup) -> Context {
    let action = |width| match group {
        FiniteGroup::C2 => GroupAction::bilateral_c2(width).unwrap(),
        FiniteGroup::D2 => GroupAction::quadruped_d2(width).unwrap(),
        FiniteGroup::Dn(6) => ring(width),
        _ => panic!("unknown fixture"),
    };
    let observations = channels(action(2), "input");
    Context {
        source: "source-calibration-1".into(),
        features: observations.clone(),
        observations,
        targets: channels(action(1), "output"),
        map: Features::Identity,
    }
}

fn informative(c: &Context, seed: &mut u64) -> Sample {
    let input: Vec<_> = (0..c.observations.action.dim).map(|_| draw(seed)).collect();
    let target = (0..c.targets.action.dim)
        .map(|i| {
            let second = match c.observations.action.group {
                // The difference of neighboring axial channels is reflection-even.
                FiniteGroup::Dn(6) => {
                    0.25 * (input[2 * ((i + 1) % 6) + 1] - input[2 * ((i + 5) % 6) + 1])
                }
                _ => 0.4 * input[2 * i + 1],
            };
            1.1 * input[2 * i] + second + 0.23
        })
        .collect();
    Sample { input, target }
}

fn act(op: &SignedPermOp, x: &[f64]) -> Vec<f64> {
    op.to_matrix().matvec(x).unwrap()
}

fn orbit(c: &Context, row: &Sample) -> SourceOrbit {
    let views = c
        .observations
        .elements
        .iter()
        .enumerate()
        .map(|(g, name)| {
            (
                name.clone(),
                Sample {
                    input: act(&c.observations.action.ops[g], &row.input),
                    target: act(&c.targets.action.ops[g], &row.target),
                },
            )
        })
        .collect();
    SourceOrbit {
        context: c.source.clone(),
        views,
    }
}

// Independent Householder QR on actual augmented rows, with explicit
// sqrt(N lambda) identity observations. No Gram matrix or normal equations.
fn literal(
    verified: &VerifiedReadout,
    samples: &[Sample],
    copies: usize,
    penalty: f64,
    intercept: Intercept,
) -> LinearPolicy {
    let c = verified.context();
    let d = c.features.action.dim;
    let n = d + usize::from(intercept != Intercept::None);
    let t = c.targets.action.dim;
    let mut rows = Vec::new();
    for sample in samples {
        for (_, view) in orbit(c, sample).views.into_iter().take(copies) {
            let mut x = verified.features(&view.input).unwrap();
            if n > d {
                x.push(1.0);
            }
            x.extend(view.target);
            rows.push(x);
        }
    }
    let ridge = (rows.len() as f64 * penalty).sqrt();
    for j in 0..if intercept == Intercept::Free { d } else { n } {
        let mut row = vec![0.0; n + t];
        row[j] = ridge;
        rows.push(row);
    }
    for k in 0..n {
        let mut u: Vec<_> = rows[k..].iter().map(|row| row[k]).collect();
        let alpha = u.iter().copied().fold(0.0, f64::hypot).copysign(u[0]);
        u[0] += alpha;
        let norm2 = u.iter().map(|x| x * x).sum::<f64>();
        assert!(norm2 > 0.0);
        for j in k..n + t {
            let a = 2.0
                * u.iter()
                    .zip(&rows[k..])
                    .map(|(x, row)| x * row[j])
                    .sum::<f64>()
                / norm2;
            for (x, row) in u.iter().zip(&mut rows[k..]) {
                row[j] -= a * x;
            }
        }
    }
    let mut weights = Vec::new();
    let mut bias = Vec::new();
    for j in n..n + t {
        let mut x = vec![0.0; n];
        for k in (0..n).rev() {
            let r = rows[k][k + 1..n]
                .iter()
                .zip(&x[k + 1..])
                .map(|(a, b)| a * b)
                .sum::<f64>();
            x[k] = (rows[k][j] - r) / rows[k][k];
        }
        weights.extend_from_slice(&x[..d]);
        bias.push(if n > d { x[d] } else { 0.0 });
    }
    LinearPolicy::new(d, t, weights, bias).unwrap()
}

fn error(x: &[f64], y: &[f64]) -> f64 {
    assert_eq!(x.len(), y.len());
    let mut maximum = 0.0_f64;
    for (a, b) in x.iter().zip(y) {
        assert!(a.is_finite() && b.is_finite());
        maximum = maximum.max((a - b).abs());
    }
    maximum
}

fn cpu_ns() -> Option<u64> {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[test]
fn withheld_orbits_match_qr_and_analytic_averages_at_every_prefix() {
    for group in [FiniteGroup::C2, FiniteGroup::D2, FiniteGroup::Dn(6)] {
        let start = Instant::now();
        let cpu = cpu_ns();
        let mut seed = SEED;
        let c = fixture(group);
        let order = group.order().unwrap();
        let validation = orbit(&c, &informative(&c, &mut seed));
        let verified =
            VerifiedReadout::new(c.clone(), LAMBDA, Intercept::Free, &[validation]).unwrap();
        assert_eq!(verified.verification_cost().0, order);
        let train: Vec<_> = (0..40).map(|_| informative(&c, &mut seed)).collect();
        let withheld: Vec<_> = (0..16)
            .map(|_| orbit(&c, &informative(&c, &mut seed)))
            .collect();
        let mut online = verified.stream().unwrap();
        assert_eq!(
            online
                .snapshot(Method::Schur, BlockPolicy::Checked)
                .unwrap_err(),
            FitError::Empty
        );
        let mut maximum = 0.0_f64;
        for end in [1, 8, 24, 40] {
            let begin = online.count();
            let cost = online.update(&c, begin, &train[begin..end]).unwrap();
            assert_eq!(cost.feature_calls, end - begin);
            let block = online
                .snapshot(Method::Schur, BlockPolicy::Checked)
                .unwrap();
            let analytic = online
                .snapshot(Method::Analytic, BlockPolicy::Checked)
                .unwrap();
            let raw = online
                .snapshot(Method::Ordinary, BlockPolicy::Checked)
                .unwrap();
            assert_eq!(
                (block.originals, block.virtual_examples, block.feature_calls),
                (end, end * (order - 1), end)
            );
            assert_eq!(raw.virtual_examples, 0);
            assert!(block.defect <= 1e-10 && analytic.defect <= 1e-10);
            assert_eq!(block.dense_fallback, None);
            assert_eq!(
                block.isotypic_ranks.iter().sum::<usize>(),
                c.features.action.dim + 1
            );
            if group == FiniteGroup::Dn(6) {
                assert_eq!(block.isotypic_ranks, [2, 1, 1, 1, 4, 4]);
                assert_eq!(block.factor_dims, [2, 1, 1, 1, 2, 2]);
            }
            let qr = literal(&verified, &train[..end], order, LAMBDA, Intercept::Free);
            let ordinary = literal(&verified, &train[..end], 1, LAMBDA, Intercept::Free);
            let mut loss = 0.0;
            let mut baseline = 0.0;
            let means: Vec<_> = (0..c.targets.action.dim)
                .map(|j| train[..end].iter().map(|r| r.target[j]).sum::<f64>() / end as f64)
                .collect();
            for orbit in &withheld {
                let first = block.policy.forward(&orbit.views[0].1.input).unwrap();
                for (g, (_, row)) in orbit.views.iter().enumerate() {
                    let x = &row.input;
                    let got = block.policy.forward(x).unwrap();
                    maximum = maximum
                        .max(error(&got, &qr.forward(x).unwrap()))
                        .max(error(&got, &analytic.policy.forward(x).unwrap()))
                        .max(error(&got, &act(&c.targets.action.ops[g], &first)))
                        .max(error(
                            &raw.policy.forward(x).unwrap(),
                            &ordinary.forward(x).unwrap(),
                        ));
                    for ((a, b), target) in got.iter().zip(&means).zip(&row.target) {
                        loss += (a - target).powi(2);
                        baseline += (b - target).powi(2);
                    }
                }
            }
            assert!(
                maximum <= 1e-10,
                "{group:?}, n={end}, max error={maximum:e}"
            );
            if end == 40 {
                assert!(loss < baseline * 0.01);
                let mut one = verified.stream().unwrap();
                one.update(&c, 0, &train).unwrap();
                assert_eq!(
                    one.snapshot(Method::Schur, BlockPolicy::Checked)
                        .unwrap()
                        .policy,
                    block.policy
                );
                let reference = one
                    .snapshot(Method::Schur, BlockPolicy::ReferenceOnly)
                    .unwrap();
                assert_eq!(reference.dense_fallback, Some(DenseReason::ReferenceOnly));
                assert_eq!(reference.policy, analytic.policy);
                let cpu = cpu.zip(cpu_ns()).and_then(|(a, b)| b.checked_sub(a));
                writeln!(io::stdout().lock(),"readout seed={SEED} group={group:?} train_orbits={end} held_out_orbits={} originals={} virtual={} feature_calls={} validation_calls={} ranks={:?} factors={:?} max_error={maximum:e} defect={:e} loss={loss} constant_loss={baseline} inclusive_cpu_ns={cpu:?} wall_ns={}",
                    withheld.len(),block.originals,block.virtual_examples,block.feature_calls,
                    verified.verification_cost().0,block.isotypic_ranks,block.factor_dims,block.defect,
                    start.elapsed().as_nanos()).unwrap();
            }
        }
    }
}

#[test]
fn nonfaithful_actions_fixed_points_and_missing_output_types_use_only_permitted_bias() {
    let op = |signs: Vec<i8>| SignedPermOp::new((0..signs.len()).collect(), signs).unwrap();
    let rep = |signs: Vec<i8>| {
        GroupAction::new(
            FiniteGroup::C2,
            signs.len(),
            vec![SignedPermOp::identity(signs.len()), op(signs)],
        )
        .unwrap()
    };
    let mut c = fixture(FiniteGroup::C2);
    c.observations = channels(rep(vec![1, 1]), "state");
    c.features = c.observations.clone();
    c.targets = channels(rep(vec![-1, 1]), "torque");
    for channel in &mut c.targets.layout {
        channel.unit = "N m".into();
    }
    let validation = orbit(
        &c,
        &Sample {
            input: vec![7.0, 2.0],
            target: vec![0.06, 0.3],
        },
    );
    let samples: Vec<_> = (1..=8)
        .map(|k| Sample {
            input: vec![k as f64, k as f64],
            target: vec![2.0, 3.0],
        })
        .collect();
    for mode in [Intercept::Free, Intercept::None, Intercept::Penalized] {
        let spec = VerifiedReadout::new(c.clone(), LAMBDA, mode, std::slice::from_ref(&validation))
            .unwrap();
        let mut stream = spec.stream().unwrap();
        stream.update(&c, 0, &samples).unwrap();
        let head = stream
            .snapshot(Method::Schur, BlockPolicy::Checked)
            .unwrap()
            .policy;
        let expected = literal(&spec, &samples, 2, LAMBDA, mode);
        assert!(error(&head.weights, &expected.weights) < 1e-10);
        assert!(error(&head.bias, &expected.bias) < 1e-10);
        let cmd = head.propose_torques(&[1.0, 1.0], 42).unwrap().into_inner();
        assert_eq!(cmd.tick, 42);
        assert_eq!(cmd.torques_nm[0], 0.0);
        assert!((cmd.torques_nm[1] - expected.forward(&[1.0, 1.0]).unwrap()[1]).abs() < 1e-10);
        if mode == Intercept::Free {
            assert!((head.bias[1] - 3.0).abs() < 1e-10);
        }
        if mode == Intercept::None {
            assert_eq!(head.bias, [0.0, 0.0]);
        }
    }
}

#[test]
fn stale_context_overflow_and_validation_leakage_leave_prefix_unchanged() {
    let c = fixture(FiniteGroup::C2);
    let mut seed = SEED;
    let validation = orbit(&c, &informative(&c, &mut seed));
    let spec = VerifiedReadout::new(
        c.clone(),
        0.1,
        Intercept::Free,
        std::slice::from_ref(&validation),
    )
    .unwrap();
    let mut stream = spec.stream().unwrap();
    let first = informative(&c, &mut seed);
    let second = informative(&c, &mut seed);
    stream.update(&c, 0, std::slice::from_ref(&first)).unwrap();
    let before = stream
        .snapshot(Method::Schur, BlockPolicy::Checked)
        .unwrap();
    let mut broken = c.clone();
    broken.source.push_str("-moved");
    assert_eq!(
        stream
            .update(&broken, 1, std::slice::from_ref(&second))
            .unwrap_err(),
        FitError::Context
    );
    broken = c.clone();
    broken.targets.layout.swap(0, 1);
    assert_eq!(
        stream
            .update(&broken, 1, std::slice::from_ref(&second))
            .unwrap_err(),
        FitError::Context
    );
    broken = c.clone();
    broken.observations.action.ops[1].signs.fill(-1);
    assert_eq!(
        stream
            .update(&broken, 1, std::slice::from_ref(&second))
            .unwrap_err(),
        FitError::Context
    );
    assert_eq!(
        stream
            .update(&c, 0, std::slice::from_ref(&second))
            .unwrap_err(),
        FitError::Split
    );
    assert_eq!(
        stream
            .update(&c, 1, &[validation.views[1].1.clone()])
            .unwrap_err(),
        FitError::Split
    );
    for bad in [f64::NAN, f64::MAX, f64::INFINITY] {
        let mut corrupt = second.clone();
        corrupt.input[1] = bad;
        assert!(stream.update(&c, 1, &[second.clone(), corrupt]).is_err());
    }
    let mut bad = second.clone();
    bad.input.fill(2.0);
    bad.target[1] = f64::MAX;
    assert!(stream.update(&c, 1, &[second.clone(), bad]).is_err());
    assert_eq!(stream.count(), 1);
    assert_eq!(
        stream
            .snapshot(Method::Schur, BlockPolicy::Checked)
            .unwrap()
            .policy,
        before.policy
    );
    stream.update(&c, 1, std::slice::from_ref(&second)).unwrap();
    let mut control = spec.stream().unwrap();
    control.update(&c, 0, &[first, second]).unwrap();
    assert_eq!(
        stream
            .snapshot(Method::Schur, BlockPolicy::Checked)
            .unwrap()
            .policy,
        control
            .snapshot(Method::Schur, BlockPolicy::Checked)
            .unwrap()
            .policy
    );
}

#[test]
fn ambiguous_signs_wrong_generator_and_false_hidden_symmetry_cannot_enter() {
    let mut seed = SEED;
    let c = fixture(FiniteGroup::Dn(6));
    let validation = orbit(&c, &informative(&c, &mut seed));
    let validate = |ctx: Context, orbit: SourceOrbit| {
        VerifiedReadout::new(ctx, LAMBDA, Intercept::Free, &[orbit])
    };
    let mut stale = c.clone();
    stale.targets.elements.swap(1, 5);
    assert_eq!(
        validate(stale, validation.clone()).unwrap_err(),
        FitError::Layout
    );
    let mut inverse = c.clone();
    // Send r to r^-1 and s to s. This is even a valid group action,
    // yet each physical target was recorded under the *original* r.
    for j in [0, 6] {
        inverse.targets.action.ops.swap(1 + j, 5 + j);
        inverse.targets.action.ops.swap(2 + j, 4 + j);
    }
    inverse.targets.action.validate().unwrap();
    assert_eq!(
        validate(inverse, validation.clone()).unwrap_err(),
        FitError::Validation
    );
    let mut sign = validation.clone();
    sign.views[4].1.target[0] *= -1.0;
    assert_eq!(validate(c.clone(), sign).unwrap_err(), FitError::Validation);
    let mut scale = c.clone();
    scale.features.layout[0].scale = 0.001;
    assert_eq!(
        validate(scale, validation.clone()).unwrap_err(),
        FitError::Layout
    );
    let mut doubled = c.clone();
    doubled.targets.layout[0].name = doubled.targets.layout[1].name.clone();
    assert!(validate(doubled, validation.clone()).is_err());
    let zero = orbit(
        &c,
        &Sample {
            input: vec![0.0; 12],
            target: vec![0.0; 6],
        },
    );
    assert_eq!(validate(c.clone(), zero).unwrap_err(), FitError::Validation);
    let mut c = fixture(FiniteGroup::C2);
    let one = Sample {
        input: vec![1., 2., 3., 4.],
        target: vec![0.7, 0.2],
    };
    let calibration = orbit(&c, &one);
    let mut hidden = LinearPolicy::new(4, 4, vec![0.0; 16], vec![0.0; 4]).unwrap();
    // Dot product vanishes on both [1,2,3,4] and [3,4,1,2].
    // Finite tests alone would accept the first feature.
    hidden.weights[..4].copy_from_slice(&[1., -1., -1., 1.]);
    for (_, view) in &calibration.views {
        assert_eq!(hidden.forward(&view.input).unwrap(), [0.; 4]);
    }
    c.map = Features::FrozenTanh(hidden);
    assert_eq!(
        validate(c.clone(), calibration.clone()).unwrap_err(),
        FitError::Witness
    );
    let mut id = vec![0.0; 16];
    for i in 0..4 {
        id[i * 5] = 1.0;
    }
    c.map = Features::FrozenTanh(LinearPolicy::new(4, 4, id, vec![0.1; 4]).unwrap());
    let spec = validate(c.clone(), calibration).unwrap();
    let mut stream = spec.stream().unwrap();
    let rows: Vec<_> = (0..10).map(|_| informative(&c, &mut seed)).collect();
    stream.update(&c, 0, &rows).unwrap();
    let matched = stream
        .snapshot(Method::Schur, BlockPolicy::Checked)
        .unwrap();
    let refit = |penalty| literal(&spec, &rows, 2, penalty, Intercept::Free);
    assert!(error(&matched.policy.weights, &refit(LAMBDA).weights) < 1e-10);
    for wrong in [LAMBDA / rows.len() as f64, LAMBDA * 2.0] {
        assert!(error(&matched.policy.weights, &refit(wrong).weights) > 1e-5);
    }
    let mut transposed = vec![0.0; 8];
    for i in 0..2 {
        for j in 0..4 {
            transposed[j * 2 + i] = matched.policy.weights[i * 4 + j];
        }
    }
    assert!(error(&matched.policy.weights, &transposed) > 1e-4);
    let mut malformed = matched.policy.clone();
    malformed.bias.clear();
    assert!(malformed.forward(&[0.0; 4]).is_err());
}

#[test]
fn calibration_must_be_separating_and_held_out_even_with_sensor_roundoff() {
    let c = fixture(FiniteGroup::C2);
    let mut sample = Sample {
        input: vec![1.0, 2.0, 3.0, 4.0],
        target: vec![0.25, -0.25 + 1e-14],
    };
    let validate =
        |ridge, rows: &[SourceOrbit]| VerifiedReadout::new(c.clone(), ridge, Intercept::Free, rows);
    assert_eq!(
        validate(LAMBDA, &[orbit(&c, &sample)]).unwrap_err(),
        FitError::Validation
    );
    sample.target[1] = 0.5;
    let mut validation = orbit(&c, &sample);
    let exact = validation.views[1].1.clone();
    validation.views[1].1.input[0] += 1e-14;
    for bad in [0.0, -0.1, f64::INFINITY, f64::NAN] {
        assert_eq!(
            validate(bad, std::slice::from_ref(&validation)).unwrap_err(),
            FitError::Penalty
        );
    }
    let spec = validate(LAMBDA, std::slice::from_ref(&validation)).unwrap();
    let mut stream = spec.stream().unwrap();
    assert_eq!(stream.update(&c, 0, &[]).unwrap_err(), FitError::Empty);
    let measured = validation.views[1].1.clone();
    let inverse = orbit(&c, &measured).views[1].1.clone();
    assert_ne!(inverse.input, sample.input);
    for row in [exact, measured, inverse] {
        assert_eq!(stream.update(&c, 0, &[row]).unwrap_err(), FitError::Split);
    }
    assert_eq!(stream.count(), 0);
    validation.views.pop();
    assert_eq!(
        validate(LAMBDA, &[validation]).unwrap_err(),
        FitError::Validation
    );
}
