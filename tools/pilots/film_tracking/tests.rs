use super::*;

#[test]
fn worked_point() {
    let hc = ExactRat { num: 20, den: 1 };
    let f = ExactRat { num: 1, den: 2 };
    let roughness = ExactRat { num: 5, den: 1 };
    let deps = exact_deposits_um(hc, f, 3);
    assert_eq!(deps, vec![(10, 1), (5, 1), (5, 2)]);
    let ev = exact_tracked_revolutions(hc, f, roughness).expect("worked point");
    assert_eq!(ev.revolutions, 2);
    assert!(ev.hit_exact_boundary);
    let len = tracked_length_m(ev.revolutions, 0.1);
    assert!((len - 2.0 * std::f64::consts::PI * 0.2).abs() < 1.0e-12);
}

#[test]
fn boundary_is_inclusive() {
    let hc = ExactRat { num: 20, den: 1 };
    let f = ExactRat { num: 1, den: 2 };
    let ev_exact =
        exact_tracked_revolutions(hc, f, ExactRat { num: 5, den: 1 }).expect("exact boundary");
    assert_eq!(ev_exact.revolutions, 2);
    assert!(ev_exact.hit_exact_boundary);
    let ev_above = exact_tracked_revolutions(
        hc,
        f,
        ExactRat {
            num: 5_000_001,
            den: 1_000_000,
        },
    )
    .expect("just above boundary");
    assert_eq!(ev_above.revolutions, 1);
    assert!(!ev_above.hit_exact_boundary);
}

#[test]
fn no_tracking() {
    let ev = exact_tracked_revolutions(
        ExactRat { num: 5, den: 1 },
        ExactRat { num: 1, den: 10 },
        ExactRat { num: 1, den: 1 },
    )
    .expect("no tracking");
    assert_eq!(ev.revolutions, 0);
    assert_eq!(tracked_length_m(ev.revolutions, 0.1), 0.0);
}

#[test]
fn monotone() {
    // Deterministic LCG over 10^4 rational triples testing monotonicity in h_c and sigma.
    let mut state = 0x5EED_19B0_7000_0001_u64;
    let mut next_u64 = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        state
    };
    for _ in 0..10_000 {
        let hc1 = 1 + (next_u64() % 150);
        let hc2 = hc1 + (next_u64() % 50);
        let f_num = 1 + (next_u64() % 19);
        let f = ExactRat {
            num: f_num,
            den: 20,
        };
        let rough1 = 1 + (next_u64() % 30);
        let rough2 = rough1 + (next_u64() % 20);

        let n_hc1 = exact_tracked_revolutions(
            ExactRat { num: hc1, den: 1 },
            f,
            ExactRat {
                num: rough1,
                den: 1,
            },
        )
        .expect("hc1")
        .revolutions;
        let n_hc2 = exact_tracked_revolutions(
            ExactRat { num: hc2, den: 1 },
            f,
            ExactRat {
                num: rough1,
                den: 1,
            },
        )
        .expect("hc2")
        .revolutions;
        assert!(
            n_hc2 >= n_hc1,
            "non-monotone in h_c: {hc1}->{n_hc1}, {hc2}->{n_hc2}"
        );

        let n_rough2 = exact_tracked_revolutions(
            ExactRat { num: hc1, den: 1 },
            f,
            ExactRat {
                num: rough2,
                den: 1,
            },
        )
        .expect("rough2")
        .revolutions;
        assert!(
            n_rough2 <= n_hc1,
            "non-monotone in sigma: {rough1}->{n_hc1}, {rough2}->{n_rough2}"
        );
    }
}

#[test]
fn closed_form() {
    let pbox = ParameterBox::admitted_registered();
    let summary = evaluate_box(&pbox).expect("admitted box eval");
    assert_eq!(
        summary.closed_form_mismatches_non_boundary, 0,
        "f64 closed form must match exact iteration everywhere away from exact d_k == sigma"
    );
}

#[test]
fn blake3_matches_standard_vectors() {
    assert_eq!(
        blake3_hex(b""),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
    assert_eq!(
        blake3_hex(b"hello"),
        "ea8f163db38682925e4491c5e58d4bb3506ef8c14eb78a86e908c5624a67200f"
    );
    let seq: Vec<u8> = (0..2500).map(|i| (i % 251) as u8).collect();
    assert_eq!(
        blake3_hex(&seq),
        "95e809954ebdd862debeb347d5715c09e73d150cd0704d4bbd834993a730e2ff"
    );
    let seq3000: Vec<u8> = (0..3000u32).map(|i| ((i * 37) & 0xff) as u8).collect();
    assert_eq!(
        blake3_hex(&seq3000),
        "12a60f5e52eac348d1fbe78facb45add11e8b58942ae1f189cf92ec74b5cc6dd"
    );
}
