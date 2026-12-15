//! C-05.S10, the free rotational restriction of the Legendre relation.
//! Zero linear momentum, no potential and no inputs. BD-087 owns the
//! full SE(3) Newton oracle. Here the small step permits fixed iteration.
use frob_lie::reference::{quat_mul, so3_rotate, vec3_cross};

#[derive(Clone, Copy, PartialEq)]
pub enum Step {
    Cayley,
    WrongSign,
    OffGroup,
}

#[derive(Clone, Copy, Debug)]
struct State {
    pi: [f64; 3],
    q: [f64; 4],
}

const START: State = State {
    pi: [1., 2., 0.],
    q: [1., 0., 0., 0.],
};

fn distance(a: State, b: State) -> f64 {
    a.pi.iter()
        .chain(&a.q)
        .zip(b.pi.into_iter().chain(b.q))
        .map(|(u, v)| (u - v).powi(2))
        .sum::<f64>()
        .sqrt()
}

impl State {
    // The solved Cayley increment is a stage velocity. At a time node
    // omega = J^-1 pi, so compare the Hamiltonian to H(START) = 1.5 J.
    fn energy(self) -> f64 {
        let [a, b, c] = self.pi;
        (a * a + b * b / 2. + c * c / 3.) / 2.
    }

    fn advance(&mut self, h: f64, method: Step) -> Result<f64, String> {
        let [a, b, c] = self.pi;
        let [mut x, mut y, mut z] = [a, b / 2., c / 3.];
        let half = if method == Step::WrongSign {
            -h / 2.
        } else {
            h / 2.
        };
        // pi = Iw + (h/2) w cross Iw + (h/2)^2 w (w dot Iw).
        for _ in 0..12 {
            let twice_energy = x * x + 2. * y * y + 3. * z * z;
            let d = twice_energy * (h * h / 4.);
            let l = a - (half * y * z + d * x);
            let m = (b - (-2. * half * x * z + d * y)) / 2.;
            let k = (c - (half * x * y + d * z)) / 3.;
            if (x - l).abs().max((y - m).abs()).max((z - k).abs()) < 1e-15 {
                let v = [x * h / 2., y * h / 2., z * h / 2.];
                let [i, j, k] = v;
                let factor = 2. / (1. + i * i + j * j + k * k);
                // R(cay(h w))^T pi, evaluated as an increment. This
                // transport stays the same in the wrong-sign experiment.
                let first = vec3_cross(self.pi, v);
                let second = vec3_cross(first, v);
                self.pi = std::array::from_fn(|u| self.pi[u] + factor * (first[u] + second[u]));
                self.q = quat_mul(self.q, [1., i, j, k]);
                if method != Step::OffGroup {
                    let n = self.q.iter().map(|x| x * x).sum::<f64>().sqrt();
                    self.q = self.q.map(|x| x / n);
                }
                return Ok(twice_energy / 2.);
            }
            [x, y, z] = [l, m, k];
        }
        Err(format!(
            "unconverged Legendre solve at h={h}, state={self:?}"
        ))
    }

    fn momentum_error(self) -> f64 {
        let p = so3_rotate(self.q, self.pi);
        (p.into_iter()
            .zip(START.pi)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            / 5.)
            .sqrt()
    }
}

#[derive(Debug)]
pub struct Sweep {
    pub orders: [f64; 2],
    pub energy_ratios: [f64; 3],
    pub stage_ratios: [f64; 3],
    pub momentum: f64,
    pub reverse: f64,
    pub energy_span: f64,
}

impl Sweep {
    pub fn second_order(&self) -> bool {
        self.orders.iter().all(|p| (1.9..=2.1).contains(p))
            && self
                .energy_ratios
                .iter()
                .chain(&self.stage_ratios)
                .all(|r| (3.6..=4.4).contains(r))
    }
}

pub fn sweep(method: Step) -> Result<Sweep, String> {
    let mut states = [START; 4];
    let mut spans = [0.; 4];
    let mut stages = [0.; 4];
    let mut momentum: f64 = 0.;
    for (j, state) in states.iter_mut().enumerate() {
        let count = 250 << j;
        let mut lo = START.energy();
        let mut hi = lo;
        let mut stage_lo = f64::INFINITY;
        let mut stage_hi = f64::NEG_INFINITY;
        for _ in 0..count {
            let stage = state.advance(1. / f64::from(count), method)?;
            stage_lo = stage_lo.min(stage);
            stage_hi = stage_hi.max(stage);
            let e = state.energy();
            lo = lo.min(e);
            hi = hi.max(e);
            let error = state.momentum_error();
            if !error.is_finite() {
                return Err(format!("nonfinite momentum at {state:?}"));
            }
            momentum = momentum.max(error);
        }
        spans[j] = hi - lo;
        stages[j] = stage_hi - stage_lo;
    }
    let gap = |i: usize| distance(states[i], states[i + 1]);
    let mut back = states[1];
    for _ in 0..500 {
        back.advance(-0.002, method)?;
    }
    Ok(Sweep {
        orders: std::array::from_fn(|i| (gap(i) / gap(i + 1)).log2()),
        energy_ratios: std::array::from_fn(|i| spans[i] / spans[i + 1]),
        stage_ratios: std::array::from_fn(|i| stages[i] / stages[i + 1]),
        momentum,
        reverse: distance(back, START),
        energy_span: spans[1],
    })
}

#[derive(Debug)]
pub struct Flight {
    pub max_momentum: f64,
    pub max_membership: f64,
    pub energy_span: f64,
    pub drift: f64,
    pub drift_limit: f64,
    pub stage_span: f64,
    pub stage_drift: f64,
    pub stage_limit: f64,
}

fn trend(blocks: &[f64; 100]) -> (f64, f64) {
    let mean = blocks.iter().sum::<f64>() / 100.;
    let centered = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (i as f64 - 49.5, b - mean));
    let xx = centered.clone().map(|(x, _)| x * x).sum::<f64>();
    let slope = centered.clone().map(|(x, y)| x * y).sum::<f64>() / xx;
    let rss = centered.map(|(x, y)| (y - x * slope).powi(2)).sum::<f64>();
    (100. * slope, 300. * (rss / (98. * xx)).sqrt())
}

pub fn million_steps() -> Result<Flight, String> {
    let mut state = START;
    let mut max_momentum: f64 = 0.;
    let mut max_membership: f64 = 0.;
    let initial = START.energy();
    let mut lo = initial;
    let mut hi = initial;
    let mut stage_lo = f64::INFINITY;
    let mut stage_hi = f64::NEG_INFINITY;
    // Report a fitted change over the whole run. Use 20 s block means
    // so the slope test does not treat adjacent time steps as independent.
    let mut blocks = [0.; 100];
    let mut stage_blocks = [0.; 100];
    for (j, block) in blocks.iter_mut().enumerate() {
        for i in 1..=10_000 {
            let step = 10_000 * j + i;
            let stage = state.advance(0.002, Step::Cayley)?;
            let e = state.energy();
            let err = state.momentum_error();
            let residual = (state.q.iter().map(|x| x * x).sum::<f64>() - 1.).abs() / f64::EPSILON;
            if !(err <= 1e-12 && residual <= 4. && (e - initial).abs() <= 4e-6 && stage.is_finite())
            {
                return Err(format!(
                    "step={step} state={state:?} momentum={err} residual={residual} E={e}"
                ));
            }
            max_momentum = max_momentum.max(err);
            max_membership = max_membership.max(residual);
            lo = lo.min(e);
            hi = hi.max(e);
            *block += (e - initial) / 10_000.;
            stage_lo = stage_lo.min(stage);
            stage_hi = stage_hi.max(stage);
            stage_blocks[j] += (stage - initial) / 10_000.;
        }
    }
    let (drift, drift_limit) = trend(&blocks);
    let (stage_drift, stage_limit) = trend(&stage_blocks);
    let summary = Flight {
        max_momentum,
        max_membership,
        energy_span: hi - lo,
        drift,
        drift_limit,
        stage_span: stage_hi - stage_lo,
        stage_drift,
        stage_limit,
    };
    if !(summary.energy_span <= 4e-6
        && summary.drift.abs() <= summary.drift_limit
        && summary.stage_span <= 4e-6
        && summary.stage_drift.abs() <= summary.stage_limit)
    {
        return Err(format!("unbounded energy or secular drift: {summary:?}"));
    }
    Ok(summary)
}
