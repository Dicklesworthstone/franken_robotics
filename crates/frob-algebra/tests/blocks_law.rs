#![cfg(feature = "testkit")]
#![forbid(unsafe_code)]

use frob_algebra::SignedPermOp;
use frob_algebra::blocks::{COEFFICIENT_BITS, Presentation, testkit};
use std::io::{self, Write};
use std::time::Instant;

#[test]
fn po_marrow_05_containment_and_rank_gate_set() {
    let seed = std::env::var("FROB_TEST_SEED")
        .unwrap_or_else(|_| "0".to_string())
        .parse::<u64>()
        .expect("seed");
    let mut groups = 0;
    let mut pairs = 0;
    let mut basis_maps = 0;
    for shape in Presentation::gate_set() {
        let start = Instant::now();
        let r = testkit::run(shape, seed).unwrap();
        assert_eq!(r.shape, shape);
        assert_eq!(r.pairs, 100);
        assert!(r.peak_bits > 0 && r.peak_bits <= COEFFICIENT_BITS);
        assert!(r.basis_maps > 0);
        groups += 1;
        pairs += r.pairs;
        basis_maps += r.basis_maps;
        writeln!(io::stdout().lock(),
            "block_law group={shape:?} seed={seed} pairs={} maps={} zero_rank={} peak_bits={} budget={} wall_us={}",
            r.pairs,
            r.basis_maps,
            r.zero_rank,
            r.peak_bits,
            COEFFICIENT_BITS,
            start.elapsed().as_micros()
        ).unwrap();
    }
    assert_eq!((groups, pairs), (49, 4900));
    writeln!(
        io::stdout().lock(),
        "block_summary groups={groups} pairs={pairs} basis_maps={basis_maps}"
    )
    .unwrap();
}

#[test]
fn regular_hom_is_additive_for_every_presentation() {
    for shape in Presentation::gate_set() {
        let n = shape.order().unwrap();
        let a = shape.regular_action(1).unwrap();
        let b = shape.regular_action(2).unwrap();
        let report = shape.audit(&a, &a).unwrap();
        assert_eq!((report.weight_count, report.bias_count), (n, 1));
        let twice = shape.audit(&b, &a).unwrap();
        assert_eq!(twice.reynolds_rank, 2 * report.reynolds_rank);
        let both = shape.audit(&b, &b).unwrap();
        assert_eq!((both.weight_count, both.bias_count), (4 * n, 2));
    }
}

#[test]
fn axial_and_polar_signs_are_distinguished_by_fixed_units() {
    let shape = Presentation::CyclicTimesC2(2);
    let polar: Vec<_> = [[1, 1, 1], [1, -1, 1], [-1, 1, 1], [-1, -1, 1]]
        .map(|v| SignedPermOp::new(vec![0, 1, 2], v.into()).unwrap())
        .into();
    let mut axial = polar.clone();
    for op in &mut axial[1..3] {
        for sign in &mut op.signs {
            *sign *= -1;
        }
    }
    let right = shape.audit(&axial, &polar).unwrap();
    let wrong = shape.audit(&polar, &polar).unwrap();
    assert_eq!(right.weight_count, 2);
    assert_eq!(wrong.weight_count, 3);
    assert_eq!(right.bias_count, 1);
    assert_eq!(shape.audit(&polar, &axial).unwrap().bias_count, 0);
}

#[test]
fn zero_dimensional_hom_is_valid_and_deterministic() {
    let shape = Presentation::Cyclic(2);
    let a = vec![SignedPermOp::identity(3); 2];
    let mut b = a.clone();
    b[1].signs.fill(-1);
    let r = shape.audit(&a, &b).unwrap();
    assert_eq!((r.weight_count, r.reynolds_rank, r.bias_count), (0, 0, 0));
    assert_eq!(
        testkit::run(shape, 117).unwrap(),
        testkit::run(shape, 117).unwrap()
    );
}
