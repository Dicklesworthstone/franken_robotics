//! Polynomials in ascending power order. Empty coefficients are exactly
//! zero, and all other results have a nonzero leading coefficient.

use super::{Error, Meter, Poly, Q};

pub(super) fn trim(p: &mut Poly) {
    while p.last() == Some(&Q::ZERO) {
        p.pop();
    }
}

pub(super) fn add(ctx: &mut Meter, mut a: Poly, b: &[Q], minus: bool) -> Result<Poly, Error> {
    a.resize(a.len().max(b.len()), Q::ZERO);
    for (x, y) in a.iter_mut().zip(b) {
        if *y != Q::ZERO {
            *x = ctx.add(x, y, minus)?;
        }
    }
    trim(&mut a);
    Ok(a)
}

fn combine(
    ctx: &mut Meter,
    target: &mut [Q],
    input: &[Q],
    scale: &Q,
    minus: bool,
) -> Result<(), Error> {
    debug_assert!(target.len() >= input.len());
    for (t, x) in target.iter_mut().zip(input) {
        if *x == Q::ZERO {
            continue;
        }
        let prod = if *scale == Q::ONE {
            x.clone()
        } else {
            ctx.product(x, scale, false)?
        };
        *t = if !minus && *t == Q::ZERO {
            prod
        } else {
            ctx.add(t, &prod, minus)?
        };
    }
    Ok(())
}

pub(super) fn times(ctx: &mut Meter, a: &[Q], b: &[Q]) -> Result<Poly, Error> {
    if a.is_empty() || b.is_empty() {
        return Ok(vec![]);
    }
    let mut out = vec![Q::ZERO; a.len() + b.len() - 1];
    for (i, y) in b.iter().enumerate() {
        if *y != Q::ZERO {
            combine(ctx, &mut out[i..], a, y, false)?;
        }
    }
    Ok(out)
}

pub(super) fn reduce(ctx: &mut Meter, mut a: Poly, monic: &[Q]) -> Result<Poly, Error> {
    let degree = monic.len() - 1;
    debug_assert_eq!(monic[degree], Q::ONE);
    while a.len() > degree {
        let factor = a.pop().expect("positive degree");
        if factor != Q::ZERO {
            let start = a.len() - degree;
            combine(ctx, &mut a[start..], &monic[..degree], &factor, true)?;
        }
    }
    trim(&mut a);
    Ok(a)
}

fn divide(ctx: &mut Meter, mut a: Poly, b: &[Q]) -> Result<(Poly, Poly), Error> {
    let lead = b.last().ok_or(Error::DivisionByZero)?;
    let mut q = vec![Q::ZERO; (a.len() + 1).saturating_sub(b.len())];
    while a.len() >= b.len() {
        let k = a.len() - b.len();
        let x = a.pop().expect("positive degree");
        q[k] = ctx.product(&x, lead, true)?;
        combine(ctx, &mut a[k..], &b[..b.len() - 1], &q[k], true)?;
        trim(&mut a);
    }
    Ok((q, a))
}

// Maintain r ≡ u*x and s ≡ v*x modulo Φ. Φ is irreducible, so the last
// nonzero remainder for nonzero x is a nonzero scalar.
pub(super) fn inverse(ctx: &mut Meter, x: &[Q], phi: &[Q]) -> Result<Poly, Error> {
    if x.is_empty() {
        return Err(Error::DivisionByZero);
    }
    let (mut r, mut s) = (phi.to_vec(), x.to_vec());
    let (mut u, mut v) = (vec![], vec![Q::ONE]);
    while s.len() > 1 {
        let (q, rem) = divide(ctx, r, &s)?;
        let qv = times(ctx, &q, &v)?;
        let next = add(ctx, u, &qv, true)?;
        (u, v) = (v, next);
        (r, s) = (s, rem);
    }
    let scale = s.first().ok_or(Error::DivisionByZero)?;
    for c in &mut v {
        *c = ctx.product(c, scale, true)?;
    }
    Ok(v)
}

// For prime p, Φ_{p k}(x) = Φ_k(x^p), divided by Φ_k(x) iff p ∤ k.
// Uses no table of special orders, minimal polynomials or floating roots.
pub(super) fn cyclotomic(ctx: &mut Meter, n: u32) -> Result<Poly, Error> {
    if n == 0 {
        return Err(Error::IncompatibleField);
    }
    if n == 1 {
        return Ok(vec![Q::Short(-1, 1), Q::ONE]);
    }
    let p = (2..)
        .take_while(|&p| p <= n / p)
        .find(|p| n.is_multiple_of(*p))
        .unwrap_or(n);
    let k = n / p;
    let smaller = cyclotomic(ctx, k)?;
    let len = (smaller.len() - 1)
        .checked_mul(p as usize)
        .and_then(|d| d.checked_add(1))
        .ok_or(Error::InvalidShape)?;
    let mut composed = Vec::new();
    composed
        .try_reserve_exact(len)
        .map_err(|_| Error::InvalidShape)?;
    composed.resize(len, Q::ZERO);
    for (x, c) in composed.iter_mut().step_by(p as usize).zip(&smaller) {
        *x = c.clone();
    }
    if k.is_multiple_of(p) {
        return Ok(composed);
    }
    let (quotient, remainder) = divide(ctx, composed, &smaller)?;
    if !remainder.is_empty() {
        return Err(Error::IncompatibleField);
    }
    Ok(quotient)
}

// Φ_M(z) is reciprocal for M>2. After division by z^d, pair opposite
// powers using S_0=2, S_1=t and S_{j+1}=t S_j - S_{j-1}, t=z+z^-1.
pub(super) fn real_minimal(ctx: &mut Meter, phi: &[Q]) -> Result<Poly, Error> {
    let d = phi.len() / 2;
    let mut out = vec![Q::ZERO; d + 1];
    if phi.len() == 2 {
        out[0] = ctx.add(&phi[0], &phi[0], false)?;
        out[1] = Q::ONE;
        return Ok(out);
    }
    out[0] = phi[d].clone();
    let two = ctx.add(&Q::ONE, &Q::ONE, false)?;
    let (mut prev, mut term) = (vec![two], vec![Q::ZERO, Q::ONE]);
    for (j, coefficient) in phi[d + 1..].iter().enumerate() {
        if *coefficient != Q::ZERO {
            combine(ctx, &mut out, &term, coefficient, false)?
        }
        if j + 1 < d {
            let mut shifted = vec![Q::ZERO];
            shifted.extend_from_slice(&term);
            let next = add(ctx, shifted, &prev, true)?;
            (prev, term) = (term, next);
        }
    }
    Ok(out)
}
