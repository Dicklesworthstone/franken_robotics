//! Independent checks of the §38.5 replays, plus the explicit full power run.
#![forbid(unsafe_code)]

use frob_conformance::tenfold::draft_rule::{self, BRIEF_COUNTS, CAMPAIGNS, confirms, simulate};

#[test]
fn count_pairs_is_2145() {
    let n = 64;
    assert_eq!((0..=n).map(|a| n + 1 - a).sum::<u32>(), 2145);
}

// Invert the binomial tail directly, independent of the archive's SciPy
// beta quantiles. The tail probability increases with p.
fn lower(k: u32, n: u32) -> f64 {
    if k == 0 {
        return 0.;
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..54 {
        let p: f64 = (lo + hi) / 2.;
        let mut term = (1. - p).powi(n as i32);
        let mut tail = 0.;
        for j in 1..=n {
            term *= f64::from(n + 1 - j) / f64::from(j) * p / (1. - p);
            if j >= k {
                tail += term;
            }
        }
        if tail < 0.0125 {
            lo = p;
        } else {
            hi = p;
        }
    }
    (lo + hi) / 2.
}

#[test]
fn verdict_counts_sum() {
    let n = 64;
    let intervals: Vec<_> = (0..=n)
        .map(|i| (lower(i, n), 1. - lower(n - i, n)))
        .collect();
    let mut counts = [0_usize; 4];
    let mut first = [None; 4];
    for (a, &(al, ah)) in intervals.iter().enumerate() {
        for (b, &(bl, bh)) in intervals.iter().take(intervals.len() - a).enumerate() {
            let (lo, hi) = (bl - ah, bh - al);
            if lo > 0.05 {
                if let Some(slot) = first.get_mut(a) {
                    slot.get_or_insert(b);
                }
                counts[0] += 1;
            } else if hi < -0.05 {
                counts[1] += 1;
            } else if lo >= -0.05 && hi <= 0.05 {
                counts[2] += 1;
            } else {
                counts[3] += 1;
            }
        }
    }
    assert_eq!(counts, [521, 521, 0, 1103]);
    assert_eq!(counts.iter().sum::<usize>(), 2145);
    assert_eq!(first, [Some(15), Some(17), Some(19), Some(21)]);
}

#[test]
fn interval_half_width() {
    let width = |alpha: f64, n: u32| 1. - (alpha / 2.).powf(1. / f64::from(n));
    let first = |alpha| (1..=200).find(|&n| width(alpha, n) <= 0.05);
    assert_eq!(format!("{:.4}", width(0.025, 64)), "0.0662");
    assert_eq!(format!("{:.4}", width(0.05, 64)), "0.0560");
    assert_eq!(format!("{:.4}", width(0.10, 64)), "0.0457");
    assert_eq!((first(0.025), first(0.05)), (Some(86), Some(72)));
}

fn inertia() -> f64 {
    let radius = 0.075_f64;
    0.5 * 0.2 * (radius / 0.060).powi(2) * radius.powi(2) + 2e-4
}

#[test]
fn spin_inertia_sum() {
    assert!((inertia() - (8.7890625e-4 + 2e-4)).abs() < 1e-18);
    assert!((inertia() - 0.00107890625).abs() < 1e-18);
}

#[test]
fn instantaneous_multiplier() {
    let dt_over_j = 0.01 / inertia();
    let a = (-0.002 * dt_over_j).exp();
    let radius = (a - 200. * (1. - a)).abs();
    let undamped = (1. - 0.4 * dt_over_j).abs();
    assert_eq!(format!("{radius:.4}"), "2.6917");
    assert_eq!(
        format!("undamped control {undamped:.4}"),
        "undamped control 2.7075"
    );
}

#[test]
fn draft_rule_binomial_core() {
    let successes = (0_u8..64).filter(|&bits| confirms(bits)).count();
    assert_eq!(successes, 11);
    assert_eq!(format!("{:.4}", successes as f64 / 64.), "0.1719");
    assert!(!confirms(0b11_1101), "missing a held-out brief");
    assert!(!confirms(0b00_0111), "three passing briefs");
    assert!(confirms(0b01_1011));
}

#[test]
fn power_sanity_bound() {
    assert_eq!(
        BRIEF_COUNTS.map(|b| 2_f64.powi(-(b as i32))),
        [0.125, 0.015625, 1. / 4096., 1. / 16777216.]
    );
}

#[test]
fn power_simulation_seeded() {
    let one = simulate(20261223, 257, 1).expect("serial");
    assert_eq!(one, simulate(20261223, 257, 8).expect("partitioned"));
    assert_ne!(one, simulate(20261224, 257, 2).expect("distinct seed"));
    assert_eq!(one.len(), 63);
    assert!(simulate(0, 0, 1).is_err() && simulate(0, 1, 9).is_err());
    let (rows, tail) = one.as_chunks::<{ draft_rule::RATIOS.len() }>();
    assert!(tail.is_empty());
    for row in rows {
        assert!(
            row.windows(2)
                .all(|w| w[0].counts.confirmed <= w[1].counts.confirmed)
        );
        for cell in row {
            assert!(cell.counts.confirmed <= cell.counts.point_only);
            assert!(cell.counts.every_brief.windows(2).all(|w| w[0] >= w[1]));
        }
    }
    assert!(
        one.iter()
            .any(|c| c.counts.confirmed > 0 && c.counts.confirmed < c.counts.point_only)
    );
}

#[test]
fn kappa_of_scaled_identity() {
    let eigenvalues = [1_f64, 1e4];
    let scaled = eigenvalues.map(|x| {
        let d = 1. / x.sqrt();
        d * x * d
    });
    assert_eq!(eigenvalues[1] / eigenvalues[0], 1e4);
    assert_eq!(scaled[1] / scaled[0], 1.);
}

#[test]
fn half_precision_criterion() {
    let unit_roundoff = 2_f64.powi(-11);
    assert_eq!(2048. * unit_roundoff, 1.);
    assert!(2047. * unit_roundoff < 1.);
}

#[test]
#[ignore = "full PT-14 Monte Carlo grid, invoked by pilots_rerun_misc.sh"]
#[allow(clippy::print_stdout)] // The script reads these lines.
fn draft_rule_power_grid() {
    let seed: u64 = std::env::var("FROB_TEST_SEED")
        .expect("pilot seed")
        .parse()
        .expect("u64 seed");
    let threads: usize =
        std::env::var("FROB_PILOT_THREADS").map_or(2, |n| n.parse().expect("thread count"));
    for cell in simulate(seed, CAMPAIGNS, threads).expect("complete campaign grid") {
        let c = cell.counts;
        let [b3, b6, b12, b24] = c.every_brief;
        println!(
            "pt14 {seed} {} {} {} {} {} {} {} {b3} {b6} {b12} {b24}",
            cell.k,
            cell.sigma,
            cell.true_ratio,
            cell.campaigns,
            c.point_hits,
            c.point_only,
            c.confirmed
        );
    }
}
