//! Power of the historical four-of-six decision rule (N38a-11, PILOT-PT-14).
//!
//! This is the simulation shared with N39b-16, separate from the tournament
//! scorer. The archive gives a lower-bound threshold but no construction.
//! Use the one-sided normal interval on the difference of mean log times.
//! Within one campaign the cells share standard normal draws. This pairs the
//! changes of k, sigma and true ratio without coupling briefs or the two arms.

use std::f64::consts::TAU;
use std::thread;

pub const SEEDS_PER_ARM: [usize; 3] = [5, 10, 20];
pub const LOG_SIGMA: [f64; 3] = [0.25, 0.5, 1.0];
pub const RATIOS: [f64; 7] = [5., 7., 8.5, 10., 12., 15., 20.];
pub const BRIEF_COUNTS: [usize; 4] = [3, 6, 12, 24];
pub const CAMPAIGNS: u32 = 100_000;
const CELLS: usize = SEEDS_PER_ARM.len() * LOG_SIGMA.len() * RATIOS.len();
const SAMPLES: usize = 20;
const BRIEFS: usize = 24;
const DRAFT_BRIEFS: usize = 6;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    /// Number of the six individual point estimates >= 10, summed over campaigns.
    pub point_hits: u64,
    /// Four including the two held-out, before applying the lower bound.
    pub point_only: u32,
    pub confirmed: u32,
    /// Context only: ratio of sample means >= 10 on every one of B briefs.
    pub every_brief: [u32; 4],
}

impl Counts {
    fn include(&mut self, other: Self) {
        self.point_hits += other.point_hits;
        self.point_only += other.point_only;
        self.confirmed += other.confirmed;
        for (total, n) in self.every_brief.iter_mut().zip(other.every_brief) {
            *total += n;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub k: usize,
    pub sigma: f64,
    pub true_ratio: f64,
    pub campaigns: u32,
    pub counts: Counts,
}

/// Bits 0 and 1 denote the held-out briefs. Only the first six bits count.
#[must_use]
pub fn confirms(briefs: u8) -> bool {
    briefs & 3 == 3 && (briefs & 0b11_1111).count_ones() >= 4
}

// SplitMix64 at a fixed address. Midpoints of 2^52 bins exclude zero and
// one, including after binary64 rounding. Each Box-Muller pair provides the
// independent standard normal log times of the two arms.
fn uniform(seed: u64, index: u64) -> f64 {
    let mut x = seed.wrapping_add(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(index + 1));
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (((x ^ (x >> 31)) >> 12) as f64 + 0.5) / (1_u64 << 52) as f64
}

fn normals(seed: u64, index: u64) -> (f64, f64) {
    let radius = (-2. * uniform(seed, 2 * index).ln()).sqrt();
    let (s, c) = (TAU * uniform(seed, 2 * index + 1)).sin_cos();
    (radius * c, radius * s)
}

#[derive(Default)]
struct Trial {
    point: u8,
    bounded: u8,
    mean_failures: u32,
}

impl Trial {
    fn observe_draft(&mut self, brief: usize, estimate: f64, lower: f64) {
        if estimate >= 10. {
            self.point |= 1 << brief;
            if lower > 5. {
                self.bounded |= 1 << brief;
            }
        }
    }

    fn add(&self, counts: &mut Counts) {
        counts.point_hits += u64::from(self.point.count_ones());
        counts.point_only += u32::from(confirms(self.point));
        counts.confirmed += u32::from(confirms(self.bounded));
        for (b, n) in BRIEF_COUNTS.into_iter().zip(&mut counts.every_brief) {
            *n += u32::from(self.mean_failures & ((1 << b) - 1) == 0);
        }
    }
}

#[derive(Default)]
struct Arm {
    log_sum: f64,
    log_sq: f64,
    times: [f64; SAMPLES],
    sum: f64,
}

impl Arm {
    fn push(&mut self, i: usize, log_time: f64) {
        self.log_sum += log_time;
        self.log_sq += log_time * log_time;
        self.times[i] = log_time.exp();
        self.sum += self.times[i];
    }

    fn variance(&self, n: f64) -> f64 {
        ((self.log_sq - self.log_sum.powi(2) / n) / (n - 1.)).max(0.)
    }

    fn median(&self, k: usize) -> f64 {
        let mut sample = self.times;
        sample[..k].sort_unstable_by(f64::total_cmp);
        // For even k use the average of the two central times in seconds.
        (sample[(k - 1) / 2] + sample[k / 2]) * 0.5
    }
}

fn brief(trials: &mut [Trial; CELLS], b: usize, draws: &[(f64, f64); SAMPLES]) {
    for (s, sigma) in LOG_SIGMA.into_iter().enumerate() {
        let (mut own, mut rival) = (Arm::default(), Arm::default());
        let mut start = 0;
        for (j, k) in SEEDS_PER_ARM.into_iter().enumerate() {
            for (i, &(x, y)) in draws.iter().enumerate().take(k).skip(start) {
                own.push(i, sigma * x);
                rival.push(i, sigma * y);
            }
            start = k;
            // Multiplication of all rival times by R scales both statistics
            // by R and adds ln R to the difference of mean logs.
            let draft = (b < DRAFT_BRIEFS).then(|| {
                let n = k as f64;
                let se = ((own.variance(n) + rival.variance(n)) / n).sqrt();
                let lower = ((rival.log_sum - own.log_sum) / n - 1.645 * se).exp();
                (rival.median(k) / own.median(k), lower)
            });
            let base = (j * LOG_SIGMA.len() + s) * RATIOS.len();
            for (i, ratio) in RATIOS.into_iter().enumerate() {
                let t = &mut trials[base + i];
                if ratio * rival.sum < 10. * own.sum {
                    t.mean_failures |= 1 << b;
                }
                if let Some((point, lower)) = draft {
                    t.observe_draft(b, ratio * point, ratio * lower);
                }
            }
        }
    }
}

fn partition(seed: u64, campaigns: u32, first: usize, stride: usize) -> [Counts; CELLS] {
    let mut counts = [Counts::default(); CELLS];
    for campaign in (first..campaigns as usize).step_by(stride) {
        let mut trials = std::array::from_fn(|_| Trial::default());
        for b in 0..BRIEFS {
            let start = (campaign as u64 * BRIEFS as u64 + b as u64) * SAMPLES as u64;
            let draws = std::array::from_fn(|i| normals(seed, start + i as u64));
            brief(&mut trials, b, &draws);
        }
        for (trial, cell) in trials.iter().zip(&mut counts) {
            trial.add(cell);
        }
    }
    counts
}

/// Run the complete 3 × 3 × 7 grid. Use [`CAMPAIGNS`] for the ledger run.
/// All reductions are integer sums and all addresses depend only on the
/// campaign, brief and replicate, independent of thread assignment.
pub fn simulate(seed: u64, campaigns: u32, threads: usize) -> Result<Vec<Cell>, &'static str> {
    if campaigns == 0 || !(1..=8).contains(&threads) {
        return Err("positive campaigns and one to eight threads required");
    }
    let counts = thread::scope(|scope| {
        let mut jobs = Vec::new();
        for first in 1..threads {
            jobs.push(
                thread::Builder::new()
                    .spawn_scoped(scope, move || partition(seed, campaigns, first, threads))
                    .map_err(|_| "could not start pilot thread")?,
            );
        }
        let mut counts = partition(seed, campaigns, 0, threads);
        for job in jobs {
            let partial = job.join().map_err(|_| "pilot worker failed")?;
            for (total, part) in counts.iter_mut().zip(partial) {
                total.include(part);
            }
        }
        Ok::<_, &'static str>(counts)
    })?;
    Ok(counts
        .into_iter()
        .enumerate()
        .map(|(i, counts)| {
            let group = i / RATIOS.len();
            Cell {
                k: SEEDS_PER_ARM[group / LOG_SIGMA.len()],
                sigma: LOG_SIGMA[group % LOG_SIGMA.len()],
                true_ratio: RATIOS[i % RATIOS.len()],
                campaigns,
                counts,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_uses_seconds_and_bound_is_strict() {
        let mut arm = Arm::default();
        for (i, x) in [1_f64, 9., 3., 5.].into_iter().enumerate() {
            arm.push(i, x.ln());
        }
        assert!((arm.median(4) - 4.).abs() < 1e-14);
        let mut trial = Trial::default();
        trial.observe_draft(0, 10., 5.);
        trial.observe_draft(1, 10., 5_f64.next_up());
        trial.observe_draft(2, 10_f64.next_down(), 6.);
        assert_eq!((trial.point, trial.bounded), (3, 2));
        let mut grid = std::array::from_fn(|_| Trial::default());
        brief(&mut grid, 0, &[(0., 0.); SAMPLES]);
        // Identical unit times, zero log variance. At R=10 the point
        // estimate meets its inclusive threshold, and the lower bound is 10.
        assert_eq!(grid[3].bounded, 1);
        assert_eq!(grid[2].point, 0);
        assert_eq!(grid[3].mean_failures, 0);
        assert_eq!(grid[2].mean_failures, 1);
    }
}
