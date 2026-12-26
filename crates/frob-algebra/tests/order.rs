//! BD-052. Exact mass and catalogue fixtures, order laws and negative controls.
#![forbid(unsafe_code)]

use frob_algebra::order::{
    Antichain, AntichainOrder, Bounded, Chain, DownSet, FiniteOrder, IterationError, MAX_ANTICHAIN,
    MAX_FINITE_ORDER, Monotonicity, Opposite, OrderError, Outcome, Poset, Product, ProductN, UpSet,
    Upper, bracket, check_monotone, dominates, is_antichain, is_upper_witness, kleene,
    kleene_antichain, one_minimal, try_kleene,
};
use frob_core::exact::{Budget, Error, Rational as Q};
use std::io::{self, Write};

fn record(name: &str, values: std::fmt::Arguments<'_>) {
    writeln!(io::stdout().lock(), "BD052 {name} {values}").unwrap();
}

fn q(n: i64, d: i64) -> Q {
    Q::new(n.into(), d.into(), &mut Budget::default()).unwrap()
}

fn gain(length: Q) -> Q {
    let b = &mut Budget::default();
    Q::from(12)
        .times(&q(1, 4), b)
        .unwrap()
        .times(&q(981, 100), b)
        .unwrap()
        .times(&length, b)
        .unwrap()
        .divide(&Q::from(15), b)
        .unwrap()
}

fn affine(base: Q, k: Q) -> impl Fn(&Q, &mut Budget) -> Result<Q, Error> {
    move |x, b| base.plus(&k.times(x, b)?, b)
}

fn spiral(k: &Q, steps: usize) -> Outcome<Q> {
    let f = affine(Q::from(6), k.clone());
    let b = &mut Budget::default();
    try_kleene(|x| f(x, b), &Chain(Q::from(0)), &Q::from(100), steps).unwrap()
}

#[test]
fn mass_spiral_closed_form() {
    let k = gain(q(3, 10));
    assert_eq!(k, q(2943, 5000));
    let limit = q(30000, 2057);
    let f = affine(Q::from(6), k.clone());
    let b = &mut Budget::default();
    let mut values = vec![Q::from(0)];
    let prefix = try_kleene(
        |x| {
            let next = f(x, b)?;
            values.push(next.clone());
            Ok::<_, Error>(next)
        },
        &Chain(Q::from(0)),
        &Q::from(100),
        60,
    )
    .unwrap();
    assert_eq!(
        prefix,
        Outcome::Budget {
            last: values[60].clone(),
            iterations: 60
        }
    );
    let mut power = Q::from(1);
    for (i, x) in values.iter().enumerate() {
        let expected = limit
            .times(&Q::from(1).minus(&power, b).unwrap(), b)
            .unwrap();
        assert_eq!(x, &expected, "first differing iterate {i}");
        power = power.times(&k, b).unwrap();
    }
    assert_eq!(
        values[1..4],
        [Q::from(6), q(23829, 2500), q(145128747, 12500000)]
    );
    let bounds = bracket(f, Q::from(0), 40, Upper::Witness(limit.clone()), b).unwrap();
    assert_eq!(bounds.arithmetic(), "exact-rational");
    assert_eq!(bounds.lower(), &values[40]);
    assert_eq!(bounds.upper(), Some(&limit));
    for i in [39, 40] {
        let gap = limit
            .minus(&values[i], b)
            .unwrap()
            .divide(&limit, b)
            .unwrap();
        assert_eq!(
            gap < q(1, 1_000_000_000),
            i == 40,
            "iteration {i}, gap={gap}"
        );
    }
    record(
        "spiral",
        format_args!(
            "gain={k} x1={} x2={} x3={} x40={} upper={limit}",
            values[1],
            values[2],
            values[3],
            bounds.lower()
        ),
    );
}

#[test]
fn mass_spiral_long_legs() {
    let b = &mut Budget::default();
    let k = gain(q(1, 2));
    assert_eq!(k, q(981, 1000));
    let bounds = bracket(
        affine(Q::from(6), k.clone()),
        Q::from(0),
        40,
        Upper::Contraction(k.clone()),
        b,
    )
    .unwrap();
    let limit = bounds.upper().unwrap();
    assert_eq!(limit, &q(6000, 19));
    let over = gain(q(51, 100));
    assert_eq!(over, q(50031, 50000));
    let Outcome::LeftBound { chain, .. } = spiral(&over, 40) else {
        panic!("missed exit")
    };
    assert_eq!(chain.len(), 18);
    record(
        "long",
        format_args!(
            "gain={k} upper={limit} divergent={over} exit={}",
            chain.len() - 1
        ),
    );
}

#[test]
fn divergent_loop_left_bound() {
    for (length, expected_gain, step, name) in [
        (q(3, 5), q(2943, 2500), 9, "divergent"),
        (q(13, 25), q(12753, 12500), 15, "ka077"),
        (q(500, 981), Q::from(1), 17, "unit_gain"),
    ] {
        let k = gain(length);
        assert_eq!(k, expected_gain);
        let Outcome::Budget { last, iterations } = spiral(&k, 2) else {
            panic!("cap treated as convergence")
        };
        assert_eq!(iterations, 2);
        let f = affine(Q::from(6), k.clone());
        assert!(!is_upper_witness(|x| f(x, &mut Budget::default()), &last).unwrap());
        let Outcome::LeftBound {
            chain,
            first_exceeding_component,
        } = spiral(&k, step)
        else {
            panic!("no witness at iteration {step}")
        };
        assert_eq!(first_exceeding_component, 0);
        assert_eq!(chain.len(), step + 1);
        assert_eq!(chain[0], Q::from(0));
        for (i, pair) in chain.windows(2).enumerate() {
            assert!(pair[0] <= Q::from(100));
            assert_eq!(
                f(&pair[0], &mut Budget::default()).unwrap(),
                pair[1],
                "edge {i}"
            );
        }
        assert!(chain[step] > Q::from(100));
        record(
            name,
            format_args!("gain={k} cap2={last} exit={step} last={}", chain[step]),
        );
    }
}

#[test]
fn left_bound_chain_replays() {
    let f = |(x, y): &(u32, u32)| (x + 1, y + 3);
    let poset = Product(Chain(0), Chain(0));
    let bound = (9, 7);
    let Outcome::LeftBound {
        chain,
        first_exceeding_component,
    } = kleene(f, &poset, &bound, 3).unwrap()
    else {
        panic!("no resource witness")
    };
    assert_eq!(first_exceeding_component, 1);
    assert_eq!(chain, [(0, 0), (1, 3), (2, 6), (3, 9)]);
    for (i, pair) in chain.windows(2).enumerate() {
        assert!(poset.leq(&pair[0], &bound));
        assert_eq!(f(&pair[0]), pair[1], "edge {i}");
    }
    assert!(!poset.leq(chain.last().unwrap(), &bound));
    record(
        "replay",
        format_args!(
            "component={first_exceeding_component} states={}",
            chain.len()
        ),
    );
}

// One unit is 0.05 kg. Total mass in these units is 120 + 12 * rating.
// The gain applies to all twelve actuators, hence the second division by 12.
fn required(rating: &u32) -> u32 {
    ((120_u32 + 12 * *rating) * 2943).div_ceil(12 * 5000)
}

#[test]
fn catalogue_fixed_point_exact_equality() {
    let mut visited = Vec::new();
    let out = kleene(
        |x| {
            visited.push(*x);
            required(x)
        },
        &Chain(0),
        &100,
        7,
    )
    .unwrap();
    assert_eq!(visited, [0, 6, 10, 12, 13, 14, 15]);
    assert_eq!(
        out,
        Outcome::FixedPoint {
            value: 15,
            iterations: 6
        }
    );
    assert_eq!(
        kleene(required, &Chain(0), &100, 6).unwrap(),
        Outcome::Budget {
            last: 15,
            iterations: 6
        }
    );
    record("catalogue", format_args!("visits={visited:?}"));
}

#[test]
fn catalogue_fixed_point_is_least() {
    let fixed: Vec<_> = (0..=100).filter(|i| required(i) == *i).collect();
    assert_eq!(fixed, [15, 16]);
    let Outcome::FixedPoint { value, .. } = kleene(required, &Chain(0), &100, 101).unwrap() else {
        panic!("missed the least catalogue point")
    };
    assert_eq!(value, fixed[0]);
    // Relabel every rating by the strictly increasing map i ↦ 7i + 3.
    let relabel = |i| 7 * i + 3;
    let step = |i: &u32| relabel(required(&((i - 3) / 7)));
    assert_eq!(
        kleene(step, &Chain(relabel(0)), &relabel(100), 101).unwrap(),
        Outcome::FixedPoint {
            value: relabel(value),
            iterations: 6
        }
    );
    record(
        "least",
        format_args!(
            "fixed={fixed:?} least={value} relabelled={}",
            relabel(value)
        ),
    );
}

#[test]
fn starting_above_bottom_misses_the_least_point() {
    let f = |x: &u8| match *x {
        0..=2 => 2,
        3..=7 => 7,
        _ => 9,
    };
    let wrong = f(&5);
    assert_eq!(f(&wrong), wrong);
    assert_eq!(wrong, 7);
    let out = kleene(f, &Chain(0), &9, 2).unwrap();
    assert_eq!(
        out,
        Outcome::FixedPoint {
            value: 2,
            iterations: 1
        }
    );
    assert_ne!(
        out,
        Outcome::FixedPoint {
            value: wrong,
            iterations: 1
        }
    );
    record(
        "wrong_start",
        format_args!("start=5 fixed={wrong} least={}", f(&0)),
    );
}

#[test]
fn pack_small_increment_is_not_a_fixed_point() {
    let b = &mut Budget::default();
    let k = q(99, 100);
    let f = affine(Q::from(1), k.clone());
    let count = 527;
    let pack = bracket(&f, Q::from(0), count, Upper::Contraction(k.clone()), b).unwrap();
    let x = pack.lower();
    assert!(q(99499, 1000) < *x && *x < q(99500, 1000));
    assert_eq!(pack.upper(), Some(&Q::from(100)));
    let y = f(x, b).unwrap();
    let z = f(&y, b).unwrap();
    // The increments decrease geometrically. Locate the first strict
    // crossing on the two adjacent steps of the worked example.
    let increments = [y.minus(x, b).unwrap(), z.minus(&y, b).unwrap()];
    let first = count + increments.iter().position(|d| d < &q(5, 1000)).unwrap();
    assert_eq!(first, 528);
    assert!(increments[0] > q(5, 1000));
    assert!(!is_upper_witness(|t| f(t, b), &y).unwrap());
    assert_eq!(f(&q(199, 2), b).unwrap(), q(99505, 1000));
    assert_eq!(f(&q(999, 10), b).unwrap(), q(99901, 1000));
    let rejected = bracket(&f, Q::from(0), 2, Upper::Witness(q(999, 10)), b).unwrap();
    assert_eq!(rejected.label(), "lower-bound-only");
    assert_eq!(rejected.upper(), None);
    assert_eq!(
        bracket(&f, Q::from(0), 2, Upper::None, b).unwrap(),
        rejected
    );
    let proposal = bracket(&f, q(199, 2), 1, Upper::Contraction(k), b).unwrap();
    assert_eq!(proposal.upper(), Some(&Q::from(100)));
    record(
        "pack",
        format_args!("x527={x} upper={} strict5g={first}", pack.upper().unwrap()),
    );
    record(
        "increment",
        format_args!("x528={y} rejected={}", rejected.label()),
    );
}

#[test]
fn mass_spiral_fill_error_ka262() {
    let k = gain(q(3, 10));
    let b = &mut Budget::default();
    // The worked card rounds the input. Keep the registered input too.
    for (name, added, expected) in [
        ("ka262", "20.7572625", q(1660581, 32912)),
        ("rounded_input", "20.8", q(104000, 2057)),
    ] {
        let base = Q::parse_design(added, b).unwrap();
        let f = affine(base.clone(), k.clone());
        let bounds = bracket(&f, Q::from(0), 40, Upper::Contraction(k.clone()), b).unwrap();
        assert_eq!(bounds.upper(), Some(&expected));
        assert_eq!(f(&expected, b).unwrap(), expected);
        assert!(bounds.lower() > &q(30000, 2057));
        record(name, format_args!("structure={base} upper={expected}"));
    }
}

#[test]
fn antichain_minimal_and_maximal() {
    type Pair = (u8, u8);
    let p = Product(Chain(0), Chain(0));
    let items: [Pair; 5] = [(1, 5), (2, 2), (3, 3), (5, 1), (2, 6)];
    let minima = Antichain::minimal(&p, items).unwrap();
    assert_eq!(minima.members(), &[(1, 5), (2, 2), (5, 1)]);
    assert_eq!(
        Antichain::maximal(&p, items).unwrap().members(),
        &[(2, 6), (3, 3), (5, 1)]
    );
    assert!(!is_antichain(&p, &items));
    assert!(is_antichain(&p, minima.members()));
    assert!(!is_antichain(&p, &[(1, 2), (1, 2)]));
    let bytes = |&(x, y): &Pair| vec![x, y];
    let digest = minima.digest(bytes);
    assert_eq!(
        digest.to_hex(),
        "7decf0ca0220d9e110a300cd3e6be2966d32a5a26795e783225ad2bf4d27523f"
    );
    for mut code in 0..120 {
        let mut permuted = items;
        for i in (1..items.len()).rev() {
            permuted.swap(i, code % (i + 1));
            code /= i + 1;
        }
        let result = Antichain::minimal(&p, permuted.into_iter().chain([items[0]])).unwrap();
        assert_eq!(result, minima);
        assert_eq!(result.digest(bytes), digest);
    }
    // Requiring strict improvement of the first coordinate keeps (2, 6)
    // in this two-point set. Equality of that coordinate must suffice.
    let pair = [(2, 2), (2, 6)];
    assert!(dominates(&p, &pair[0], &pair[1]));
    assert_eq!(Antichain::minimal(&p, pair).unwrap().members(), &[(2, 2)]);
    record(
        "antichain",
        format_args!("points={:?} digest={}", minima.members(), digest.to_hex()),
    );
    record("strict_coordinate", format_args!("dominated={:?}", pair[1]));
}

#[test]
fn frontier_capacity_and_dominated_inputs() {
    // A real width-65,536 antichain, plus one dominated extra candidate.
    let plane = Product(Chain(0), Chain(0));
    let line = (0..MAX_ANTICHAIN).map(|i| (i, MAX_ANTICHAIN - i));
    let full = Antichain::minimal(&plane, line.clone().chain([(1, MAX_ANTICHAIN)])).unwrap();
    assert_eq!(full.members().len(), MAX_ANTICHAIN);
    assert!(is_antichain(&plane, full.members()));
    assert!(AntichainOrder(&plane).leq(&full, &full));
    let overflow = Antichain::minimal(&plane, line.chain([(MAX_ANTICHAIN, 0)])).unwrap_err();
    assert_eq!(
        overflow,
        OrderError::Capacity {
            requested: 65_537,
            limit: 65_536
        }
    );
    record(
        "capacity",
        format_args!("width={} overflow={overflow:?}", full.members().len()),
    );
}

#[test]
fn every_frontier_on_a_small_grid() {
    // Compare the sorted pair sweep and binary-search membership to
    // direct existential tests, including ties and empty sets.
    let p = Product(Chain(0), Chain(0));
    let grid = |i: usize| (i / 3, i % 3);
    let mut cases = 0;
    for mask in 0..512 {
        let data: Vec<_> = (0..9).filter(|i| mask & (1 << i) != 0).map(grid).collect();
        let up = UpSet::new(&p, data.iter().copied()).unwrap();
        let down = DownSet::new(&p, data.iter().copied()).unwrap();
        for (x, y) in (0..9).map(grid) {
            assert_eq!(
                up.contains(&p, &(x, y)),
                data.iter().any(|&(a, b)| a <= x && b <= y)
            );
            assert_eq!(
                down.contains(&p, &(x, y)),
                data.iter().any(|&(a, b)| x <= a && y <= b)
            );
            cases += 1;
        }
    }
    // Lexicographic storage is unrelated to a mixed order.
    let mixed = Product(Chain(0), Opposite(Chain(0)));
    let a = Antichain::minimal(&mixed, [(2, 4), (1, 1), (1, 3), (2, 2)]).unwrap();
    assert_eq!(a.members(), &[(1, 3), (2, 4)]);
    record("grid", format_args!("membership_pairs={cases}"));
}

#[test]
fn upset_membership_by_antichain() {
    // A non-lattice. The two lower elements have two minimal common
    // upper bounds, so choosing a single join would drop one.
    let p = FiniteOrder::new(4, |a, b| a == b || (a < 2 && b >= 2)).unwrap();
    let a = UpSet::new(&p, [0]).unwrap();
    let b = UpSet::new(&p, [1]).unwrap();
    let x = DownSet::new(&p, [2]).unwrap();
    let y = DownSet::new(&p, [3]).unwrap();
    let common = a.intersection(&p, &b, p.elements()).unwrap();
    let lower = x.intersection(&p, &y, p.elements()).unwrap();
    assert_eq!(common.generators().members(), &[2, 3]);
    assert_eq!(lower.generators().members(), &[0, 1]);
    for i in p.elements() {
        assert_eq!(a.contains(&p, &i), i != 1);
        assert_eq!(x.contains(&p, &i), i != 3);
        assert!(a.union(&p, &b).unwrap().contains(&p, &i));
        assert!(x.union(&p, &y).unwrap().contains(&p, &i));
        assert_eq!(common.contains(&p, &i), i >= 2);
        assert_eq!(lower.contains(&p, &i), i < 2);
    }
    let empty = UpSet::new(&p, []).unwrap();
    assert_eq!(a.union(&p, &empty).unwrap(), a);
    assert_eq!(a.intersection(&p, &empty, p.elements()).unwrap(), empty);
    record(
        "sets",
        format_args!(
            "up={:?} down={:?}",
            common.generators().members(),
            lower.generators().members()
        ),
    );
}

#[test]
fn one_minimal_predicate() {
    let pred = |&(x, y): &(u8, u8)| x + y >= 4;
    let minimal = one_minimal(pred, &(2, 2), [(1, 2), (2, 1)]);
    let reducible = one_minimal(pred, &(2, 3), [(1, 3), (2, 2)]);
    assert!(minimal && !reducible);
    assert!(!one_minimal(pred, &(0, 0), []));
    // One-minimality does not imply global minimality for this predicate.
    assert!(one_minimal(|x| *x == 0 || *x == 2, &2, [1]));
    record("covers", format_args!("at22={minimal} at23={reducible}"));
}

#[test]
fn finite_order_validation() {
    let cycle = FiniteOrder::new(2, |_, _| true).unwrap_err();
    assert_eq!(cycle, OrderError::NotAntisymmetric { a: 0, b: 1 });
    assert_eq!(
        FiniteOrder::new(2, |a, b| a < b).unwrap_err(),
        OrderError::NotReflexive { a: 0 }
    );
    let broken = FiniteOrder::new(66, |a, b| a == b || (a, b) == (1, 63) || (a, b) == (63, 65));
    assert_eq!(
        broken.unwrap_err(),
        OrderError::NotTransitive { a: 1, b: 63, c: 65 }
    );
    let finite = FiniteOrder::new(66, |a, b| a >= b).unwrap();
    let reverse = finite.bounded().unwrap();
    assert_eq!(reverse.bottom(), 65);
    assert!(!finite.leq(&65, &66));
    assert_eq!(
        kleene(|x| x.saturating_sub(1), &reverse, &0, 66).unwrap(),
        Outcome::FixedPoint {
            value: 0,
            iterations: 65
        }
    );
    let unordered = FiniteOrder::new(3, |a, b| a == b).unwrap();
    assert!(unordered.bounded().is_none());
    assert!(
        FiniteOrder::new(0, |_, _| unreachable!())
            .unwrap()
            .bounded()
            .is_none()
    );
    let too_many = FiniteOrder::new(4097, |_, _| panic!("checked before enumeration"));
    assert_eq!(MAX_FINITE_ORDER, 4096);
    assert_eq!(
        too_many.unwrap_err(),
        OrderError::Capacity {
            requested: 4097,
            limit: 4096
        }
    );
    assert_eq!(MAX_ANTICHAIN, 65_536);
    assert_eq!(
        Antichain::minimal(&finite, [66]),
        Err(OrderError::OutsideDomain)
    );
    record("cycle", format_args!("{cycle:?}"));
}

#[test]
fn product_and_opposite_orders() {
    let cost = Product(Chain(0), Opposite(Chain(0)));
    assert!(cost.leq(&(1, 5), &(2, 3)));
    assert!(!cost.leq(&(1, 3), &(2, 5)));
    let p = ProductN(vec![Chain(0), Chain(1), Chain(2)]);
    assert_eq!(p.bottom(), vec![0, 1, 2]);
    assert!(!p.leq(&vec![0, 1], &p.bottom()));
    assert!(!p.leq(&p.bottom(), &vec![0, 1, 2, 3]));
    assert_eq!(
        p.first_exceeding_component(&vec![0, 3, 4], &p.bottom()),
        Some(1)
    );
    assert_eq!(
        kleene(|_| vec![1, 2], &p, &vec![2, 3, 4], 1),
        Err(IterationError::OutsideDomain { k: 0 })
    );
    assert_eq!(
        kleene(|x| x.clone(), &p, &vec![0, 1], 1),
        Err(IterationError::InvalidBound)
    );
    record("product", format_args!("bottom={:?}", p.bottom()));
}

#[test]
fn not_ascending_detected() {
    let order = Chain(0_usize);
    let bad = |x: &usize| [0, 2, 1][*x];
    // Checking only the orbit of zero would miss this decrease.
    let violation = check_monotone(bad, &order, &[0, 1, 2]);
    assert_eq!(violation, Monotonicity::Violation { a: 1, b: 2 });
    assert_eq!(
        check_monotone(|x| x + 1, &order, &[2, 1, 0]),
        Monotonicity::Monotone
    );
    let result = kleene(|x| 1 - x, &order, &1, 2);
    assert_eq!(
        result,
        Err(IterationError::NotAscending {
            k: 1,
            x_k: 1,
            x_k1: 0
        })
    );
    assert_eq!(
        kleene(|_| panic!("zero budget"), &order, &1, 0),
        Ok(Outcome::Budget {
            last: 0,
            iterations: 0
        })
    );
    record("flip", format_args!("result={result:?}"));
    record("monotonicity", format_args!("{violation:?}"));
}

#[test]
fn antichain_kleene_two_resources() {
    let p = Product(Chain(0_u8), Chain(0_u8));
    let order = AntichainOrder(&p);
    let bound = Antichain::minimal(&p, [(15, 15)]).unwrap();
    let next = |a: &Antichain<(u8, u8)>| {
        a.members()
            .iter()
            .flat_map(|&(x, y)| [(x + u8::from(x < 3), y), (x, y + u8::from(y < 5)), (15, 15)])
            .collect::<Vec<_>>()
    };
    let Outcome::FixedPoint { value, iterations } = kleene_antichain(next, &p, &bound, 32).unwrap()
    else {
        panic!("two-resource loop failed to stabilize")
    };
    assert_eq!(value.members(), &[(0, 5), (3, 0)]);
    assert!(order.leq(&order.bottom(), &value));
    assert!(order.leq(&value, &bound));
    let feasible = UpSet::new(&p, value.members().iter().copied()).unwrap();
    for x in 0..16 {
        for y in 0..16 {
            let singly = Antichain::minimal(&p, [(x, y)]).unwrap();
            let closes = next(&singly).iter().any(|&(a, b)| a <= x && b <= y);
            assert_eq!(closes, x >= 3 || y >= 5);
            assert_eq!(
                feasible.contains(&p, &(x, y)),
                closes,
                "resource pair {x},{y}"
            );
        }
    }
    record(
        "pareto",
        format_args!("points={:?} iterations={iterations}", value.members()),
    );
}

#[test]
fn continuous_proposals_are_checked() {
    let b = &mut Budget::default();
    let mut calls = 0;
    let rejected = bracket(
        |x: &f64, _| {
            calls += 1;
            Ok(1.0 + 0.99 * x)
        },
        0.0,
        8,
        Upper::Contraction(0.1),
        b,
    )
    .unwrap();
    assert_eq!(calls, 9);
    assert_eq!(rejected.label(), "lower-bound-only");
    assert_eq!(rejected.arithmetic(), "continuous-f64");
    let rounded = bracket(|x: &f64, _| Ok(*x + 1.0), 1e30, 2, Upper::None, b).unwrap();
    assert_eq!(rounded.label(), "lower-bound-only");
    assert_eq!(
        bracket(|x: &f64, _| Ok(*x), 0.0, 1, Upper::Contraction(1.0), b),
        Err(IterationError::Map(OrderError::InvalidContraction))
    );
    assert_eq!(
        is_upper_witness(|_| Ok(f64::INFINITY), &0.0),
        Err(Error::NonFinite)
    );
    assert_eq!(
        bracket(|_, _| Ok(f64::NAN), 0.0, 1, Upper::None, b),
        Err(IterationError::Map(OrderError::Arithmetic(
            Error::NonFinite
        )))
    );
    let mut tiny = Budget::new("spiral", "0..100", 8);
    record(
        "bad_contraction",
        format_args!("evaluations={calls} result={}", rejected.label()),
    );
    assert!(matches!(
        bracket(
            affine(Q::from(6), q(2943, 5000)),
            Q::from(0),
            40,
            Upper::None,
            &mut tiny
        ),
        Err(IterationError::Map(OrderError::Arithmetic(Error::Budget(
            _
        ))))
    ));
}

#[test]
fn increasing_structure_increases_the_least_mass() {
    let k = gain(q(3, 10));
    let b = &mut Budget::default();
    let mut last = Q::from(0);
    for mf in 1..=20 {
        let result = bracket(
            affine(Q::from(mf), k.clone()),
            Q::from(0),
            40,
            Upper::Contraction(k.clone()),
            b,
        )
        .unwrap();
        let upper = result.upper().unwrap();
        assert_eq!(upper, &q(mf * 5000, 2057));
        assert!(upper > &last);
        last = upper.clone();
    }
    record("raising_structure", format_args!("last={last}"));
}
