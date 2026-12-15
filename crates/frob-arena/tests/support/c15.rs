//! C-15 reference shared by the law suite and the host known answers.
//! The production endpoints are a separate BD-124 binding.
use std::sync::OnceLock;

pub const GRID: u128 = 1 << 32;
const MASS: u128 = 1 << 74;

// Compare Pr[X >= k] with 1/tail. Scale the binomial PMF by its
// largest term. Both outward recurrences have ratios at most one,
// so terms stay <= MASS and products fit in 74 + 8 + 32 bits.
fn below(n: u128, k: u128, p: u128, tail: u128) -> bool {
    let q = GRID - p;
    let mode = (n + 1) * p / GRID;
    let mut sums = [[0_u128; 2]; 2];
    let mut term = [MASS; 2];
    let mut push = |j: u128, t: [u128; 2]| {
        let s = &mut sums[usize::from(j >= k)];
        s[0] += t[0];
        s[1] += t[1];
    };
    let next = |[lo, hi]: [u128; 2], a: u128, b: u128| [lo * a / b, (hi * a).div_ceil(b)];
    push(mode, term);
    for j in (1..=mode).rev() {
        term = next(term, j * q, (n + 1 - j) * p);
        push(j - 1, term);
    }
    term = [MASS; 2];
    for j in mode..n {
        term = next(term, (n - j) * p, (j + 1) * q);
        push(j + 1, term);
    }
    let [rest, upper] = sums;
    if (tail - 1) * upper[1] < rest[0] {
        return true;
    }
    assert!(
        (tail - 1) * upper[0] > rest[1],
        "unresolved tail n={n} k={k} p={p}/{GRID}"
    );
    false
}

fn lower(n: u32, k: u32, tail: u128) -> [u128; 2] {
    assert!((1..=256).contains(&n) && k <= n && matches!(tail, 40 | 80));
    if k == 0 {
        return [0, 0];
    }
    let (mut l, mut h) = (0, GRID);
    while h - l > 1 {
        let m = (l + h) / 2;
        if below(n.into(), k.into(), m, tail) {
            l = m
        } else {
            h = m
        }
    }
    [l, h]
}

pub fn radius(n: u32, tail: u128) -> [u128; 2] {
    let [lo, hi] = lower(n, n, tail);
    [GRID - hi, GRID - lo]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Prefer,
    Inferior,
    Tie,
    Inconclusive,
}

pub struct Rule {
    lower: Vec<[u128; 2]>,
}
impl Rule {
    pub fn new(n: u32, tail: u128) -> Self {
        Self {
            lower: (0..=n).map(|k| lower(n, k, tail)).collect(),
        }
    }
    pub fn brackets(&self) -> &[[u128; 2]] {
        &self.lower
    }
    pub fn verdict(&self, a: usize, b: usize) -> Verdict {
        let n = self.lower.len() - 1;
        assert!(a + b <= n);
        // Each endpoint shifted up by one to keep the arithmetic unsigned.
        let endpoint =
            |i: usize, j: usize| [0, 1].map(|k| 20 * (self.lower[i][k] + self.lower[n - j][k]));
        let x = endpoint(b, a);
        let y = endpoint(a, b);
        if x[0] > 21 * GRID {
            return Verdict::Prefer;
        }
        if y[0] > 21 * GRID {
            return Verdict::Inferior;
        }
        if x[0].min(y[0]) >= 19 * GRID {
            return Verdict::Tie;
        }
        assert!(
            x[1].max(y[1]) <= 21 * GRID && x[1].min(y[1]) < 19 * GRID,
            "unresolved margin n={n} a={a} b={b} x={x:?} y={y:?}"
        );
        Verdict::Inconclusive
    }
    pub fn tally(&self) -> [usize; 4] {
        let mut counts = [0; 4];
        for a in 0..self.lower.len() {
            for b in 0..self.lower.len() - a {
                counts[self.verdict(a, b) as usize] += 1;
            }
        }
        counts
    }
}

pub fn first_tie() -> u32 {
    static FIRST: OnceLock<u32> = OnceLock::new();
    *FIRST.get_or_init(|| {
        (1..=256)
            .find(|&n| Rule::new(n, 80).tally()[2] != 0)
            .expect("tie in the declared search range")
    })
}

pub struct Stream(pub u64);
impl Stream {
    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

// Exact one-sided symmetric tail cut at a single look. The first
// count still in the rejection region is one above the last j visited.
fn cut(n: u32) -> u32 {
    let (mut term, mut tail) = (1_u128, 0_u128);
    for j in (0..=n).rev() {
        tail += term;
        if 20 * tail > 1_u128 << n {
            return j + 1;
        }
        term = term * u128::from(j) / u128::from(n - j + 1);
    }
    0
}

#[derive(Debug, Clone, Copy)]
pub struct Calibration {
    pub anytime: u32,
    pub peeking: u32,
    pub hindsight: u32,
}

// Each row is the minimum wins for 5^w 3^(n-w) >= 20 * 4^n.
// Carry the boundary product, or the all-win product before the
// boundary exists. At the next look either one more loss suffices or
// one more win is necessary. Bracket both comparisons in units of 2^-96.
fn crossing_counts() -> [u32; 500] {
    const ONE: u128 = 1 << 96;
    let (mut lo, mut hi, mut wins) = (ONE, ONE, 0_u32);
    std::array::from_fn(|i| {
        let factor = if lo * 3 >= 80 * ONE {
            3
        } else {
            assert!(hi * 3 < 80 * ONE, "uncertain loss boundary at {i}");
            wins += 1;
            5
        };
        lo = lo * factor / 4;
        hi = (hi * factor).div_ceil(4);
        if lo >= 20 * ONE {
            wins
        } else {
            assert!(hi < 20 * ONE && wins as usize == i + 1);
            wins + 1
        }
    })
}

pub fn calibrate(seed: u64) -> Calibration {
    let cuts: Vec<_> = (1..=8).map(|i| cut(8 * i)).collect();
    let boundary = crossing_counts();
    let all_wins = (1..=500)
        .find(|&n| boundary[n - 1] as usize <= n)
        .expect("all-win path reaches the threshold");
    let mut counts = Calibration {
        anytime: 0,
        peeking: 0,
        hindsight: 0,
    };
    for i in 0..10_000_u64 {
        let mut stream = Stream(seed.wrapping_add(i * 500 * 0x10001));
        let (mut crossed, mut peek, mut wins) = (false, false, 0_u32);
        for (index, &threshold) in boundary.iter().enumerate() {
            let j = index + 1;
            wins += u32::from(stream.draw() >> 63 == 1);
            crossed |= wins >= threshold;
            if j <= 64 && j % 8 == 0 {
                peek |= wins >= cuts[j / 8 - 1];
            }
        }
        counts.anytime += u32::from(crossed);
        counts.peeking += u32::from(peek);
        // The hindsight control skips every losing bet.
        counts.hindsight += u32::from(wins as usize >= all_wins);
    }
    counts
}

// Exact odds with p0=1/20. The alternative is either 3/10 or 1/2.
// For a clean outcome the ratios are 19/14 and 19/10 respectively.
pub fn odds(n: u32, k: u32, half: bool, invert: bool) -> (u128, u128) {
    assert!(k <= n && n <= 30);
    let (clean, bad) = if half { (10_u128, 10_u128) } else { (14, 6) };
    let (a, b) = if invert {
        (bad.pow(k), 1)
    } else {
        (1, bad.pow(k))
    };
    (19_u128.pow(n - k) * a, clean.pow(n - k) * b)
}
pub fn promotion(k: u32, level: u128, half: bool, invert: bool) -> Option<u32> {
    assert!(k <= 2 && matches!(level, 10 | 100));
    (k..=30).find(|&n| {
        let (a, b) = odds(n, k, half, invert);
        a / b >= level
    })
}

// Accumulate in units of alpha, reducing after every request. Check
// the proposed closed form independently by cross multiplication.
pub fn spend(m: u32, constant: bool) -> Option<(u128, u128)> {
    let (mut x, mut y) = (0, 1);
    for i in 1..=u128::from(m) {
        let d = if constant { 1 } else { i * (i + 1) };
        (x, y) = (x * d + y, y * d);
        if x >= y || x * (i + 1) != i * y {
            return None;
        }
        let (mut a, mut b) = (x, y);
        while b != 0 {
            (a, b) = (b, a % b)
        }
        x /= a;
        y /= a;
    }
    Some((x, 20 * y))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Mixed,
    Unreachable(u32),
    Uncontrolled,
    Span,
    Address,
    Envelope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    D0,
    D1,
    Uncontrolled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    World,
    Event,
    Training,
}

#[derive(Clone, Copy)]
pub struct Study {
    pub fixed: Option<u32>,
    pub anytime: bool,
    pub sealed: bool,
    pub require_tie: bool,
    pub classes: [Class; 2],
    pub span: Option<u32>,
    pub key: Key,
    pub envelope: [u8; 32],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ignore {
    Nothing,
    Mode,
    Reachability,
    Class,
    Address,
    Envelope,
}

impl Study {
    pub const BASE: Self = Self {
        fixed: None,
        anytime: true,
        sealed: false,
        require_tie: false,
        classes: [Class::D0; 2],
        span: Some(1),
        key: Key::World,
        envelope: [1; 32],
    };
    pub fn admit(self, ignore: Ignore) -> Result<(), Refusal> {
        if ignore != Ignore::Mode && (self.fixed.is_some() == self.anytime || self.sealed) {
            return Err(Refusal::Mixed);
        }
        if ignore != Ignore::Class
            && (self.classes[0] != self.classes[1] || self.classes[0] == Class::Uncontrolled)
        {
            return Err(Refusal::Uncontrolled);
        }
        if self.anytime && self.span.unwrap_or(0) == 0 {
            return Err(Refusal::Span);
        }
        if ignore != Ignore::Address && self.key != Key::World {
            return Err(Refusal::Address);
        }
        if let Some(n) = self.fixed
            && self.require_tie
            && ignore != Ignore::Reachability
            && Rule::new(n, 80).tally()[2] == 0
        {
            return Err(Refusal::Unreachable(first_tie()));
        }
        Ok(())
    }
    pub fn observe(
        &self,
        previous: (u32, u32),
        hash: [u8; 32],
        exceeded: bool,
        ignore: Ignore,
    ) -> Result<(u32, u32), Refusal> {
        if ignore != Ignore::Envelope && hash != self.envelope {
            return Err(Refusal::Envelope);
        }
        Ok((previous.0 + 1, previous.1 + u32::from(exceeded)))
    }
}

pub fn tie_request(n: u32) -> Study {
    Study {
        fixed: Some(n),
        anytime: false,
        require_tie: true,
        ..Study::BASE
    }
}
