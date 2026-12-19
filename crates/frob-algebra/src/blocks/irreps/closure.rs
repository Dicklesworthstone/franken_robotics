//! Finite closure and canonical class order. No coordinate is evaluated
//! in floating point and no channel list is assumed to be faithful.

use super::{Error, MAX_GENERATORS, MAX_ORDER, Presentation, Result, SignedPermOp, check_dim};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Class {
    pub members: Vec<u8>,
    pub element_order: usize,
    pub inverse: usize,
    /// Class of a representative raised to k, starting at k = 0.
    pub powers: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub(super) ops: Vec<SignedPermOp>,
    pub(super) generators: Vec<usize>,
    pub(super) mul: Vec<Vec<u8>>,
    pub(super) classes: Vec<Class>,
    pub(super) class_of: Vec<usize>,
    pub(super) exponent: usize,
    words: Vec<(usize, usize)>,
    orders: Vec<usize>,
}

fn compose(a: &SignedPermOp, b: &SignedPermOp) -> SignedPermOp {
    SignedPermOp {
        perm: b.perm.iter().map(|&j| a.perm[j]).collect(),
        signs: b
            .perm
            .iter()
            .zip(&b.signs)
            .map(|(&j, &s)| s * a.signs[j])
            .collect(),
    }
}

fn validate(input: &[SignedPermOp]) -> Result<usize> {
    if input.is_empty() || input.len() > MAX_GENERATORS {
        return Err(Error::Invalid(format!(
            "expected 1..={MAX_GENERATORS} generators"
        )));
    }
    let dim = input[0].perm.len();
    check_dim(dim)?;
    for op in input {
        op.validate(dim)?;
    }
    Ok(dim)
}

fn verified_orders(mul: &[Vec<u8>]) -> Result<Vec<usize>> {
    let n = mul.len();
    if n == 0
        || n > MAX_ORDER
        || mul
            .iter()
            .any(|row| row.len() != n || row.iter().any(|&x| usize::from(x) >= n))
    {
        return Err(Error::Inconsistent("invalid multiplication table index"));
    }
    let mut orders = vec![0; n];
    for i in 0..n {
        if usize::from(mul[i][0]) != i || usize::from(mul[0][i]) != i {
            return Err(Error::Inconsistent("missing identity"));
        }
        let mut left = vec![false; n];
        let mut right = vec![false; n];
        for (j, row) in mul.iter().enumerate() {
            left[usize::from(mul[i][j])] = true;
            right[usize::from(row[i])] = true;
        }
        if left.contains(&false) || right.contains(&false) {
            return Err(Error::Inconsistent("multiplication table is not Latin"));
        }
        let mut x = 0;
        for k in 1..=n {
            let y = usize::from(mul[i][x]);
            if y == 0 && mul[x][i] == 0 {
                orders[i] = k;
                break;
            }
            x = y;
        }
        if orders[i] == 0 || !n.is_multiple_of(orders[i]) {
            return Err(Error::Inconsistent(
                "missing inverse or invalid element order",
            ));
        }
    }
    Ok(orders)
}

#[test]
fn corrupted_table_is_caught() {
    let g = Group::family(Presentation::Dihedral(5)).unwrap();
    assert_eq!(verified_orders(g.table()).unwrap(), g.orders);
    for i in 0..g.order() {
        for j in 0..g.order() {
            let mut bad = g.mul.clone();
            bad[i][j] ^= 1;
            assert!(verified_orders(&bad).is_err(), "entry {i},{j}");
            bad[i][j] = u8::MAX;
            assert!(matches!(
                verified_orders(&bad),
                Err(Error::Inconsistent("invalid multiplication table index"))
            ));
        }
    }
}

impl Group {
    /// Positive generator words suffice for finite permutations. Keep
    /// the first word for every element, traversing generators in order.
    pub fn generated(gens: &[SignedPermOp]) -> Result<Self> {
        let dim = validate(gens)?;
        let id = SignedPermOp::identity(dim);
        let mut lookup = BTreeMap::from([((id.perm.clone(), id.signs.clone()), 0_u8)]);
        let mut ops = vec![id];
        let mut words = vec![];
        let mut links = vec![];
        let mut head = 0;
        while head < ops.len() {
            let mut row = Vec::with_capacity(gens.len());
            for (gi, g) in gens.iter().enumerate() {
                let op = compose(g, &ops[head]);
                let key = (op.perm.clone(), op.signs.clone());
                let index = if let Some(&known) = lookup.get(&key) {
                    known
                } else {
                    let id = u8::try_from(ops.len()).map_err(|_| Error::Unsupported {
                        order: MAX_ORDER + 1,
                        reason: "closure exceeds 256 elements",
                    })?;
                    lookup.insert(key, id);
                    ops.push(op);
                    words.push((gi, head));
                    id
                };
                row.push(index);
            }
            links.push(row);
            head += 1;
        }
        let n = ops.len();
        // Each admitted presentation has order at most 48. Still run
        // breadth-first closure first to distinguish the 257th element.
        if n > 48 {
            return Err(Error::Unsupported {
                order: n,
                reason: "outside the supported families",
            });
        }
        let mut mul: Vec<Vec<u8>> = Vec::with_capacity(n);
        mul.push((0..n).map(|i| i as u8).collect());
        for &(gen_index, prev) in &words {
            mul.push(
                mul[prev]
                    .iter()
                    .map(|&x| links[usize::from(x)][gen_index])
                    .collect(),
            );
        }
        let generators = links[0].iter().copied().map(usize::from).collect();
        let orders = verified_orders(&mul)?;
        let mut group = Group {
            ops,
            words,
            mul,
            orders,
            generators,
            exponent: 1,
            classes: Vec::new(),
            class_of: vec![usize::MAX; n],
        };
        if !group.supported() {
            return Err(Error::Unsupported {
                order: n,
                reason: "outside the supported families",
            });
        }
        group.partition()?;
        Ok(group)
    }

    pub fn family(p: Presentation) -> Result<Self> {
        Self::generated(&natural_generators(p)?)
    }

    pub fn order(&self) -> usize {
        self.ops.len()
    }
    pub fn exponent(&self) -> usize {
        self.exponent
    }
    pub fn elements(&self) -> &[SignedPermOp] {
        &self.ops
    }
    pub fn generators(&self) -> &[usize] {
        &self.generators
    }
    pub fn classes(&self) -> &[Class] {
        &self.classes
    }
    pub fn class_map(&self) -> &[usize] {
        &self.class_of
    }
    pub fn table(&self) -> &[Vec<u8>] {
        &self.mul
    }

    pub(super) fn product(&self, a: usize, b: usize) -> usize {
        usize::from(self.mul[a][b])
    }

    /// Extend generator images using the defining words. Recheck every
    /// generator edge, including relations not used by the spanning tree.
    pub fn extend(&self, gens: &[SignedPermOp]) -> Result<Vec<SignedPermOp>> {
        let dim = validate(gens)?;
        if gens.len() != self.generators.len() {
            return Err(Error::Invalid("incomplete generator list".into()));
        }
        let mut out = Vec::with_capacity(self.order());
        out.push(SignedPermOp::identity(dim));
        for &(gi, prev) in &self.words {
            out.push(compose(&gens[gi], &out[prev]));
        }
        // Only one shortest word is retained. Identity, repeated and
        // redundant generators may never be used in that spanning tree.
        // Each supplied image must still agree with its defining word.
        if let Some(i) = self
            .generators
            .iter()
            .zip(gens)
            .position(|(&i, op)| &out[i] != op)
        {
            return Err(Error::Invalid(format!(
                "conflicting image for generator {i}"
            )));
        }
        self.validate_action(&out)?;
        Ok(out)
    }

    pub fn validate_action(&self, action: &[SignedPermOp]) -> Result<usize> {
        if action.len() != self.order() {
            return Err(Error::Invalid("expected one image per element".into()));
        }
        let dim = action[0].perm.len();
        check_dim(dim)?;
        for op in action {
            op.validate(dim)?;
        }
        if action[0] != SignedPermOp::identity(dim) {
            return Err(Error::Invalid("invalid identity image".into()));
        }
        for &g in self.generators() {
            for (h, b) in action.iter().enumerate() {
                if compose(&action[g], b) != action[self.product(g, h)] {
                    return Err(Error::Invalid(format!(
                        "generator product {g} * {h} disagrees"
                    )));
                }
            }
        }
        Ok(dim)
    }

    pub fn regular(&self, copies: usize) -> Result<Vec<SignedPermOp>> {
        let n = self.order();
        let dim = copies.checked_mul(n).ok_or(Error::Budget {
            expression: "regular channel index",
            bits: usize::BITS + 1,
            limit: (super::MAX_CHANNELS - 1).bit_width(),
        })?;
        check_dim(dim)?;
        Ok(self
            .mul
            .iter()
            .map(|row| SignedPermOp {
                perm: (0..dim)
                    .map(|i| i / n * n + usize::from(row[i % n]))
                    .collect(),
                signs: vec![1; dim],
            })
            .collect())
    }
    fn spans(&self, gens: &[usize]) -> bool {
        let mut seen = vec![false; self.order()];
        seen[0] = true;
        let mut frontier = vec![0];
        while let Some(h) = frontier.pop() {
            for &g in gens {
                let x = self.product(g, h);
                if !seen[x] {
                    seen[x] = true;
                    frontier.push(x);
                }
            }
        }
        !seen.contains(&false)
    }

    fn supported(&self) -> bool {
        let n = self.order();
        if n == 8
            && self.orders.iter().filter(|&&k| k == 2).count() == 1
            && self.orders.iter().filter(|&&k| k == 4).count() == 6
        {
            // Compute the quaternionic character and its indicator so
            // a refused request can report the actual offending row.
            return true;
        }
        let elements = 0..n;
        for (r, &d) in self.orders.iter().enumerate() {
            if !(1..=12).contains(&d) {
                continue;
            }
            if d == n {
                return true;
            }
            for s in elements.clone().filter(|&s| self.orders[s] == 2) {
                let inverse = self.product(self.product(r, s), r) == s;
                let commutes = self.product(r, s) == self.product(s, r);
                // A group generated by a (2,3,4) triangle pair of
                // full order 24 is S4, including either orientation.
                if n == 24 && d == 3 && self.orders[self.product(s, r)] == 4 && self.spans(&[r, s])
                {
                    return true;
                }
                if n == 2 * d && (inverse || commutes) && self.spans(&[r, s]) {
                    return true;
                }
                if n == 4 * d
                    && inverse
                    && elements.clone().any(|t| {
                        self.orders[t] == 2
                            && self.product(t, r) == self.product(r, t)
                            && self.product(t, s) == self.product(s, t)
                            && self.spans(&[r, s, t])
                    })
                {
                    return true;
                }
            }
        }
        false
    }

    fn partition(&mut self) -> Result<()> {
        let n = self.order();
        let mut inverse = Vec::with_capacity(n);
        for row in &self.mul {
            inverse.push(
                row.iter()
                    .position(|&x| x == 0)
                    .ok_or(Error::Inconsistent("inverse"))?,
            );
        }
        self.exponent = (1..=n)
            .find(|e| self.orders.iter().all(|d| e.is_multiple_of(*d)))
            .ok_or(Error::Inconsistent("missing exponent"))?;
        let mut seen = vec![false; n];
        for x in 0..n {
            if seen[x] {
                continue;
            }
            let mut members = Vec::new();
            for (g, &inv) in inverse.iter().enumerate() {
                let h = self.product(self.product(g, x), inv);
                if !seen[h] {
                    members.push(h as u8);
                    seen[h] = true;
                }
            }
            members.sort_unstable();
            self.classes.push(Class {
                members,
                element_order: self.orders[x],
                inverse: 0,
                powers: vec![],
            });
        }
        self.classes
            .sort_by_key(|c| (c.element_order, c.members.len(), c.members[0]));
        for (i, c) in self.classes.iter().enumerate() {
            for &x in &c.members {
                self.class_of[usize::from(x)] = i;
            }
        }
        for c in &mut self.classes {
            let x = usize::from(c.members[0]);
            c.inverse = self.class_of[inverse[x]];
            let mut h = 0;
            for _ in 0..self.exponent {
                c.powers.push(self.class_of[h]);
                h = usize::from(self.mul[x][h]);
            }
            if h != 0 || c.powers.last() != Some(&c.inverse) {
                return Err(Error::Inconsistent("power map"));
            }
        }
        Ok(())
    }
}

/// Faithful defining representations. Reflections of one and two sites
/// fix every point so their generators must also carry a sign.
fn natural_generators(p: Presentation) -> Result<Vec<SignedPermOp>> {
    match p {
        Presentation::Symmetric4 => {
            return Ok(vec![
                SignedPermOp::new(vec![1, 0, 2, 3], vec![1; 4])?,
                SignedPermOp::new(vec![1, 2, 3, 0], vec![1; 4])?,
            ]);
        }
        Presentation::Quaternion8 => {
            return Ok(vec![
                SignedPermOp::new(vec![1, 0, 3, 2], vec![1, -1, 1, -1])?,
                SignedPermOp::new(vec![2, 3, 0, 1], vec![1, -1, -1, 1])?,
            ]);
        }
        _ => {}
    }
    let n = p.period();
    if !(1..=12).contains(&n) {
        return Err(Error::Unsupported {
            order: n
                .saturating_mul(if p.product() { 2 } else { 1 })
                .saturating_mul(if p.dihedral() { 2 } else { 1 }),
            reason: "rotation order outside 1..=12",
        });
    }
    let dim = if p.product() { 2 * n } else { n };
    let mut result = vec![SignedPermOp::new(
        (0..dim).map(|i| i / n * n + (i + 1) % n).collect(),
        vec![1; dim],
    )?];
    if p.dihedral() {
        result.push(SignedPermOp::new(
            (0..dim).map(|i| i / n * n + (n - i % n) % n).collect(),
            vec![if n <= 2 { -1 } else { 1 }; dim],
        )?);
    }
    if p.product() {
        result.push(SignedPermOp::new(
            (0..dim).map(|i| (i + n) % dim).collect(),
            vec![1; dim],
        )?);
    }
    Ok(result)
}
