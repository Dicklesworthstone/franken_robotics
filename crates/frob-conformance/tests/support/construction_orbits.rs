//! Exact host witnesses for the contact, hexapod and ballast constructions.
use std::collections::{BTreeMap, BTreeSet};

use frob_conformance::compendium::d5::{
    WreathGroup, brute_force_orbit_count, burnside_orbit_count, group_c2, group_c2_x_c2_feet,
    group_d6_hexapod, group_sagittal_mirror_hexapod, wreath_ports_admissible,
};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;
use frob_core::testkit::registry::{KnownAnswers, Tolerance};

fn check(ctx: &Ctx, id: &str, witness: String, truth: String) -> Outcome {
    let rows = match KnownAnswers::load(&ctx.workspace_root) {
        Ok((rows, _)) => rows,
        Err(e) => return Outcome::fail(e.to_string()),
    };
    let Some(row) = rows.get(id) else {
        return Outcome::fail(format!("missing {id}"));
    };
    let expected = row.truth.value.as_str().and_then(|value| {
        if id == "KA-127" {
            value.strip_suffix("; merged members replay bit-identically")
        } else {
            Some(value)
        }
    });
    if row.tolerance != Tolerance::Exact || expected != Some(truth.as_str()) {
        return Outcome::fail(format!("{id} measured {witness}, expected {:?}", row.truth));
    }
    Outcome::Pass {
        measured: Some(Measured::exact(&row.fixture, witness, "count", truth)),
        determinism: Some(DetClass::D0Exact),
        synthetic: true,
    }
}

fn contacts(ctx: &mut Ctx) -> Outcome {
    let group = group_c2_x_c2_feet();
    let states = burnside_orbit_count(&group, 3);
    // Canonicalize a source, changed foot and new value together. Quotienting
    // the endpoints independently would erase distinct directed transitions.
    let mut edges = BTreeSet::new();
    for n in 0..81usize {
        let src = [1, 3, 9, 27].map(|weight| n / weight % 3);
        for (foot, old) in src.into_iter().enumerate() {
            for new in 0..3 {
                if new != old {
                    let rep = group
                        .elements
                        .iter()
                        .map(|p| {
                            let mut image = [0; 4];
                            for i in 0..4 {
                                image[p.apply(i)] = src[i];
                            }
                            (image, p.apply(foot), new)
                        })
                        .min()
                        .expect("the identity acts on every edge");
                    edges.insert(rep);
                }
            }
        }
    }
    let transitions = edges.len();
    check(
        ctx,
        "KA-096",
        format!("{states}/{transitions}"),
        format!("(3⁴ + 3·3²)/4 = {states} strata and 648/4 = {transitions} one-foot transitions"),
    )
}

fn hexapod(ctx: &mut Ctx, mirror_only: bool) -> Outcome {
    let group = if mirror_only {
        group_sagittal_mirror_hexapod()
    } else {
        group_d6_hexapod()
    };
    let count = burnside_orbit_count(&group, 10);
    let (id, formula) = if mirror_only {
        ("KA-124", "(10⁶ + 10³)/2")
    } else {
        ("KA-123", "(10⁶ + 2·10 + 2·10² + 10³ + 3·10⁴ + 3·10³)/12")
    };
    if count == 0 {
        return Outcome::fail("empty hexapod quotient");
    }
    let tenths = (10_000_000 + count / 2) / count;
    let unit = if mirror_only { "" } else { " distinct designs" };
    check(
        ctx,
        id,
        count.to_string(),
        format!(
            "{formula} = {},{:03}{unit}, a factor of {}.{}",
            count / 1000,
            count % 1000,
            tenths / 10,
            tenths % 10
        ),
    )
}

fn three_types(ctx: &mut Ctx) -> Outcome {
    let group = group_d6_hexapod();
    let count = burnside_orbit_count(&group, 3);
    let enumerated = brute_force_orbit_count(&group, 3);
    if count != enumerated as u128 {
        return Outcome::fail(format!("Burnside {count}, enumeration {enumerated}"));
    }
    check(
        ctx,
        "KA-125",
        count.to_string(),
        format!(
            "The formula gives {count}, and brute-force enumeration of 3⁶ assignments confirms it"
        ),
    )
}

fn hub(ctx: &mut Ctx) -> Outcome {
    let flip = group_c2();
    let swap = group_c2();
    if !wreath_ports_admissible(&flip, &[0, 0], &swap, &[1, 1])
        || wreath_ports_admissible(&flip, &[0, 1], &swap, &[1, 1])
    {
        return Outcome::fail("a local flip must preserve both ports");
    }
    let swap_only = burnside_orbit_count(&swap, 6);
    let group = WreathGroup::new(flip, swap);
    let order = group.elements.len();
    let count = group.orbit_count(3);
    if count != group.brute_force_orbit_count(3) as u128 || swap_only != 21 {
        return Outcome::fail(format!("wreath={count}, swap only={swap_only}"));
    }
    check(
        ctx,
        "KA-126",
        format!("{order}/{count}/{swap_only}"),
        format!(
            "The group C₂ ≀ C₂ has order {order}; the count is (4k² + 4k)/8 = (k² + k)/2, which is {count} for k = 3 against 36 raw assignments"
        ),
    )
}

// Use descending cardinalities so a slot contributes at most once. This
// computes the host quotient. Replay of merged pairs belongs to G5.
fn ballast(ctx: &mut Ctx) -> Outcome {
    let mut keys: [BTreeMap<(u32, u32), u32>; 9] = std::array::from_fn(|_| BTreeMap::new());
    keys[0].insert((0, 0), 1);
    for x in 1..=24 {
        for k in (1..=8).rev() {
            let (below, above) = keys.split_at_mut(k);
            for (&(sum, squares), &ways) in &below[k - 1] {
                *above[0].entry((sum + x, squares + x * x)).or_default() += ways;
            }
        }
    }
    let placements: u32 = keys[8].values().sum();
    let classes = keys[8].len();
    if keys[8].values().max() != Some(&214) {
        return Outcome::fail("unexpected largest ballast class");
    }
    check(
        ctx,
        "KA-127",
        format!("placements={placements},classes={classes}"),
        format!(
            "C(24, 8) = {},{:03} placements fall into {},{:03} classes",
            placements / 1000,
            placements % 1000,
            classes / 1000,
            classes % 1000
        ),
    )
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, gates: &'static [&'static str], milestone, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier: Tier::G1KnownAnswers,
            site: Site::Host,
            gates,
            controls: &[],
            milestone,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        })
    };
    const PHYLUM: &[&str] = &["GATE-PHYLUM-01"];
    add("ka:KA-096@host", &["GATE-GAIT-01"], Milestone::M4, contacts);
    add("ka:KA-123@host", PHYLUM, Milestone::M1, |ctx| {
        hexapod(ctx, false)
    });
    add("ka:KA-124@host", PHYLUM, Milestone::M1, |ctx| {
        hexapod(ctx, true)
    });
    add("ka:KA-125@host", PHYLUM, Milestone::M1, three_types);
    add("ka:KA-126@host", PHYLUM, Milestone::M1, hub);
    add("ka:KA-127@host", PHYLUM, Milestone::M3, ballast);
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
