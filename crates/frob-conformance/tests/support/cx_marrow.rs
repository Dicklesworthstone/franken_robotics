//! Independent exact witnesses for the Marrow counterexamples, with production
//! coadjoint, point velocity and wrench maps checked against the witnesses.
use std::collections::BTreeSet;
use std::path::Path;

use frob_conformance::control_runner::verify_synthetic_fixture;
use frob_core::registry::toml::{self, Table, Value};
use frob_lie::{LieAlgebra, Quat, Se3, Se3Ops, So3, Vec3, twist, wrench};

fn require(ok: bool, why: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why.into()) }
}

pub fn free_body() -> Result<(), String> {
    // The integer inputs, cross products and inner products here are exact in f64.
    let zero = Vec3::new(0., 0., 0.);
    let omega = Vec3::new(1., 1., 0.);
    let momentum = Vec3::new(omega.x, 2. * omega.y, 3. * omega.z);
    let rate = twist(omega, zero).coad(wrench(momentum, zero)).torque;
    let transport = omega.cross(momentum);
    let reversed = rate.scale(-1.);
    require(
        rate == Vec3::new(0., 0., -1.)
            && rate + transport == zero
            && reversed == Vec3::new(0., 0., 1.)
            && reversed + transport == Vec3::new(0., 0., 2.)
            && omega.dot(rate) == 0.
            && omega.dot(reversed) == 0.,
        "CX-116 spatial momentum must expose a sign error invisible to energy",
    )
}

fn planar_arm() -> Result<(), String> {
    // Angles 0, π/2. Work in decimetres so every intermediate is integral.
    let links = [[4, 0], [0, 3]];
    let tool = [links[0][0] + links[1][0], links[0][1] + links[1][1]];
    let z = Vec3::new(0., 0., 1.);
    let zero = Vec3::new(0., 0., 0.);
    let force = wrench(zero, Vec3::new(10., 0., 0.));
    let rotation = So3::try_from_quat(Quat {
        w: 1.,
        x: 0.,
        y: 0.,
        z: 0.,
    })
    .map_err(|e| format!("{e:?}"))?;
    for (joint, column) in [([0, 0], [-3, 4]), (links[0], [-3, 0])] {
        let [x, y] = [tool[0] - joint[0], tool[1] - joint[1]];
        let point = Se3::from_parts(rotation, Vec3::new(-f64::from(x), -f64::from(y), 0.))
            .map_err(|e| format!("{e:?}"))?;
        let axis = twist(z, zero);
        let velocity = point.adjoint_twist(axis);
        let lower = z.cross(Vec3::new(-f64::from(joint[0]), -f64::from(joint[1]), 0.));
        let forward = point
            .inverse()
            .map_err(|e| format!("{e:?}"))?
            .coadjoint_wrench(force);
        let wrong = point.coadjoint_wrench(force);
        require(
            [-y, x] == column
                && velocity.linear == Vec3::new(-f64::from(y), f64::from(x), 0.)
                && force.pairing(velocity) == -30.
                && forward.pairing(axis) == -30.
                && force.force.dot(lower) == 0.
                && wrong.pairing(axis) == 30.,
            "CX-117 point, lower screw rows and reversed map must give -3, 0 and +3 N m",
        )?;
    }
    Ok(())
}

fn fixture(root: &Path, path: &str, id: &str) -> Result<Table, String> {
    let file = verify_synthetic_fixture(root, path)?;
    let t =
        toml::parse(&std::fs::read(file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    require(t.get("id").and_then(Value::as_str) == Some(id), id)?;
    Ok(t)
}

fn pair(t: &Table, key: &str) -> Result<[i64; 2], String> {
    let Some([a, b]) = t.get(key).and_then(Value::as_array) else {
        return Err(key.to_owned());
    };
    Ok([a.value.as_int().ok_or(key)?, b.value.as_int().ok_or(key)?])
}

fn symmetry(root: &Path) -> Result<(), String> {
    let corners = [(-1, -1), (-1, 1), (1, -1), (1, 1)];
    let mech: Vec<_> = corners
        .iter()
        .filter(|&&(a, b)| {
            corners
                .iter()
                .all(|(x, y)| corners.contains(&(a * x, b * y)))
        })
        .collect();
    // The forward ray is (1,0). Only its first component constrains the signs.
    require(
        mech.len() == 4 && mech.iter().filter(|g| g.0 == 1).count() == 2,
        "CX-118 forward lidar must remove two mechanical symmetries",
    )?;

    let latches = fixture(root, "fixtures/gauntlet/cx119_two_latches.toml", "CX-119")?;
    let initial = pair(&latches, "initial")?;
    let required = latches
        .get("required_closed")
        .and_then(Value::as_int)
        .ok_or("CX-119")?;
    let actions = [[0, 0], [1, 0], [0, 1], [1, 1]];
    let winners: Vec<_> = actions
        .into_iter()
        .filter(|[a, b]| a + b == required)
        .collect();
    require(
        initial == [0, 0]
            && actions
                .iter()
                .filter(|[a, b]| a == b)
                .all(|a| !winners.contains(a))
            && winners == [[1, 0], [0, 1]],
        "CX-119 tied actions fail, uniform orbit succeeds",
    )?;

    let world = fixture(
        root,
        "fixtures/gauntlet/cx120_one_sided_patch.toml",
        "CX-120",
    )?;
    let [l, r] = pair(&world, "friction_milli")?;
    let [wl, wr] = pair(&world, "weights")?;
    let worlds = [(l, r, wl), (r, l, wr)];
    require(
        [l, r] == [100, 800]
            && wl > 0
            && worlds.iter().all(|&(a, b, w)| {
                worlds.contains(&(b, a, w))
                    && worlds.iter().filter(|&&(x, y, _)| (a, b) == (x, y)).count() == 1
            }),
        "CX-120 mirror must preserve the distribution and move each world",
    )?;

    let design = fixture(root, "fixtures/gauntlet/cx121_sole_material.toml", "CX-121")?;
    let values = |key| {
        design
            .get(key)
            .and_then(Value::as_array)
            .filter(|v| v.len() == 4)
            .ok_or("CX-121 malformed interface")
    };
    let mirror = values("mirror")?;
    let enc = values("encoders")?;
    let sole = values("sole")?;
    let mut mismatches = Vec::new();
    for (i, j) in [1usize, 0, 3, 2].into_iter().enumerate() {
        require(
            mirror[i].value.as_int() == i64::try_from(j).ok()
                && enc[i].value.as_str() == Some("ankle")
                && enc[i].value.eq_values(&enc[j].value)
                && sole[i].value.as_str() == Some(if i == 0 { "felt" } else { "rubber" }),
            "CX-121 invalid encoder permutation",
        )?;
        if !sole[i].value.eq_values(&sole[j].value) {
            mismatches.push(i);
        }
    }
    require(
        mismatches == [0, 1] && sole[1].value.eq_values(&sole[2].value),
        "CX-121 expected a single changed sole, first mismatch on the interface card",
    )
}

// Reynolds projection of a matrix unit averages over its orbit of ordered
// index pairs. Distinct orbit sums are independent (disjoint support).
fn reynolds_rank(reflections: bool) -> usize {
    let mut orbits = BTreeSet::new();
    for i in 0..3 {
        for j in 0..3 {
            let mut orbit = BTreeSet::new();
            for k in 0..3 {
                orbit.insert(((i + k) % 3, (j + k) % 3));
                if reflections {
                    orbit.insert(((3 - i + k) % 3, (3 - j + k) % 3));
                }
            }
            orbits.insert(orbit);
        }
    }
    orbits.len()
}

pub fn numbers(root: &Path) -> Result<(), String> {
    free_body()?;
    planar_arm()?;
    symmetry(root)?;
    let skew = |[a, b, c]: [i32; 3]| [b - c, c - a, a - b];
    let cycle = |[a, b, c]: [i32; 3]| [b, c, a];
    let mirror = |[a, b, c]: [i32; 3]| [a, c, b];
    let basis = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
    require(
        reynolds_rank(false) == 3
            && reynolds_rank(true) == 2
            && basis.iter().all(|&v| skew(cycle(v)) == cycle(skew(v)))
            && basis.iter().any(|&v| skew(mirror(v)) != mirror(skew(v))),
        "CX-122 a real scalar loses the antisymmetric circulant",
    )?;

    let [x, y, z] = [0.3f32, 0.4, 0.5];
    // All three stored inputs are integer multiples of 2^-25. Promotion is
    // exact, as are scaling by a power of two and the signed i64 products.
    let [a, b, c] = [x, y, z].map(|v| (f64::from(v) * 33_554_432.) as i64);
    require(
        x * x + y * y == z * z && a * a + b * b - c * c == 13_421_773,
        "CX-123 plain equality hides positive residual 13421773 * 2^-50",
    )?;

    let polar = |[x, y, z]: [i32; 3]| [x, -y, z];
    let cross =
        |[a, b, c]: [i32; 3], [x, y, z]: [i32; 3]| [b * z - c * y, c * x - a * z, a * y - b * x];
    let axis = cross(basis[0], basis[1]);
    let axial = cross(polar(basis[0]), polar(basis[1]));
    let negate = |v: [i32; 3]| v.map(|x| -x);
    let limits = [-2, 5];
    let sign = if axial == polar(axis) { 1 } else { -1 };
    require(
        axial == negate(polar(axis))
            && axial == [0, 0, -1]
            && sign == -1
            && [sign * limits[1], sign * limits[0]] == [-5, 2]
            && sign * 3 == -3
            && sign * (-7) == 7,
        "CX-124 reverse limits, encoder and gear signs when retaining a polar axis",
    )?;

    // θ/π = 2k at the identity. Return 4E/π² and 2τ/π as exact integers.
    let spring = |k: i32| {
        let q = 2 * k;
        (q * q, -q)
    };
    require(
        spring(1) == (4, -2) && spring(0) == (0, 0),
        "omitting the lifted turn loses π² J and -π N m",
    )
}

use frob_conformance::alloc::{ALLOCATIONS_PATH, AllocationLedger, RegistryKind, issue_pending};
use frob_conformance::counterexamples::{CxValidationOptions, validate};
use frob_conformance::tiers::{
    Budget, Entry, FilterExtension, FilterResolution, Measured, Milestone, Outcome, Site,
    TableError, TierTable,
};
use frob_core::testkit::registry::{COUNTEREXAMPLES_PATH, ControlKind, Counterexamples, PlanCase};

pub const TURN: &str = "turn-count-is-state";
pub const PLANTS: [&str; 10] = [
    "N13-18:M1",
    "BD-047:cx-117",
    "N13-16:cx-118",
    "N13-16:cx-119",
    "N13-16:cx-120",
    "N13-15:cx-121",
    "N13-14:cx-122",
    "N13-10:cx-123",
    "N13-02:cx-124",
    "N13-35:turn-count-is-state",
];
pub const GATES: [&[u8]; 10] = [
    &[1, 4],
    &[1],
    &[3],
    &[3],
    &[3],
    &[3],
    &[2, 4],
    &[1, 5],
    &[1, 4],
    &[6],
];
pub const DUE: [&str; 10] = ["M1", "M1", "M3", "M3", "M3", "M3", "M4", "M2", "M1", "M1"];

pub struct Chapter {
    pub ledger: AllocationLedger,
    pub rows: Counterexamples,
    pub ids: [String; 10],
    pub pending: bool,
}

pub fn chapter(root: &Path, exit: bool) -> Result<Chapter, String> {
    let mut ledger = AllocationLedger::load(root).map_err(|e| e.to_string())?;
    let mut raw =
        std::fs::read_to_string(root.join(COUNTEREXAMPLES_PATH)).map_err(|e| e.to_string())?;
    let owners: Vec<_> = ledger
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Cx && b.owner == "N13-CX")
        .collect();
    let [block] = owners.as_slice() else {
        return Err("N13-CX requires one allocation request".into());
    };
    require(
        block.count == 1
            && block.tags == [TURN]
            && block.milestone.as_deref() == Some("M1")
            && block.section == "§13.11",
        "N13-CX invalid allocation request",
    )?;
    let pending = block.is_pending();
    if pending && exit {
        return Err("provisional-tag-past-due: turn-count-is-state".into());
    }
    // The live catalogue accepts numbered entries only. Before issue, exercise
    // the real allocator against a copy, never claiming the preview as a seed.
    if pending {
        issue_pending(&mut ledger, ALLOCATIONS_PATH).map_err(|e| e.to_string())?;
    }
    let blocks = ledger.issued_blocks_for_owner(RegistryKind::Cx, "N13-CX");
    let [block] = blocks.as_slice() else {
        return Err("N13-CX allocation did not resolve uniquely".into());
    };
    let turn = RegistryKind::Cx.format_id(block.first.ok_or("missing CX number")?);
    if pending {
        let staged = include_str!("../../registry/marrow/counterexamples.toml");
        let marker = format!("id = \"{TURN}\"");
        require(
            staged.lines().filter(|s| *s == marker).count() == 1,
            "bad pending CX id",
        )?;
        raw.push('\n');
        raw.push_str(&staged.replacen(&marker, &format!("id = \"{turn}\""), 1));
    }
    let rows = Counterexamples::parse_str(&raw, COUNTEREXAMPLES_PATH).map_err(|e| e.to_string())?;
    let mut opts = CxValidationOptions::for_root(root);
    opts.allocations = Some(&ledger);
    let report =
        validate(&rows, &opts).map_err(|errors| format!("{COUNTEREXAMPLES_PATH}: {errors:?}"))?;
    require(
        report
            .chapters
            .iter()
            .any(|c| c.bead == "N13-CX" && c.present == 9)
            && rows
                .get(TURN)
                .is_some_and(|r| r.id == turn && r.slug.as_deref() == Some(TURN)),
        "N13-CX requires nine plan rows and one issued turn case",
    )?;
    let ids = std::array::from_fn(|i| {
        if i == 9 {
            turn.clone()
        } else {
            format!("CX-{}", 116 + i)
        }
    });
    for (i, id) in ids.iter().enumerate() {
        let row = rows
            .get(id)
            .ok_or_else(|| format!("{COUNTEREXAMPLES_PATH}: missing {id}"))?;
        let kind = match i {
            3 | 5 => ControlKind::PlantedDesign,
            4 => ControlKind::PlantedWorld,
            _ => ControlKind::Mutation,
        };
        let mut gates: Vec<_> = row
            .rule_ids
            .iter()
            .filter(|r| r.starts_with("GATE-"))
            .cloned()
            .collect();
        gates.sort();
        let expected: Vec<_> = GATES[i]
            .iter()
            .map(|n| format!("GATE-MARROW-{n:02}"))
            .collect();
        let extra: &[&str] = match i {
            0 => &["ADR-MARROW-05"],
            2 => &["ADR-MARROW-06", "PO-MARROW-04", "FROB-REF-109"],
            6 => &["ADR-MARROW-07", "PO-MARROW-05"],
            7 => &["ADR-MARROW-08"],
            8 => &["ADR-MARROW-09"],
            _ => &[],
        };
        if !row.numeric
            || row.id != *id
            || row.plan_case != PlanCase::Numbers
            || row.label != "DESIGN"
            || !row.case_supplied_by.is_empty()
            || !row.same_as.is_empty()
            || [&row.shortcut, &row.case, &row.rule]
                .iter()
                .any(|s| s.trim().is_empty())
            || !row.defined_in.starts_with("§13.")
            || row.control_kind != kind
            || row.due.as_deref() != Some(DUE[i])
            || !matches!(row.plant.as_slice(),[p] if p.id==PLANTS[i])
            || gates != expected
            || !extra.iter().all(|x| row.rule_ids.iter().any(|r| r == x))
        {
            return Err(format!(
                "{COUNTEREXAMPLES_PATH}: {id} invalid case, plant, kind, rules or gates"
            ));
        }
    }
    Ok(Chapter {
        ledger,
        rows,
        ids,
        pending,
    })
}

const FILTERS: [&str; 6] = [
    "cx_registry_marrow",
    "cx_entries_have_kind",
    "cx_marrow",
    "cx_controls_fire",
    "cx_blind",
    "cx_late",
];
const LAW: &str = "law:cx_marrow@host";

// Match the control-review runner. The exit flag and current milestone are
// separate inputs, and an allocation-only check has its own milestone.
pub fn exit_required(root: &Path) -> Result<bool, String> {
    if let Ok(raw) = std::env::var("FROB_ALLOCATIONS_MILESTONE") {
        let m = Milestone::parse(&raw).ok_or("invalid FROB_ALLOCATIONS_MILESTONE")?;
        if m >= Milestone::M1 {
            return Ok(true);
        }
    }
    if !std::env::var("FROB_MILESTONE_EXIT").is_ok_and(|v| v == "1" || v == "true") {
        return Ok(false);
    }
    let gates = frob_conformance::gates_v0::GateRegistry::load(root).map_err(|e| e.to_string())?;
    let m = frob_conformance::control_runner::history::resolve_review_milestone(None, &gates)?;
    Ok(m >= Milestone::M1)
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: LAW,
        tier: base.tier(),
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |ctx| {
            let root = &ctx.workspace_root;
            let check = exit_required(root)
                .and_then(|exit| chapter(root, exit))
                .and_then(|c| {
                    numbers(root)?;
                    Ok(c.ids.len())
                });
            match check {
                Ok(n) => Outcome::pass(Measured::exact(
                    "marrow_witnesses",
                    n.to_string(),
                    "cases",
                    "10",
                )),
                Err(e) => Outcome::fail(e),
            }
        },
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())?
        .with_extensions(&[FilterExtension {
            name: "cx_registry_marrow",
            prefix: "cx_registry_marrow",
            resolve: |suffix, args, _| {
                if !suffix.is_empty() || (!args.is_empty() && args != &FILTERS[1..]) {
                    return Err("expected the Marrow chapter or its six named filters".into());
                }
                Ok(FilterResolution {
                    entry_ids: vec![LAW.into()],
                    count_override: None,
                })
            },
        }])
}
