//! Host fixtures for KA-114/115 and KA-119..122. These are synthetic
//! observations. The same row's device and referee sites run separately.
use std::collections::{BTreeMap, BTreeSet};

use frob_conformance::{
    compendium::{
        d5,
        d8::SplitMix64,
        rat::{r, ri},
    },
    tiers::{Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable},
};
use frob_core::{evidence::DetClass, id::hash_blob};

#[path = "construction_audits.rs"]
mod audits;

fn exact(name: &str, value: String, expected: &str) -> Outcome {
    if value != expected {
        return Outcome::fail(format!("{name}: got {value}, expected {expected}"));
    }
    Outcome::Pass {
        measured: Some(Measured::exact(name, value, "exact", expected)),
        determinism: Some(DetClass::D0Exact),
        synthetic: true,
    }
}

fn labels(_: &mut Ctx) -> Outcome {
    // Each subset's lower corner minimizes x+y over its two box constraints.
    // Thus checking that corner decides feasibility on the entire square.
    let feasible = |mask: u8| {
        let x = if mask & 1 != 0 { r(2, 3) } else { ri(0) };
        let y = if mask & 2 != 0 { r(2, 3) } else { ri(0) };
        mask & 4 == 0 || x + y <= ri(1)
    };
    for (mask, x, y) in [
        (3u8, ri(1), ri(1)),
        (5, r(2, 3), ri(0)),
        (6, ri(0), r(2, 3)),
    ] {
        let hits = u8::from(x >= r(2, 3))
            | (u8::from(y >= r(2, 3)) << 1)
            | (u8::from(x + y <= ri(1)) << 2);
        if hits != mask || !feasible(mask) {
            return Outcome::fail(format!("pair {mask} witnessed only {hits}"));
        }
    }
    let edges: Vec<u8> = (1..=7)
        .filter(|&s| !feasible(s) && (0..3).all(|i| s & (1 << i) == 0 || feasible(s ^ (1 << i))))
        .collect();
    let labels = if feasible(7) {
        1
    } else if (1..7).any(|s| feasible(s) && feasible(7 ^ s)) {
        2
    } else {
        3
    };
    exact(
        "minimum labels and minimal infeasible masks",
        format!("{labels},{edges:?}"),
        "2,[7]",
    )
}

fn schedules(_: &mut Ctx) -> Outcome {
    // Each adjacent pair of event IDs is a delivery and a read on one
    // channel. Classify by precedence, independently execute the reads.
    fn enumerate(events: &mut [usize; 6], at: usize, visit: &mut impl FnMut(&[usize; 6])) {
        if at == events.len() {
            visit(events);
            return;
        }
        for j in at..events.len() {
            events.swap(at, j);
            enumerate(events, at + 1, visit);
            events.swap(at, j);
        }
    }
    let mut classes = BTreeMap::new();
    let mut mutant = BTreeMap::new();
    let mut count = 0;
    enumerate(&mut [0, 1, 2, 3, 4, 5], 0, &mut |order| {
        let mut delivered = [0_u8; 3];
        let mut reads = [0_u8; 3];
        let mut position = [0; 6];
        for (i, &e) in order.iter().enumerate() {
            position[e] = i;
            if e % 2 == 0 {
                delivered[e / 2] = 1;
            } else {
                reads[e / 2] = delivered[e / 2];
            }
        }
        let key = (0..3).fold(0u8, |k, i| {
            k | (u8::from(position[2 * i] < position[2 * i + 1]) << i)
        });
        let digest = hash_blob(&reads).to_hex();
        let (size, digests) = classes.entry(key).or_insert_with(|| (0, BTreeSet::new()));
        *size += 1;
        digests.insert(digest.clone());
        // Merge the schedules that differ only on the third race.
        mutant
            .entry(key & 3)
            .or_insert_with(BTreeSet::new)
            .insert(digest);
        count += 1;
    });
    if classes.values().any(|(n, s)| *n != 90 || s.len() != 1)
        || mutant.values().any(|s| s.len() != 2)
        || classes
            .values()
            .flat_map(|(_, s)| s)
            .collect::<BTreeSet<_>>()
            .len()
            != 8
    {
        return Outcome::fail("wrong schedule multiplicity or a missed stale read");
    }
    exact(
        "schedules, classes, classes after dropping one conflict",
        format!("{count},{},{}", classes.len(), mutant.len()),
        "720,8,4",
    )
}

fn pendulum(_: &mut Ctx) -> Outcome {
    // Columns (T, length, g, mass) in MLT coordinates.
    let dims = [[0, 0, 1], [0, 1, 0], [0, 1, -2], [1, 0, 0]].map(|d| d.map(ri));
    let rank = d5::exponent_matrix(&dims).rank();
    let group = [ri(1), r(-1, 2), r(1, 2), ri(0)];
    for n in [3, 4] {
        let matrix = d5::exponent_matrix(&dims[..n]);
        let basis = d5::dimensionless_group_basis(&dims[..n]);
        // Dropping mass removes a column AND a rank. Counting base units
        // instead of rank would erase the group on the second fixture.
        if matrix.rank() != n - 1
            || d5::dimensionless_group_count(&dims[..n]) != 1
            || basis.len() != 1
            || basis[0][0].is_zero()
            || matrix.mul_vec(&group[..n]).iter().any(|v| !v.is_zero())
            || basis[0]
                .iter()
                .zip(&group)
                .any(|(actual, target)| actual != &(&basis[0][0] * target))
        {
            return Outcome::fail(format!("pendulum with {n} quantities: {basis:?}"));
        }
    }
    exact(
        "rank and MLT null vector",
        format!("{rank},{group:?}"),
        "3,[1, -1/2, 1/2, 0]",
    )
}

fn torque(_: &mut Ctx) -> Outcome {
    let s = d5::constant_density_torque_scaling(&ri(2));
    let before = r(6, 5);
    let after = &before * &s.torque_group_ratio;
    let group = "actuator torque group";
    let a = [("length ratio", r(2, 3)), (group, before.clone())];
    let b = [("length ratio", r(2, 3)), (group, after.clone())];
    let comparison = d5::check_full_similarity(&a, &b);
    if before < ri(1)
        || after >= ri(1)
        || s.motor_torque_ratio != s.mass_ratio
        || comparison.similar
        || comparison.differing_groups != [group]
        || !d5::check_full_similarity(&a[..1], &b[..1]).similar
    {
        return Outcome::fail(format!("incorrect stand verdict {s:?} {comparison:?}"));
    }
    exact(
        "mass, static torque, normalized motor before and after",
        format!(
            "{},{},{before},{after}",
            s.mass_ratio, s.static_torque_ratio
        ),
        "8,16,6/5,3/5",
    )
}

fn delay(_: &mut Ctx) -> Outcome {
    let lambda = r(1, 4);
    let Some(factor) = d5::delay_group_scaling_ratio(&lambda) else {
        return Outcome::fail("rational delay scaling refused");
    };
    let Some(scales) = d5::canonical_derived_scales(&ri(1), &lambda, &ri(1)) else {
        return Outcome::fail("canonical scales refused");
    };
    let latency = r(1, 50);
    let normalized = &latency / &scales.time;
    if normalized == latency
        || normalized != &latency * &factor
        || factor.powu(2) != d5::delay_group_scaling_ratio_squared(&lambda)
    {
        return Outcome::fail(format!("fixed delay lost scale dependence: {normalized}"));
    }
    exact(
        "delay ratio and scaled latency group",
        format!("{factor},{normalized}"),
        "2,1/25",
    )
}

// Use the same arithmetic sequence at native precision, including the
// ground-contact branch and the cell used for the spatial index.
macro_rules! falling_body {
    ($name:ident, $f:ty) => {
        fn $name(seed: u64) -> Result<usize, String> {
            let step = |(mut y, mut v): ($f,$f), mass: $f, h: $f, cell: $f| {
                v -= 9.81*h;
                y += v*h;
                let contact = y < 0.;
                let impulse = if contact {
                    let impulse = -1.75*mass*v;
                    y = -y;
                    v *= -0.75;
                    impulse
                } else { 0. };
                ((y,v), impulse, contact, (y/cell).floor())
            };
            let mut rng = SplitMix64::new(seed);
            let mut contacts = 0usize;
            let mut checked = 0usize;
            let mut hidden_detected = false;
            let mut decimal_detected = false;
            for state in 0..10_000 {
                let y = 3. + 4. * rng.next_open01() as $f;
                let v = 4. * rng.next_open01() as $f - 2.;
                let m = 1. + rng.next_open01() as $f;
                let h: $f = 1. / 120.;
                let mut a = (y,v);
                let mut b = (4.*y,2.*v);
                let ((y1,_),_,_,cell) = step(a,m,h,8.);
                hidden_detected |= step(b,2.*m,2.*h,8.).3 != cell;
                let t = (10.0 as $f).sqrt();
                let ((yd,_),_,_,_) = step((10.*y,t*v),2.*m,t*h,80.);
                decimal_detected |= yd.to_bits() != (10.*y1).to_bits();
                for tick in 0..1000 {
                    let (next,j,hit,index) = step(a,m,h,8.);
                    let (scaled,k,scaled_hit,scaled_index) = step(b,2.*m,2.*h,32.);
                    let expected = [(4.*next.0).to_bits(),(2.*next.1).to_bits(),(4.*j).to_bits()];
                    let actual = [scaled.0.to_bits(),scaled.1.to_bits(),k.to_bits()];
                    if hit != scaled_hit || index.to_bits()!=scaled_index.to_bits() || expected!=actual {
                        return Err(format!("{} seed={seed} state={state} tick={tick} contact={hit}/{scaled_hit} cell={index}/{scaled_index} expected={expected:x?} actual={actual:x?}",stringify!($f)));
                    }
                    contacts+=usize::from(hit);
                    checked+=1;
                    a = next;
                    b = scaled;
                }
            }
            if !hidden_detected || !decimal_detected || contacts == 0 || contacts == checked {
                return Err(format!("missing scaling controls or branch coverage: {hidden_detected}/{decimal_detected}/{contacts}"));
            }
            Ok(checked)
        }
    };
}
falling_body!(fall32, f32);
falling_body!(fall64, f64);

fn similarity(ctx: &mut Ctx) -> Outcome {
    let scale = |dim| d5::scale_factor_mlt(&ri(2), &ri(4), &ri(2), dim);
    if scale([0, 1, -2]) != ri(1) || scale([0, 1, -1]) != ri(2) || scale([1, 1, -1]) != ri(4) {
        return Outcome::fail("gravity, speed or impulse has the wrong MLT exponent");
    }
    match fall32(ctx.seed).and_then(|a| fall64(ctx.seed).map(|b| a + b)) {
        Ok(n) => exact(
            "bit-matched host steps in f32 and f64",
            n.to_string(),
            "20000000",
        ),
        Err(e) => Outcome::fail(e),
    }
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    let mut add = |id: &'static str,
                   gates: &'static [&'static str],
                   milestone,
                   run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier,
            site: Site::Host,
            gates,
            controls: &[],
            milestone,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    use Milestone::{M2, M3};
    const AUGUR: &[&str] = &["GATE-AUGUR-19"];
    const PHYLUM: &[&str] = &["GATE-PHYLUM-01"];
    const FID: &[&str] = &["GATE-FID-08"];
    const CHRON: &[&str] = &["GATE-CHRON-09"];
    const ATEL: &[&str] = &["GATE-ATEL-08"];
    const NEMESIS: &[&str] = &["GATE-NEMESIS-04"];
    match tier {
        Tier::G0Laws => {
            add("ka:KA-135@host", FID, M3, audits::stopping);
            add("ka:KA-137@host", ATEL, M3, audits::ladder);
            add("ka:KA-141@host", NEMESIS, M3, audits::coverage);
        }
        Tier::G1KnownAnswers => {
            add("ka:KA-114@host", AUGUR, M2, labels);
            add("ka:KA-115@host", AUGUR, M2, schedules);
            add("ka:KA-119@host", PHYLUM, M2, pendulum);
            add("ka:KA-120@host", PHYLUM, M2, torque);
            add("ka:KA-121@host", PHYLUM, M2, delay);
            add("ka:KA-132@host", FID, M3, audits::variance);
            add("ka:KA-133@host", CHRON, M3, audits::unbiased);
            add("ka:KA-134@host", CHRON, M3, audits::correction);
            add("ka:KA-136@host", ATEL, M3, audits::conformal);
            add("ka:KA-138@host", NEMESIS, M3, audits::zero_failures);
            add("ka:KA-139@host", NEMESIS, M3, audits::mixture);
            add(
                "ka:KA-140@host",
                &["GATE-NEMESIS-05"],
                M3,
                audits::splitting,
            );
        }
        Tier::G3Metamorphic => add("ka:KA-122@host", &["GATE-GAUNT-03"], M2, similarity),
        _ => return Ok(base),
    }
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
