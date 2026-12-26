//! N10a-11. Test the reference first. Production subjects bind to the
//! same laws at BD-052, BD-063 and BD-077.
#![forbid(unsafe_code)]

#[path = "support/budget.rs"]
mod budget;
#[path = "support/invalidation.rs"]
mod invalidation;

use budget::{
    BudgetSubject, Bus, Closure, Invalid, LONG, Reference, SHORT, Spiral, WithOrder, q, real,
};
use frob_core::exact::{Budget, Rational as Q};
use frob_core::testkit::prop::{Gen, base_seed};
use invalidation::{EditSubject, GLOBALS, Memo, Product, QUAD, digest};
use std::collections::BTreeSet;
use std::io::{self, Write};

fn generator(name: &str) -> Gen {
    let seed = std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().unwrap());
    Gen::new(base_seed("frob-design", name, seed), 0)
}

#[test]
fn b1_kleene_finite_chains() {
    fn check<S: BudgetSubject>() {
        let mut rng = generator("b1_kleene_finite_chains");
        for case in 0..1000 {
            let n = rng.u64_range(0, 1, 64);
            let mut random_map = || {
                let mut image: Vec<_> = (0..n)
                    .map(|_| rng.u64_range(1, 0, n - 1) as usize)
                    .collect();
                image.sort_unstable();
                image
            };
            let (a, b) = (random_map(), random_map());
            let series: Vec<_> = a.iter().map(|&x| b[x]).collect();
            for map in [a, series] {
                let first = (0..map.len()).find(|&i| map[i] == i).unwrap();
                assert_eq!(S::least(&map), Ok(first), "case={case} {map:?}");
            }
        }
        assert_eq!(S::least(&[0, 1, 2]), Ok(0));
        assert_eq!(S::least(&[1, 2, 3, 3]), Ok(3));
        assert_eq!(S::least(&[1]), Err(Invalid::OutsideChain));
    }
    check::<WithOrder>();
    check::<Reference>();
}

#[test]
fn b2_mass_spiral_exact() {
    fn check<S: BudgetSubject>() {
        let card = Spiral::read(SHORT);
        let k = q(2943, 5000);
        let mass = q(30000, 2057);
        assert_eq!(card.gain(), k);
        assert_eq!(card.structure, Q::from(6));
        let trace = S::close(&card, 40);
        assert_eq!(trace.verdict, Closure::Fixed(mass.clone()));
        assert_eq!(trace.chain.len(), 41);
        let b = &mut Budget::default();
        let mut power = Q::from(1);
        for (i, value) in trace.chain.iter().enumerate() {
            let expected = mass
                .times(&Q::from(1).minus(&power, b).unwrap(), b)
                .unwrap();
            assert_eq!(value, &expected, "iteration {i}");
            power = power.times(&k, b).unwrap();
        }
        let kg = real(&mass);
        let relative = (S::iterate_f64(&card, 40) / kg - 1.).abs();
        assert!(relative <= 1e-9, "relative={relative}");
        assert!((S::iterate_f64(&card, 39) / kg - 1.).abs() > 1e-9);
        assert_eq!(
            format!("{:.2} {:.2} {kg:.1}", real(&k), kg / 6.),
            "0.59 2.43 14.6"
        );
        assert_eq!(format!("{:.4} {kg:.2}", kg / 6.), "2.4307 14.58");
        writeln!(
            io::stdout().lock(),
            "{}_short gain={} mass_kg={kg} relative={relative}",
            S::METRIC_PREFIX,
            real(&k)
        )
        .unwrap();
    }
    check::<WithOrder>();
    check::<Reference>();
}

#[test]
fn b2_mass_spiral_long_leg() {
    fn check<S: BudgetSubject>() {
        let mut p = Spiral::read(SHORT);
        p.length = q(1, 2);
        assert_eq!(p.gain(), q(981, 1000));
        // The finite fixed point exceeds the short fixture's declared bound.
        assert_eq!(S::close(&p, 40).verdict, Closure::AboveBound);
        p.bound = Q::from(400);
        let Closure::Fixed(mass) = S::close(&p, 40).verdict else {
            panic!("missed finite point")
        };
        assert_eq!(mass, q(6000, 19));
        let factor = real(&mass) / 6.;
        assert_eq!(format!("{factor:.1} {factor:.0}"), "52.6 53");
    }
    check::<WithOrder>();
    check::<Reference>();
}

#[test]
fn b3_divergent_loop() {
    fn check<S: BudgetSubject>() {
        let mut p = Spiral::read(LONG);
        assert_eq!(p.length, q(13, 25));
        assert_eq!(p.gain(), q(12753, 12500));
        assert_eq!(
            S::close(&p, 2).verdict,
            Closure::Exhausted,
            "KA-077: observed closure after two steps at L = 0.52 m, the cap is not convergence"
        );
        for length in [p.length.clone(), q(500, 981)] {
            p.length = length;
            let trace = S::close(&p, 40);
            let k = p.gain();
            assert_eq!(
                trace.verdict,
                Closure::Divergent {
                    code: "FROB-REF-116",
                    gain: k.clone(),
                    parameters: Box::new(p.clone())
                }
            );
            assert_eq!(trace.chain[0], Q::from(0));
            let b = &mut Budget::default();
            for step in trace.chain.windows(2) {
                assert!(step[0] < step[1] && step[0] <= p.bound);
                assert_eq!(
                    step[1],
                    p.structure.plus(&k.times(&step[0], b).unwrap(), b).unwrap()
                );
            }
            let last = trace.chain.last().unwrap();
            assert!(last > &p.bound);
            writeln!(
                io::stdout().lock(),
                "{}_divergent gain={} bound_kg={} witness_kg={} steps={}",
                S::METRIC_PREFIX,
                real(&k),
                real(&p.bound),
                real(last),
                trace.chain.len() - 1
            )
            .unwrap();
        }
    }
    check::<WithOrder>();
    check::<Reference>();
}

#[test]
fn b3_step_catalogue() {
    fn check<S: BudgetSubject>() {
        let p = Spiral::read(SHORT);
        // Torque ratings 3, 6, 12 Nm at 15 Nm/kg. Required torques are
        // 6.1803, 7.9461, 11.4777 Nm respectively.
        let entries = [
            (Q::from(3), q(1, 5)),
            (Q::from(6), q(2, 5)),
            (Q::from(12), q(4, 5)),
        ];
        assert_eq!(S::catalogue(&p, &entries), Ok(Some(2)));
        assert_eq!(S::catalogue(&p, &entries[..2]), Ok(None));
        let mut extended = entries.to_vec();
        extended.push((Q::from(15), Q::from(1)));
        assert_eq!(
            S::catalogue(&p, &extended),
            Ok(Some(2)),
            "least of two closing assignments"
        );
    }
    check::<WithOrder>();
    check::<Reference>();
}

#[test]
fn b4_non_monotone_refused() {
    fn check<S: BudgetSubject>() {
        // The decrease lies beyond a fixed point at zero.
        assert_eq!(S::least(&[0, 2, 1]), Err(Invalid::Decreasing(1)));
        let entries = [(Q::from(3), q(2, 5)), (Q::from(6), q(1, 5))];
        assert_eq!(
            S::catalogue(&Spiral::read(SHORT), &entries),
            Err(Invalid::Decreasing(0))
        );
    }
    check::<WithOrder>();
    check::<Reference>();
}

#[test]
fn b5_two_finger_bus() {
    fn check<S: BudgetSubject>() {
        let mut bus = Bus::read();
        assert_eq!((bus.capacity, bus.needs, bus.deadline), (1, [1, 1], 2));
        assert!(S::schedules(&bus, 1).is_empty());
        let schedules = S::schedules(&bus, bus.deadline);
        assert_eq!(
            schedules,
            BTreeSet::from([[0, 1], [1, 0]]),
            "KA-080: observed schedules on a unit bus must include both finger orders"
        );
        bus.capacity = 2;
        assert_eq!(S::schedules(&bus, 1), BTreeSet::from([[0, 0]]));
        bus.needs[0] = 3;
        assert!(S::schedules(&bus, 2).is_empty());
        writeln!(io::stdout().lock(), "c12_bus feasible={schedules:?}").unwrap();
    }
    check::<Reference>();
}

#[test]
fn b6_controls() {
    fn check<C: EditSubject, S: BudgetSubject>() {
        let mut memo = C::default();
        let initial = memo.compile(QUAD).unwrap();
        assert_eq!(initial.bytes, QUAD.full());
        let mut p = QUAD;
        p.offsets[0] *= -1;
        let mirror = memo.compile(p).unwrap();
        assert_eq!(mirror.bytes, p.full());
        for i in 1..4 {
            let sibling = Product::Leg(i);
            assert_eq!(mirror.bytes[&sibling], initial.bytes[&sibling]);
            assert!(!mirror.invalidated.contains(&sibling));
            assert!(!mirror.evaluated.contains(&sibling));
        }
        assert!(mirror.evaluated.contains(&Product::Leg(0)));
        p.bus += 1;
        let shared = memo.compile(p).unwrap();
        assert_eq!(
            shared.invalidated,
            BTreeSet::from(GLOBALS),
            "KA-079: observed invalidation after a bus edit must include every global result"
        );
        assert_eq!(shared.evaluated, shared.invalidated);
        assert_eq!(shared.bytes, p.full());
        p.orientations[1] = 1;
        assert!(matches!(memo.compile(p), Err("FROB-REF-108")));
        p.orientations[1] = -1;
        assert!(memo.compile(p).unwrap().evaluated.is_empty());
        let bus = Bus::read();
        assert!(!S::schedules(&bus, bus.deadline).is_empty());
        writeln!(
            io::stdout().lock(),
            "c12_edits mirror={:?} shared={:?}",
            mirror.invalidated,
            shared.invalidated
        )
        .unwrap();
    }
    check::<Memo, Reference>();
}

#[test]
fn b7_invalidation_superset() {
    fn check<C: EditSubject>() {
        let mut rng = generator("b7_invalidation_superset");
        let mut memo = C::default();
        let mut design = QUAD;
        let mut previous = design.full();
        assert_eq!(memo.compile(design).unwrap().bytes, previous);
        for case in 0..10_000 {
            let original = design;
            let field = rng.u64_range(0, 0, 8) as usize;
            let step = rng.i64_range(1, 1, 11);
            match field {
                0..=3 => {
                    design.offsets[field] = if rng.bool(2) {
                        -design.offsets[field]
                    } else {
                        design.offsets[field] + step
                    }
                }
                4 => design.bus += step,
                5 => design.sink += step,
                6 => design.linkage += step,
                7 => design.contact += step,
                _ => design.label += 1,
            }
            let result = memo.compile(design).unwrap();
            let shadow = design.full();
            for (product, truth) in &shadow {
                if !result.invalidated.contains(product) {
                    assert_eq!(
                        &previous[product], truth,
                        "first stale reuse case={case} field={field} product={product:?}"
                    );
                }
                assert_eq!(
                    &result.bytes[product], truth,
                    "case={case} field={field} product={product:?}"
                );
            }
            assert_eq!(result.bytes.len(), shadow.len());
            assert!(result.evaluated.is_subset(&result.invalidated));
            match field {
                0..=3 => {
                    for i in 0..4 {
                        if i != field {
                            assert!(!result.invalidated.contains(&Product::Leg(i)));
                        }
                    }
                }
                4..=7 => assert_eq!(result.invalidated, BTreeSet::from(GLOBALS)),
                _ => assert!(result.invalidated.is_empty()),
            }
            let restored = memo.compile(original).unwrap();
            assert_eq!(restored.bytes, previous, "inverse edit {case}");
            assert!(restored.evaluated.is_empty(), "inverse edit {case}");
            let replay = memo.compile(design).unwrap();
            assert_eq!(replay.bytes, shadow);
            assert!(replay.evaluated.is_empty());
            previous = shadow;
        }
        writeln!(io::stdout().lock(), "c12_shadow edits=10000").unwrap();
    }
    check::<Memo>();
}

#[test]
fn b8_hash_only_reuse_refused() {
    fn check<C: EditSubject>() {
        let mut memo = C::default();
        memo.compile(QUAD).unwrap();
        memo.forget_implication(Product::Leg(0));
        let mut edited = QUAD;
        edited.bus += 1;
        // Leg 0 is an exact byte hit across this edit. It still needs its
        // own equality witness before its local verdict can transfer.
        assert!(
            matches!(memo.compile(edited), Err("FROB-REF-835")),
            "CX-037: a cache hit without an equality witness requires FROB-REF-835"
        );

        let deps = [QUAD.offsets[0], QUAD.bus];
        let changed = [QUAD.offsets[0], QUAD.bus + 1];
        let key = Some(digest(&deps));
        assert_eq!(digest(&deps[..1]), digest(&changed[..1]));
        assert_eq!(C::authorize(Some("equality"), key, &deps, &deps), Ok(()));
        assert_eq!(C::authorize(None, key, &deps, &deps), Err("FROB-REF-835"));
        assert_eq!(
            C::authorize(Some("equality"), key, &deps, &changed),
            Err("FROB-REF-835")
        );
        for rule in ["future", "symmetry", "polarity", "monotonicity"] {
            assert_eq!(
                C::authorize(Some(rule), key, &deps, &changed),
                Err("FROB-REF-835")
            );
        }
        assert_eq!(
            C::authorize(Some("equality"), None, &deps, &deps),
            Err("FROB-REF-162")
        );
        assert_eq!(
            C::authorize(Some("equality"), Some(digest(&changed)), &deps, &deps),
            Err("FROB-REF-162")
        );
    }
    check::<Memo>();
}
