use super::{Poly, RigidCard::*, evaluate as value, expand, residual, specimen};
fn cross([x, y, z]: [i32; 3], [a, b, c]: [i32; 3]) -> [i32; 3] {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}
fn add(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
fn dot(a: [i32; 3], b: [i32; 3]) -> i32 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

#[test]
fn coadjoint_pairing_identity_expands() {
    specimen(
        Coadjoint,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/accept-T-16-coadjoint.frobcert"
        ),
    );
    let (left, right) = expand(Coadjoint);
    assert_eq!(left, right);
    assert_eq!(left.len(), 18);
    for (powers, coefficient) in left {
        assert_eq!(coefficient.abs(), 1);
        let (blocks, tail) = powers[..18].as_chunks::<6>();
        assert!(tail.is_empty());
        for block in blocks {
            assert_eq!(block.iter().sum::<u8>(), 1);
        }
    }
}
const SPOT: [usize; 6] = [0, 4, 7, 11, 14, 15];
#[test]
fn coadjoint_spot_check() {
    let (x, y, z) = ([1, 0, 0], [0, 1, 0], [0, 0, 1]);
    let (w, v, a, b, t, f) = (x, y, y, z, z, x);
    let bracket = (cross(w, a), add(cross(w, b), cross(v, a)));
    assert_eq!(bracket, (z, [0, -1, 0]));
    let dual = (add(cross(t, w), cross(f, v)), cross(f, w));
    assert_eq!(dual, ([0, 1, 1], [0; 3]));
    assert_eq!(dot(dual.0, a) + dot(dual.1, b), 1);
    assert_eq!(dot(t, bracket.0) + dot(f, bracket.1), 1);
    let (left, right) = expand(Coadjoint);
    assert_eq!((value(&left, &SPOT), value(&right, &SPOT)), (1, 1));
}

#[test]
fn free_body_sign_check() {
    let w = [1, 1, 0];
    let momentum = std::array::from_fn(|i| [1, 2, 3][i] * w[i]);
    let rate = cross(momentum, w);
    let wrong = cross(w, momentum);
    assert_eq!(rate, [0, 0, -1]);
    assert_eq!(wrong, [0, 0, 1]);
    // A constant kinetic energy does not detect the spurious torque.
    assert_eq!((dot(w, rate), dot(w, wrong)), (0, 0));
    assert_eq!(add(rate, cross(w, momentum)), [0; 3]);
    assert_eq!(add(wrong, cross(w, momentum)), [0, 0, 2]);
    // The equation is linear in momentum. Probe its x and y columns.
    let probe = |p: &Poly| value(p, &[0, 1, 8, 12]) + 2 * value(p, &[0, 1, 8, 13]);
    assert_eq!(probe(&expand(Coadjoint).0), -1);
    assert_eq!(probe(&expand(MinusCoadjoint).0), 1);
}

#[test]
fn minus_sign_coadjoint_rejects() {
    specimen(
        MinusCoadjoint,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-16-minus.frobcert"
        ),
    );
    let (left, right) = expand(MinusCoadjoint);
    assert_eq!((value(&left, &SPOT), value(&right, &SPOT)), (-1, 1));
    let terms = residual(MinusCoadjoint);
    assert_eq!(terms.len(), 18);
    for (powers, c) in right {
        assert_eq!(terms[&powers], -2 * c);
    }
}

#[test]
fn changed_coefficient_rejects() {
    specimen(
        CoadjointCoefficient,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-16-coefficient.frobcert"
        ),
    );
    let terms = residual(CoadjointCoefficient);
    assert_eq!(terms.len(), 1);
    assert_eq!(value(&terms, &[5, 6, 16]), 1);
}

// The constant coefficient in eta selects power. Each linear one selects
// a bracket identity. The independent chart variable prevents cancellation.
fn component(terms: Poly, chart: u8, bracket: bool) -> Poly {
    terms
        .into_iter()
        .filter(|(key, _)| key[22] == chart && key[6..12].contains(&1) == bracket)
        .collect()
}

#[test]
fn parity_preserves_pairing() {
    specimen(
        Parity,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/accept-T-16-parity.frobcert"
        ),
    );
    let (a, b) = expand(Parity);
    assert_eq!(a.len(), 912);
    for chart in [0, 1] {
        let power = component(a.clone(), chart, false);
        assert_eq!(power, component(b.clone(), chart, false));
        assert_eq!(power.len(), 60);
        assert_eq!(power.values().map(|c| c.abs()).sum::<i64>(), 96);
    }
}

#[test]
fn parity_preserves_bracket() {
    let (a, b) = expand(Parity);
    assert_eq!(a, b);
    for chart in [0, 1] {
        let bracket = component(a.clone(), chart, true);
        assert_eq!(bracket.len(), 396);
        assert_eq!(bracket.values().map(|c| c.abs()).sum::<i64>(), 720);
    }
}

#[test]
fn axial_as_polar_rejects() {
    specimen(
        AxialAsPolar,
        include_bytes!(
            "../../../frob-cert/tests/specimens/poly-identity/reject-T-16-polar.frobcert"
        ),
    );
    let terms = residual(AxialAsPolar);
    assert_eq!(terms.len(), 792);
    for chart in [0, 1] {
        assert!(component(terms.clone(), chart, false).is_empty());
        assert_eq!(component(terms.clone(), chart, true).len(), 396);
    }
    // Mapped x cross mapped y gives -z, the wrong image of z is +z.
    assert_eq!(value(&terms, &[0, 7, 14, 18]), -2);
}

#[test]
fn sagittal_mirror_table() {
    let (left, _) = expand(Parity);
    for (q, chart, expected) in [
        (18, 0, [-1, 1, -1]),
        (18, 1, [1, -1, -1]),
        // Exactly pi about z. Neither expression divides by the scalar part.
        (21, 0, [1, -1, -1]),
        (21, 1, [-1, 1, -1]),
    ] {
        let terms = component(left.clone(), chart, true);
        for (i, sign) in expected.into_iter().enumerate() {
            let j = (i + 1) % 3;
            let k = (i + 2) % 3;
            // [omega_j,eta_k] selects axis i. Probe angular and linear outputs.
            assert_eq!(value(&terms, &[j, 6 + k, 12 + i, q, 22]), sign);
            assert_eq!(value(&terms, &[j, 9 + k, 15 + i, q, 22]), -sign);
        }
    }
}
