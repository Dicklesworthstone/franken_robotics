//! Paired estimators for the planar CPU experiment. The sampling unit
//! is a training seed, never a frame, optimizer update, or mirrored view.
use frob_learn::policy::augmentation::velocity::{Evaluation, TARGET};

pub const RESAMPLES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub score: f64,
    pub rate: f64,
    pub level: f64,
    pub penalty: f64,
}

impl Look {
    /// Each independent scene and its reflection form a single bounded
    /// observation. Spend the look level over both co-primary endpoints.
    pub fn measure(index: usize, panel: &Evaluation) -> Self {
        let k = (index + 1) as f64;
        let level = 0.05 / (2. * k * (k + 1.));
        let n = panel.episodes.len() as f64;
        Self {
            score: panel.mean_score,
            rate: f64::from(panel.passes) / n,
            level,
            penalty: (-level.ln() / n).sqrt(), // 2 * (n / 2) independent-pair bound
        }
    }

    pub fn crossed(self) -> bool {
        self.score.min(self.rate) >= TARGET
    }

    pub fn attained(self) -> bool {
        self.score.min(self.rate) - self.penalty > TARGET
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub transitions: u64,
    pub elapsed_ns: u128,
    pub look: Look,
    pub test: f64,
    pub patch: f64,
    pub shift: f64,
    pub passes: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub seed: u64,
    pub points: Vec<Point>,
}

impl Curve {
    pub fn by_time(&self, budget_ns: u128) -> Option<Point> {
        self.points
            .iter()
            .rev()
            .copied()
            .find(|p| p.elapsed_ns <= budget_ns)
    }

    pub fn stop(&self) -> (Point, bool) {
        match self.points.iter().find(|p| p.look.attained()) {
            Some(p) => (*p, false),
            None => (self.points[self.points.len() - 1], true),
        }
    }
}

pub fn validate_pair(
    n: &Curve,
    a: &Curve,
    seed: u64,
    schedule: &[u64],
) -> Result<(), &'static str> {
    if n.seed != seed || a.seed != seed {
        return Err("unpaired seed");
    }
    for run in [n, a] {
        if schedule.is_empty()
            || run
                .points
                .iter()
                .map(|p| p.transitions)
                .ne(schedule.iter().copied())
            || run.points.iter().any(|p| {
                p.transitions == 0
                    || p.elapsed_ns == 0
                    || ![
                        p.look.score,
                        p.look.rate,
                        p.test,
                        p.patch,
                        p.shift,
                        p.passes,
                    ]
                    .iter()
                    .all(|v| (0.0..=1.0).contains(v))
                    || !p.look.penalty.is_finite()
                    || p.look.penalty < 0.
            })
            || run
                .points
                .windows(2)
                .any(|p| p[0].elapsed_ns >= p[1].elapsed_ns || p[0].transitions >= p[1].transitions)
        {
            return Err("missing, invalid or unordered checkpoint");
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub struct Interval {
    pub estimate: f64,
    pub lower: f64,
    pub upper: f64,
}

#[derive(Debug, Clone, Copy)]
pub enum Estimate {
    Difference,
    Ratio,
}

/// Every metric uses the same resampled indices. Ratios are of totals,
/// so a fast seed never gets disproportionate weight in the mean.
pub fn paired(pairs: &[(f64, f64)], statistic: Estimate) -> Result<Interval, &'static str> {
    if pairs.is_empty()
        || pairs.iter().any(|&(n, a)| {
            !n.is_finite() || !a.is_finite() || matches!(statistic, Estimate::Ratio) && n <= 0.
        })
    {
        return Err("undefined paired comparison");
    }
    let summarize = |(n, a): (f64, f64)| match statistic {
        Estimate::Difference => (a - n) / pairs.len() as f64,
        Estimate::Ratio => a / n,
    };
    let add = |(n, a), &(x, y): &(f64, f64)| (n + x, a + y);
    let estimate = summarize(pairs.iter().fold((0., 0.), add));
    let mut state = 0x4d59_5df4_d0f3_3173_u64;
    let mut samples = Vec::with_capacity(RESAMPLES);
    for _ in 0..RESAMPLES {
        let mut total = (0., 0.);
        for _ in pairs {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let index = ((u128::from(state) * pairs.len() as u128) >> 64) as usize;
            total = add(total, &pairs[index]);
        }
        samples.push(summarize(total));
    }
    samples.sort_unstable_by(f64::total_cmp);
    let tail = RESAMPLES / 40;
    Ok(Interval {
        estimate,
        lower: samples[tail],
        upper: samples[RESAMPLES - 1 - tail],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Curve {
        let points = [20, 40, 80]
            .into_iter()
            .map(|k| Point {
                transitions: k,
                elapsed_ns: u128::from(k) * 2,
                look: Look {
                    score: 0.9,
                    rate: 0.61,
                    level: 0.01,
                    penalty: 0.1,
                },
                test: 1.,
                patch: 0.,
                shift: 0.5,
                passes: 0.75,
            })
            .collect();
        Curve { seed: 37, points }
    }

    #[test]
    fn no_future_model_at_budget_cutoff() {
        let run = fixture();
        assert_eq!(run.by_time(39), None);
        assert_eq!(run.by_time(40), Some(run.points[0]));
        assert_eq!(run.by_time(79), Some(run.points[0]));
        assert_eq!(run.by_time(80), Some(run.points[1]));
        assert_eq!(run.by_time(999), Some(run.points[2]));
    }

    #[test]
    fn crossing_is_not_attainment_and_misses_pay_full_cap() {
        let mut run = fixture();
        assert!(run.points[0].look.crossed());
        assert_eq!(run.stop(), (run.points[2], true));
        run.points[1].look.rate = 0.9;
        assert_eq!(run.stop(), (run.points[1], false));
        run.points[1].look.score = 0.;
        assert_eq!(run.stop(), (run.points[2], true));
    }

    #[test]
    fn refuse_seed_substitution_incomplete_or_unsorted_curve() {
        let n = fixture();
        let valid = |a: &Curve| validate_pair(&n, a, 37, &[20, 40, 80]);
        assert!(valid(&n).is_ok());
        let mut a = n.clone();
        a.seed = 41;
        assert_eq!(valid(&a), Err("unpaired seed"));
        a.seed = 37;
        a.points[2].elapsed_ns = 1;
        assert!(valid(&a).is_err());
        a.points.pop();
        assert!(valid(&a).is_err());
    }

    #[test]
    fn paired_intervals_keep_seed_effects_and_detect_planted_change() {
        let pairs = [(10., 6.), (100., 60.), (35., 21.)];
        let ratio = paired(&pairs, Estimate::Ratio).unwrap();
        assert_eq!((ratio.estimate, ratio.lower, ratio.upper), (0.6, 0.6, 0.6));
        let d = paired(&[(12., 10.), (2048., 2046.)], Estimate::Difference).unwrap();
        assert_eq!((d.estimate, d.lower, d.upper), (-2., -2., -2.));
        assert!(paired(&[(0., 1.)], Estimate::Ratio).is_err());
        let r = paired(&[(1., 4.), (9., 6.)], Estimate::Ratio).unwrap();
        assert_eq!(r.estimate, 1.);
        assert!(r.lower < 1. && r.upper > 1.);
    }
}
