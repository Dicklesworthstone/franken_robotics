//! N17-KA. Host oracles, independent of the simulator and planner.
//! The examples below exercise the stated controls. Only tier carriers can
//! establish replay, device, refusal and cross-platform claims.

use super::workspace_root;
use frob_conformance::known_answers::{
    ValidationOptions, check_printouts_match, load_and_validate, load_derivation_file,
    validate_ids_and_history,
};
use frob_core::testkit::registry::{Controls, KnownAnswers, Row, Tolerance};
use std::collections::BTreeSet;
use std::sync::OnceLock;

// Stable observations are compared independently of the libtest timing lines.
macro_rules! record {
    ($($arg:tt)*) => {{
        use std::io::Write;
        writeln!(std::io::stdout().lock(), $($arg)*).unwrap();
    }};
}

fn rows() -> &'static KnownAnswers {
    static REGISTRY: OnceLock<KnownAnswers> = OnceLock::new();
    REGISTRY.get_or_init(|| KnownAnswers::load(&workspace_root()).unwrap().0)
}

fn row(n: u16) -> &'static Row {
    let id = format!("KA-{n}");
    let found = rows().get(&id);
    assert!(found.is_some(), "{id} missing");
    found.unwrap()
}

// A matching substring in a larger number (e.g. 186,185 or 86,185.5)
// cannot satisfy an exact pin. Allow sentence punctuation after the value.
fn matches_pin(truth: &str, expected: &str) -> bool {
    truth.match_indices(expected).any(|(start, matched)| {
        let prefix = &truth[..start];
        let suffix = &truth[start + matched.len()..];
        (prefix.is_empty() || prefix.ends_with([' ', '(', '=']))
            && (suffix.is_empty()
                || suffix.starts_with([' ', ')', ';'])
                || suffix == "."
                || suffix.starts_with(". ")
                || suffix.starts_with(", "))
    })
}

fn pin(n: u16, expected: &str) {
    let r = row(n);
    let truth = r.truth.value.as_str().unwrap();
    assert!(
        matches_pin(truth, expected),
        "KA-{n} expected {expected} in {truth} ({})",
        r.derivation
    );
    record!("PHYLUM KA-{n} recomputed={expected} truth={truth}");
}

#[test]
fn ka_registry_lint_phylum() {
    let root = workspace_root();
    let symbols = frob_conformance::invariants::discover_workspace_test_symbols(&root);
    let (ka, report) = load_and_validate(&root, &ValidationOptions::for_root(&root)).unwrap();
    let controls = Controls::load(&root).unwrap().0;
    let mut records = Vec::new();
    for n in 365..=386 {
        let r = row(n);
        records.push(r.clone());
        let d = load_derivation_file(&root, &r.derivation).unwrap();
        assert!(d.is_some(), "{} missing {}", r.id, r.derivation);
        let d = d.unwrap();
        let binding = d
            .front_matter
            .row_entries
            .iter()
            .find(|b| b.id == r.id)
            .unwrap();
        assert!(!binding.tests.is_empty());
        for test in &binding.tests {
            let name = test.rsplit("::").next().unwrap();
            assert!(symbols.contains(name), "{} missing test {test}", r.id);
        }
        // Host oracles are not mechanism citations. Report any missing named
        // KA test at its due milestone. The E2E tier receipt checks bindings.
        let citation = format!("ka{n}");
        if !symbols
            .iter()
            .any(|s| s.replace('_', "").to_ascii_lowercase().contains(&citation))
        {
            record!(
                "PHYLUM_UNCITED {} due={} carriers={}",
                r.id,
                r.due,
                binding.carrier.as_deref().unwrap()
            );
        }
        assert_eq!(r.derivation, format!("docs/derivations/{}.md", r.fixture));
        assert!(!r.control.text.is_empty() && !r.control.text.starts_with("none stated"));
        if matches!(n, 368..=372 | 374 | 376 | 383 | 386) {
            assert!(r.control.text.starts_with("DESIGN"));
        }
        let status = report.row(&r.id).unwrap();
        if r.control.nc.is_empty() {
            assert!(!status.eligibility.is_eligible(), "{} missing NC", r.id);
            assert!(
                !controls.all().iter().any(|c| c.seed == r.id),
                "{} orphaned control",
                r.id
            );
        }
        for id in &r.control.nc {
            assert!(controls.get(id).is_some(), "{} missing {id}", r.id);
        }
        assert_eq!(r.printed.is_empty(), n != 371);
        assert!(
            !status.has_state(&frob_conformance::known_answers::Eligibility::ObligationDerivation)
        );
        assert_eq!(r.label, if n == 374 { "FACT" } else { "DESIGN" });
        assert_eq!(
            r.tolerance,
            if n == 381 {
                Tolerance::Rel("0.01".into())
            } else {
                Tolerance::Exact
            }
        );
        record!(
            "PHYLUM_ROW {} {} {} {} {} {} {}",
            r.id,
            r.tier,
            r.sites.join(","),
            status.eligibility.label().replace(' ', "_"),
            r.derivation,
            r.due,
            binding.carrier.as_deref().unwrap()
        );
    }
    assert_eq!(row(367).same_as, "KA-127");
    assert_eq!(row(367).fixture, row(127).fixture);
    assert_eq!(row(367).derivation, row(127).derivation);
    let mut bad = records.clone();
    bad[1].id = bad[0].id.clone();
    assert!(validate_ids_and_history(None, &bad, "reuse", false).is_err());
    bad[1].id = "KA-9999".to_owned();
    assert!(validate_ids_and_history(Some(&records), &bad, "renumber", false).is_err());
    check_printouts_match(&root, ka.all(), &report).unwrap();
}

#[test]
fn ka_phylum_controls_resolve_in_memory() {
    use frob_conformance::counterexamples::{
        RuleGates, SeedFindings, SeedInput, SeedMap, seed_in_memory,
    };
    use frob_conformance::gates_v0::GateRegistry;
    use frob_core::testkit::registry::Counterexamples;
    let root = workspace_root();
    let pilots = frob_conformance::pilots::load_register(&root).unwrap();
    let seeded = seed_in_memory(SeedInput {
        root: &root,
        counterexamples: Counterexamples::load(&root).unwrap().0,
        known_answers: rows().clone(),
        controls: Controls::load(&root).unwrap().0,
        gates: GateRegistry::load(&root).unwrap(),
        rule_gates: RuleGates::load(&root).unwrap().0,
        seed_map: SeedMap::load(&root).unwrap().0,
        existing_findings: SeedFindings::load(&root).unwrap().0,
        pilots: Some(&pilots),
    })
    .unwrap();
    for n in 365..=386 {
        let original = row(n);
        let linked = seeded
            .known_answers
            .iter()
            .find(|r| r.id == original.id)
            .unwrap();
        assert!(!linked.control.nc.is_empty(), "{} did not seed", linked.id);
        for nc in &linked.control.nc {
            let c = seeded.controls.iter().find(|c| &c.id == nc).unwrap();
            assert_eq!(c.seed, linked.id);
            assert!(!c.gate.is_empty(), "{} has no gate", c.id);
        }
    }
}

fn words<const N: usize>(k: u8) -> impl Iterator<Item = [u8; N]> {
    let size = (0..N).fold(1usize, |acc, _| acc * usize::from(k));
    (0..size).map(move |mut x| {
        std::array::from_fn(|_| {
            let digit = u8::try_from(x % usize::from(k)).unwrap();
            x /= usize::from(k);
            digit
        })
    })
}

fn hexagon(k: u8) -> (usize, usize, usize) {
    let (mut full, mut mirror, mut rotations) = (0, 0, 0);
    for a in words::<6>(k) {
        let mut b = a;
        b.reverse();
        mirror += usize::from(a <= b);
        // Count each orbit at its lexicographically least word. Stabilizers
        // may produce that word several times, so never count group elements.
        let least = |mut image: [u8; 6]| {
            (0..6).all(|_| {
                image.rotate_left(1);
                a <= image
            })
        };
        if least(a) {
            rotations += 1;
            full += usize::from(least(b));
        }
    }
    (full, mirror, rotations)
}

#[test]
fn ka_phylum_orbit_counts_bruteforce() {
    assert_eq!(hexagon(2).0, 13);
    assert_eq!(hexagon(3).0, 92);
    let (full, mirror, cyclic) = hexagon(10);
    assert_eq!((full, mirror, cyclic), (86185, 500500, 166870));
    assert_eq!(
        full * 12,
        1_000_000 + 2 * 10 + 2 * 100 + 1000 + 3 * 10000 + 3 * 1000
    );
    assert_eq!(mirror * 2, 1_000_000 + 1000);
    assert_ne!(cyclic, full);
    assert_ne!(full, mirror);
    pin(365, "86,185");
    pin(366, "500,500");
    for wrong in ["186,185", "86,185.5", "86,185,000", "-86,185"] {
        assert!(!matches_pin(wrong, "86,185"));
    }
    let mut quad = (0, 0);
    for a @ [w, x, y, z] in words::<4>(3) {
        if a <= [x, w, z, y] {
            quad.1 += 1;
            quad.0 += usize::from(a <= [y, z, w, x] && a <= [z, y, x, w]);
        }
    }
    assert_eq!(quad, (27, 45));
}

fn ballast(slots: u32, count: u32) -> (usize, usize) {
    fn visit(hi: u32, left: u32, s: u32, q: u32, keys: &mut BTreeSet<(u32, u32)>) -> usize {
        if left == 0 {
            keys.insert((s, q));
            return 1;
        }
        (left..=hi)
            .map(|x| visit(x - 1, left - 1, s + x, q + x * x, keys))
            .sum()
    }
    let mut keys = BTreeSet::new();
    (visit(slots, count, 0, 0, &mut keys), keys.len())
}

#[test]
fn ka_phylum_ballast_classes_bruteforce() {
    assert_eq!(ballast(8, 3), (56, 54));
    assert_eq!(ballast(12, 4), (495, 395));
    assert_eq!(ballast(24, 8), (735471, 24546));
    for id in [127, 367] {
        pin(id, "735,471");
        pin(id, "24,546");
    }
    let moments = |xs: &[u32]| xs.iter().fold((0, 0), |(s, q), x| (s + x, q + x * x));
    assert_eq!(moments(&[1, 5, 6]), (12, 62));
    assert_eq!(moments(&[2, 3, 7]), (12, 62));
    let a = moments(&[1, 4, 5, 6, 7, 8, 9, 10]);
    let b = moments(&[2, 3, 5, 6, 7, 8, 9, 10]);
    assert_eq!(a.0, b.0);
    assert_eq!(a.1 - b.1, 4);
    // KA-380: identical moments cannot stand in for a lidar read.
    let visible = |slots: [u32; 3]| (moments(&slots), slots.contains(&1));
    assert_ne!(visible([1, 5, 6]), visible([2, 3, 7]));
    pin(380, "Zero false quotients");
}

const WEIGHTS: [[u128; 3]; 3] = [[5, 5, 0], [9, 1, 0], [89, 10, 1]];
fn overhead(w: [u128; 3], p: u32) -> (u128, u128) {
    let m = if w[2] == 0 { 35u128 } else { 66 };
    let moment = |p| {
        [18u128, 35, 66]
            .into_iter()
            .zip(w)
            .map(|(l, n)| n * l.pow(p))
            .sum::<u128>()
    };
    (m.pow(p) * moment(0), moment(p))
}

#[test]
fn ka_phylum_padding_fractions() {
    let fractions = [
        [(70, 53), (2450, 1549), (85750, 48707)],
        [(350, 197), (12250, 4141), (428750, 95363)],
        [(3300, 1009), (217800, 22721), (14374800, 617647)],
    ];
    for (w, expected) in WEIGHTS.into_iter().zip(fractions) {
        let (a, b) = overhead(w, 1);
        for (p, (n, d)) in (1..=3).zip(expected) {
            let (x, y) = overhead(w, p);
            assert_eq!(x * d, y * n);
            pin(368, &format!("{n}/{d}"));
            assert!(x * b >= y * a && x * b.pow(p) <= y * a.pow(p) && x * b.pow(3) <= y * a.pow(3));
            assert!(18u128.pow(p) * w.iter().sum::<u128>() < y);
            if p > 1 {
                assert_ne!(x * b.pow(p), y * a.pow(p));
            }
        }
    }
    pin(369, "1/r ≤ Ωₚ ≤ r⁻ᵖ ≤ r⁻³");
    let covers = |n| 12 * 5u64.pow(n) >= 66 * 4u64.pow(n);
    assert!(!covers(7) && covers(8));
    let cap = |p| decimal(5u128.pow(p), 4u128.pow(p), 2);
    assert_eq!(
        (cap(1), cap(2), cap(3)),
        ("1.25".to_owned(), "1.56".to_owned(), "1.95".to_owned())
    );
    pin(370, "125/64");
}

// Nearest decimal at a prescribed precision, by integer arithmetic only.
fn decimal(n: u128, d: u128, places: usize) -> String {
    let scale = 10u128.pow(u32::try_from(places).unwrap());
    let rounded = (n * scale + d / 2) / d;
    if places == 0 {
        return rounded.to_string();
    }
    format!("{}.{:0places$}", rounded / scale, rounded % scale)
}

fn card(n: u128, d: u128, digits: [usize; 3], crossover: usize) -> String {
    let times = [8192_u128, 512, 128]
        .into_iter()
        .zip(digits)
        .map(|(worlds, p)| {
            let one = decimal(900 * d + worlds * n, 2000 * d, p);
            let two = decimal(1800 + worlds, 2000, p);
            format!("{one}/{two}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let cross = |launch: u128| decimal(launch * d, n - d, crossover);
    format!("{times} ms and crossovers {} and {}", cross(900), cross(90))
}

#[test]
fn ka_phylum_card_and_mixing() {
    let (a, b) = overhead(WEIGHTS[1], 1);
    let (c, d) = overhead(WEIGHTS[1], 2);
    let (e, f) = overhead(WEIGHTS[1], 3);
    let n = 2 * a * d * f + 3 * c * b * f + 5 * e * b * d;
    let den = 10 * b * d * f;
    assert_eq!(n * 77794942051, den * 271565495110);
    assert_eq!(decimal(n, den, 4), "3.4908");
    pin(371, "271565495110/77794942051");
    let exact = card(n, den, [2, 3, 3], 1);
    let rounded = card(7, 2, [1, 2, 2], 0);
    assert_eq!(
        exact,
        "14.75/5.00, 1.344/1.156, 0.673/0.964 ms and crossovers 361.3 and 36.1"
    );
    assert_eq!(
        rounded,
        "14.8/5.0, 1.35/1.16, 0.67/0.96 ms and crossovers 360 and 36"
    );
    assert!(matches_pin(&row(371).printed, &rounded));
    pin(371, &exact);
    assert_ne!(exact, rounded);
    assert_eq!(900 * den / (n - den) + 1, 362);
    let launches = |extra: u128| extra * 900 * 2 / (7 - 2);
    assert_eq!((launches(1), launches(2)), (360, 720));
    let mut ratios = Vec::new();
    for (w, p) in [(16_u128, 1), (64, 1), (256, 2), (1024, 2), (2048, 2)] {
        let work = 512 * (900 + w) * 10;
        let measured = decimal(work, 9000 + 13 * 512 * w, p);
        assert_ne!(measured, decimal(work, 9000 + 10 * 512 * w, p));
        ratios.push(measured);
    }
    assert_eq!(ratios.join(", "), "40.6, 11.3, 3.46, 1.44, 1.11");
    pin(372, &ratios.join(", "));
}

#[test]
fn ka_phylum_bounds() {
    for (fraction, rate, overhead, places, expected) in [
        (85_u128, 0_u128, 0_u128, 2, "6.67"),
        (97, 40, 2, 2, "13.47"),
        (15, 4, 2, 3, "1.102"),
        (35, 4, 2, 3, "1.320"),
    ] {
        let r = rate.max(1);
        let work = (100 - fraction + overhead) * r + if rate == 0 { 0 } else { fraction };
        assert_eq!(decimal(100 * r, work, places), expected);
    }
    pin(373, "6.7, 13.5, 1.10, 1.32");
    let surviving_cost = |survivors| survivors * 5;
    let speedup = 100 * 10 / surviving_cost(10);
    assert_eq!(speedup, 20);
    assert_ne!(speedup, 10 * 5);
    assert_eq!(decimal(262, 262 - 53, 4), "1.2536");
    assert_eq!(decimal(524, 524 - 53, 4), "1.1125");
    assert_eq!(decimal(100, 100 - 16, 3), "1.190");
    assert_ne!(decimal(262, 209, 2), decimal(262 + 53, 262, 2));
    pin(374, "262/209");
    pin(374, "524/471");
    pin(374, "25/21");
}

#[test]
fn ka_phylum_cohort_and_reuse() {
    let [a, b, c] = [1e8_f32, -1e8, 1.0];
    assert_eq!(((a + b) + c).to_bits(), 1.0_f32.to_bits());
    assert_eq!((a + (b + c)).to_bits(), 0.0_f32.to_bits());
    pin(375, "retains its digest");

    let batch = |worlds: [u16; 3], leak: bool| {
        let mut records = worlds
            .into_iter()
            .enumerate()
            .map(|(slot, w)| (w, w * w, leak.then_some(slot)))
            .collect::<Vec<_>>();
        records.sort_unstable();
        records
    };
    assert_eq!(batch([3, 1, 2], false), batch([2, 3, 1], false));
    assert_ne!(batch([3, 1, 2], true), batch([2, 3, 1], true));
    pin(376, "sorted by world address");
    let original = [2, 5, 7, 11];
    let mirrored = [11, 7, 5, 2];
    for (w, &value) in mirrored.iter().enumerate() {
        assert_eq!(value, original[3 - w]);
        assert_ne!(value, original[w]);
    }
    let mut distribution = mirrored;
    distribution.sort_unstable();
    assert_eq!(distribution, original);
    pin(377, "g⁻¹·w");

    let schedules = |ticks: u32, limit: u32| {
        (0..ticks)
            .map(|i| {
                (0..ticks)
                    .filter(|&j| 1 + u32::from(i == j) <= limit)
                    .count()
            })
            .sum::<usize>()
    };
    assert_eq!((schedules(1, 1), schedules(2, 1)), (0, 2));
    // A sum-of-peaks test would reject both serialized schedules.
    let peak_prune = |limit| 2 > limit;
    assert!(peak_prune(1) && schedules(2, 1) > 0);
    pin(378, "Zero one-tick schedules and two two-tick schedules");

    // Independent two-finger witness. Evaluate a bus edit, an unrelated
    // edit and a polarity change in varying order against direct enumeration.
    let mut state = 17_u32;
    let mut seen = [0; 3];
    for _ in 0..10_000 {
        let mut limit = 1;
        let mut cached = schedules(2, limit);
        for _ in 0..6 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let edit = ((state >> 16) % 3) as usize;
            seen[edit] += 1;
            let actual = match edit {
                0 => Some(cached),
                1 => {
                    limit = 3 - limit;
                    let refreshed = if limit == 1 { 2 } else { 4 };
                    assert_ne!(refreshed, cached);
                    cached = refreshed;
                    Some(cached)
                }
                _ => None, // reversed port sign, no state change
            };
            let full = schedules(2, limit);
            assert_eq!(actual, (edit != 2).then_some(full));
        }
    }
    assert!(seen.into_iter().all(|n| n > 0));
    pin(379, "invalidate a shared bus");
}

#[test]
fn ka_phylum_stencil() {
    // At alpha = pi/4 multiply ranges by g to stay in exact integers.
    let (v, delta, g) = (5_i32, 1, 10);
    let range = |speed: i32| speed.pow(2);
    let diff = |f: &dyn Fn(i32) -> i32| f(v + delta) - f(v - delta);
    assert_eq!(diff(&range), 2 * delta * 2 * v);
    assert_eq!(diff(&range), 2 * delta * g);
    assert_ne!(diff(&|u| i32::from(range(u) >= 25)) * g, diff(&range));
    pin(381, "2v sin(2α)/g");

    let plus = [false, true, false];
    let minus = [false, false, false];
    let end = plus.iter().zip(minus).position(|(&a, b)| a != b).unwrap();
    assert_eq!(end, 1);
    assert_ne!(end, plus.len());
    pin(382, "truncated-horizon");

    let mut worlds = BTreeSet::new();
    let mut shared = BTreeSet::new();
    for seed in 0..64 {
        for offset in -20..=20 {
            worlds.insert((seed, offset));
            for draw in 0..3 {
                shared.insert((seed, draw));
            }
        }
    }
    assert_eq!(worlds.len(), 2624);
    assert_eq!(worlds.iter().filter(|&&(_, i)| i != 0).count(), 2560);
    assert_eq!(shared.len(), 64 * 3);
    assert_ne!(shared.len(), worlds.len() * 3);
    pin(383, "2,624 worlds");
    pin(384, "same stream address");
}

#[test]
fn ka_phylum_generator_and_map() {
    let mut masses = [0usize; 4];
    let production = |i: usize| 2 * (i / 4) + usize::from(i % 4 != 0);
    let split = |i: usize| i.min(3 - i);
    for i in 0..8 {
        let leaf = production(i);
        masses[leaf] += 1;
        assert_eq!(split(leaf), split(3 - leaf));
        assert_ne!(leaf, production(7 - i));
    }
    assert_eq!(masses, [1, 3, 1, 3]);
    assert_eq!(masses.iter().sum::<usize>(), 8);
    pin(385, "unit total probability");

    let cells = [(6, 'A'), (7, 'A'), (7, 'B')];
    for a in cells {
        assert_eq!(a.max(a), a);
        for b in cells {
            assert_eq!(a.max(b), b.max(a));
            for c in cells {
                assert_eq!(a.max(b).max(c), a.max(b.max(c)));
            }
        }
    }
    let first = |a: (i32, char), b: (i32, char)| if a.0 >= b.0 { a } else { b };
    assert_ne!(first(cells[1], cells[2]), first(cells[2], cells[1]));
    pin(386, "commutative, associative and idempotent");
}

#[test]
fn ka_phylum_bare_selection_retains_unbound_sites() {
    use frob_conformance::known_answers::KNOWN_ANSWERS_PATH;
    use frob_conformance::tiers::{
        RunError, RunOptions, SelectError, Tier, TierTable, read_and_verify_receipt, run_tier,
    };
    let root = super::scratch_dir("phylum-tiers");
    let path = root.join(KNOWN_ANSWERS_PATH);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::copy(workspace_root().join(KNOWN_ANSWERS_PATH), path).unwrap();
    let mut opts = RunOptions::for_scratch(root.clone(), root.join("receipts"));
    for n in [369, 371, 375, 376] {
        let r = row(n);
        let tier = Tier::parse(&r.tier).unwrap();
        let table = TierTable::new(tier, &[]).unwrap();
        opts.filter = Some(r.id.clone());
        let output = run_tier(&table, &opts).unwrap();
        assert!(output.has_failure);
        let (receipt, _) = read_and_verify_receipt(&output.receipt_path).unwrap();
        assert_eq!(receipt.tier, tier);
        assert_eq!(receipt.filter, r.id);
        assert_eq!(receipt.entries.len(), r.sites.len());
        assert_eq!(
            receipt.counts.obligations,
            u64::try_from(r.sites.len()).unwrap()
        );
        assert!(receipt.gates.is_empty());
        for (item, site) in receipt.entries.iter().zip(&r.sites) {
            assert_eq!(item.id, format!("ka:{}@{site}", r.id));
            assert_eq!(item.site.as_str(), site.as_str());
            assert_eq!(item.outcome, "obligation");
            assert!(item.measured.is_none());
            assert!(item.first_diff.as_deref().unwrap().starts_with("unbound:"));
        }
    }
    let g1 = TierTable::new(Tier::G1KnownAnswers, &[]).unwrap();
    for id in ["KA-369", "KA-999999", "KA-371@cuda"] {
        opts.filter = Some(id.to_owned());
        assert!(matches!(
            run_tier(&g1, &opts),
            Err(RunError::Selection(SelectError::EmptySelection { .. }))
        ));
    }
}

#[test]
fn ka_phylum_scratch_controls() {
    use frob_conformance::known_answers::{Eligibility, KNOWN_ANSWERS_PATH, parse_and_validate};
    use frob_conformance::reasons::HarnessReason;
    use std::fs;
    let root = workspace_root();
    let opts = ValidationOptions::for_root(&root);
    let original = fs::read_to_string(root.join(KNOWN_ANSWERS_PATH)).unwrap();
    let scratch = std::env::var_os("FROB_KA_SCRATCH").map_or_else(
        || super::scratch_dir("phylum-plants"),
        std::path::PathBuf::from,
    );
    fs::create_dir_all(&scratch).unwrap();
    let plant = |name: &str, from: &str, to: &str| {
        let copy = original.replacen(from, to, 1);
        assert_ne!(copy, original, "plant {name} missed {from}");
        let path = scratch.join(format!("{name}.toml"));
        fs::write(&path, copy).unwrap();
        fs::read(path).unwrap()
    };
    let duplicate = plant("reused-id", r#"id = "KA-366""#, r#"id = "KA-365""#);
    let err = parse_and_validate(&duplicate, &opts).unwrap_err();
    assert_eq!(err.reason, Some(HarnessReason::Reused));
    record!("PHYLUM_REJECT reused-id KA-365");
    let missing = plant(
        "missing-derivation",
        &row(365).derivation,
        "docs/derivations/phylum-absent.md",
    );
    let (_, report) = parse_and_validate(&missing, &opts).unwrap();
    assert!(
        report
            .row("KA-365")
            .unwrap()
            .has_state(&Eligibility::ObligationDerivation)
    );
    record!("PHYLUM_REJECT missing-derivation docs/derivations/phylum-absent.md");
    let exact = card(271565495110, 77794942051, [2, 3, 3], 1);
    let rounded = card(7, 2, [1, 2, 2], 0);
    let swapped = plant("rounded-as-defect", &exact, &rounded);
    let (wrong, _) = parse_and_validate(&swapped, &opts).unwrap();
    let wrong_truth = wrong.get("KA-371").unwrap().truth.value.as_str().unwrap();
    assert!(matches_pin(wrong_truth, &rounded) && !matches_pin(wrong_truth, &exact));
    record!("PHYLUM_REJECT rounded-as-defect got={rounded} expected={exact}");
}
