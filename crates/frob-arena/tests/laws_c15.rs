//! C-15. Reference admission until BD-124 binds the two production paths.
//! path-pending: s5, s6 and s7 check reference refusals. The two verb-specific
//! code families and repair text are checked by scripts/e2e/spec_c15.sh.
#![forbid(unsafe_code)]
#[path = "support/c15.rs"]
pub mod law;
use law::{Class, GRID, Ignore, Key, Refusal, Rule, Study, Verdict, tie_request};
use std::io::Write;
use std::sync::OnceLock;

fn seed() -> u64 {
    std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().expect("decimal seed"))
}
fn counts() -> law::Calibration {
    static RESULT: OnceLock<law::Calibration> = OnceLock::new();
    *RESULT.get_or_init(|| law::calibrate(seed()))
}

#[test]
fn s1_null_calibration() {
    let c = counts();
    let n = if frob_core::planted!(frob_arena::planted::CATALOG, "nc-0508") {
        c.peeking
    } else {
        c.anytime
    };
    assert!(
        n > 0 && n <= 565 && c.peeking > 565,
        "seed={} {c:?}",
        seed()
    );
    if seed() == 0 {
        // Independent integer products for every prefix of the seed-0 stream.
        assert_eq!((n, c.peeking, c.hindsight), (449, 1182, 10000));
    }
    writeln!(
        std::io::stdout().lock(),
        "C15_NULL studies=10000 pairs=500 crossings={n} repeated={} hindsight={}",
        c.peeking,
        c.hindsight
    )
    .unwrap();
}
#[test]
fn s1_predictable_bets() {
    let c = counts();
    let n = if frob_core::planted!(frob_arena::planted::CATALOG, "nc-0509") {
        c.hindsight
    } else {
        c.anytime
    };
    assert!(n <= 565 && c.hindsight > 565, "{c:?}");
}
#[test]
fn s2_promotion_table() {
    let invert = frob_core::planted!(frob_arena::planted::CATALOG, "nc-0510");
    let rows = [0, 1, 2].map(|k| law::promotion(k, 100, false, invert));
    assert_eq!(rows, [Some(16), Some(22), Some(29)]);
    assert_eq!(law::promotion(0, 10, false, invert), Some(8));
    assert_eq!(law::promotion(0, 100, true, invert), Some(8));
    for (k, n) in [(0, 16), (1, 22), (2, 29)] {
        let reached = |j| 19_u128.pow(j - k) >= 100 * 14_u128.pow(j - k) * 6_u128.pow(k);
        assert!(reached(n) && !reached(n - 1));
    }
    let [a, b, c] = rows.map(Option::unwrap);
    writeln!(
        std::io::stdout().lock(),
        "C15_ODDS clean={a} one={b} two={c}"
    )
    .unwrap();
}
#[test]
fn s2_rejection_table() {
    let (a, b) = law::odds(
        3,
        2,
        false,
        frob_core::planted!(frob_arena::planted::CATALOG, "nc-0511"),
    );
    assert_eq!((b, a), (36 * 14, 19));
    assert!(b >= 20 * a);
    let (x, y) = law::odds(3, 1, false, false);
    assert!(y < 20 * x);
}
#[test]
fn s2_envelope_frozen() {
    let ignore = if frob_core::planted!(frob_arena::planted::CATALOG, "nc-0523") {
        Ignore::Envelope
    } else {
        Ignore::Nothing
    };
    let plan = Study::BASE;
    let first = plan.observe((0, 0), plan.envelope, false, ignore).unwrap();
    assert_eq!(first, (1, 0));
    let mut changed = plan.envelope;
    changed[31] ^= 1;
    assert_eq!(
        plan.observe(first, changed, true, ignore),
        Err(Refusal::Envelope)
    );
    assert_eq!(plan.observe(first, plan.envelope, true, ignore), Ok((2, 1)));
}

// Cross-check every inverted tail independently by adding one Bernoulli
// trial at a time. The weighted average preserves the previous error bound
// and flooring adds less than one unit per trial. Products fit in 120 bits.
fn check_brackets(n: u32, rule: &Rule) {
    const ONE: u128 = 1 << 88;
    let tail = |k: usize, p: u128| {
        let mut at_least = vec![0_u128; k + 1];
        at_least[0] = ONE;
        for j in 1..=n as usize {
            for m in (1..=j.min(k)).rev() {
                at_least[m] = ((GRID - p) * at_least[m] + p * at_least[m - 1]) / GRID;
            }
        }
        at_least[k]
    };
    assert_eq!(rule.brackets()[0], [0, 0]);
    for (k, &[lo, hi]) in rule.brackets().iter().enumerate().skip(1) {
        assert_eq!(hi, lo + 1);
        assert!(
            80 * (tail(k, lo) + u128::from(n)) < ONE && 80 * tail(k, hi) > ONE,
            "tail does not bracket 1/80 at n={n} k={k} lo={lo} hi={hi}"
        );
    }
}

fn check_table(n: u32, wrong_level: bool, expected: [usize; 4]) {
    let rule = Rule::new(n, if wrong_level { 40 } else { 80 });
    check_brackets(n, &rule);
    let got = rule.tally();
    let total = got.iter().sum::<usize>();
    assert_eq!(total, ((n + 1) * (n + 2) / 2) as usize);
    assert_eq!(got, expected, "n={n}");
    for a in 0..=n as usize {
        for b in 0..=n as usize - a {
            let reversed = match rule.verdict(b, a) {
                Verdict::Prefer => Verdict::Inferior,
                Verdict::Inferior => Verdict::Prefer,
                v => v,
            };
            assert_eq!(rule.verdict(a, b), reversed, "n={n} a={a} b={b}");
        }
    }
    if n == 64 {
        for (a, b) in [15, 17, 19, 21, 23].into_iter().enumerate() {
            assert_eq!(
                (0..=64 - a).find(|&i| rule.verdict(a, i) == Verdict::Prefer),
                Some(b),
                "a={a}"
            );
        }
    }
    if n == 86 {
        assert_eq!(rule.verdict(0, 0), Verdict::Tie);
    }
    let [prefer, inferior, tie, undecided] = got;
    writeln!(
        std::io::stdout().lock(),
        "C15_N{n} pairs={total} prefer={prefer} inferior={inferior} tie={tie} inconclusive={undecided}"
    )
    .unwrap();
}
#[test]
fn s3_reachability_64() {
    check_table(
        64,
        frob_core::planted!(frob_arena::planted::CATALOG, "nc-0512"),
        [521, 521, 0, 1103],
    );
}
#[test]
fn s3_reachability_86() {
    check_table(
        86,
        frob_core::planted!(frob_arena::planted::CATALOG, "nc-0513"),
        [1031, 1031, 1, 1765],
    );
}
#[test]
fn s3_reachability_128() {
    check_table(
        128,
        frob_core::planted!(frob_arena::planted::CATALOG, "nc-0514"),
        [2517, 2517, 4, 3347],
    );
}
#[test]
fn s3_reachability_256() {
    check_table(
        256,
        frob_core::planted!(frob_arena::planted::CATALOG, "nc-0515"),
        [11384, 11384, 39, 10346],
    );
}
#[test]
fn s3_perfect_concordance() {
    let tail = if frob_core::planted!(frob_arena::planted::CATALOG, "nc-0516") {
        40
    } else {
        80
    };
    let digits = |n, level| law::radius(n, level).map(|x| (10000 * x + GRID / 2) / GRID);
    assert_eq!(digits(64, tail), [662; 2]);
    assert_eq!(digits(64, 40), [560; 2]);
    assert!(20 * law::radius(85, tail)[0] > GRID);
    assert!(20 * law::radius(86, tail)[1] < GRID);
    assert_eq!(digits(86, tail), [497; 2]);
    assert_eq!(law::first_tie(), 86);
}
#[test]
fn s4_level_series() {
    let spend = |m| {
        law::spend(
            m,
            frob_core::planted!(frob_arena::planted::CATALOG, "nc-0517"),
        )
    };
    assert_eq!(spend(0), Some((0, 20)));
    assert_eq!(spend(1), Some((1, 40)));
    assert_eq!(spend(2), Some((2, 60)));
    assert_eq!(spend(3), Some((3, 80)));
    assert_eq!(spend(10000), Some((10000, 200020)));
}
#[test]
fn s5_mixed_types_refused() {
    let check = |s: Study| {
        s.admit(
            if frob_core::planted!(frob_arena::planted::CATALOG, "nc-0518") {
                Ignore::Mode
            } else {
                Ignore::Nothing
            },
        )
    };
    let fixed = Study {
        require_tie: false,
        ..tie_request(64)
    };
    assert_eq!(check(fixed), Ok(()));
    assert_eq!(check(Study::BASE), Ok(()));
    for bad in [
        Study {
            anytime: true,
            ..fixed
        },
        Study {
            sealed: true,
            ..Study::BASE
        },
        Study {
            sealed: true,
            ..fixed
        },
        Study {
            anytime: false,
            ..Study::BASE
        },
    ] {
        assert_eq!(check(bad), Err(Refusal::Mixed));
    }
}
#[test]
fn s6_unreachable_verdict_refused() {
    let check = |n| {
        tie_request(n).admit(
            if frob_core::planted!(frob_arena::planted::CATALOG, "cx-040") {
                Ignore::Reachability
            } else {
                Ignore::Nothing
            },
        )
    };
    for n in [64, 85] {
        assert_eq!(check(n), Err(Refusal::Unreachable(86)));
    }
    assert_eq!(check(86), Ok(()));
}
#[test]
fn s7_uncontrolled_class_refused() {
    let check = |classes| {
        Study {
            classes,
            ..Study::BASE
        }
        .admit(
            if frob_core::planted!(frob_arena::planted::CATALOG, "nc-0520") {
                Ignore::Class
            } else {
                Ignore::Nothing
            },
        )
    };
    for classes in [
        [Class::D0, Class::D1],
        [Class::Uncontrolled; 2],
        [Class::Uncontrolled, Class::D0],
    ] {
        assert_eq!(check(classes), Err(Refusal::Uncontrolled));
    }
    assert_eq!(check([Class::D1; 2]), Ok(()));
}
#[test]
fn s7_pairing_preconditions() {
    let check = |s: Study| {
        s.admit(
            if frob_core::planted!(frob_arena::planted::CATALOG, "nc-0524") {
                Ignore::Address
            } else {
                Ignore::Nothing
            },
        )
    };
    for key in [Key::Training, Key::Event] {
        assert_eq!(check(Study { key, ..Study::BASE }), Err(Refusal::Address));
    }
    for span in [None, Some(0)] {
        assert_eq!(
            check(Study {
                span,
                ..Study::BASE
            }),
            Err(Refusal::Span)
        );
    }
    assert_eq!(
        check(Study {
            span: None,
            require_tie: false,
            ..tie_request(64)
        }),
        Ok(())
    );
}
#[test]
fn s8_proper_scores() {
    for k in 1..10_u32 {
        // Report j/10. Multiply the mean log score by 10, then
        // exponentiate and cancel the common denominator 10^10.
        let log = |j: u32| u64::from(j).pow(k) * u64::from(10 - j).pow(10 - k);
        let loss = |j: u32| k * (10 - j).pow(2) + (10 - k) * j.pow(2);
        for j in 1..10 {
            assert_eq!(loss(j), loss(k) + 10 * k.abs_diff(j).pow(2));
            let report = if frob_core::planted!(frob_arena::planted::CATALOG, "nc-0521") {
                10 - j
            } else {
                j
            };
            assert_eq!(log(report) >= log(k), k == j, "truth {k} report {j}");
        }
    }
}
#[test]
fn pair_accounting_identity() {
    let mut rng = law::Stream(seed());
    for planned in 1..=500 {
        let mut counts = [0; 5];
        for _ in 0..planned {
            let outcome = (rng.draw() % 5) as usize;
            if outcome != 4 || !frob_core::planted!(frob_arena::planted::CATALOG, "nc-0522") {
                counts[outcome] += 1;
            }
        }
        assert_eq!(counts.iter().sum::<u32>(), planned, "{counts:?}");
    }
}
