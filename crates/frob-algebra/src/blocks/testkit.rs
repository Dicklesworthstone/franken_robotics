//! Reproducible PO-MARROW-05 challenge spaces. Generate actual
//! representations by inducing signs on cyclic stabilizers, taking
//! direct sums, and changing the sign and order of the channel axes.

use super::action::Table;
use super::irreps::Group;
use super::{AlgebraError, Presentation, Result, SignedPermOp, invalid};
use frob_core::id::hash_blob;

pub const PAIRS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LawReport {
    pub shape: Presentation,
    pub pairs: usize,
    pub peak_bits: u32,
    pub basis_maps: usize,
    pub zero_rank: usize,
}

struct Draw {
    key: Vec<u8>,
    bytes: [u8; 32],
    pos: usize,
    page: u64,
}

impl Draw {
    fn new(seed: u64, shape: Presentation, index: usize, side: &str) -> Self {
        let key = format!("frob.po-marrow-05/1/{shape:?}/{seed}/{index}/{side}/").into_bytes();
        Self {
            key,
            bytes: [0; 32],
            pos: 32,
            page: 0,
        }
    }

    fn below(&mut self, n: usize) -> usize {
        loop {
            if self.pos == 32 {
                self.key.extend_from_slice(&self.page.to_le_bytes());
                self.bytes = *hash_blob(&self.key).as_bytes();
                self.key.truncate(self.key.len() - 8);
                self.page += 1;
                self.pos = 0;
            }
            let value = usize::from(self.bytes[self.pos]);
            self.pos += 1;
            if value < 256 - 256 % n {
                return value % n;
            }
        }
    }
    fn sign(&mut self) -> i8 {
        if self.below(2) == 0 { 1 } else { -1 }
    }
}

// A left coset tH has a chosen representative t. If gt = uh, its
// channel is sent to uH with the sign of h. This builds useful signed
// examples even when that sign cannot extend to a character of G.
fn induced(t: &Table, generator: usize, mut sign: i8) -> Result<Vec<SignedPermOp>> {
    let n = t.elements.len();
    let mut subgroup = vec![0];
    let mut g = generator;
    while g != 0 {
        subgroup.push(g);
        g = t.mul[generator][g];
    }
    if subgroup.len() % 2 == 1 {
        sign = 1;
    }
    let mut reps = vec![];
    let mut coset = vec![None; n];
    for i in 0..n {
        if coset[i].is_some() {
            continue;
        }
        let mut value = 1;
        for &h in &subgroup {
            coset[t.mul[i][h]] = Some((reps.len(), value));
            value *= sign;
        }
        reps.push(i);
    }
    t.mul
        .iter()
        .map(|row| {
            let mut p = vec![];
            let mut s = vec![];
            for &j in &reps {
                let (dest, parity) = coset[row[j]].ok_or_else(|| invalid("uncovered coset"))?;
                p.push(dest);
                s.push(parity);
            }
            SignedPermOp::new(p, s)
        })
        .collect()
}

fn channels(
    t: &Table,
    pool: &[Vec<SignedPermOp>],
    rng: &mut Draw,
    dim: usize,
) -> Result<Vec<SignedPermOp>> {
    let mut result = vec![SignedPermOp::identity(dim); t.elements.len()];
    let mut labels: Vec<_> = (0..dim).collect();
    for j in (1..dim).rev() {
        labels.swap(j, rng.below(j + 1));
    }
    let axes: Vec<_> = (0..dim).map(|_| rng.sign()).collect();
    let mut base = 0;
    while base < dim {
        let start = rng.below(pool.len());
        // Include all line characters so even a one-channel remainder
        // can transform nontrivially. Rotate the starting orbit at random.
        let choice = pool[start..]
            .iter()
            .chain(&pool[..start])
            .find(|ops| ops[0].perm.len() <= dim - base)
            .ok_or_else(|| invalid("no fitting channel orbit"))?;
        for (op, part) in result.iter_mut().zip(choice) {
            for (j, &k) in part.perm.iter().enumerate() {
                let (a, b) = (labels[base + j], labels[base + k]);
                op.perm[a] = b;
                op.signs[a] = axes[a] * part.signs[j] * axes[b];
            }
        }
        base += choice[0].perm.len();
    }
    Ok(result)
}

fn trace(op: &SignedPermOp) -> i64 {
    op.perm
        .iter()
        .enumerate()
        .filter(|&(j, k)| j == *k)
        .map(|(i, _)| i64::from(op.signs[i]))
        .sum()
}

/// A repeatable family of challenge spaces shared by the character and
/// aligned-basis tests. Their internal element orders need not coincide.
pub struct SignedChallenges {
    t: Table,
    shape: Presentation,
    seed: u64,
    pool: Vec<Vec<SignedPermOp>>,
    group: Group,
}

pub struct ChannelPair {
    pub input: Vec<SignedPermOp>,
    pub output: Vec<SignedPermOp>,
}

impl SignedChallenges {
    pub fn new(shape: Presentation, seed: u64) -> Result<Self> {
        let t = Table::canonical(shape)?;
        let mut pool = vec![];
        for g in 0..t.elements.len() {
            for sign in [1, -1] {
                pool.push(induced(&t, g, sign)?);
            }
        }
        for ir in super::Irrep::list(shape)
            .into_iter()
            .filter(|ir| ir.dimension() == 1)
        {
            pool.push(
                t.elements
                    .iter()
                    .map(|&g| SignedPermOp::new(vec![0], vec![ir.sign(g)]))
                    .collect::<Result<_>>()?,
            );
        }
        let regular = t.regular(1)?;
        let mut gens: Vec<_> = t.generators.iter().map(|&j| regular[j].clone()).collect();
        if gens.is_empty() {
            gens.push(regular[0].clone());
        }
        let group = Group::generated(&gens).map_err(|e| invalid(&e.to_string()))?;
        if group.order() != t.elements.len() {
            return Err(invalid("challenge group lost elements"));
        }
        Ok(Self {
            t,
            shape,
            seed,
            pool,
            group,
        })
    }

    pub fn group(&self) -> &Group {
        &self.group
    }

    fn canonical_pair(&self, k: usize) -> Result<ChannelPair> {
        let (shape, seed) = (self.shape, self.seed);
        let mut a = Draw::new(seed, shape, k, "in");
        let mut b = Draw::new(seed, shape, k, "out");
        // Cover all 24 dimensions on both sides before randomizing sizes.
        let m = if k < 24 { k + 1 } else { a.below(24) + 1 };
        let l = if k < 24 {
            1 + (7 * k + 11) % 24
        } else {
            b.below(24) + 1
        };
        Ok(ChannelPair {
            input: channels(&self.t, &self.pool, &mut a, m)?,
            output: channels(&self.t, &self.pool, &mut b, l)?,
        })
    }

    fn reordered(&self, ops: &[SignedPermOp]) -> Vec<SignedPermOp> {
        // Left multiplication sends the identity to the element itself.
        self.group
            .elements()
            .iter()
            .map(|g| ops[g.perm[0]].clone())
            .collect()
    }

    /// Both lists are in the order of group().elements().
    pub fn pair(&self, index: usize) -> Result<ChannelPair> {
        let x = self.canonical_pair(index)?;
        Ok(ChannelPair {
            input: self.reordered(&x.input),
            output: self.reordered(&x.output),
        })
    }
}

/// The exact loop shared by the host test and the gate carrier. On
/// disagreement the error contains the full signed input and output.
pub fn run(shape: Presentation, seed: u64) -> Result<LawReport> {
    let cases = SignedChallenges::new(shape, seed)?;
    let characters = cases
        .group()
        .characters()
        .map_err(|e| invalid(&e.to_string()))?;
    let mut report = LawReport {
        shape,
        pairs: 0,
        peak_bits: 0,
        basis_maps: 0,
        zero_rank: 0,
    };
    for k in 0..PAIRS {
        let ChannelPair { input, output } = cases.canonical_pair(k)?;
        let pair = shape.audit(&input, &output).map_err(|e| match e {
            AlgebraError::InvalidRepresentation(msg) => AlgebraError::InvalidRepresentation(
                format!("{shape:?} seed={seed} pair={k} {msg} input={input:?} output={output:?}"),
            ),
            other => other,
        })?;
        // Trace of the rational idempotent is its rank, independently
        // of the signed-orbit basis and of the character decomposition.
        let sum: i64 = input
            .iter()
            .zip(&output)
            .map(|(x, y)| trace(x) * trace(y))
            .sum();
        let count = characters
            .count(&cases.reordered(&input), &cases.reordered(&output))
            .map_err(|e| invalid(&format!("{shape:?} seed={seed} pair={k}: {e}")))?;
        if sum != (pair.reynolds_rank * cases.group().order()) as i64
            || count.free_parameters != pair.weight_count
            || count.bias_parameters != pair.bias_count
            || count.reynolds_rank != pair.reynolds_rank
            || pair.weight_count != pair.reynolds_rank
        {
            return Err(invalid(&format!(
                "Reynolds trace {shape:?} seed={seed} pair={k} input={input:?} output={output:?}"
            )));
        }
        report.pairs += 1;
        report.basis_maps += pair.weight_count;
        report.peak_bits = report
            .peak_bits
            .max(pair.peak_coefficient_bits)
            .max(characters.peak_coefficient_bits());
        report.zero_rank += usize::from(pair.weight_count == 0);
    }
    Ok(report)
}
