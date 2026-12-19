//! PO-MARROW-05. Compare every unnormalized basis map to the signed
//! matrix-unit action. No square root, floating-point evaluation or rank
//! threshold participates in this check. A common nonzero normalization
//! of an individual map cannot change containment or rank.

use super::action::Table;
use super::basis::{CopyBasis, Direction};
use super::exact::{Field, MAX_PERIOD};
use super::{Block, EquivariantLinear, Result, SignedPermOp, invalid};

/// An entry is an integer or a cosine of an integer phase. Folding the
/// sign and then the phase makes equality exact since cosine is injective
/// on [0,pi]. The imaginary basis map uses the quarter turn J.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    Integer(i8),
    Cos(usize),
}

fn entry(x: Direction, y: Direction, n: usize, imaginary: bool, negative: bool) -> Result<Entry> {
    match (x, y) {
        (Direction::Axis(a), Direction::Axis(b)) if !imaginary => {
            let d: i8 = a.into_iter().zip(b).map(|(s, t)| s * t).sum();
            Ok(Entry::Integer(if negative { -d } else { d }))
        }
        (Direction::Ray(a), Direction::Ray(b)) => {
            let u =
                (a + 4 * n - b + usize::from(imaginary) * 3 * n + usize::from(negative) * 2 * n)
                    % (4 * n);
            Ok(Entry::Cos(u.min(4 * n - u)))
        }
        _ => Err(invalid("incompatible block coordinates")),
    }
}

// Twice one coordinate in Z[ζ_(4n)]. Both kinds of direction must use
// the same field when pairing inequivalent copies on the same orbit.
fn component(v: Direction, i: usize, n: usize) -> [(usize, i64); 2] {
    match v {
        Direction::Axis(x) => [(0, 2 * i64::from(x[i])), (0, 0)],
        Direction::Ray(x) => {
            // 2 cos(t) = z^t + z^-t. Shift by -pi/2 for sine.
            let r = (x + 3 * n * i) % (4 * n);
            [(r, 1), (4 * n - r, 1)]
        }
    }
}

fn gram(
    (a, d): (&CopyBasis, usize),
    (b, e): (&CopyBasis, usize),
    n: usize,
    f: &mut Field,
    same: bool,
) -> Result<()> {
    if a.rows.len() != b.rows.len() {
        return Err(invalid("inconsistent copy supports"));
    }
    for i in 0..d {
        for j in 0..e {
            let mut p = [0; MAX_PERIOD];
            for (&(row, x), &(other, y)) in a.rows.iter().zip(&b.rows) {
                if row != other {
                    return Err(invalid("inconsistent support order"));
                }
                for (r, u) in component(x, i, n) {
                    for (s, v) in component(y, j, n) {
                        if u != 0 && v != 0 {
                            f.arithmetic.add(&mut p[(r + s) % (4 * n)], u * v)?;
                        }
                    }
                }
            }
            let trace_term = if same && i == j {
                let norm = match a.rows[0].1 {
                    Direction::Ray(_) => 1,
                    Direction::Axis(v) => v.into_iter().map(|x| i64::from(x * x)).sum(),
                };
                4 * a.rows.len() as i64 * norm
            } else {
                0
            };
            if f.mean(p, 1)? * d as i64 != trace_term || (same && i == j && trace_term == 0) {
                return Err(invalid("dependent or misnormalized copies"));
            }
        }
    }
    Ok(())
}

fn check_gram<'a>(
    copies: impl Iterator<Item = (&'a CopyBasis, usize)>,
    ops: &[SignedPermOp],
    n: usize,
    f: &mut Field,
) -> Result<()> {
    // Each orbit starts at its least index and is enumerated in group
    // order. Check this partition independently before skipping disjoint
    // pairs. A repeated irrep with a fresh label must fail the Gram check.
    let mut orbits = vec![Vec::new(); ops[0].perm.len()];
    for (a, d) in copies {
        let &(root, _) = a.rows.first().ok_or_else(|| invalid("empty basis"))?;
        let mut support = Vec::new();
        for op in ops {
            let j = op.perm[root];
            if !support.contains(&j) {
                support.push(j);
            }
        }
        if support.iter().min() != Some(&root) || a.rows.iter().map(|r| r.0).ne(support) {
            return Err(invalid("noncanonical orbit support"));
        }
        gram((a, d), (a, d), n, f, true)?;
        for &prior in &orbits[root] {
            gram((a, d), prior, n, f, false)?;
        }
        orbits[root].push((a, d));
    }
    for (root, copies) in orbits.iter().enumerate() {
        let size = ops
            .iter()
            .map(|op| op.perm[root])
            .collect::<std::collections::BTreeSet<_>>();
        if size.first() == Some(&root) && copies.iter().map(|(_, d)| d).sum::<usize>() != size.len()
        {
            return Err(invalid("incomplete channel orbit"));
        }
    }
    Ok(())
}

fn image(rows: &CopyBasis, op: &SignedPermOp) -> Result<Vec<(Direction, bool)>> {
    rows.rows
        .iter()
        .map(|&(j, _)| {
            let index = op.perm[j];
            let v = rows
                .rows
                .iter()
                .find(|&&(at, _)| at == index)
                .ok_or_else(|| invalid("copy support escapes its orbit"))?;
            Ok((v.1, op.signs[j] < 0))
        })
        .collect()
}

fn fixed(
    block: &Block,
    table: &Table,
    input: &[SignedPermOp],
    output: &[SignedPermOp],
) -> Result<()> {
    let n = table.shape.period();
    for &g in &table.generators {
        let images: Vec<_> = block
            .input
            .iter()
            .map(|a| image(a, &input[g]))
            .collect::<Result<_>>()?;
        for b in &block.output {
            let by = image(b, &output[g])?;
            for (a, ax) in block.input.iter().zip(&images) {
                for (&(_, u), &(y, sy)) in b.rows.iter().zip(&by) {
                    for (&(_, v), &(x, sx)) in a.rows.iter().zip(ax) {
                        for k in 0..=usize::from(block.complex) {
                            if entry(u, v, n, k != 0, false)? != entry(y, x, n, k != 0, sy ^ sx)? {
                                return Err(invalid(
                                    "block unit is not fixed by the Reynolds action",
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn verify(layer: &EquivariantLinear, table: &Table) -> Result<u32> {
    let n = table.shape.period();
    let mut field = Field::new(4 * n)?;
    check_gram(
        layer
            .blocks
            .iter()
            .flat_map(|b| b.input.iter().map(|a| (a, b.dimension))),
        &layer.input,
        n,
        &mut field,
    )?;
    check_gram(
        layer
            .blocks
            .iter()
            .flat_map(|b| b.output.iter().map(|a| (a, b.dimension))),
        &layer.output,
        n,
        &mut field,
    )?;
    let mut rank = 0;
    for block in &layer.blocks {
        fixed(block, table, &layer.input, &layer.output)?;
        // The two full Gram identities reduce the pairing to that of I and J:
        // tr(I^t J)=0, tr(J^t J)=2 for complex type.
        rank += block.input.len() * block.output.len() * (1 + usize::from(block.complex));
    }
    if rank != layer.audit.reynolds_rank {
        return Err(invalid("basis does not span the Reynolds image"));
    }
    Ok(field.arithmetic.peak())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::Presentation;

    #[test]
    fn repeated_isotype_cannot_pass_by_rank_count_alone() {
        let t = Table::canonical(Presentation::Cyclic(5)).unwrap();
        let ops = t.regular(1).unwrap();
        let mut layer = EquivariantLinear::build(&t, &ops, &ops).unwrap();
        verify(&layer, &t).unwrap();
        // Both complex summands have two columns and two parameters.
        // Copying one preserves the count and fixes every emitted map.
        layer.blocks[2] = layer.blocks[1].clone();
        fixed(&layer.blocks[2], &t, &ops, &ops).unwrap();
        assert!(verify(&layer, &t).is_err());
    }

    #[test]
    fn aligned_copies_same_action() {
        let table = Table::canonical(Presentation::Dihedral(5)).unwrap();
        let regular = table.regular(1).unwrap();
        let mut layer = EquivariantLinear::build(&table, &regular, &regular).unwrap();
        verify(&layer, &table).unwrap();
        let block = layer.blocks.iter_mut().find(|b| b.dimension == 2).unwrap();
        assert_eq!(block.output.len(), 2);
        // Choose the opposite transfer for the second copy only. The
        // copy stays orthogonal but its action is no longer the same.
        for (_, d) in &mut block.output[1].rows {
            let Direction::Ray(t) = d else {
                panic!("expected plane")
            };
            *t = (20 - *t) % 20;
        }
        assert!(fixed(block, &table, &regular, &regular).is_err());
    }

    #[test]
    fn complex_scalar_only_and_nonconjugate_action_are_detected() {
        for n in [3, 5, 7] {
            let t = Table::canonical(Presentation::Cyclic(n)).unwrap();
            let ops = t.regular(1).unwrap();
            let mut layer = EquivariantLinear::build(&t, &ops, &ops).unwrap();
            verify(&layer, &t).unwrap();
            let block = &mut layer.blocks[1];
            for (_, d) in &mut block.input[0].rows {
                if let Direction::Ray(a) = d {
                    *a = (4 * n - *a) % (4 * n);
                }
            }
            // Reversing the input frequency makes a sum of angles where
            // the projector should contain their difference.
            assert!(fixed(block, &t, &ops, &ops).is_err());
            let mut real = EquivariantLinear::build(&t, &ops, &ops).unwrap();
            real.blocks[1].complex = false;
            assert!(verify(&real, &t).is_err());
        }
    }
}
