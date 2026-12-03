#![deny(unsafe_code)]

//! Exact-rational coupling-budget pilot on 200 finite Markov fixtures
//! (`N25e-01`, `PILOT-COUPLING-01`, `GATE-AUGUR-25`, `KILL-COUPLING`; §25.29, §25.11, C-40).
//!
//! Computes exact total-variation coupling budgets `eps_t = max_{(x_A, x_B) in R} TV(p_t, q_t)`
//! and exact source/target acceptance probabilities and expected rewards via arbitrary-precision
//! rational forward propagation (`frob_cert::rational::Rational` / `frob_cert::bigint::BigInt`).
//! Zero floating-point arithmetic, zero `unsafe`, determinism class D0.

use std::fmt;

use frob_cert::bigint::BigInt;
use frob_cert::rational::Rational;
use frob_core::canon::{self, CanonError, Canonical, Value};
use frob_core::id::hash_blob;

/// Canonical pilot identifier (`PILOT-COUPLING-01`).
pub const PILOT_ID: &str = "PILOT-COUPLING-01";
/// Owning bead key (`N25e-01`).
pub const BEAD_ID: &str = "N25e-01";
/// Integrated gate identifier (`GATE-AUGUR-25`).
pub const INTEGRATED_GATE: &str = "GATE-AUGUR-25";
/// Kill-gate identifier (`KILL-COUPLING`).
pub const KILL_GATE: &str = "KILL-COUPLING";
/// Frozen protocol path relative to workspace root.
pub const PROTOCOL_PATH: &str = "docs/pilots/PILOT-COUPLING-01.md";
/// Known-answer tag for Fixture 0 (two-outcome reversal).
pub const KA_TAG_REVERSAL: &str = "augur-late-01";
/// Known-answer tag for Fixture 1 (ten-step chain).
pub const KA_TAG_CHAIN: &str = "augur-late-02";

/// Exact rational alias (`frob_cert::rational::Rational`).
pub type Rat = Rational;

/// Helper constructing an exact reduced rational `p / q` (`q != 0`).
#[must_use]
pub fn rat(p: i64, q: i64) -> Rat {
    Rat::from_i64_pair(p, q).expect("valid non-zero rational within compiled bit limit")
}

/// Exact rational addition.
#[must_use]
pub fn r_add(a: &Rat, b: &Rat) -> Rat {
    a.add(b).expect("exact rational add within bit limit")
}

/// Exact rational subtraction.
#[must_use]
pub fn r_sub(a: &Rat, b: &Rat) -> Rat {
    a.sub(b).expect("exact rational sub within bit limit")
}

/// Exact rational multiplication.
#[must_use]
pub fn r_mul(a: &Rat, b: &Rat) -> Rat {
    a.mul(b).expect("exact rational mul within bit limit")
}

/// Exact rational division.
#[must_use]
pub fn r_div(a: &Rat, b: &Rat) -> Rat {
    a.div(b).expect("exact rational div within bit limit")
}

/// Exact round-half-to-even decimal formatting of a `Rational` using pure `BigInt` arithmetic.
#[must_use]
pub fn format_decimal(r: &Rat, places: usize) -> String {
    let neg = r.is_negative();
    let abs_num = r.num().abs();
    let den = r.den();

    let scale = BigInt::from_i64(10)
        .pow_u32(places as u32)
        .expect("decimal scale within bit limit");
    let scaled = abs_num.mul(&scale).expect("decimal mul within bit limit");
    let (mut q, rem) = scaled
        .div_rem_trunc(den)
        .expect("decimal div_rem within bit limit");
    let two_rem = rem
        .mul(&BigInt::from_i64(2))
        .expect("decimal 2*rem within bit limit");
    match two_rem.cmp(den) {
        std::cmp::Ordering::Greater => {
            q = q.add(&BigInt::one()).expect("round up");
        }
        std::cmp::Ordering::Equal => {
            let (_, mod2) = q.div_rem_trunc(&BigInt::from_i64(2)).expect("parity check");
            if !mod2.is_zero() {
                q = q.add(&BigInt::one()).expect("round half to even");
            }
        }
        std::cmp::Ordering::Less => {}
    }

    let sign = if neg && !q.is_zero() { "-" } else { "" };
    if places == 0 {
        return format!("{sign}{}", q.to_decimal_string());
    }
    let digits = q.to_decimal_string();
    if digits.len() <= places {
        let pad = "0".repeat(places - digits.len());
        format!("{sign}0.{pad}{digits}")
    } else {
        let split = digits.len() - places;
        format!("{sign}{}.{}", &digits[..split], &digits[split..])
    }
}

/// Acceptance predicate on a trajectory.
///
/// Every valid fixture uses a label-history predicate (`TerminalLabelIn`, `AlwaysLabelIn`,
/// or `EventuallyLabelIn`). `UnpreservedStateEq` is used exclusively by negative control (c)
/// to verify that a state predicate not preserved by `R` violates the transported bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptPred {
    /// Accepts iff `ell(s_T) in good_labels`.
    TerminalLabelIn(Vec<usize>),
    /// Accepts iff `ell(s_t) in good_labels` for every `t in 0..=T`.
    AlwaysLabelIn(Vec<usize>),
    /// Accepts iff `ell(s_t) in good_labels` for at least one `t in 0..=T`.
    EventuallyLabelIn(Vec<usize>),
    /// Negative control only: accepts iff raw terminal state `s_T == target_state`
    /// (not preserved by label-equality relation `R`).
    UnpreservedStateEq(usize),
}

impl AcceptPred {
    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::TerminalLabelIn(_) => "terminal-label-in",
            Self::AlwaysLabelIn(_) => "always-label-in",
            Self::EventuallyLabelIn(_) => "eventually-label-in",
            Self::UnpreservedStateEq(_) => "unpreserved-state-eq",
        }
    }

    #[must_use]
    pub fn is_label_preserved(&self) -> bool {
        !matches!(self, Self::UnpreservedStateEq(_))
    }
}

/// Additive reward on label histories bounded in `[0, bound_b]`.
///
/// `step_weights` has length `horizon + 1`; each inner vector has length `num_labels`
/// with `0 <= step_weights[t][lam]` and `sum_{t=0}^T max_lam step_weights[t][lam] <= bound_b`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelReward {
    pub step_weights: Vec<Vec<Rat>>,
    pub bound_b: Rat,
}

/// One finite Markov coupling-budget fixture `(S_A, S_B, Lambda, K_A, K_B, R, T, accept, reward)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkovFixture {
    pub seed: u64,
    pub name: String,
    pub ka_tag: Option<String>,
    pub num_labels: usize,
    pub labels_a: Vec<usize>,
    pub labels_b: Vec<usize>,
    pub init_a: usize,
    pub init_b: usize,
    /// `kernels_a[t][x][y]` = transition probability `K_A^{(t)}(x -> y)`.
    pub kernels_a: Vec<Vec<Vec<Rat>>>,
    /// `kernels_b[t][x][y]` = transition probability `K_B^{(t)}(x -> y)`.
    pub kernels_b: Vec<Vec<Vec<Rat>>>,
    pub horizon: usize,
    pub accept: AcceptPred,
    pub reward: LabelReward,
    pub perturbation_step: Rat,
    /// Optional chance claim threshold (e.g. `95/100` on Fixture 0) to record transportability.
    pub claim_threshold: Option<Rat>,
}

/// Budget aggregation mode (sound exact max vs planted negative-control mutants).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetMode {
    /// Sound mode: `eps_t = max_{(x_A, x_B) in R} TV(p_t, q_t)`.
    ExactMax,
    /// Negative control (a): arithmetic mean of TV over related pairs instead of maximum.
    MutantMeanOverRelated,
    /// Negative control (b): treats chance claim as universal (`eps_t = 0`), transporting `P_A` unchanged.
    MutantUniversalZero,
}

impl BudgetMode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExactMax => "exact-max",
            Self::MutantMeanOverRelated => "mean-instead-of-max",
            Self::MutantUniversalZero => "universal-label",
        }
    }
}

impl fmt::Display for BudgetMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Exact evaluation result for one fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureEval {
    pub seed: u64,
    pub name: String,
    pub ka_tag: Option<String>,
    pub n_a: usize,
    pub n_b: usize,
    pub num_labels: usize,
    pub horizon: usize,
    pub accept_kind: String,
    pub perturbation_step: Rat,
    pub step_eps: Vec<Rat>,
    pub sum_eps: Rat,
    pub p_a: Rat,
    pub p_b: Rat,
    pub chance_lb: Rat,
    pub chance_slack: Rat,
    pub chance_violated: bool,
    pub reward_bound_b: Rat,
    pub e_a: Rat,
    pub e_b: Rat,
    pub exp_abs_diff: Rat,
    pub exp_bound: Rat,
    pub exp_slack: Rat,
    pub exp_violated: bool,
    pub claim_threshold: Option<Rat>,
    pub claim_transported: Option<bool>,
}

/// Outcome of one registered negative control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlOutcome {
    pub id: String,
    pub description: String,
    pub caught: bool,
    pub violations: usize,
    pub witness_seed: u64,
    pub reported_budget: Rat,
    pub reported_lb: Rat,
    pub exact_p_b: Rat,
}

/// Summary statistics over a seed range (exact rationals + integer counts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotSummary {
    pub seed_start: u64,
    pub seed_end_exclusive: u64,
    pub fixture_count: usize,
    pub mode: BudgetMode,
    pub chance_violations: usize,
    pub expectation_violations: usize,
    pub total_violations: usize,
    pub first_violating_seed: Option<u64>,
    pub budget_below_0_01_count: usize,
    pub budget_below_0_02_count: usize,
    pub budget_below_0_05_count: usize,
    pub budget_below_0_01_share: Rat,
    pub budget_below_0_02_share: Rat,
    pub budget_below_0_05_share: Rat,
    pub sum_eps_min: Rat,
    pub sum_eps_median: Rat,
    pub sum_eps_p90: Rat,
    pub sum_eps_max: Rat,
    pub chance_slack_min: Rat,
    pub chance_slack_median: Rat,
    pub chance_slack_p90: Rat,
    pub chance_slack_max: Rat,
    pub exp_slack_min: Rat,
    pub exp_slack_median: Rat,
    pub exp_slack_p90: Rat,
    pub exp_slack_max: Rat,
    pub all_controls_caught: bool,
    pub falsifier_holds: bool,
    pub verdict: String,
}

/// Complete deterministic D0 pilot output (summary + rows + negative controls).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotReport {
    pub protocol_path: String,
    pub protocol_blake3: String,
    pub summary: PilotSummary,
    pub controls: Vec<ControlOutcome>,
    pub fixtures: Vec<FixtureEval>,
}

// ---------------------------------------------------------------------------
// Core exact-rational probability & total-variation primitives
// ---------------------------------------------------------------------------

/// Exact total-variation distance `TV(p, q) = (1/2) * sum_i |p[i] - q[i]|`.
#[must_use]
pub fn total_variation(p: &[Rat], q: &[Rat]) -> Rat {
    assert_eq!(
        p.len(),
        q.len(),
        "distributions must have equal support size"
    );
    let mut sum = Rat::zero();
    for (pi, qi) in p.iter().zip(q.iter()) {
        let diff = r_sub(pi, qi).abs();
        sum = r_add(&sum, &diff);
    }
    r_mul(&sum, &rat(1, 2))
}

/// Push forward a state distribution `row` through labelling `labels: S -> 0..num_labels`.
#[must_use]
pub fn label_pushforward(row: &[Rat], labels: &[usize], num_labels: usize) -> Vec<Rat> {
    assert_eq!(row.len(), labels.len(), "row length must match state count");
    let mut out = vec![Rat::zero(); num_labels];
    for (prob, &lam) in row.iter().zip(labels.iter()) {
        assert!(lam < num_labels, "label out of bounds");
        out[lam] = r_add(&out[lam], prob);
    }
    out
}

/// Compute step `t` coupling budget `eps_t` under `mode`.
#[must_use]
pub fn step_budget(fixture: &MarkovFixture, t: usize, mode: BudgetMode) -> Rat {
    assert!(t < fixture.horizon, "step index out of horizon");
    if mode == BudgetMode::MutantUniversalZero {
        return Rat::zero();
    }

    let push_a: Vec<Vec<Rat>> = fixture.kernels_a[t]
        .iter()
        .map(|row| label_pushforward(row, &fixture.labels_a, fixture.num_labels))
        .collect();
    let push_b: Vec<Vec<Rat>> = fixture.kernels_b[t]
        .iter()
        .map(|row| label_pushforward(row, &fixture.labels_b, fixture.num_labels))
        .collect();

    let mut max_tv = Rat::zero();
    let mut sum_tv = Rat::zero();
    let mut pair_count = 0i64;

    for (xa, &la) in fixture.labels_a.iter().enumerate() {
        for (xb, &lb) in fixture.labels_b.iter().enumerate() {
            if la == lb {
                let tv = total_variation(&push_a[xa], &push_b[xb]);
                if tv > max_tv {
                    max_tv = tv.clone();
                }
                sum_tv = r_add(&sum_tv, &tv);
                pair_count += 1;
            }
        }
    }
    assert!(pair_count > 0, "relation R must contain at least one pair");

    match mode {
        BudgetMode::ExactMax => max_tv,
        BudgetMode::MutantMeanOverRelated => r_div(&sum_tv, &Rat::from_i64(pair_count)),
        BudgetMode::MutantUniversalZero => Rat::zero(),
    }
}

/// Compute per-step budgets `(eps_0..eps_{T-1})` and exact sum `sum_eps`.
#[must_use]
pub fn total_budget(fixture: &MarkovFixture, mode: BudgetMode) -> (Vec<Rat>, Rat) {
    let mut steps = Vec::with_capacity(fixture.horizon);
    let mut total = Rat::zero();
    for t in 0..fixture.horizon {
        let eps = step_budget(fixture, t, mode);
        total = r_add(&total, &eps);
        steps.push(eps);
    }
    (steps, total)
}

/// Compute `lcm` of positive `BigInt`s using `gcd`.
fn bigint_lcm(a: &BigInt, b: &BigInt) -> BigInt {
    if a.is_one() {
        return b.clone();
    }
    if b.is_one() {
        return a.clone();
    }
    let g = a.gcd(b).expect("bigint gcd");
    let (q, _) = a.div_rem_trunc(&g).expect("bigint div by gcd");
    q.mul(b).expect("bigint lcm mul")
}

/// Scale a rational kernel matrix `K` to an exact common denominator `(D, int_matrix)`.
///
/// Doing forward propagation in integer numerators over a single shared denominator avoids
/// per-entry GCD overhead during matrix-vector multiplication while staying 100% exact.
fn scale_kernel_exact(kernel: &[Vec<Rat>]) -> (BigInt, Vec<Vec<BigInt>>) {
    let mut common = BigInt::one();
    for row in kernel {
        for entry in row {
            if !entry.is_zero() {
                common = bigint_lcm(&common, entry.den());
            }
        }
    }
    let scaled = kernel
        .iter()
        .map(|row| {
            row.iter()
                .map(|entry| {
                    if entry.is_zero() {
                        BigInt::zero()
                    } else {
                        let (factor, _) = common.div_rem_trunc(entry.den()).expect("exact div");
                        entry.num().mul(&factor).expect("scale entry")
                    }
                })
                .collect()
        })
        .collect();
    (common, scaled)
}

/// Advance an exact unreduced distribution vector `vec` through integer-scaled kernel `mat`.
fn step_unreduced(vec: &[BigInt], mat: &[Vec<BigInt>]) -> Vec<BigInt> {
    let n = mat.len();
    let mut next = vec![BigInt::zero(); n];
    for (x, vx) in vec.iter().enumerate() {
        if vx.is_zero() {
            continue;
        }
        let row = &mat[x];
        for (y, mxy) in row.iter().enumerate() {
            if mxy.is_zero() {
                continue;
            }
            let prod = vx.mul(mxy).expect("bigint matvec mul");
            next[y] = next[y].add(&prod).expect("bigint matvec add");
        }
    }
    next
}

/// Exact acceptance probability by exact forward propagation of state distributions.
#[must_use]
pub fn exact_acceptance_prob(
    kernels: &[Vec<Vec<Rat>>],
    labels: &[usize],
    init: usize,
    accept: &AcceptPred,
) -> Rat {
    let n = labels.len();
    match accept {
        AcceptPred::TerminalLabelIn(good) => {
            let mut dist = vec![BigInt::zero(); n];
            dist[init] = BigInt::one();
            let mut den = BigInt::one();
            for k in kernels {
                let (kd, km) = scale_kernel_exact(k);
                dist = step_unreduced(&dist, &km);
                den = den.mul(&kd).expect("den mul");
            }
            let mut num = BigInt::zero();
            for (x, px) in dist.iter().enumerate() {
                if good.contains(&labels[x]) {
                    num = num.add(px).expect("sum terminal");
                }
            }
            Rat::new(num, den).expect("exact terminal prob")
        }
        AcceptPred::AlwaysLabelIn(good) => {
            if !good.contains(&labels[init]) {
                return Rat::zero();
            }
            let mut dist = vec![BigInt::zero(); n];
            dist[init] = BigInt::one();
            let mut den = BigInt::one();
            for k in kernels {
                let (kd, km) = scale_kernel_exact(k);
                dist = step_unreduced(&dist, &km);
                for (x, px) in dist.iter_mut().enumerate() {
                    if !good.contains(&labels[x]) {
                        *px = BigInt::zero();
                    }
                }
                den = den.mul(&kd).expect("den mul");
            }
            let mut num = BigInt::zero();
            for px in &dist {
                num = num.add(px).expect("sum always");
            }
            Rat::new(num, den).expect("exact always prob")
        }
        AcceptPred::EventuallyLabelIn(good) => {
            let mut hit = vec![BigInt::zero(); n];
            let mut miss = vec![BigInt::zero(); n];
            if good.contains(&labels[init]) {
                hit[init] = BigInt::one();
            } else {
                miss[init] = BigInt::one();
            }
            let mut den = BigInt::one();
            for k in kernels {
                let (kd, km) = scale_kernel_exact(k);
                let mut next_hit = step_unreduced(&hit, &km);
                let from_miss = step_unreduced(&miss, &km);
                let mut next_miss = vec![BigInt::zero(); n];
                for x in 0..n {
                    if good.contains(&labels[x]) {
                        next_hit[x] = next_hit[x].add(&from_miss[x]).expect("move hit");
                    } else {
                        next_miss[x] = from_miss[x].clone();
                    }
                }
                hit = next_hit;
                miss = next_miss;
                den = den.mul(&kd).expect("den mul");
            }
            let mut num = BigInt::zero();
            for px in &hit {
                num = num.add(px).expect("sum hit");
            }
            Rat::new(num, den).expect("exact eventually prob")
        }
        AcceptPred::UnpreservedStateEq(target_state) => {
            let mut dist = vec![BigInt::zero(); n];
            dist[init] = BigInt::one();
            let mut den = BigInt::one();
            for k in kernels {
                let (kd, km) = scale_kernel_exact(k);
                dist = step_unreduced(&dist, &km);
                den = den.mul(&kd).expect("den mul");
            }
            let num = dist
                .get(*target_state)
                .cloned()
                .unwrap_or_else(BigInt::zero);
            Rat::new(num, den).expect("exact unpreserved prob")
        }
    }
}

/// Exact expected additive label-history reward `E[sum_{t=0}^T w_t(ell(s_t))]`.
#[must_use]
pub fn exact_expected_reward(
    kernels: &[Vec<Vec<Rat>>],
    labels: &[usize],
    init: usize,
    reward: &LabelReward,
) -> Rat {
    assert_eq!(
        reward.step_weights.len(),
        kernels.len() + 1,
        "reward weights must cover steps 0..=T"
    );
    let n = labels.len();
    let mut dist = vec![BigInt::zero(); n];
    dist[init] = BigInt::one();
    let mut den = BigInt::one();
    let mut total_exp = Rat::zero();

    for t in 0..=kernels.len() {
        let weights = &reward.step_weights[t];
        // Compute exact step expectation sum_x (dist[x] / den) * weights[labels[x]]
        // using label-aggregated counts for speed.
        let mut label_mass = vec![BigInt::zero(); weights.len()];
        for (x, px) in dist.iter().enumerate() {
            if !px.is_zero() {
                let lam = labels[x];
                label_mass[lam] = label_mass[lam].add(px).expect("agg label mass");
            }
        }
        for (lam, mass) in label_mass.iter().enumerate() {
            if !mass.is_zero() && !weights[lam].is_zero() {
                let p_lam = Rat::new(mass.clone(), den.clone()).expect("p_lam");
                let term = r_mul(&p_lam, &weights[lam]);
                total_exp = r_add(&total_exp, &term);
            }
        }
        if t < kernels.len() {
            let (kd, km) = scale_kernel_exact(&kernels[t]);
            dist = step_unreduced(&dist, &km);
            den = den.mul(&kd).expect("den mul");
        }
    }

    total_exp
}

/// Validate structural invariants of a fixture (row-stochasticity, denominator bound, initial pair in R).
pub fn validate_fixture(fixture: &MarkovFixture, max_den: i64) -> Result<(), String> {
    if max_den <= 0 {
        return Err(format!("max_den must be positive, got {max_den}"));
    }
    if fixture.horizon == 0 {
        return Err("horizon must be >= 1".to_owned());
    }
    if fixture.num_labels == 0 {
        return Err("num_labels must be >= 1".to_owned());
    }
    if fixture.labels_a.is_empty() || fixture.labels_b.is_empty() {
        return Err("state sets S_A and S_B must be non-empty".to_owned());
    }
    for (side, labels) in [("A", &fixture.labels_a), ("B", &fixture.labels_b)] {
        for (state, &lam) in labels.iter().enumerate() {
            if lam >= fixture.num_labels {
                return Err(format!(
                    "side {side} state {state} label {lam} >= num_labels ({})",
                    fixture.num_labels
                ));
            }
        }
    }
    let Some(&init_la) = fixture.labels_a.get(fixture.init_a) else {
        return Err(format!(
            "init_a ({}) out of bounds for |S_A| = {}",
            fixture.init_a,
            fixture.labels_a.len()
        ));
    };
    let Some(&init_lb) = fixture.labels_b.get(fixture.init_b) else {
        return Err(format!(
            "init_b ({}) out of bounds for |S_B| = {}",
            fixture.init_b,
            fixture.labels_b.len()
        ));
    };
    if init_la != init_lb {
        return Err("initial states must share a label so (init_a, init_b) in R".to_owned());
    }
    let max_den_bi = BigInt::from_i64(max_den);
    for (side, kernels, labels) in [
        ("A", &fixture.kernels_a, &fixture.labels_a),
        ("B", &fixture.kernels_b, &fixture.labels_b),
    ] {
        if kernels.len() != fixture.horizon {
            return Err(format!("side {side} kernel count != horizon"));
        }
        let n = labels.len();
        for (t, mat) in kernels.iter().enumerate() {
            if mat.len() != n {
                return Err(format!("side {side} step {t} rows != {n}"));
            }
            for (r, row) in mat.iter().enumerate() {
                if row.len() != n {
                    return Err(format!("side {side} step {t} row {r} cols != {n}"));
                }
                let mut sum = Rat::zero();
                for (c, entry) in row.iter().enumerate() {
                    if entry.is_negative() {
                        return Err(format!(
                            "side {side} step {t} ({r},{c}) negative probability {entry}"
                        ));
                    }
                    if entry.den() > &max_den_bi {
                        return Err(format!(
                            "side {side} step {t} ({r},{c}) denominator {} exceeds {max_den}",
                            entry.den()
                        ));
                    }
                    sum = r_add(&sum, entry);
                }
                if sum != Rat::one() {
                    return Err(format!("side {side} step {t} row {r} sums to {sum} != 1"));
                }
            }
        }
    }
    // Check reward range [0, B] on every label history.
    if fixture.reward.bound_b.is_negative() {
        return Err("reward bound B must be non-negative".to_owned());
    }
    if fixture.reward.step_weights.len() != fixture.horizon + 1 {
        return Err(format!(
            "reward step_weights length ({}) != horizon + 1 ({})",
            fixture.reward.step_weights.len(),
            fixture.horizon + 1
        ));
    }
    let mut worst_sum = Rat::zero();
    for (t, weights) in fixture.reward.step_weights.iter().enumerate() {
        if weights.len() != fixture.num_labels {
            return Err(format!("reward step {t} weights length != num_labels"));
        }
        let mut step_max = Rat::zero();
        for w in weights {
            if w.is_negative() {
                return Err(format!("negative reward weight {w} at step {t}"));
            }
            if *w > step_max {
                step_max = w.clone();
            }
        }
        worst_sum = r_add(&worst_sum, &step_max);
    }
    if worst_sum > fixture.reward.bound_b {
        return Err(format!(
            "worst-case reward sum {worst_sum} exceeds bound B {}",
            fixture.reward.bound_b
        ));
    }
    Ok(())
}

/// Evaluate one fixture under `mode`, returning exact budgets, bounds, truth, and slacks.
#[must_use]
pub fn evaluate_fixture(fixture: &MarkovFixture, mode: BudgetMode) -> FixtureEval {
    let (step_eps, sum_eps) = total_budget(fixture, mode);
    let p_a = exact_acceptance_prob(
        &fixture.kernels_a,
        &fixture.labels_a,
        fixture.init_a,
        &fixture.accept,
    );
    let p_b = exact_acceptance_prob(
        &fixture.kernels_b,
        &fixture.labels_b,
        fixture.init_b,
        &fixture.accept,
    );
    let chance_lb = r_sub(&p_a, &sum_eps);
    let chance_slack = r_sub(&p_b, &chance_lb);
    let chance_violated = chance_lb > p_b;

    let e_a = exact_expected_reward(
        &fixture.kernels_a,
        &fixture.labels_a,
        fixture.init_a,
        &fixture.reward,
    );
    let e_b = exact_expected_reward(
        &fixture.kernels_b,
        &fixture.labels_b,
        fixture.init_b,
        &fixture.reward,
    );
    let exp_abs_diff = r_sub(&e_b, &e_a).abs();
    let exp_bound = r_mul(&fixture.reward.bound_b, &sum_eps);
    let exp_slack = r_sub(&exp_bound, &exp_abs_diff);
    let exp_violated = exp_abs_diff > exp_bound;

    let claim_transported = fixture
        .claim_threshold
        .as_ref()
        .map(|thr| chance_lb >= *thr);

    FixtureEval {
        seed: fixture.seed,
        name: fixture.name.clone(),
        ka_tag: fixture.ka_tag.clone(),
        n_a: fixture.labels_a.len(),
        n_b: fixture.labels_b.len(),
        num_labels: fixture.num_labels,
        horizon: fixture.horizon,
        accept_kind: fixture.accept.kind_name().to_owned(),
        perturbation_step: fixture.perturbation_step.clone(),
        step_eps,
        sum_eps,
        p_a,
        p_b,
        chance_lb,
        chance_slack,
        chance_violated,
        reward_bound_b: fixture.reward.bound_b.clone(),
        e_a,
        e_b,
        exp_abs_diff,
        exp_bound,
        exp_slack,
        exp_violated,
        claim_threshold: fixture.claim_threshold.clone(),
        claim_transported,
    }
}

// ---------------------------------------------------------------------------
// Seeded deterministic PRNG & fixture constructors (Seeds 0..200 + controls)
// ---------------------------------------------------------------------------

struct SplitMix64(u64);

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        debug_assert!(bound > 0);
        (self.next_u64() as usize) % bound
    }
}

/// Fixture 0 (`augur-late-01`): two-outcome reversal (`0.99` source vs `0.01` target).
///
/// Exact expected values: `sum_eps = 49/50` (`0.98`), `P_A = 99/100`, `LB = 1/100` (`0.01`),
/// `P_B = 1/100`, claim `"at least 95/100"` refused (`claim_transported = false`).
#[must_use]
pub fn fixture_zero_reversal() -> MarkovFixture {
    // States: 0 = start (label 0), 1 = fail (label 1), 2 = succ (label 2).
    let ka_0 = vec![
        vec![Rat::zero(), rat(1, 100), rat(99, 100)],
        vec![Rat::zero(), Rat::one(), Rat::zero()],
        vec![Rat::zero(), Rat::zero(), Rat::one()],
    ];
    let kb_0 = vec![
        vec![Rat::zero(), rat(99, 100), rat(1, 100)],
        vec![Rat::zero(), Rat::one(), Rat::zero()],
        vec![Rat::zero(), Rat::zero(), Rat::one()],
    ];
    MarkovFixture {
        seed: 0,
        name: "fixture-0-two-outcome-reversal".to_owned(),
        ka_tag: Some(KA_TAG_REVERSAL.to_owned()),
        num_labels: 3,
        labels_a: vec![0, 1, 2],
        labels_b: vec![0, 1, 2],
        init_a: 0,
        init_b: 0,
        kernels_a: vec![ka_0],
        kernels_b: vec![kb_0],
        horizon: 1,
        accept: AcceptPred::TerminalLabelIn(vec![2]),
        reward: LabelReward {
            step_weights: vec![
                vec![Rat::zero(), Rat::zero(), Rat::zero()],
                vec![Rat::zero(), Rat::zero(), Rat::one()],
            ],
            bound_b: Rat::one(),
        },
        perturbation_step: rat(49, 50),
        claim_threshold: Some(rat(95, 100)),
    }
}

/// Fixture 1 (`augur-late-02`): ten-step chain with `eps_t = 3/1000` per step and `P_A = 99/100`.
///
/// Exact expected values: `sum_eps = 3/100`, `LB = 24/25` (`0.96`),
/// `P_B = (987/1000) * (997/1000)^9 > 24/25`.
#[must_use]
pub fn fixture_one_ten_step_chain() -> MarkovFixture {
    // States: 0 = fail (label 0, absorbing), 1 = ok (label 1), 2 = ok_alt (label 1).
    // Step 0: from ok states, A stays ok with 990/1000 (fail 10/1000);
    //         B stays ok with 987/1000 (fail 13/1000) => TV = 3/1000.
    // Steps 1..9: from ok states, A stays ok with 1000/1000 (fail 0/1000);
    //             B stays ok with 997/1000 (fail 3/1000) => TV = 3/1000.
    let mut kernels_a = Vec::with_capacity(10);
    let mut kernels_b = Vec::with_capacity(10);
    for t in 0..10 {
        let (a_fail, a_ok, b_fail, b_ok) = if t == 0 {
            (rat(10, 1000), rat(990, 1000), rat(13, 1000), rat(987, 1000))
        } else {
            (Rat::zero(), Rat::one(), rat(3, 1000), rat(997, 1000))
        };
        let ka = vec![
            vec![Rat::one(), Rat::zero(), Rat::zero()],
            vec![a_fail.clone(), a_ok.clone(), Rat::zero()],
            vec![a_fail, Rat::zero(), a_ok],
        ];
        let kb = vec![
            vec![Rat::one(), Rat::zero(), Rat::zero()],
            vec![b_fail.clone(), b_ok.clone(), Rat::zero()],
            vec![b_fail, Rat::zero(), b_ok],
        ];
        kernels_a.push(ka);
        kernels_b.push(kb);
    }

    let mut step_weights = vec![vec![Rat::zero(), Rat::zero()]; 11];
    step_weights[10] = vec![Rat::zero(), Rat::one()];

    MarkovFixture {
        seed: 1,
        name: "fixture-1-ten-step-chain".to_owned(),
        ka_tag: Some(KA_TAG_CHAIN.to_owned()),
        num_labels: 2,
        labels_a: vec![0, 1, 1],
        labels_b: vec![0, 1, 1],
        init_a: 1,
        init_b: 1,
        kernels_a,
        kernels_b,
        horizon: 10,
        accept: AcceptPred::AlwaysLabelIn(vec![1]),
        reward: LabelReward {
            step_weights,
            bound_b: Rat::one(),
        },
        perturbation_step: rat(3, 1000),
        claim_threshold: Some(rat(95, 100)),
    }
}

/// Generate a random integer vector of length `k` summing to `total` (mills).
fn sample_mills_simplex(rng: &mut SplitMix64, k: usize, total: i64) -> Vec<i64> {
    if k == 1 {
        return vec![total];
    }
    let raw: Vec<i64> = (0..k).map(|_| 1 + (rng.next_usize(100) as i64)).collect();
    let raw_sum: i64 = raw.iter().sum();
    let mut out = Vec::with_capacity(k);
    let mut assigned = 0i64;
    for (idx, &w) in raw.iter().enumerate() {
        if idx + 1 == k {
            out.push(total - assigned);
        } else {
            let v = (w * total) / raw_sum;
            out.push(v);
            assigned += v;
        }
    }
    out
}

/// Split integer `mass` across `members.len()` state indices deterministically.
fn split_mass_across_states(
    rng: &mut SplitMix64,
    mass: i64,
    members: &[usize],
    row_mills: &mut [i64],
) {
    if mass == 0 || members.is_empty() {
        return;
    }
    if members.len() == 1 {
        row_mills[members[0]] += mass;
        return;
    }
    let parts = sample_mills_simplex(rng, members.len(), mass);
    for (&st, part) in members.iter().zip(parts) {
        row_mills[st] += part;
    }
}

/// Perturb a label-level distribution (in mills summing to 1000) by exact integer mass transfer
/// of up to `delta_mills` toward a chosen receiver label `recv`, preserving sum = 1000 and
/// `TV <= delta_mills / 1000`.
fn perturb_mills(base: &[i64], delta_mills: i64, recv: usize, shift: usize) -> Vec<i64> {
    let mut out = base.to_vec();
    if delta_mills <= 0 || out.len() <= 1 {
        return out;
    }
    let k = out.len();
    let available = 1000 - out[recv];
    let mut rem = delta_mills.min(available);
    let mut transferred = 0i64;
    for offset in 1..k {
        if rem == 0 {
            break;
        }
        let donor = (recv + shift + offset) % k;
        if donor == recv {
            continue;
        }
        let take = out[donor].min(rem);
        out[donor] -= take;
        transferred += take;
        rem -= take;
    }
    out[recv] += transferred;
    out
}

/// Deterministic seeded generator for fixture `seed` (`0` = reversal, `1` = 10-step chain,
/// `>= 2` = random finite Markov fixture per protocol `PILOT-COUPLING-01`).
#[must_use]
pub fn generate_seeded_fixture(seed: u64) -> MarkovFixture {
    if seed == 0 {
        return fixture_zero_reversal();
    }
    if seed == 1 {
        return fixture_one_ten_step_chain();
    }

    const PERTURB_MILLS: [i64; 6] = [0, 1, 3, 10, 50, 300];
    let mut rng = SplitMix64::new(seed ^ 0x4E32_3545_2D30_3155);

    let n_a = 3 + rng.next_usize(6); // [3, 8]
    let n_b = 3 + rng.next_usize(6); // [3, 8]
    let min_n = n_a.min(n_b);
    let num_labels = 2 + rng.next_usize(min_n - 1); // [2, min(n_a, n_b)]
    let horizon = 1 + rng.next_usize(12); // [1, 12]
    let delta_mills = PERTURB_MILLS[rng.next_usize(PERTURB_MILLS.len())];

    let build_labels = |rng: &mut SplitMix64, n: usize| -> Vec<usize> {
        let mut labs: Vec<usize> = (0..num_labels).collect();
        while labs.len() < n {
            labs.push(rng.next_usize(num_labels));
        }
        for i in (1..labs.len()).rev() {
            let j = rng.next_usize(i + 1);
            labs.swap(i, j);
        }
        labs
    };

    let labels_a = build_labels(&mut rng, n_a);
    let labels_b = build_labels(&mut rng, n_b);

    let mut by_label_a: Vec<Vec<usize>> = vec![Vec::new(); num_labels];
    for (x, &l) in labels_a.iter().enumerate() {
        by_label_a[l].push(x);
    }
    let mut by_label_b: Vec<Vec<usize>> = vec![Vec::new(); num_labels];
    for (x, &l) in labels_b.iter().enumerate() {
        by_label_b[l].push(x);
    }

    let init_label = rng.next_usize(num_labels);
    let init_a = by_label_a[init_label][rng.next_usize(by_label_a[init_label].len())];
    let init_b = by_label_b[init_label][rng.next_usize(by_label_b[init_label].len())];

    let mut kernels_a = Vec::with_capacity(horizon);
    let mut kernels_b = Vec::with_capacity(horizon);

    for _t in 0..horizon {
        let mut base_label_rows: Vec<Vec<i64>> = Vec::with_capacity(num_labels);
        for _lam in 0..num_labels {
            base_label_rows.push(sample_mills_simplex(&mut rng, num_labels, 1000));
        }

        let mut ka_t = Vec::with_capacity(n_a);
        for &lam in &labels_a {
            let mut row_mills = vec![0i64; n_a];
            for (next_lam, &mass) in base_label_rows[lam].iter().enumerate() {
                split_mass_across_states(&mut rng, mass, &by_label_a[next_lam], &mut row_mills);
            }
            ka_t.push(row_mills.into_iter().map(|m| rat(m, 1000)).collect());
        }

        let mut kb_t = Vec::with_capacity(n_b);
        for (xb, &lam) in labels_b.iter().enumerate() {
            let recv = rng.next_usize(num_labels);
            let shift = rng.next_usize(num_labels);
            // Vary per-state perturbation slightly (between half and full delta_mills) while
            // guaranteeing at least one state per label receives full delta_mills.
            let local_delta = if xb == by_label_b[lam][0] || delta_mills <= 1 {
                delta_mills
            } else {
                delta_mills / 2 + (rng.next_usize((delta_mills / 2 + 1) as usize) as i64)
            };
            let pert = perturb_mills(&base_label_rows[lam], local_delta, recv, shift);
            let mut row_mills = vec![0i64; n_b];
            for (next_lam, &mass) in pert.iter().enumerate() {
                split_mass_across_states(&mut rng, mass, &by_label_b[next_lam], &mut row_mills);
            }
            kb_t.push(row_mills.into_iter().map(|m| rat(m, 1000)).collect());
        }

        kernels_a.push(ka_t);
        kernels_b.push(kb_t);
    }

    // Build a proper non-empty label subset for acceptance.
    let mut good_labels = Vec::new();
    let subset_sz = 1 + rng.next_usize(num_labels - 1);
    let mut perm: Vec<usize> = (0..num_labels).collect();
    for i in (1..perm.len()).rev() {
        let j = rng.next_usize(i + 1);
        perm.swap(i, j);
    }
    good_labels.extend_from_slice(&perm[..subset_sz]);
    if seed % 3 == 1 && !good_labels.contains(&init_label) {
        good_labels[0] = init_label;
    }
    good_labels.sort_unstable();

    let accept = match seed % 3 {
        0 => AcceptPred::TerminalLabelIn(good_labels),
        1 => AcceptPred::AlwaysLabelIn(good_labels),
        _ => AcceptPred::EventuallyLabelIn(good_labels),
    };

    // Exact additive label-history reward in [0, B] with B in 1..=10.
    let bound_b = Rat::from_i64(1 + (rng.next_usize(10) as i64));
    let per_step_cap = r_div(&bound_b, &Rat::from_i64((horizon + 1) as i64));
    let mut step_weights = Vec::with_capacity(horizon + 1);
    for _t in 0..=horizon {
        let mut w_t = Vec::with_capacity(num_labels);
        for _lam in 0..num_labels {
            let frac = rat(rng.next_usize(11) as i64, 10);
            w_t.push(r_mul(&per_step_cap, &frac));
        }
        step_weights.push(w_t);
    }

    MarkovFixture {
        seed,
        name: format!("fixture-{seed:03}"),
        ka_tag: None,
        num_labels,
        labels_a,
        labels_b,
        init_a,
        init_b,
        kernels_a,
        kernels_b,
        horizon,
        accept,
        reward: LabelReward {
            step_weights,
            bound_b,
        },
        perturbation_step: rat(delta_mills, 1000),
        claim_threshold: None,
    }
}

/// Negative control (a) planted fixture (`mean_instead_of_max_is_caught`, N25e-01 Test Plan):
/// `T = 1`, two related pairs `(a, b)` (start, `TV = 1/2`) and `(a', b')` (unreached, `TV = 0`).
/// Exact `P_A = 1`, `P_B = 1/2`: sound max gives `LB = 1/2` (holds with equality), whereas
/// mean mutant gives `eps = 1/4` and `LB = 3/4 > 1/2` (caught violation).
#[must_use]
pub fn planted_mean_vs_max_fixture() -> MarkovFixture {
    // States: 0 = a (label 0 = fail), 1 = a' (label 1 = succ).
    // Related pairs in R: ONLY (0, 0) = (a, b) and (1, 1) = (a', b').
    let ka = vec![vec![Rat::zero(), Rat::one()], vec![Rat::zero(), Rat::one()]];
    let kb = vec![vec![rat(1, 2), rat(1, 2)], vec![Rat::zero(), Rat::one()]];
    MarkovFixture {
        seed: 1001,
        name: "nc-mean-instead-of-max".to_owned(),
        ka_tag: None,
        num_labels: 2,
        labels_a: vec![0, 1],
        labels_b: vec![0, 1],
        init_a: 0,
        init_b: 0,
        kernels_a: vec![ka],
        kernels_b: vec![kb],
        horizon: 1,
        accept: AcceptPred::TerminalLabelIn(vec![1]),
        reward: LabelReward {
            step_weights: vec![
                vec![Rat::zero(), Rat::zero()],
                vec![Rat::zero(), Rat::one()],
            ],
            bound_b: Rat::one(),
        },
        perturbation_step: rat(1, 2),
        claim_threshold: None,
    }
}

/// Negative control (c) planted fixture (`unpreserved_feature_is_caught`):
/// States `1` and `2` share label `1`, so label-level TV is `0` at every related pair (`sum_eps = 0`),
/// while acceptance reads raw state `s_T == 1` (unpreserved by `R`), giving `P_A = 1`, `P_B = 0`,
/// and `LB = 1 > 0` (caught violation).
#[must_use]
pub fn planted_unpreserved_feature_fixture() -> MarkovFixture {
    let ka = vec![
        vec![Rat::zero(), Rat::one(), Rat::zero()],
        vec![Rat::zero(), Rat::one(), Rat::zero()],
        vec![Rat::zero(), Rat::one(), Rat::zero()],
    ];
    let kb = vec![
        vec![Rat::zero(), Rat::zero(), Rat::one()],
        vec![Rat::zero(), Rat::zero(), Rat::one()],
        vec![Rat::zero(), Rat::zero(), Rat::one()],
    ];
    MarkovFixture {
        seed: 1003,
        name: "nc-unpreserved-feature".to_owned(),
        ka_tag: None,
        num_labels: 2,
        labels_a: vec![0, 1, 1],
        labels_b: vec![0, 1, 1],
        init_a: 0,
        init_b: 0,
        kernels_a: vec![ka],
        kernels_b: vec![kb],
        horizon: 1,
        accept: AcceptPred::UnpreservedStateEq(1),
        reward: LabelReward {
            step_weights: vec![
                vec![Rat::zero(), Rat::zero()],
                vec![Rat::zero(), Rat::one()],
            ],
            bound_b: Rat::one(),
        },
        perturbation_step: Rat::zero(),
        claim_threshold: None,
    }
}

/// Run all three registered negative controls and verify each produces at least one violation.
#[must_use]
pub fn run_negative_controls() -> Vec<ControlOutcome> {
    // Control (a): mean-instead-of-max on planted T=1 two-pair fixture.
    let f_mean = planted_mean_vs_max_fixture();
    let e_mean = evaluate_fixture(&f_mean, BudgetMode::MutantMeanOverRelated);
    let c_mean = ControlOutcome {
        id: "mean-instead-of-max".to_owned(),
        description: "Replaces max TV over R with arithmetic mean on planted T=1 two-pair fixture (reports 1/4 -> LB 3/4 > P_B 1/2)".to_owned(),
        caught: e_mean.chance_violated,
        violations: usize::from(e_mean.chance_violated) + usize::from(e_mean.exp_violated),
        witness_seed: f_mean.seed,
        reported_budget: e_mean.sum_eps,
        reported_lb: e_mean.chance_lb,
        exact_p_b: e_mean.p_b,
    };

    // Control (b): universal-label mutant on Fixture 0 (transports 99/100 unchanged vs 1/100).
    let f_univ = fixture_zero_reversal();
    let e_univ = evaluate_fixture(&f_univ, BudgetMode::MutantUniversalZero);
    let c_univ = ControlOutcome {
        id: "universal-label".to_owned(),
        description: "Marks chance claim universal on Fixture 0 and transports P_A = 99/100 unchanged (LB 99/100 > P_B 1/100)".to_owned(),
        caught: e_univ.chance_violated,
        violations: usize::from(e_univ.chance_violated) + usize::from(e_univ.exp_violated),
        witness_seed: f_univ.seed,
        reported_budget: e_univ.sum_eps,
        reported_lb: e_univ.chance_lb,
        exact_p_b: e_univ.p_b,
    };

    // Control (c): acceptance predicate reading a state feature unpreserved by R.
    let f_unp = planted_unpreserved_feature_fixture();
    let e_unp = evaluate_fixture(&f_unp, BudgetMode::ExactMax);
    let c_unp = ControlOutcome {
        id: "unpreserved-feature".to_owned(),
        description: "Acceptance predicate reads raw state index not preserved by label relation R (sum_eps = 0 -> LB 1 > P_B 0)".to_owned(),
        caught: e_unp.chance_violated,
        violations: usize::from(e_unp.chance_violated) + usize::from(e_unp.exp_violated),
        witness_seed: f_unp.seed,
        reported_budget: e_unp.sum_eps,
        reported_lb: e_unp.chance_lb,
        exact_p_b: e_unp.p_b,
    };

    vec![c_mean, c_univ, c_unp]
}

// ---------------------------------------------------------------------------
// Metamorphic transformations (N25e-01 Test Plan)
// ---------------------------------------------------------------------------

/// Relabel (permute) state indices of `S_A` and `S_B` bijectively; every observable quantity
/// (`sum_eps`, `P_A`, `P_B`, `E_A`, `E_B`, bounds, slacks) must remain identical.
#[must_use]
pub fn relabel_states(
    fixture: &MarkovFixture,
    perm_a: &[usize],
    perm_b: &[usize],
) -> MarkovFixture {
    assert!(
        fixture.accept.is_label_preserved(),
        "relabel_states requires a label-preserved acceptance predicate"
    );
    assert_eq!(perm_a.len(), fixture.labels_a.len());
    assert_eq!(perm_b.len(), fixture.labels_b.len());

    let permute_side = |labels: &[usize],
                        init: usize,
                        kernels: &[Vec<Vec<Rat>>],
                        perm: &[usize]|
     -> (Vec<usize>, usize, Vec<Vec<Vec<Rat>>>) {
        let n = labels.len();
        let mut seen = vec![false; n];
        let mut inv = vec![0usize; n];
        for (old, &new_idx) in perm.iter().enumerate() {
            assert!(
                new_idx < n,
                "permutation target {new_idx} out of bounds for {n} states"
            );
            assert!(
                !seen[new_idx],
                "permutation is not a bijection: duplicate target {new_idx}"
            );
            seen[new_idx] = true;
            inv[new_idx] = old;
        }
        let new_labels: Vec<usize> = (0..n).map(|new_idx| labels[inv[new_idx]]).collect();
        let new_init = perm[init];
        let new_kernels: Vec<Vec<Vec<Rat>>> = kernels
            .iter()
            .map(|mat| {
                (0..n)
                    .map(|ni| (0..n).map(|nj| mat[inv[ni]][inv[nj]].clone()).collect())
                    .collect()
            })
            .collect();
        (new_labels, new_init, new_kernels)
    };

    let (labels_a, init_a, kernels_a) = permute_side(
        &fixture.labels_a,
        fixture.init_a,
        &fixture.kernels_a,
        perm_a,
    );
    let (labels_b, init_b, kernels_b) = permute_side(
        &fixture.labels_b,
        fixture.init_b,
        &fixture.kernels_b,
        perm_b,
    );

    let mut out = fixture.clone();
    out.labels_a = labels_a;
    out.labels_b = labels_b;
    out.init_a = init_a;
    out.init_b = init_b;
    out.kernels_a = kernels_a;
    out.kernels_b = kernels_b;
    out
}

/// Append one step with identical state-identity kernels (label pushforward is `delta_{ell(x)}`,
/// so `TV = 0` at every related pair and total budget increases by exact `0`).
#[must_use]
pub fn append_identical_step(fixture: &MarkovFixture) -> MarkovFixture {
    let id_mat = |n: usize| -> Vec<Vec<Rat>> {
        (0..n)
            .map(|i| {
                (0..n)
                    .map(|j| if i == j { Rat::one() } else { Rat::zero() })
                    .collect()
            })
            .collect()
    };
    let mut out = fixture.clone();
    out.kernels_a.push(id_mat(fixture.labels_a.len()));
    out.kernels_b.push(id_mat(fixture.labels_b.len()));
    out.horizon += 1;
    out.reward
        .step_weights
        .push(vec![Rat::zero(); fixture.num_labels]);
    out
}

/// Scale reward weights and bound `B` by positive exact rational `factor`.
#[must_use]
pub fn scale_reward(fixture: &MarkovFixture, factor: &Rat) -> MarkovFixture {
    assert!(factor.is_positive(), "reward scale factor must be positive");
    let mut out = fixture.clone();
    out.reward.bound_b = r_mul(&fixture.reward.bound_b, factor);
    out.reward.step_weights = fixture
        .reward
        .step_weights
        .iter()
        .map(|row| row.iter().map(|w| r_mul(w, factor)).collect())
        .collect();
    out
}

// ---------------------------------------------------------------------------
// Quantile helpers & full pilot runner
// ---------------------------------------------------------------------------

fn sorted_quantile(sorted: &[Rat], num: usize, den: usize) -> Rat {
    if sorted.is_empty() {
        return Rat::zero();
    }
    let idx = ((sorted.len() - 1) * num) / den;
    sorted[idx].clone()
}

/// Execute the pilot over `seed_start..seed_end_exclusive` under `mode`.
///
/// When `include_unpreserved_plant` is `true`, replaces Fixture 0 with the unpreserved-feature
/// negative-control fixture so CLI `--mutant unpreserved-feature --assert-sound` triggers a
/// violation deterministically.
#[must_use]
pub fn run_pilot(
    seed_start: u64,
    seed_end_exclusive: u64,
    mode: BudgetMode,
    include_unpreserved_plant: bool,
    protocol_blake3: &str,
) -> PilotReport {
    assert!(
        seed_end_exclusive > seed_start,
        "seed range must be non-empty"
    );

    let mut fixtures = Vec::with_capacity((seed_end_exclusive - seed_start) as usize);
    for seed in seed_start..seed_end_exclusive {
        let fx = if include_unpreserved_plant && seed == seed_start {
            planted_unpreserved_feature_fixture()
        } else {
            let f = generate_seeded_fixture(seed);
            validate_fixture(&f, 1000).expect("generated fixture must satisfy protocol invariants");
            f
        };
        fixtures.push(evaluate_fixture(&fx, mode));
    }

    // For `--mutant mean-instead-of-max`, also evaluate the planted T=1 two-pair fixture if the
    // requested seed range didn't already trigger a violation, ensuring the mutant is always caught.
    if mode == BudgetMode::MutantMeanOverRelated
        && !fixtures.iter().any(|e| e.chance_violated || e.exp_violated)
    {
        let fx = planted_mean_vs_max_fixture();
        fixtures.push(evaluate_fixture(&fx, mode));
    }

    let count = fixtures.len();
    let count_rat = Rat::from_i64(count as i64);

    let chance_violations = fixtures.iter().filter(|e| e.chance_violated).count();
    let expectation_violations = fixtures.iter().filter(|e| e.exp_violated).count();
    let total_violations = fixtures
        .iter()
        .filter(|e| e.chance_violated || e.exp_violated)
        .count();
    let first_violating_seed = fixtures
        .iter()
        .find(|e| e.chance_violated || e.exp_violated)
        .map(|e| e.seed);

    let t01 = rat(1, 100);
    let t02 = rat(2, 100);
    let t05 = rat(5, 100);
    let budget_below_0_01_count = fixtures.iter().filter(|e| e.sum_eps < t01).count();
    let budget_below_0_02_count = fixtures.iter().filter(|e| e.sum_eps < t02).count();
    let budget_below_0_05_count = fixtures.iter().filter(|e| e.sum_eps < t05).count();

    let mut eps_sorted: Vec<Rat> = fixtures.iter().map(|e| e.sum_eps.clone()).collect();
    eps_sorted.sort();
    let mut cslack_sorted: Vec<Rat> = fixtures.iter().map(|e| e.chance_slack.clone()).collect();
    cslack_sorted.sort();
    let mut eslack_sorted: Vec<Rat> = fixtures.iter().map(|e| e.exp_slack.clone()).collect();
    eslack_sorted.sort();

    let controls = run_negative_controls();
    let all_controls_caught = controls.iter().all(|c| c.caught);
    let falsifier_holds = total_violations > 0;
    let verdict = if falsifier_holds {
        "falsifier-holds".to_owned()
    } else {
        "falsifier-rejected".to_owned()
    };

    let summary = PilotSummary {
        seed_start,
        seed_end_exclusive,
        fixture_count: count,
        mode,
        chance_violations,
        expectation_violations,
        total_violations,
        first_violating_seed,
        budget_below_0_01_count,
        budget_below_0_02_count,
        budget_below_0_05_count,
        budget_below_0_01_share: r_div(&Rat::from_i64(budget_below_0_01_count as i64), &count_rat),
        budget_below_0_02_share: r_div(&Rat::from_i64(budget_below_0_02_count as i64), &count_rat),
        budget_below_0_05_share: r_div(&Rat::from_i64(budget_below_0_05_count as i64), &count_rat),
        sum_eps_min: eps_sorted.first().cloned().unwrap_or_else(Rat::zero),
        sum_eps_median: sorted_quantile(&eps_sorted, 1, 2),
        sum_eps_p90: sorted_quantile(&eps_sorted, 9, 10),
        sum_eps_max: eps_sorted.last().cloned().unwrap_or_else(Rat::zero),
        chance_slack_min: cslack_sorted.first().cloned().unwrap_or_else(Rat::zero),
        chance_slack_median: sorted_quantile(&cslack_sorted, 1, 2),
        chance_slack_p90: sorted_quantile(&cslack_sorted, 9, 10),
        chance_slack_max: cslack_sorted.last().cloned().unwrap_or_else(Rat::zero),
        exp_slack_min: eslack_sorted.first().cloned().unwrap_or_else(Rat::zero),
        exp_slack_median: sorted_quantile(&eslack_sorted, 1, 2),
        exp_slack_p90: sorted_quantile(&eslack_sorted, 9, 10),
        exp_slack_max: eslack_sorted.last().cloned().unwrap_or_else(Rat::zero),
        all_controls_caught,
        falsifier_holds,
        verdict,
    };

    PilotReport {
        protocol_path: PROTOCOL_PATH.to_owned(),
        protocol_blake3: protocol_blake3.to_owned(),
        summary,
        controls,
        fixtures,
    }
}

// ---------------------------------------------------------------------------
// Canonical D0 JSON & Markdown rendering
// ---------------------------------------------------------------------------

impl Canonical for ControlOutcome {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("caught", self.caught)?;
            o.str("description", &self.description)?;
            o.str("exact_p_b", &self.exact_p_b.to_slash_string())?;
            o.str("id", &self.id)?;
            o.str("reported_budget", &self.reported_budget.to_slash_string())?;
            o.str("reported_lb", &self.reported_lb.to_slash_string())?;
            o.int53("violations", self.violations as i64)?;
            o.int53("witness_seed", self.witness_seed as i64)?;
            Ok(())
        })
    }
}

impl Canonical for FixtureEval {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("accept_kind", &self.accept_kind)?;
            o.str("chance_lb", &self.chance_lb.to_slash_string())?;
            o.str("chance_slack", &self.chance_slack.to_slash_string())?;
            o.bool("chance_violated", self.chance_violated)?;
            match &self.claim_threshold {
                Some(thr) => o.str("claim_threshold", &thr.to_slash_string())?,
                None => o.null("claim_threshold")?,
            }
            match self.claim_transported {
                Some(b) => o.bool("claim_transported", b)?,
                None => o.null("claim_transported")?,
            }
            o.str("e_a", &self.e_a.to_slash_string())?;
            o.str("e_b", &self.e_b.to_slash_string())?;
            o.str("exp_abs_diff", &self.exp_abs_diff.to_slash_string())?;
            o.str("exp_bound", &self.exp_bound.to_slash_string())?;
            o.str("exp_slack", &self.exp_slack.to_slash_string())?;
            o.bool("exp_violated", self.exp_violated)?;
            o.int53("horizon", self.horizon as i64)?;
            match &self.ka_tag {
                Some(tag) => o.str("ka_tag", tag)?,
                None => o.null("ka_tag")?,
            }
            o.int53("n_a", self.n_a as i64)?;
            o.int53("n_b", self.n_b as i64)?;
            o.str("name", &self.name)?;
            o.int53("num_labels", self.num_labels as i64)?;
            o.str("p_a", &self.p_a.to_slash_string())?;
            o.str("p_b", &self.p_b.to_slash_string())?;
            o.str(
                "perturbation_step",
                &self.perturbation_step.to_slash_string(),
            )?;
            o.str("reward_bound_b", &self.reward_bound_b.to_slash_string())?;
            o.int53("seed", self.seed as i64)?;
            o.array("step_eps", |a| {
                for eps in &self.step_eps {
                    a.push_str(&eps.to_slash_string());
                }
                Ok(())
            })?;
            o.str("sum_eps", &self.sum_eps.to_slash_string())?;
            Ok(())
        })
    }
}

impl Canonical for PilotSummary {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.bool("all_controls_caught", self.all_controls_caught)?;
            o.int53(
                "budget_below_0_01_count",
                self.budget_below_0_01_count as i64,
            )?;
            o.str(
                "budget_below_0_01_share",
                &self.budget_below_0_01_share.to_slash_string(),
            )?;
            o.int53(
                "budget_below_0_02_count",
                self.budget_below_0_02_count as i64,
            )?;
            o.str(
                "budget_below_0_02_share",
                &self.budget_below_0_02_share.to_slash_string(),
            )?;
            o.int53(
                "budget_below_0_05_count",
                self.budget_below_0_05_count as i64,
            )?;
            o.str(
                "budget_below_0_05_share",
                &self.budget_below_0_05_share.to_slash_string(),
            )?;
            o.str("chance_slack_max", &self.chance_slack_max.to_slash_string())?;
            o.str(
                "chance_slack_median",
                &self.chance_slack_median.to_slash_string(),
            )?;
            o.str("chance_slack_min", &self.chance_slack_min.to_slash_string())?;
            o.str("chance_slack_p90", &self.chance_slack_p90.to_slash_string())?;
            o.int53("chance_violations", self.chance_violations as i64)?;
            o.str("exp_slack_max", &self.exp_slack_max.to_slash_string())?;
            o.str("exp_slack_median", &self.exp_slack_median.to_slash_string())?;
            o.str("exp_slack_min", &self.exp_slack_min.to_slash_string())?;
            o.str("exp_slack_p90", &self.exp_slack_p90.to_slash_string())?;
            o.int53("expectation_violations", self.expectation_violations as i64)?;
            o.bool("falsifier_holds", self.falsifier_holds)?;
            match self.first_violating_seed {
                Some(s) => o.int53("first_violating_seed", s as i64)?,
                None => o.null("first_violating_seed")?,
            }
            o.int53("fixture_count", self.fixture_count as i64)?;
            o.str("mode", self.mode.as_str())?;
            o.int53("seed_end_exclusive", self.seed_end_exclusive as i64)?;
            o.int53("seed_start", self.seed_start as i64)?;
            o.str("sum_eps_max", &self.sum_eps_max.to_slash_string())?;
            o.str("sum_eps_median", &self.sum_eps_median.to_slash_string())?;
            o.str("sum_eps_min", &self.sum_eps_min.to_slash_string())?;
            o.str("sum_eps_p90", &self.sum_eps_p90.to_slash_string())?;
            o.int53("total_violations", self.total_violations as i64)?;
            o.str("verdict", &self.verdict)?;
            Ok(())
        })
    }
}

impl Canonical for PilotReport {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("arithmetic", "exact-rational-bigint")?;
            o.str("bead", BEAD_ID)?;
            o.array("controls", |a| {
                for ctrl in &self.controls {
                    a.push_term(ctrl)?;
                }
                Ok(())
            })?;
            o.str("determinism", "D0")?;
            o.str("evidence_class", "Tested")?;
            o.array("fixtures", |a| {
                for fx in &self.fixtures {
                    a.push_term(fx)?;
                }
                Ok(())
            })?;
            o.str("integrated_gate", INTEGRATED_GATE)?;
            o.str("kill_gate", KILL_GATE)?;
            o.array("limits", |a| {
                a.push_str("Finite-state discrete-time Markov fixtures with label-equality relation R only (no continuous dynamics or physics).");
                a.push_str("Evidence class is Tested for no violation on the 200 finite fixtures; proves nothing about physical transfer (covered by N25e-04 tray stage).");
                a.push_str("No product proposer or bundle checker code (N25e-02 and N25e-03 are gated downstream beads).");
                Ok(())
            })?;
            o.str("pilot_id", PILOT_ID)?;
            o.str("protocol_blake3", &self.protocol_blake3)?;
            o.str("protocol_path", &self.protocol_path)?;
            o.str("schema", "frob.pilot.coupling_budget/1")?;
            o.member_term("summary", &self.summary)?;
            Ok(())
        })
    }
}

/// Render `PilotReport` to canonical D0 JSON bytes (with trailing newline) and its BLAKE3 hex digest.
#[must_use]
pub fn render_pilot_json(report: &PilotReport) -> (String, String) {
    let mut text = canon::to_canonical(report)
        .expect("canonical pilot JSON")
        .as_str()
        .to_owned();
    text.push('\n');
    let digest = hash_blob(text.as_bytes()).to_hex();
    (text, digest)
}

/// Render `docs/pilots/coupling_budget.md` deterministically (D0) from `report`.
#[must_use]
pub fn render_pilot_report_markdown(report: &PilotReport, receipt_blake3: &str) -> String {
    let s = &report.summary;
    let f0 = report.fixtures.iter().find(|f| f.seed == 0);
    let f1 = report.fixtures.iter().find(|f| f.seed == 1);

    let kill_reading = if let Some(seed) = s.first_violating_seed {
        format!("violated bound on fixture seed {seed} (triggers first clause of `KILL-COUPLING`)")
    } else {
        "no violated bound (0 of 200 violated for chance and expectation bounds)".to_owned()
    };

    let mut out = String::new();
    out.push_str("# Coupling-Budget Pilot Report (`PILOT-COUPLING-01`, `N25e-01`)\n\n");
    out.push_str(&format!("- **Pilot ID:** `{PILOT_ID}`\n"));
    out.push_str(&format!("- **Bead:** `{BEAD_ID}` (`WP-66`, `M4`)\n"));
    out.push_str(&format!(
        "- **Integrated gate (pilot reading):** `{INTEGRATED_GATE}`\n"
    ));
    out.push_str(&format!(
        "- **Kill gate:** `{KILL_GATE}` (M4 finite clause `N25ex-01`; M8 tray clause `N25e-06`)\n"
    ));
    out.push_str(&format!(
        "- **Frozen protocol:** `{}` (`{}`)\n",
        report.protocol_path, report.protocol_blake3
    ));
    out.push_str(&format!("- **Canonical JSON receipt:** `blake3:{receipt_blake3}` (`D0`, exact rational arithmetic)\n"));
    out.push_str("- **Evidence class:** `Tested` for \"no violation on 200 finite Markov fixtures\" (proves nothing about physical transfer; tray stage is `N25e-04`).\n\n");

    out.push_str("## 1. Falsifier, Outcome, and First Reading of `KILL-COUPLING`\n\n");
    out.push_str("- **Frozen falsifier:** one transported bound of 200 violated by the exact target value (`LB_chance > P_B(accept)` or `|E_B - E_A| > B * sum_eps`).\n");
    out.push_str(&format!("- **Outcome:** **`{}`** (`chance_violations = {}`, `expectation_violations = {}`, `total_violations = {}` across `{}` fixtures, seeds `{}..{}`).\n",
        s.verdict, s.chance_violations, s.expectation_violations, s.total_violations, s.fixture_count, s.seed_start, s.seed_end_exclusive));
    out.push_str(&format!(
        "- **First reading of `KILL-COUPLING` (M4 `N25ex-01`, M8 `N25e-06`):** {kill_reading}.\n\n"
    ));

    out.push_str("## 2. Stated Benefit Ceiling and Slack-Threshold Evidence\n\n");
    out.push_str("- **Ceiling (stated before measurement):** the budget helps only when `sum_eps` is smaller than the claim's slack; it saves one qualification study per transported skill whose `sum_eps` is below the claim slack and **no simulation time** (`none on speed`).\n\n");
    out.push_str("| Claim slack threshold | Fixtures with `sum_eps < threshold` | Exact share | Decimal share |\n");
    out.push_str("|---|---:|---|---:|\n");
    out.push_str(&format!(
        "| `0.01` (`1/100`) | {} / {} | `{}` | `{}` |\n",
        s.budget_below_0_01_count,
        s.fixture_count,
        s.budget_below_0_01_share,
        format_decimal(&s.budget_below_0_01_share, 4)
    ));
    out.push_str(&format!(
        "| `0.02` (`1/50`) | {} / {} | `{}` | `{}` |\n",
        s.budget_below_0_02_count,
        s.fixture_count,
        s.budget_below_0_02_share,
        format_decimal(&s.budget_below_0_02_share, 4)
    ));
    out.push_str(&format!(
        "| `0.05` (`1/20`) | {} / {} | `{}` | `{}` |\n\n",
        s.budget_below_0_05_count,
        s.fixture_count,
        s.budget_below_0_05_share,
        format_decimal(&s.budget_below_0_05_share, 4)
    ));

    out.push_str("## 3. Distribution of Coupling Budget and Slack (`200` Fixtures)\n\n");
    out.push_str("| Quantity | Min | Median | P90 | Max |\n");
    out.push_str("|---|---:|---:|---:|---:|\n");
    out.push_str(&format!(
        "| `sum_eps` | `{}` ({}) | `{}` ({}) | `{}` ({}) | `{}` ({}) |\n",
        s.sum_eps_min,
        format_decimal(&s.sum_eps_min, 4),
        s.sum_eps_median,
        format_decimal(&s.sum_eps_median, 4),
        s.sum_eps_p90,
        format_decimal(&s.sum_eps_p90, 4),
        s.sum_eps_max,
        format_decimal(&s.sum_eps_max, 4),
    ));
    out.push_str(&format!(
        "| Chance slack `P_B - LB` | `{}` ({}) | `{}` ({}) | `{}` ({}) | `{}` ({}) |\n",
        s.chance_slack_min,
        format_decimal(&s.chance_slack_min, 4),
        s.chance_slack_median,
        format_decimal(&s.chance_slack_median, 4),
        s.chance_slack_p90,
        format_decimal(&s.chance_slack_p90, 4),
        s.chance_slack_max,
        format_decimal(&s.chance_slack_max, 4),
    ));
    out.push_str(&format!(
        "| Expectation slack `B*sum_eps - |E_B - E_A|` | `{}` ({}) | `{}` ({}) | `{}` ({}) | `{}` ({}) |\n\n",
        s.exp_slack_min,
        format_decimal(&s.exp_slack_min, 4),
        s.exp_slack_median,
        format_decimal(&s.exp_slack_median, 4),
        s.exp_slack_p90,
        format_decimal(&s.exp_slack_p90, 4),
        s.exp_slack_max,
        format_decimal(&s.exp_slack_max, 4),
    ));

    out.push_str("## 4. Known-Answer Fixtures (`augur-late-01`, `augur-late-02`)\n\n");
    if let Some(r0) = f0 {
        out.push_str(&format!(
            "- **Fixture 0 (`{KA_TAG_REVERSAL}`, two-outcome reversal):** `sum_eps = {}` (`{}`), `P_A = {}`, transported `LB = {}` (`{}`), exact `P_B = {}` (`{}`), chance slack `{}`, claim `>= 95/100` transported = `{}`.\n",
            r0.sum_eps,
            format_decimal(&r0.sum_eps, 2),
            r0.p_a,
            r0.chance_lb,
            format_decimal(&r0.chance_lb, 2),
            r0.p_b,
            format_decimal(&r0.p_b, 2),
            r0.chance_slack,
            r0.claim_transported.unwrap_or(false),
        ));
    }
    if let Some(r1) = f1 {
        out.push_str(&format!(
            "- **Fixture 1 (`{KA_TAG_CHAIN}`, ten-step chain):** `sum_eps = {}` (`{}`), `P_A = {}`, transported `LB = {}` (`{}`), exact `P_B = {}` (`>= 0.96`, holds = `{}`), chance slack `{}`.\n\n",
            r1.sum_eps,
            format_decimal(&r1.sum_eps, 2),
            r1.p_a,
            r1.chance_lb,
            format_decimal(&r1.chance_lb, 2),
            format_decimal(&r1.p_b, 6),
            !r1.chance_violated,
            format_decimal(&r1.chance_slack, 6),
        ));
    }

    out.push_str("## 5. Negative Controls (Falsifier Power)\n\n");
    out.push_str("| Control | Witness seed | Reported budget | Reported `LB` | Exact `P_B` | Violations | Caught |\n");
    out.push_str("|---|---:|---|---|---|---:|---|\n");
    for c in &report.controls {
        out.push_str(&format!(
            "| `{}` | {} | `{}` | `{}` | `{}` | {} | `{}` |\n",
            c.id,
            c.witness_seed,
            c.reported_budget,
            c.reported_lb,
            c.exact_p_b,
            c.violations,
            c.caught
        ));
    }
    out.push_str(&format!(
        "\nAll controls caught: `{}`.\n",
        s.all_controls_caught
    ));
    out
}
