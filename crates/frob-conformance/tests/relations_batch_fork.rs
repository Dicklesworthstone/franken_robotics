//! §38.7, MR-01..14. These host witnesses check arithmetic and the registry.
//! Site callbacks and qualification campaigns have separate owners and counts.
#![forbid(unsafe_code)]

#[path = "support/registered_relations.rs"]
mod registered_relations;

use std::collections::BTreeSet;
use std::fs;

use frob_conformance::compendium::{
    d5, d6, d8,
    rat::{BigNat, Rat, r, ri},
};
use frob_conformance::control_runner::examples::{
    clopper_pearson_interval_975, docking_two_gains_admitted,
};
use frob_conformance::control_runner::{
    MutationRoute, inspect_cargo_args,
    mutation::{
        check_manifest_declares_feature, crate_uses_planted, is_compile_time_feature_defect,
        resolve_mutation_route,
    },
};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::controls_print;
use frob_conformance::counterexamples::SeedMap;
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::obligations::bounds::binomial_upper_crit;
use frob_conformance::relations::{GATE, TARGET, generator};
use frob_conformance::tiers::builtins;
use frob_core::testkit::prop::Gen;
use frob_core::testkit::registry::{CompareKind, ControlKind, ControlState, Counterexamples};
use registered_relations::{check_sites, registry, root};

#[test]
fn batch_fork_registry_and_mutation_routes() {
    use CompareKind::{Bits, Bound, Exact};

    let (rows, controls) = registry();
    let (map, present) = SeedMap::load(root()).unwrap();
    assert!(present);
    let (catalogue, present) = Counterexamples::load(root()).unwrap();
    assert!(present);
    let gates = GateRegistry::load(root()).unwrap();
    let mut linked = BTreeSet::new();
    let mut direct = 0;
    let mut reused = 0;
    for (id, sites, comparison, source, names) in [
        (
            "MR-01",
            "strict lockstep cuda metal",
            Bits,
            "INV-KIN-04 INV-NUM-03 GATE-KIN-05",
            "capacity-shaped-tree normalizer-in-segment",
        ),
        (
            "MR-02",
            "lockstep cuda metal",
            Bits,
            "GATE-KIN-06 INV-PHYLUM-02",
            "late-cohort-row",
        ),
        (
            "MR-03",
            "host lockstep cuda metal",
            Bits,
            "INV-NUM-04",
            "sequential-stream",
        ),
        ("MR-04", "strict lockstep", Bits, "C-22", "mechanical-orbit"),
        ("MR-05", "host strict", Bits, "C-22", "omit-second-moment"),
        (
            "MR-06",
            "host strict lockstep cuda metal",
            Bits,
            "C-21",
            "scale-by-ten",
        ),
        (
            "MR-07",
            "host lockstep cuda metal",
            Bits,
            "PO-NUM-02 PO-TRAC-03",
            "chol-scale-by-ten",
        ),
        (
            "MR-08",
            "referee strict lockstep cuda metal",
            Bits,
            "C-27 C-29",
            "strip-prefix-queue share-fork-streams",
        ),
        (
            "MR-09",
            "referee strict",
            Bits,
            "INV-KIN-02 INV-KIN-03",
            "cx-144",
        ),
        (
            "MR-10",
            "host daemon",
            Exact,
            "C-18 GATE-PHYLUM-05",
            "omit-delivery-time",
        ),
        (
            "MR-11",
            "host auditor",
            Exact,
            "C-18 PO-LEMMA-03",
            "hash-only-transfer",
        ),
        (
            "MR-12",
            "host strict",
            Exact,
            "INV-SKEL-02 INT-FSIM-16",
            "missing-key-input",
        ),
        (
            "MR-13",
            "host daemon",
            Bound,
            "GATE-QUAL-01",
            "reuse-clusters-constant-level",
        ),
        ("MR-14", "host", Bound, "C-15", "peek-fixed-n"),
    ] {
        let row = rows.get(id).unwrap();
        let due = match id {
            "MR-10" | "MR-11" | "MR-12" | "MR-13" => "M3",
            _ => "M2",
        };
        assert_eq!(row.due, due, "{id}");
        assert_eq!(row.sites.join(" "), sites, "{id}");
        assert_eq!(row.compare, comparison, "{id}");
        assert!(!row.bound.trim().is_empty(), "{id}");
        for reference in source.split_whitespace() {
            assert!(
                row.source.iter().any(|s| s == reference),
                "{id} {reference}"
            );
        }
        assert_eq!(
            row.mutations.len(),
            names.split_whitespace().count(),
            "{id}"
        );
        for name in names.split_whitespace() {
            let m = row.mutations.iter().find(|m| m.name == name).unwrap();
            assert!(linked.insert(&m.control), "{id} duplicate {name}");
            let c = controls.get(&m.control).unwrap();
            assert_eq!(c.kind, ControlKind::Mutation);
            assert_eq!(c.defect, m.text);
            assert_eq!(c.feature.as_ref(), Some(&m.feature));
            assert_eq!(
                controls
                    .all()
                    .iter()
                    .filter(|other| other.feature == c.feature)
                    .count(),
                1,
                "duplicate plant {name}"
            );
            for gate in &c.gate {
                assert!(
                    gates.get(gate).unwrap().controls.contains(&c.id),
                    "{id} {gate}"
                );
            }
            let seeded = match name {
                "normalizer-in-segment" => Some(("CX-368", "N35-15:normalizer-in-segment")),
                "sequential-stream" => Some(("CX-371", "N35-24:sequential-stream")),
                "chol-scale-by-ten" => Some(("CX-372", "N35-30:chol-scale-by-ten")),
                "cx-144" => Some(("CX-144", "BD-083:cx-144")),
                _ => None,
            };
            if let Some((seed, plant)) = seeded {
                reused += 1;
                assert_eq!(c.seed, seed);
                assert_eq!(map.get(seed, plant), Some(c.id.as_str()));
                assert_eq!(m.feature, name);
                let cx = catalogue.get(seed).unwrap();
                let p = cx.plant.iter().find(|p| p.id == plant).unwrap();
                assert_eq!(p.target.as_ref(), Some(&c.target));
                assert_eq!(p.defect.as_ref(), Some(&c.defect));
                assert_eq!(p.expect.as_ref(), Some(&c.expect));
                assert_eq!(p.feature, c.feature);
                assert!(p.gates.as_ref().unwrap().iter().all(|g| c.gate.contains(g)));
            } else {
                direct += 1;
                assert_eq!(c.seed, id);
                assert_eq!(c.due.as_deref(), Some(due));
                assert_eq!(m.feature, c.id.to_ascii_lowercase());
                assert_eq!(
                    c.expect,
                    format!(
                        "{id} reports at least one violation on {}",
                        row.sites.join(", ")
                    )
                );
            }
            if id == "MR-01" {
                assert!(c.gate.iter().any(|g| g == "GATE-SPARK-15"));
            }
            if id == "MR-08" {
                for gate in ["GATE-AUTOPSY-01", "GATE-AUTOPSY-02"] {
                    assert!(c.gate.iter().any(|g| g == gate));
                }
            }
            let owner = match name {
                "capacity-shaped-tree" => "frob-kernels",
                "normalizer-in-segment" | "chol-scale-by-ten" => "frob-conformance",
                "sequential-stream" => "frob-core",
                "late-cohort-row" | "mechanical-orbit" | "omit-second-moment" | "scale-by-ten" => {
                    "frob-phylum"
                }
                "strip-prefix-queue" | "share-fork-streams" => "frob-chronicle",
                "cx-144" => "frob-dyn",
                "omit-delivery-time" | "hash-only-transfer" => "frob-mission",
                "missing-key-input" => "frob-design",
                "reuse-clusters-constant-level" | "peek-fixed-n" => "frob-arena",
                _ => panic!("no owner for {name}"),
            };
            let expected_state =
                if check_manifest_declares_feature(root(), owner, &m.feature).is_ok() {
                    ControlState::Runnable
                } else {
                    ControlState::Obligation
                };
            assert_eq!(
                c.state, expected_state,
                "{id} {} ({owner}/{})",
                c.id, m.feature
            );
            let route = resolve_mutation_route(root(), c, GATE, "g0_laws", false).unwrap();
            assert_eq!(
                route,
                MutationRoute::WorkspaceTier {
                    crate_name: owner.into(),
                    feature: m.feature.clone(),
                    tier_target: "g3_metamorphic".into(),
                    gate_filter: format!("mutant:{id}"),
                }
            );
            let args = inspect_cargo_args(root(), &route, true);
            let flag = if crate_uses_planted(root(), owner)
                && !is_compile_time_feature_defect(root(), owner, &m.feature)
            {
                "planted".to_owned()
            } else if owner == "frob-conformance" {
                format!("gauntlet-mutations,{}", m.feature)
            } else {
                format!("gauntlet-mutations,{owner}/{}", m.feature)
            };
            assert!(args.windows(2).any(|a| a == ["--features", &flag]));
            assert_eq!(args.last().unwrap(), &format!("mutant:{id}"));
        }
    }
    assert_eq!((direct, reused, linked.len()), (12, 4, 16));
}

#[test]
fn control_printout_agrees_with_loaded_states() {
    let (_, controls) = registry();
    let bytes = fs::read(root().join(CONTROLS_PATH)).unwrap();
    let history =
        fs::read(root().join("crates/frob-conformance/registry/control_history.ndjson")).unwrap();
    let printed = controls_print::print(&bytes, &history).unwrap();
    assert_eq!(
        printed,
        fs::read_to_string(root().join("docs/registers/CONTROLS.md")).unwrap()
    );
    let mut rows = printed.lines().filter(|line| line.starts_with("| NC-"));
    for c in controls.all() {
        let mut fields = rows.next().unwrap().split(" | ");
        assert_eq!(fields.next().unwrap(), format!("| {}", c.id));
        let state = match c.state {
            ControlState::Runnable => "runnable",
            ControlState::Obligation => "obligation",
        };
        assert_eq!(fields.nth(4), Some(state), "{}", c.id);
    }
    assert_eq!(rows.next(), None);
}

#[test]
fn batch_fork_bindings_and_plantability_at_each_milestone() {
    check_sites("MR-", 1..=14, [0, 32, 40, 40]);
}

#[test]
fn mr_01_capacity_and_cotenancy_have_distinct_witnesses() {
    // N35-15's midpoint recursion splits an odd slice after ceil(len/2).
    fn reduce(xs: &[f32]) -> f32 {
        if let [only] = xs {
            return *only;
        }
        let (left, right) = xs.split_at(xs.len().div_ceil(2));
        reduce(left) + reduce(right)
    }
    let mut lanes = [-0.0_f32; 128];
    lanes[..7].copy_from_slice(&[0.0, 0.0, 0.0, 1e8, 1.0, -1e8, 1.0]);
    // The tree anchored to the active length has eight leaves at all capacities.
    for capacity in [12_usize, 18, 32, 64, 128] {
        let bucket = &lanes[..capacity];
        assert_eq!(reduce(&bucket[..7_usize.next_power_of_two()]).to_bits(), 0);
        if capacity.is_power_of_two() {
            // The ordinary batch panel cannot distinguish the two trees.
            assert_eq!(reduce(bucket).to_bits(), 0);
        }
    }
    assert_eq!(reduce(&lanes[..12]).to_bits(), 1.0_f32.to_bits());
    assert_eq!(reduce(&lanes[..18]).to_bits(), 0);

    // Same world, unchanged slot, different neighbour. The normalizer at a
    // frozen segment boundary must not read that neighbour's observation.
    let standardize = |values: &[f32]| {
        let n = values.len() as f32;
        let mean = values.iter().sum::<f32>() / n;
        let variance = values.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n;
        values
            .iter()
            .map(|x| (x - mean) / variance.sqrt().max(f32::EPSILON))
            .collect::<Vec<_>>()
    };
    assert_eq!(standardize(&[1.0]), [0.0]);
    assert_eq!(standardize(&[1.0, 3.0]), [-1.0, 1.0]);
}

#[test]
fn mr_03_stream_independence() {
    let check = |address, step, stream: u64, extra| {
        let mut original = Gen::new(address, step);
        let mut extended = Gen::new(address, step);
        for index in 0..3 {
            let expected = original.draw_at(stream, index);
            assert_eq!(original.next_u64(stream), expected);
            let _ = extended.next_u64(extra);
            assert_eq!(extended.next_u64(stream), expected);
        }
    };
    check(42, 7, 2, 5);
    for i in 0..TARGET {
        let g = generator("MR-03", 42, i);
        let stream = g.draw_at(2, 0);
        check(g.draw_at(0, 0), g.draw_at(1, 0), stream, stream ^ 1);
    }
    // CX-371. With a single cursor the extra draw consumes stream 2's word.
    let mut sequential = Gen::new(42, 7);
    let before = sequential.draw_at(0, 0);
    let _ = sequential.next_u64(0);
    assert_ne!(sequential.next_u64(0), before);
}

#[test]
fn mr_06_power_of_two_bits() {
    let fraction = |x: f64| x.to_bits() & ((1_u64 << 52) - 1);
    let exponent = |x: f64| (x.to_bits() >> 52) & 0x7ff;
    let x = 0.3_f64;
    for (dimension, shift) in [
        ([0, 1, 0], 2),  // length
        ([0, 0, 1], 1),  // time
        ([1, 0, 0], 1),  // mass
        ([0, 1, -2], 0), // gravity
        ([1, 2, -2], 3), // energy
    ] {
        let scale = d5::scale_factor_mlt(&ri(2), &ri(4), &ri(2), dimension);
        let y = x * scale.to_f64();
        assert_eq!(fraction(y), fraction(x));
        assert_eq!(exponent(y), exponent(x) + shift);
    }
    assert_ne!(fraction(x * 10.0), fraction(x));
}

#[test]
fn mr_07_cholesky_scaling() {
    // Store the lower triangle [00, 10, 11]. Use fixed-order, unpivoted f32
    // arithmetic, including the subtraction before the second square root.
    fn factor([a, b, c]: [f32; 3]) -> [f32; 3] {
        let l00 = a.sqrt();
        let l10 = b / l00;
        let l11 = (c - l10 * l10).sqrt();
        assert!(l00.is_normal() && l11.is_normal());
        [l00, l10, l11]
    }
    fn bits(h: [f32; 3], [x, y]: [f32; 2]) -> ([u32; 3], [u32; 3]) {
        let [a, b, c] = h;
        let [l00, l10, l11] = factor(h);
        let actual = factor([x * a * x, y * b * x, y * c * y]);
        let expected = [x * l00, y * l10, y * l11];
        (actual.map(f32::to_bits), expected.map(f32::to_bits))
    }
    let h = [4.0, 2.0, 3.0];
    assert_eq!(
        factor(h).map(f32::to_bits),
        [2.0, 1.0, 2.0_f32.sqrt()].map(f32::to_bits)
    );
    // The stated example is exact even for 10: sqrt(400) = 10 * sqrt(4).
    for x in [2.0, 10.0] {
        let (actual, expected) = bits(h, [x, 0.25]);
        assert_eq!(actual, expected);
    }
    // CX-372 needs a rounding-sensitive leading pivot. Exercise both the
    // mixed diagonal in MR-07 and the 10*I variant in N35-30.
    let sensitive = [3.0, 1.0, 2.0];
    let (actual, expected) = bits(sensitive, [2.0, 0.25]);
    assert_eq!(actual, expected);
    for d in [[10.0, 0.25], [10.0, 10.0]] {
        let (actual, expected) = bits(sensitive, d);
        assert_eq!((actual[0], expected[0]), (0x418a_9067, 0x418a_9066));
        assert_ne!(actual, expected);
    }
    for i in 0..TARGET {
        let mut g = generator("MR-07", 372, i);
        let a = g.u64_range(0, 2, 512) as f32;
        let c = g.u64_range(1, 2, 512) as f32;
        let b = (g.f64_unit(2) as f32 - 0.5) * (a * c).sqrt();
        let scales = [3, 4].map(|s| 2_f32.powi(g.i64_range(s, -8, 8) as i32));
        let (actual, expected) = bits([a, b, c], scales);
        assert_eq!(actual, expected, "case {i} scales {scales:?}");
    }
}

#[test]
fn mr_09_redraw_bias() {
    let accepted = |first: f64, retry: f64| if first < 0.0 { retry } else { first };
    let signs = [-1.0, 1.0];
    let mut favorable = 0;
    for first in signs {
        for retry in signs {
            favorable += u32::from(accepted(first, retry) > 0.0);
        }
    }
    assert_eq!(favorable, 3);

    // Box-Muller produces two independent normals. The clean retry uses the
    // original variate, while the redraw branch consumes the second one.
    let mut g = Gen::new(144, 0);
    let n = 100_000;
    let (mut clean, mut redrawn) = (0, 0);
    for _ in 0..n {
        let radius = (-2.0 * (-g.f64_unit(0)).ln_1p()).sqrt();
        let (sin, cos) = (std::f64::consts::TAU * g.f64_unit(1)).sin_cos();
        let first = radius * cos;
        clean += u32::from(accepted(first, first) > 0.0);
        redrawn += u32::from(accepted(first, radius * sin) > 0.0);
    }
    for (count, p) in [(clean, 0.5_f64), (redrawn, 0.75)] {
        let share = f64::from(count) / f64::from(n);
        let se = (p * (1.0 - p) / f64::from(n)).sqrt();
        assert!((share - p).abs() <= 6.0 * se, "{count}/{n} against {p}");
    }
}

#[test]
fn mr_11_polarity_docking() {
    use d6::PolarityPrediction::{MustRecheck, Survives};

    let moves = d6::polarity_evaluate_twelve_moves();
    assert_eq!(moves.len(), 12);
    for (axis, preserves_inclusion) in [
        ("W-shrinks(eps=1/8)", true),
        ("Pi-grows(U=1)", true),
        ("Pi-shrinks(U=1/2)", false),
        ("A-weakens(tol=1/100)", true),
        ("A-strengthens(v2>=0)", false),
    ] {
        for (prefix, included) in [("in", true), ("ex", false)] {
            let label = format!("{prefix}:{axis}");
            let result = moves.iter().find(|m| m.label == label).unwrap();
            assert_eq!(result.base_included, included);
            let survives = included == preserves_inclusion;
            let expected = if survives { Survives } else { MustRecheck };
            assert_eq!(result.prediction, expected, "{label}");
            if survives {
                assert_eq!(result.evaluated_included, included, "{label}");
            }
        }
    }
    for (label, prediction) in [
        ("in:W-grows(eps=3/8)", MustRecheck),
        ("ex:W-grows(eps=1/2)", Survives),
    ] {
        let result = moves.iter().find(|m| m.label == label).unwrap();
        assert_eq!(result.prediction, prediction);
        assert!(!result.evaluated_included);
    }
    // Equality is excluded. A recheck may confirm the old verdict, e.g.
    // raising U to 1 for the excluded eps=3/8 reaches the boundary.
    for i in 16..=32 {
        for j in 0..=32 {
            let q = d6::DockingQuery {
                u_max: r(i, 32),
                eps: r(j, 64),
                gains: vec![ri(1), ri(2)],
                packet_on_time: true,
                pos_tol: Rat::zero(),
                require_v2_nonneg: false,
            };
            let expected = 2 * j < i + 16;
            assert_eq!(docking_two_gains_admitted(&q.u_max, &q.eps), expected);
            assert_eq!(d6::docking_query_feasible(&q), expected, "i={i}, j={j}");
        }
    }
}

#[test]
fn mr_13_level_series() {
    let alpha = r(1, 20);
    let mut spent = Rat::zero();
    assert!(d8::retry_level_exact(&alpha, 0).is_err());
    for i in 1..=500 {
        let next = d8::retry_level_exact(&alpha, i).unwrap();
        assert!(next.is_pos());
        spent = &spent + &next;
        assert_eq!(spent, d8::retry_budget_spent_exact(&alpha, i).unwrap());
        assert!(spent < alpha, "request {i}");
    }
    assert_eq!(spent, builtins::check_level_series_exact(500).unwrap());
    assert_eq!(spent, r(25, 501));
}

fn binomial_mass(n: u32, k: u32, p: f64) -> f64 {
    d6::binomial_u128(n, k) as f64 * p.powi(k as i32) * (1.0 - p).powi((n - k) as i32)
}

fn any_in_500(p: f64) -> f64 {
    assert!((0.0..=1.0 + 1e-12).contains(&p));
    if p >= 1.0 {
        return 1.0;
    }
    -(500.0 * (-p).ln_1p()).exp_m1()
}

#[test]
fn mr_13_mutant_rate_absolute_above() {
    // At p_max=.05 a one-sided test admits at most four failures in 200.
    // Derive the size at the actual null p=.055 before rounding it to .0132.
    let cdf4 = |p| (0..=4).map(|k| binomial_mass(200, k, p)).sum::<f64>();
    assert!(cdf4(0.05) < 0.05 && cdf4(0.05) + binomial_mass(200, 5, 0.05) > 0.05);
    let size = cdf4(0.055);
    assert!((size - 0.013_190_611_785).abs() < 1e-12);
    let mutant = any_in_500(size);
    assert!(mutant > 0.99);
    assert_eq!(format!("{mutant:.4}"), "0.9987");
    assert_eq!(binomial_upper_crit(2_000, 1, 20, 1, 100), 123);

    // Check 1 - (1 - 33/2500)^500 to four places by integer cross products.
    // The numerator and denominator separately exceed the range of f64.
    let power = |x| {
        let base = BigNat::from_u64(x);
        (0..500).fold(BigNat::one(), |acc, _| acc.mul_nat(&base))
    };
    let total = power(2500);
    let promoted = total
        .sub_nat(&power(2467))
        .mul_nat(&BigNat::from_u64(100_000));
    assert!(promoted >= total.mul_nat(&BigNat::from_u64(99_865)));
    assert!(promoted < total.mul_nat(&BigNat::from_u64(99_875)));
}

#[test]
fn mr_13_absolute_retry_spending() {
    // Pure-retry arithmetic for independent candidate arms on absolute-above.
    // Integrate out the 200 draws per arm, then draw one uniform per request
    // for the resulting nested promotion events. No daemon or ledger here.
    let size = |level: f64| {
        assert!((0.0..=0.05).contains(&level));
        let mut boundary = 0.0;
        let mut probability = 0.0;
        for failures in 0..=5 {
            boundary += binomial_mass(200, failures, 0.05);
            if boundary > level {
                return probability;
            }
            probability += binomial_mass(200, failures, 0.055);
        }
        panic!("invalid one-sided level {level}")
    };
    let alpha = r(1, 20);
    let constant = size(alpha.to_f64());
    let rates: Vec<_> = (1..=500)
        .map(|i| size(d8::retry_level_exact(&alpha, i).unwrap().to_f64()))
        .collect();
    // Past request 37 even a candidate with zero failures cannot pass.
    assert!(rates[..37].iter().all(|&p| p > 0.0));
    assert!(rates[37..].iter().all(|&p| p == 0.0));
    let total = 1.0 - rates.iter().map(|p| 1.0 - p).product::<f64>();
    assert!((total - 0.008_295_557_358).abs() < 1e-12);
    let limit = binomial_upper_crit(2_000, 1, 20, 1, 100);
    let (mut correct, mut mutant) = (0, 0);
    for campaign in 0..2_000 {
        let mut draws = Gen::new(13, campaign);
        let (mut spent, mut flat) = (false, false);
        for &rate in &rates {
            let u = draws.f64_unit(0);
            spent |= u < rate;
            flat |= u < constant;
        }
        assert!(!spent || flat);
        correct += u32::from(spent);
        mutant += u32::from(flat);
    }
    assert!(correct > 0 && correct <= limit, "correct {correct}");
    assert!(mutant > 1_980, "constant level {mutant}");
}

#[test]
fn mr_13_reused_baseline_is_conditioned_on_its_successes() {
    // N24b-18. Condition on S, the number of baseline successes among 64
    // reused clusters. The two discordant counts are then independent.
    let intervals: Vec<_> = (0..=64)
        .map(|k| clopper_pearson_interval_975(k, 64))
        .collect();
    for (world, q0, reused, fresh) in [
        ("paired-equal", 0.6, 0.034_023_039, 0.101_487_334),
        ("paired-boundary", 0.725, 0.126_397_935, 0.623_313_534),
    ] {
        let mut single = 0.0;
        let mut campaign = 0.0;
        for s in 0..=64 {
            let weight = binomial_mass(64, s, 0.6);
            let mut conditional = 0.0;
            for a in 0..=s {
                let pa = binomial_mass(s, a, 0.4);
                for b in 0..=64 - s {
                    if intervals[b as usize].0 - intervals[a as usize].1 > 0.05 {
                        conditional += pa * binomial_mass(64 - s, b, q0);
                    }
                }
            }
            single += weight * conditional;
            campaign += weight * any_in_500(conditional);
        }
        assert!((campaign - reused).abs() < 1e-9, "{world}: {campaign}");
        assert!((any_in_500(single) - fresh).abs() < 1e-9, "{world}");
    }
}

#[test]
fn mr_14_peeking_rate() {
    // Enumerate the full stopping tree once per sign stream. Count each
    // stream only at its first crossing, even if later looks also reject.
    let threshold = d8::ville_threshold_exact(&r(1, 20)).unwrap();
    let mut fixed = 0;
    let mut peeked = 0;
    let mut anytime = 0;
    for stream in 0..256_u32 {
        let mut fixed_crossed = false;
        let mut bet_crossed = false;
        for n in 1..=8_u32 {
            let k = (stream & ((1 << n) - 1)).count_ones();
            let tail: u128 = (k..=n).map(|j| d6::binomial_u128(n, j)).sum();
            let rejects = 20 * tail <= 1_u128 << n;
            fixed_crossed |= rejects;
            if n == 8 {
                fixed += u32::from(rejects);
            }
            // A predictable, fixed bet on p=.9 against p=.5 is valid at
            // every stop. Its crossings are distinct from fixed-n peeking.
            let e = d8::betting_e_binary_exact(&r(9, 10), &r(1, 2), n, k, true).unwrap();
            bet_crossed |= e >= threshold;
        }
        peeked += u32::from(fixed_crossed);
        anytime += u32::from(bet_crossed);
    }
    assert_eq!((fixed, peeked, anytime), (9, 13, 4));
    assert!(20 * fixed <= 256 && 20 * anytime <= 256 && 20 * peeked > 256);
}

#[test]
fn mr_14_adversarial_stopping() {
    // N24b-14. Freeze the sign-test rejection regions before drawing the
    // 10,000 synthetic streams. Count surviving prefixes exactly, including
    // continuations of an early rejection only once in the complement.
    let mut cutoffs = [0_u32; 65];
    let mut alive = [0_u128; 65];
    alive[0] = 1;
    for n in 1..=64_u32 {
        let total = 1_u128 << n;
        let mut tail = 0;
        let mut cutoff = n + 1;
        for k in (0..=n).rev() {
            tail += d6::binomial_u128(n, k);
            if 20 * tail <= total {
                cutoff = k;
            }
            let slot = k as usize;
            if k >= cutoff {
                alive[slot] = 0;
            } else if slot > 0 {
                alive[slot] += alive[slot - 1];
            }
        }
        assert_eq!(tail, total);
        cutoffs[n as usize] = cutoff;
        let rejected = total - alive.iter().sum::<u128>();
        match n {
            8 => assert_eq!(rejected, 13),
            16 => assert_eq!(rejected, 2 * 2869),
            32 => assert_eq!(rejected, 4 * 139_009_803),
            64 => assert_eq!(rejected, 4 * 803_285_494_362_403_851),
            _ => {}
        }
    }

    // Betting on p=3/4 against p=1/2 gives E_n = 3^k / 2^n. Compare
    // integers at every look. The fixed-n decision reads only the final k.
    let limit = binomial_upper_crit(10_000, 1, 20, 1, 100);
    assert_eq!(limit, 551);
    let (mut anytime, mut fixed, mut peeked) = (0, 0, 0);
    for case in 0..10_000 {
        let signs = Gen::new(14, case).draw_at(0, 0);
        let mut k = 0;
        let mut bet_crossed = false;
        let mut fixed_crossed = false;
        for (n, &cutoff) in cutoffs.iter().enumerate().skip(1) {
            k += ((signs >> (n - 1)) & 1) as u32;
            bet_crossed |= 3_u128.pow(k) >= 20_u128 << n;
            fixed_crossed |= k >= cutoff;
        }
        anytime += u32::from(bet_crossed);
        fixed += u32::from(k >= cutoffs[64]);
        peeked += u32::from(fixed_crossed);
    }
    assert!(anytime > 0 && anytime <= limit, "anytime {anytime}");
    assert!(fixed > 0 && fixed <= limit, "fixed {fixed}");
    assert!(peeked > limit, "peeked {peeked}");
}
