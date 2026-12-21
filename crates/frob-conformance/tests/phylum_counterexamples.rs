#![forbid(unsafe_code)]

//! N17-CX hand cases. Use integer arithmetic through the last display rounding.
//! The group acts on slots by image, so pulling back a world uses the inverse.

use std::collections::BTreeSet;

type Perm<const N: usize> = [usize; N];

fn transport<const N: usize, T: Copy>(g: Perm<N>, x: [T; N]) -> [T; N] {
    let mut out = x;
    for (i, j) in g.into_iter().enumerate() {
        out[j] = x[i];
    }
    out
}

fn radial_group() -> BTreeSet<Perm<6>> {
    (0..6)
        .flat_map(|offset| [1, 5].map(|step| std::array::from_fn(|i| (offset + i * step) % 6)))
        .collect()
}

fn cycles(g: Perm<6>) -> u32 {
    let mut visited = [false; 6];
    let mut n = 0;
    for start in 0..6 {
        if !visited[start] {
            n += 1;
            let mut j = start;
            while !visited[j] {
                visited[j] = true;
                j = g[j];
            }
            assert_eq!(j, start, "slot images must form a permutation");
        }
    }
    n
}

fn orbits(group: &BTreeSet<Perm<6>>, colors: u64) -> u64 {
    let fixed: u64 = group.iter().map(|&g| colors.pow(cycles(g))).sum();
    let order = u64::try_from(group.len()).unwrap();
    assert_eq!(fixed % order, 0);
    fixed / order
}

#[test]
fn cx153_orbit_counts() {
    let mechanical = radial_group();
    assert_eq!(mechanical.len(), 12);
    let mut histogram = [0; 7];
    for &g in &mechanical {
        histogram[cycles(g) as usize] += 1;
        for &h in &mechanical {
            assert!(mechanical.contains(&h.map(|i| g[i])));
        }
    }
    assert_eq!(histogram, [0, 2, 2, 4, 3, 0, 1]);
    // The forward direction bisects slots 0 and 5. A mirror through two
    // opposite slots has a different cycle type and a different orbit count.
    let front = [1, 0, 0, 0, 0, 1];
    let observed: BTreeSet<_> = mechanical
        .iter()
        .copied()
        .filter(|&g| transport(g, front) == front)
        .collect();
    assert_eq!(
        observed,
        BTreeSet::from([[0, 1, 2, 3, 4, 5], [5, 4, 3, 2, 1, 0]])
    );
    assert_eq!(orbits(&mechanical, 10), 86_185);
    assert_eq!(orbits(&observed, 10), 500_500);
    let rotated = transport([1, 2, 3, 4, 5, 0], front);
    assert!(mechanical.iter().any(|&g| transport(g, front) == rotated));
    assert!(observed.iter().all(|&g| transport(g, front) != rotated));
}

#[test]
fn cx154_ballast_classes() {
    // Enumerate all increasing 8-subsets. The key is the pair of moments
    // itself, with no digest collision or numeric tolerance in this check.
    fn place(first: u32, left: u32, x: u32, xx: u32, keys: &mut BTreeSet<(u32, u32)>) -> usize {
        if left == 0 {
            keys.insert((x, xx));
            return 1;
        }
        (first..=25 - left)
            .map(|slot| place(slot + 1, left - 1, x + slot, xx + slot * slot, keys))
            .sum()
    }
    let mut classes = BTreeSet::new();
    assert_eq!(place(1, 8, 0, 0, &mut classes), 735_471);
    assert_eq!(classes.len(), 24_546);
    let moments = |slots: [u32; 2]| {
        (
            slots.iter().sum::<u32>(),
            slots.iter().map(|s| s * s).sum::<u32>(),
        )
    };
    let a = moments([1, 4]);
    let b = moments([2, 3]);
    assert_eq!((a, b), ((5, 17), (5, 13)));
    let common = (5_u32..=10).fold((0, 0), |(x, xx), i| (x + i, xx + i * i));
    for (x, xx) in [a, b] {
        assert!(classes.contains(&(x + common.0, xx + common.1)));
    }
}

#[test]
fn cx155_bus_schedules() {
    let feasible = |ticks| {
        (0..ticks)
            .flat_map(|a| (0..ticks).map(move |b| (a, b)))
            .filter(|&(a, b)| (0..ticks).all(|t| u8::from(t == a) + u8::from(t == b) <= 1))
            .collect::<Vec<_>>()
    };
    assert!(feasible(1).is_empty());
    assert_eq!(feasible(2), [(0, 1), (1, 0)]);
}

#[test]
fn cx156_world_addresses_are_pulled_back() {
    let design = [2, 3, 5, 7, 11, 13];
    let worlds: Vec<_> = (0..6)
        .map(|j| std::array::from_fn::<_, 6, _>(|i| i32::from(i == j)))
        .collect();
    let score = |d: [i32; 6], w: [i32; 6]| d.into_iter().zip(w).map(|(a, b)| a * b).sum::<i32>();
    let mut wrong_direction = 0;
    for g in radial_group() {
        let moved = transport(g, design);
        let mut same_address = 0;
        let mut outcomes = Vec::new();
        for &w in &worlds {
            let result = score(moved, w);
            assert_eq!(result, score(design, g.map(|image| w[image])));
            wrong_direction += usize::from(result != score(design, transport(g, w)));
            same_address += usize::from(result == score(design, w));
            outcomes.push(result);
        }
        outcomes.sort_unstable();
        assert_eq!(outcomes, design);
        assert_eq!(
            same_address,
            g.iter().enumerate().filter(|&(i, j)| i == *j).count()
        );
    }
    // Four rotations move every address differently from their inverses.
    // An involution-only test would silently accept the wrong direction.
    assert_eq!(wrong_direction, 4 * worlds.len());

    // Pairing against a third design must use the original world on its
    // side of the comparison. Equal marginals do not preserve a win rate.
    let third = [3, 4, 6, 8, 12, 14];
    let wins = |candidate| {
        worlds
            .iter()
            .filter(|&&w| score(candidate, w) > score(third, w))
            .count()
    };
    assert_eq!(wins(design), 0);
    assert_eq!(wins(transport([1, 2, 3, 4, 5, 0], design)), 1);
}

#[test]
fn cx166_split_by_orbit() {
    // LF, RF, LH, RH in centimetres. Forward lidar permits left/right
    // reflection. A one-sided payload then removes that symmetry.
    let mirror = [1, 0, 3, 2];
    let left = [24, 21, 21, 21];
    let right = transport(mirror, left);
    let key = |d: [i32; 4], payload: [i32; 4]| {
        [[0, 1, 2, 3], mirror]
            .into_iter()
            .filter(|&g| transport(g, payload) == payload)
            .map(|g| transport(g, d))
            .min()
            .unwrap()
    };
    assert_eq!(right, [21, 24, 21, 21]);
    assert_eq!(transport(mirror, right), left);
    let split = [(40, left), (41, right)];
    let seed_side = split.map(|(seed, _)| seed % 2);
    let orbit = split.map(|(_, d)| key(d, [0; 4]));
    assert_ne!(seed_side[0], seed_side[1]);
    assert_eq!(orbit[0], orbit[1]);
    let asymmetric = [1, 0, 0, 0];
    assert_ne!(key(left, asymmetric), key(right, asymmetric));
}

#[test]
fn cx157_label_read_breaks_the_digest() {
    // A pair in a single mission class has the same table and distinct
    // labels. Check the first diverging step, without a hashing assumption.
    let trace = |table: [i64; 3], label: i64, leak: bool| {
        let mut x = 0;
        table.map(|u| {
            x += u + if leak { label } else { 0 };
            x
        })
    };
    let table = [1, -2, 1];
    assert_eq!(trace(table, 3, false), trace(table, 4, false));
    assert_ne!(trace(table, 3, true)[0], trace(table, 4, true)[0]);
}

#[test]
fn cx158_delivery_is_part_of_the_key() {
    // Synthetic schedule only. The FACT row still needs the original
    // four-state, two-scene replay by N17b-13.
    let mut incomplete = std::collections::BTreeMap::new();
    let mut complete = std::collections::BTreeMap::new();
    let mut stale = Vec::new();
    for (edit, (deadline, delivery)) in [(1, 1), (2, 1), (3, 1), (3, 4)].into_iter().enumerate() {
        let on_time = delivery <= deadline;
        assert_eq!(
            *complete.entry((deadline, delivery)).or_insert(on_time),
            on_time
        );
        if *incomplete.entry(deadline).or_insert(on_time) != on_time {
            stale.push(edit + 1);
        }
    }
    assert_eq!(stale, [4]);
}

#[test]
fn cx159_contact_couples_the_shared_mass() {
    // Plastic normal impact on a floor. The same pre-impact speed needs
    // a different stopping impulse after a rigidly attached mass changes.
    let impulses = |payload| [1, 2].map(|speed| (2 + payload) * speed);
    let before = impulses(0);
    let after = impulses(1);
    assert_eq!(before, [2, 4]);
    assert_eq!(after, [3, 6]);
    assert!(before.into_iter().zip(after).all(|(a, b)| a != b));
}

fn rounded(n: u64, d: u64, scale: u64) -> u64 {
    (n * scale + d / 2) / d
}

#[test]
fn cx160_padding_three_sizes() {
    let population = [(89, 18_u64), (10, 35), (1, 66)];
    let cost = |p| {
        population
            .iter()
            .map(|&(n, size)| n * size.pow(p))
            .sum::<u64>()
    };
    assert_eq!(rounded(cost(1), 100 * 66, 100), 31);
    for (power, scale, expected) in [(1, 100, 327), (2, 100, 959), (3, 10, 233)] {
        let numerator = 100 * 66_u64.pow(power);
        let denominator = cost(power);
        assert_eq!(rounded(numerator, denominator, scale), expected);
        assert!(numerator * cost(1) >= denominator * 6600);
        // Jensen's upper bound E[L]^p <= E[L^p], with denominators cleared.
        assert!(cost(1).pow(power) <= 100_u64.pow(power - 1) * denominator);
    }
}

#[test]
fn cx161_bucket_crossover() {
    // Quarter-microseconds keep both 0.5 us per world and 3.5x exact.
    let launch = 450_u64 * 4;
    let padded = |worlds: u64| launch + 7 * worlds;
    let split = |worlds: u64| 2 * launch + 2 * worlds;
    for (n, scale, one, two) in [
        (8192, 10, 148, 50),
        (512, 100, 135, 116),
        (128, 100, 67, 96),
    ] {
        assert_eq!(rounded(padded(n), 4000, scale), one);
        assert_eq!(rounded(split(n), 4000, scale), two);
    }
    let crossover = launch / (7 - 2);
    assert_eq!(crossover, 360);
    assert!(padded(crossover - 1) < split(crossover - 1));
    assert_eq!(padded(crossover), split(crossover));
    assert!(padded(crossover + 1) > split(crossover + 1));
}

#[test]
fn cx162_mixing_ratio() {
    // One tick is 0.05 microseconds, so the two per-world costs are 10 and 13.
    let designs = 512_u64;
    let launch = 450_u64 * 20;
    for (w, scale, answer) in [
        (16, 10, 406),
        (64, 10, 113),
        (256, 100, 346),
        (1024, 100, 144),
        (2048, 100, 111),
    ] {
        let separate = designs * (launch + 10 * w);
        let mixed = launch + 13 * designs * w;
        assert_eq!(rounded(separate, mixed, scale), answer);
    }
}

#[test]
fn cx163_speedup_bound() {
    // Fractions f and h are percentages. A zero retained fraction models
    // the infinite-speed limit without using floating-point infinity.
    let bound = |f: u64, h: u64, retained: u64, factor: u64, scale: u64| {
        rounded(100 * factor, (100 - f + h) * factor + f * retained, scale)
    };
    assert_eq!(bound(85, 0, 0, 1, 100), 667);
    assert_eq!(bound(97, 2, 1, 40, 10), 135);
    let before = 100 * 10;
    let after = (100 - 90) * (10 / 2);
    assert_eq!(before / after, 20);
    assert_ne!(before / after, 10 * 5);
}

#[test]
fn cx164_specialization_ceiling() {
    let total = 262_u64;
    let affected = 53_u64;
    assert!(3 * affected < total);
    let rest = total - affected;
    assert_eq!(rounded(total, rest, 10_000), 12536);
    assert_eq!(rounded(2 * total, 2 * rest + affected, 10_000), 11125);
    assert_eq!(rounded(100, 100 - 16, 100), 119);
}

#[test]
fn cx165_variance_scalings() {
    // Integrate exp(-x²/2) by its alternating series on [0, delta].
    // For delta <= 0.1 the first omitted term of the integral is < 2e-18.
    let density = 1.0 / std::f64::consts::TAU.sqrt();
    let mut previous = 0.0;
    for (delta, expected) in [(0.1_f64, 1833), (0.01, 1979), (0.001, 1993)] {
        let mut term = delta;
        let mut area = term;
        for k in 1..=6 {
            term *= -delta * delta / f64::from(2 * k);
            area += term / f64::from(2 * k + 1);
        }
        let p = 2.0 * density * area;
        let scaled = p * (1.0 - p) / (4.0 * delta);
        assert_eq!((scaled * 10_000.0).round(), f64::from(expected));
        assert!(previous < scaled && scaled < density / 2.0);
        previous = scaled;
    }
    assert_eq!((density * 5000.0).round(), 1995.0);
    let reciprocal_delta = 10;
    assert_eq!(reciprocal_delta * reciprocal_delta / 2, 50);
}

#[test]
fn cx673_point_mass_contact_row() {
    // Centimetres and centinewtons let the free and constrained equations
    // be checked with the same exact integer residual.
    let mass = 2;
    let gravity = 981;
    let acceleration = |normal| (normal - mass * gravity) / mass;
    assert_eq!(acceleration(0), -981);
    let reaction = mass * gravity;
    assert_eq!(reaction, 1962);
    assert_eq!(acceleration(reaction), 0);
}

#[test]
fn cx674_projector_zero_pivot() {
    // Eliminate one joint, then test the six basis vectors. This diagonal
    // projector is PSD, while its first pivot makes inversion impossible.
    let s = [1_i32, 0, 0, 0, 0, 0];
    let denominator: i32 = s.iter().map(|x| x * x).sum();
    let packet: [[i32; 6]; 6] = std::array::from_fn(|i| {
        std::array::from_fn(|j| i32::from(i == j) - s[i] * s[j] / denominator)
    });
    for (j, lambda) in [0, 1, 1, 1, 1, 1].into_iter().enumerate() {
        for (i, row) in packet.iter().enumerate() {
            assert_eq!(row[j], if i == j { lambda } else { 0 });
        }
    }
    let mut factor = [[0_i32; 6]; 6];
    let mut failed = None;
    for i in 0..6 {
        let pivot = packet[i][i] - factor[i][..i].iter().map(|x| x * x).sum::<i32>();
        if pivot <= 0 {
            failed = Some((i, pivot));
            break;
        }
        assert_eq!(pivot, 1);
        factor[i][i] = 1;
        for j in i + 1..6 {
            let inner: i32 = (0..i).map(|k| factor[i][k] * factor[j][k]).sum();
            factor[j][i] = packet[j][i] - inner;
        }
    }
    assert_eq!(failed, Some((0, 0)));
}

use ControlKind::{Mutation, PlantedInput, PlantedWorld};
use frob_conformance::alloc::{
    self, ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind,
};
use frob_conformance::counterexamples::{
    CxValidationOptions, RuleGates, serialize_counterexamples_file, validate_report,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    self, COUNTEREXAMPLES_PATH, ControlKind, Counterexample, Counterexamples, PlanCase,
};

fn catalogue() -> Counterexamples {
    let (cxs, present) = Counterexamples::load(&registry::root().unwrap()).unwrap();
    assert!(present);
    cxs
}

fn identifiers(ledger: &AllocationLedger) -> Vec<String> {
    let blocks = ledger.issued_blocks_for_owner(RegistryKind::Cx, "N17-CX");
    assert_eq!(blocks.len(), 1, "expected one issued Phylum block");
    let block = blocks[0];
    assert_eq!(block.count, 2);
    assert_eq!(block.section, "§17.21");
    assert_eq!(block.milestone.as_deref(), Some("M2"));
    assert!(matches!(
        block.status,
        BlockStatus::Filled | BlockStatus::Closed
    ));
    (153..=166)
        .chain(block.first.unwrap()..=block.last.unwrap())
        .map(|n| RegistryKind::Cx.format_id(n))
        .collect()
}

fn plant_contract(row: &Counterexample, keys: &str) -> Result<(), &'static str> {
    for plant in &row.plant {
        let Some((bead, name)) = plant.id.split_once(':') else {
            return Err("plant-id");
        };
        let prefix = format!("\"{bead}\": \"frob-");
        if name.is_empty()
            || !keys
                .lines()
                .any(|line| line.trim_start().starts_with(&prefix))
        {
            return Err("plant-bead");
        }
        if matches!(
            name,
            "cx-153"
                | "cx-162"
                | "cx-163"
                | "cx-164"
                | "cx-164-limb"
                | "cx-165-binary"
                | "limb-packet-singular"
        ) && plant
            .removed_check
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err("boundary-not-control");
        }
    }
    Ok(())
}

#[test]
fn cx_phylum_kinds_plants() {
    let root = registry::root().unwrap();
    let cxs = catalogue();
    let report = validate_report(&cxs, &CxValidationOptions::for_root(&root));
    assert!(report.is_ok(), "{:?}", report.errors);
    let chapter = report.chapters.iter().find(|c| c.bead == "N17-CX").unwrap();
    assert_eq!(chapter.present, 14);
    let keys = std::fs::read_to_string(
        root.join("planning/fable/beads/integration/load_state/main/idmap.json"),
    )
    .unwrap();
    let ledger = AllocationLedger::load(&root).unwrap();
    let ids = identifiers(&ledger);
    let gates = GateRegistry::load(&root).unwrap();
    let (rules, _) = RuleGates::load(&root).unwrap();
    let expected: &[&[(&str, ControlKind)]] = &[
        &[("N17a-23:cx-153", PlantedInput)],
        &[("N17a-26:cx-154", Mutation)],
        &[("BD-286:cx-155", Mutation)],
        &[("N17a-24:cx-156", Mutation)],
        &[("N17a-26:cx-157", Mutation)],
        &[("N17b-13:cx-158", Mutation)],
        &[("BD-286:cx-159", PlantedInput)],
        &[("N17a-05:cx-160", PlantedInput)],
        &[("N17a-05:cx-161", Mutation)],
        &[("BD-186:cx-162", PlantedInput)],
        &[("N17a-11:cx-163", PlantedInput)],
        &[
            ("N21c-16:cx-164", PlantedInput),
            ("N17b-28:cx-164-limb", PlantedInput),
        ],
        &[
            ("N17b-22:cx-165-binary", PlantedInput),
            ("N17b-22:cx-165-grazing", PlantedWorld),
            ("N17b-22:cx-165-full-horizon", Mutation),
        ],
        &[("N17a-19:cx-166", Mutation)],
        &[("N17b-27:limb-packet-standing", Mutation)],
        &[("N17b-27:limb-packet-singular", PlantedInput)],
    ];
    assert_eq!(ids.len(), expected.len());
    for (i, (id, &plants)) in ids.iter().zip(expected).enumerate() {
        let row = cxs.get(id).ok_or(id).unwrap();
        assert!(row.numeric);
        assert_eq!(row.control_kind, plants[0].1, "{id}");
        assert_eq!(row.plant.len(), plants.len(), "{id}");
        assert_eq!(plant_contract(row, &keys), Ok(()), "{id}");
        let resolved = rules.resolve_rule_ids(&row.rule_ids, &gates);
        assert!(!resolved.is_empty(), "unresolved {id}");
        for (p, &(name, kind)) in row.plant.iter().zip(plants) {
            assert_eq!(p.id, name, "{id}");
            assert_eq!(p.kind.unwrap_or(row.control_kind), kind, "{name}");
            let targets = p.gates.as_ref().unwrap_or(&resolved);
            assert!(
                !targets.is_empty() && targets.iter().all(|g| resolved.contains(g)),
                "{name}"
            );
        }
        if id == "CX-166" {
            assert_eq!(row.plan_case, PlanCase::Words);
            assert_eq!(
                row.case_supplied_by,
                "N17a-19: the mirror fixture split by seed parity"
            );
        } else {
            assert_eq!(row.plan_case, PlanCase::Numbers);
        }
        if id == "CX-158" {
            assert_eq!(row.label, "FACT");
            // The planning result is an obligation until a local rerun has a receipt.
            assert_eq!(row.rerun, Some(!row.rerun_receipt.trim().is_empty()));
        } else {
            assert_eq!(row.label, "DESIGN");
        }
        if i >= 14 {
            assert_eq!(
                row.slug.as_deref(),
                Some(plants[0].0.split_once(':').unwrap().1)
            );
        }
        assert_eq!(row.same_as, if i == 15 { "CX-024" } else { "" });
    }
}

#[test]
fn cx_phylum_allocation() {
    let root = registry::root().unwrap();
    let mut ledger = AllocationLedger::load(&root).unwrap();
    alloc::validate(&ledger, ALLOCATIONS_PATH).unwrap();
    let ids = identifiers(&ledger);
    let expected = ledger
        .blocks
        .iter()
        .position(|b| b.owner == "N17-CX")
        .unwrap();
    // Replay the request at the time it was issued, excluding later allocations and requests still pending.
    ledger.blocks.truncate(expected + 1);
    ledger.blocks.retain(|b| b.first.is_some());
    let expected = ledger.blocks.len() - 1;
    let block = &mut ledger.blocks[expected];
    let range = (block.first, block.last);
    block.first = None;
    block.last = None;
    block.status = BlockStatus::Reserved;
    alloc::issue_pending(&mut ledger, ALLOCATIONS_PATH).unwrap();
    let issued = &ledger.blocks[expected];
    assert_eq!((issued.first, issued.last), range);
    let cases = catalogue();
    let mut outside = cases.get(&ids[14]).unwrap().clone();
    outside.id = RegistryKind::Cx.format_id(issued.last.unwrap() + 1);
    let err = alloc::validate_cx_rows(&ledger, &[outside], COUNTEREXAMPLES_PATH, false, None)
        .unwrap_err();
    assert_eq!(err.reason, HarnessReason::UnallocatedNumber);
}

#[test]
fn cx_phylum_rejects_bad_plants_and_unmarked_fact() {
    let root = registry::root().unwrap();
    let keys = std::fs::read_to_string(
        root.join("planning/fable/beads/integration/load_state/main/idmap.json"),
    )
    .unwrap();
    let cases = catalogue();
    let front = cases.get("CX-153").unwrap();
    let mut bad = front.clone();
    bad.plant[0].id = "N17a-9999:cx-153".to_owned();
    assert_eq!(plant_contract(&bad, &keys), Err("plant-bead"));
    let mut bad = front.clone();
    bad.plant[0].removed_check = None;
    assert_eq!(plant_contract(&bad, &keys), Err("boundary-not-control"));
    let text = serialize_counterexamples_file(std::slice::from_ref(front));
    let empty = text.replacen("control_kind = \"planted-input\"", "control_kind = \"\"", 1);
    assert_ne!(empty, text);
    let err = Counterexamples::parse_str(&empty, COUNTEREXAMPLES_PATH).unwrap_err();
    assert!(err.to_string().contains("control kind"), "{err}");
    let mut rows = cases.all().to_vec();
    rows.iter_mut().find(|cx| cx.id == "CX-158").unwrap().rerun = None;
    let broken =
        Counterexamples::parse_str(&serialize_counterexamples_file(&rows), COUNTEREXAMPLES_PATH)
            .unwrap();
    let report = validate_report(&broken, &CxValidationOptions::for_root(&root));
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.entry == "CX-158" && e.reason == HarnessReason::FactWithoutRerun)
    );
}
