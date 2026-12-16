//! Synthetic KA-132..141 host observations for the C-25..27 constructions.
use super::{Ctx, DetClass, Measured, Outcome, SplitMix64, exact, r, ri};
use frob_conformance::compendium::d8::{self, D8Error};
use frob_core::testkit::CmpOp;

fn checked(run: impl FnOnce() -> Result<Outcome, D8Error>) -> Outcome {
    run().unwrap_or_else(|e| Outcome::fail(format!("D8 oracle: {e:?}")))
}

fn bounded(name: &str, value: f64, limit: f64) -> Outcome {
    if !value.is_finite() || !(0.0..=limit).contains(&value) {
        return Outcome::fail(format!("{name}: {value} outside [0, {limit}]"));
    }
    Outcome::Pass {
        measured: Some(Measured::bounded(
            name,
            format!("{value:e}"),
            "ratio",
            CmpOp::Le,
            format!("{limit:e}"),
            true,
        )),
        determinism: Some(DetClass::D3Tolerance),
        synthetic: true,
    }
}

fn moments(n: u32, mut draw: impl FnMut() -> f64) -> (f64, f64) {
    let (mut mean, mut m2) = (0., 0.);
    for i in 1..=n {
        let x = draw();
        let delta = x - mean;
        mean += delta / f64::from(i);
        m2 += delta * (x - mean);
    }
    (mean, m2 / f64::from(n - 1))
}

pub(super) fn variance(ctx: &mut Ctx) -> Outcome {
    checked(|| {
        let predicted = d8::control_variate_variance_exact(&ri(1), 64, 6400, &r(9, 10))?;
        if predicted != r(1981, 640_000)
            || d8::control_variate_saving_cap_exact(&r(7, 10))? != r(100, 51)
            || format!("{:.3},{:.3}", 0.8_f64.sqrt(), 0.9_f64.sqrt()) != "0.894,0.949"
        {
            return Ok(Outcome::fail(
                "control-variate variance or saving cap changed",
            ));
        }
        // Gaussian sample means have the same joint law as the full set
        // of draws. The first 64 cheap episodes are paired, the rest independent.
        let simulate = |beta: f64| {
            let mut rng = SplitMix64::new(ctx.seed);
            moments(20_000, || {
                let paired = rng.next_standard_normal() / 8.;
                let hi = 0.9 * paired + 0.19_f64.sqrt() * rng.next_standard_normal() / 8.;
                let lo = 2. * paired;
                let all = (64. * lo + 2. * 6336_f64.sqrt() * rng.next_standard_normal()) / 6400.;
                hi - beta * (lo - all)
            })
            .1
        };
        let observed = simulate(0.9 / 2.);
        let unit = simulate(1.);
        if !unit.is_finite() || unit <= 1.03 * predicted.to_f64() {
            return Ok(Outcome::fail(format!("unit beta survived: {unit}")));
        }
        Ok(bounded(
            "variance relative error over 20000 draws",
            (observed / predicted.to_f64() - 1.).abs(),
            0.03,
        ))
    })
}

pub(super) fn unbiased(_: &mut Ctx) -> Outcome {
    checked(|| {
        let mut count = 0;
        for m in [ri(0), r(1, 4), r(1, 2), ri(1), ri(7)] {
            for theta in [r(1, 10), r(1, 2), r(9, 10)] {
                for p in [r(1, 10), r(1, 2), ri(1)] {
                    let (mean, _) = d8::doubly_robust_enumeration_exact(&theta, &m, &p)?;
                    if mean != theta {
                        return Ok(Outcome::fail(format!("m={m} p={p}: {mean} != {theta}")));
                    }
                    count += 1;
                }
            }
        }
        // If the audit bit instead observes only Y != m, with theta=1/2,
        // the stated propensity no longer cancels the sampling probability.
        let biased = (d8::doubly_robust_value_exact(&ri(0), true, &ri(1), &r(1, 10))?
            + d8::doubly_robust_value_exact(&ri(0), false, &ri(0), &r(1, 10))?)
            / ri(2);
        Ok(exact(
            "unbiased cells and outcome-selected mean",
            format!("{count},{biased}"),
            "45,5",
        ))
    })
}

pub(super) fn correction(_: &mut Ctx) -> Outcome {
    checked(|| {
        let p = r(1, 10);
        let perfect = d8::doubly_robust_added_variance_exact(&ri(0), &p)?;
        let added = d8::doubly_robust_added_variance_exact(&r(1, 2), &p)?;
        let (_, total) = d8::doubly_robust_enumeration_exact(&r(1, 2), &r(1, 2), &p)?;
        let inverted = p.clone() / (ri(1) - p) * r(1, 4);
        if total - r(1, 4) != added || inverted == added {
            return Ok(Outcome::fail(
                "enumerated excess variance or inverse odds control failed",
            ));
        }
        Ok(exact(
            "perfect, half residual and inverted odds",
            format!("{perfect},{added},{inverted}"),
            "0,9/4,1/36",
        ))
    })
}

pub(super) fn stopping(ctx: &mut Ctx) -> Outcome {
    checked(|| {
        let threshold = d8::ville_threshold_exact(&r(1, 20))?.to_f64();
        // Predictable 1/2 audit, cheap and expensive signs in {-1,+1}.
        // Hence Z is in [-3,3] and this bet stays nonnegative under the null.
        let crosses = |next: &mut dyn FnMut() -> f64| {
            let mut e = 1.;
            (0..128).any(|_| {
                e *= 1. + next() / 6.;
                e >= threshold
            })
        };
        let mut rng = SplitMix64::new(ctx.seed);
        let errors = (0..10_000)
            .filter(|_| {
                crosses(&mut || {
                    let cheap = rng.next_rademacher();
                    let audit = rng.next_u64() & 1 != 0;
                    let high = rng.next_rademacher();
                    if audit {
                        cheap + 2. * (high - cheap)
                    } else {
                        cheap
                    }
                })
            })
            .count();
        let full = |high| d8::doubly_robust_value_exact(&ri(1), true, &ri(high), &ri(1));
        let good = full(1)?.to_f64();
        let reversed = full(-1)?.to_f64();
        if threshold != 20. || !crosses(&mut || good) || crosses(&mut || reversed) {
            return Ok(Outcome::fail(
                "full audit failed to distinguish the reversed stratum",
            ));
        }
        Ok(bounded(
            "null crossing rate in 10000 studies",
            errors as f64 / 10_000.,
            0.05,
        ))
    })
}

pub(super) fn conformal(_: &mut Ctx) -> Outcome {
    checked(|| {
        let alpha = r(1, 20);
        for n in 0..19 {
            if !matches!(
                d8::conformal_quantile_index_exact(n, &alpha),
                Err(D8Error::InsufficientCalibrationSamples { .. })
            ) {
                return Ok(Outcome::fail(format!(
                    "insufficient n={n} did not refuse calibration"
                )));
            }
        }
        let index = d8::conformal_quantile_index_exact(39, &alpha)?;
        let boundary = d8::conformal_quantile_index_exact(19, &alpha)?;
        // Promotion selects the highest cheap scores, where the residuals
        // are smallest. Count coverage on the full, unselected support.
        let residuals: Vec<_> = (1..=39).map(ri).collect();
        let radius = d8::conformal_qhat_exact(&residuals, &alpha)?;
        let selected = d8::conformal_qhat_exact(&residuals[..19], &alpha)?;
        let covered = residuals.iter().filter(|x| **x <= selected).count();
        Ok(exact(
            "ranks, full radius and promoted-only coverage count",
            format!("{index},{boundary},{radius},{covered}"),
            "38,19,38,19",
        ))
    })
}

pub(super) fn ladder(_: &mut Ctx) -> Outcome {
    checked(|| {
        let calibration = vec![ri(1); 39];
        let radius = d8::conformal_qhat_exact(&calibration, &r(1, 20))?;
        let cheap = [ri(12), ri(11), ri(6)];
        let expensive = [ri(2), ri(11), ri(6)];
        let promoted = d8::conformal_survivors_exact(&cheap, 1, &radius)?;
        let rescored: Vec<_> = promoted.iter().map(|&i| expensive[i].clone()).collect();
        let kept = d8::conformal_survivors_exact(&rescored, 1, &radius)?;
        let finalists: Vec<_> = kept.iter().map(|&i| promoted[i]).collect();
        // One-sided rank alarm: all 19 new residuals strictly exceed
        // every calibration residual (null probability <= 1/C(58,19)).
        let alarm = |batch: &[_]| {
            batch.len() == 19 && batch.iter().all(|v| calibration.iter().all(|x| x < v))
        };
        let stable = alarm(&calibration[..19]);
        let shifted = alarm(&vec![ri(2); 19]);
        Ok(exact(
            "promoted, finalists, stable and shifted alarms",
            format!("{promoted:?},{finalists:?},{stable},{shifted}"),
            "[0, 1],[1],false,true",
        ))
    })
}

pub(super) fn zero_failures(_: &mut Ctx) -> Outcome {
    checked(|| {
        let mut counts = Vec::new();
        for (den, tail) in [(10_000, 20), (100_000, 20), (1_000_000, 20), (10_000, 2200)] {
            counts.push(d8::zero_failure_min_episodes_exact(
                &r(1, den),
                &r(1, tail),
            )?);
        }
        let seeds: Vec<u64> = (0..29_958).collect();
        let upper = |n: usize| d8::zero_failure_upper_bounds(&seeds[..n], 0.05);
        if !(upper(29_955)?.0 > 1e-4
            && upper(29_956)?.0 <= 1e-4
            && upper(29_957)?.1 > 1e-4
            && upper(29_958)?.1 <= 1e-4)
            || !matches!(
                d8::zero_failure_upper_bounds(&[0, 0], 0.05),
                Err(D8Error::DependentSeeds { .. })
            )
        {
            return Ok(Outcome::fail(
                "exact/log boundary or repeated-seed control failed",
            ));
        }
        Ok(exact(
            "minimum independent episodes",
            format!("{counts:?}"),
            "[29956, 299572, 2995731, 76959]",
        ))
    })
}

pub(super) fn mixture(_: &mut Ctx) -> Outcome {
    checked(|| {
        // Proposal assigns no mass to the only failing atom.
        let support = [(r(1, 100), ri(0), true), (r(99, 100), ri(1), false)];
        let beta = r(1, 10);
        let (mean, max_weight) = d8::importance_sampling_expectation_exact(&support, &beta)?;
        let factor = d8::defensive_mixture_bound_factor_exact(&beta)?;
        let bound = factor.to_f64() * 20_f64.ln() / 29_956.;
        if !(0.000999..=0.0010001).contains(&bound)
            || factor != max_weight
            || d8::importance_sampling_expectation_exact(&support, &ri(0)).is_ok()
        {
            return Ok(Outcome::fail(format!(
                "nominal share control failed: {bound}"
            )));
        }
        Ok(exact(
            "failure mass and multiplier of ln(20)/29956",
            format!("{mean},{max_weight}"),
            "1/100,10",
        ))
    })
}

// Absorbing walk: from a, reach b before 0 with up probability 0.4.
// Sampling the exact first-exit kernel needs no time horizon or tail cutoff.
fn hit(a: i32, b: i32) -> f64 {
    (1.5_f64.powi(a) - 1.) / (1.5_f64.powi(b) - 1.)
}

// Skip geometric runs of misses. This samples Binomial(n,p) without
// iterating over hundreds of millions of mostly unsuccessful episodes.
fn hits(rng: &mut SplitMix64, n: usize, p: f64) -> usize {
    let log_miss = (-p).ln_1p();
    let mut remaining = n;
    let mut count = 0;
    while remaining != 0 {
        let misses = (rng.next_open01().ln() / log_miss).floor() as usize;
        if misses >= remaining {
            break;
        }
        count += 1;
        remaining -= misses + 1;
    }
    count
}

pub(super) fn splitting(ctx: &mut Ctx) -> Outcome {
    checked(|| {
        let predicted = d8::splitting_cv_squared_exact(6, &r(1, 10), 10_000)?;
        if predicted != r(27, 5000) || format!("{:.4}", predicted.to_f64().sqrt()) != "0.0735" {
            return Ok(Outcome::fail(format!("splitting formula: {predicted}")));
        }
        // Five two-site checkpoints in the lower half, then first exit
        // to 20. Each walk that reaches a checkpoint is at that exact site.
        let levels = [1, 2, 4, 6, 8, 10, 20];
        let probabilities: Vec<_> = levels
            .windows(2)
            .map(|pair| hit(pair[0], pair[1]))
            .collect();
        let mut master = SplitMix64::new(ctx.seed);
        let (mean, var) = moments(2000, || {
            let mut rng = SplitMix64::new(master.next_u64());
            probabilities
                .iter()
                .map(|&p| hits(&mut rng, 10_000, p) as f64 / 10_000.)
                .product()
        });
        let cv2 = var / mean.powi(2);
        let ratio = cv2 / predicted.to_f64();
        // Changing the numerator from 1-p0 to p0 predicts 6/10000.
        if (mean / hit(1, 20) - 1.).abs() > 0.03 || cv2 <= 2. * 6. / 10_000. {
            return Ok(Outcome::fail(format!("splitting mean={mean}, CV²={cv2}")));
        }
        Ok(bounded(
            "CV² factor vs 0.0054 over 2000 runs",
            ratio.max(ratio.recip()),
            2.,
        ))
    })
}

pub(super) fn coverage(ctx: &mut Ctx) -> Outcome {
    checked(|| {
        let mut master = SplitMix64::new(ctx.seed);
        let stream = master.next_u64();
        d8::verify_splitting_child_streams(&[stream, master.next_u64()])?;
        if !matches!(
            d8::verify_splitting_child_streams(&[stream, stream]),
            Err(D8Error::DuplicateStreams { .. })
        ) {
            return Ok(Outcome::fail("cloned walk streams accepted"));
        }
        const CRUDE: usize = 30_000;
        const TILTED: usize = 128;
        let truth = hit(1, 20);
        let w = (2_f64 / 3.).powi(19);
        let exchanged = (1. - 2. / 3.) / (1. - (2_f64 / 3.).powi(20));
        if (w * exchanged - truth).abs() > 1e-16 || (truth - 0.0001504).abs() > 5e-8 {
            return Ok(Outcome::fail(
                "exchanged walk disagrees with first-exit probability",
            ));
        }

        // Invert the exact one-sided binomial test at the candidate truth:
        // the upper limit covers iff P_truth(K <= k) >= delta/2.
        let mut mass = (1. - truth).powi(CRUDE as i32);
        let mut cdf = mass;
        let mut cutoff = 0;
        while cdf < 0.025 && cutoff < CRUDE {
            mass *= (CRUDE - cutoff) as f64 / (cutoff + 1) as f64 * truth / (1. - truth);
            cdf += mass;
            cutoff += 1;
        }
        if cutoff != 1 {
            return Ok(Outcome::fail(format!(
                "binomial rejection boundary {cutoff}"
            )));
        }
        // Every exchanged failure has exactly 19 net upward steps.
        // The bounded score is w times the indicator; truncate at w.
        let penalty = (40_f64.ln() / (2. * TILTED as f64)).sqrt();
        let mut misses = 0;
        for _ in 0..10_000 {
            let crude = hits(&mut SplitMix64::new(master.next_u64()), CRUDE, truth);
            let tilted = hits(&mut SplitMix64::new(master.next_u64()), TILTED, exchanged);
            let lower = w * (tilted as f64 / TILTED as f64 - penalty).max(0.);
            if crude < cutoff || lower > truth {
                misses += 1;
            }
        }
        Ok(bounded(
            "joint miss rate, 10000 studies of 30000 nominal and 128 exchanged",
            f64::from(misses) / 10_000.,
            0.05,
        ))
    })
}
