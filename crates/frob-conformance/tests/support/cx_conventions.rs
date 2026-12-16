//! N11-CX. Recompute the conventions witnesses through the real frame,
//! inertia, connection and docking APIs. Keep all numeric comparisons exact.
use std::path::Path;

use frob_conformance::{
    compendium::{
        d1, d6,
        rat::{Rat, mat3_diag, mat3_mul, mat3_transpose, mat3_vec, r, ri, vec3_zero},
    },
    control_runner::verify_synthetic_fixture,
    counterexamples::{CxValidationOptions, validate},
    tiers::{
        Budget, Entry, FilterExtension, FilterResolution, Measured, Milestone, Outcome, Site,
        TableError, TierTable,
    },
};
use frob_core::{
    id::hash_blob,
    registry::toml::{self, Table, Value},
    testkit::registry::{ControlKind, Counterexample, Counterexamples, PlanCase},
};
use frob_lie::{LieAlgebra, Se3, Se3Ops, So3, Vec3, twist, wrench};

pub const IDS: [&str; 8] = [
    "CX-098", "CX-099", "CX-100", "CX-101", "CX-102", "CX-103", "CX-104", "CX-105",
];
pub const PLANTS: [&str; 8] = [
    "N13-18:M1",
    "BD-047:cx-099",
    "N13-18:M4",
    "N13-04:cx-101",
    "N13-18:M7",
    "N13-06:cx-103",
    "N13-06:cx-104",
    "N13-06:cx-105",
];
const MARROW: &str = "GATE-MARROW-01";
const BATTERY: &str = "GATE-MARROW-04";
const CLOCK: &str = "GATE-SENS-04";
pub const GATES: [&[&str]; 8] = [
    &[MARROW, BATTERY],
    &[MARROW],
    &[MARROW, BATTERY],
    &[],
    &[MARROW, BATTERY],
    &[CLOCK],
    &[CLOCK],
    &[CLOCK],
];

pub fn check(rows: &Counterexamples, root: &Path) -> Result<(), String> {
    let report =
        validate(rows, &CxValidationOptions::for_root(root)).map_err(|e| format!("{e:?}"))?;
    if !report
        .chapters
        .iter()
        .any(|c| c.bead == "N11-CX" && c.present == 8)
    {
        return Err("expected eight conventions rows".into());
    }
    for (i, id) in IDS.iter().enumerate() {
        let row = rows.get(id).ok_or_else(|| format!("missing {id}"))?;
        let kind = match i {
            3 => ControlKind::PlantedDesign,
            5 => ControlKind::PlantedInput,
            _ => ControlKind::Mutation,
        };
        let gates: Vec<_> = row
            .rule_ids
            .iter()
            .map(String::as_str)
            .filter(|v| v.starts_with("GATE-"))
            .collect();
        if !row.numeric
            || row.plan_case != PlanCase::Numbers
            || !row.case_supplied_by.is_empty()
            || !row.same_as.is_empty()
            || row.label != "DESIGN"
            || row.due.as_deref() != Some("M1")
            || row.defined_in != format!("§11.{}", (i + 2).min(8))
            || [&row.shortcut, &row.case, &row.rule]
                .iter()
                .any(|s| s.trim().is_empty())
            || row.control_kind != kind
            || row.plant.len() != 1
            || row.plant[0].id != PLANTS[i]
            || gates != GATES[i]
            || (i == 3 && row.rule_ids != ["FROB-REF-168", "§11.5"])
        {
            return Err(format!("{id}: incomplete conventions case, gates or plant"));
        }
    }
    Ok(())
}

fn fixture(root: &Path, row: &Counterexample) -> Result<Table, String> {
    let path = row.plant[0]
        .fixture
        .as_deref()
        .ok_or("missing planted fixture")?;
    let bytes = std::fs::read(verify_synthetic_fixture(root, path)?).map_err(|e| e.to_string())?;
    let data = toml::parse(&bytes).map_err(|e| e.to_string())?;
    if data.get("case").and_then(Value::as_str) != Some(row.id.as_str()) {
        return Err(format!("{}: wrong fixture", row.id));
    }
    Ok(data)
}

fn frame_laws() -> Result<(), String> {
    let z = Vec3::new(0., 0., 1.);
    let zero = Vec3::default();
    let omega = Vec3::new(1., 1., 0.);
    let rate = twist(omega, z).coad(wrench(Vec3::new(1., 2., 0.), z));
    let transport = omega.cross(z);
    if rate.force + transport != zero
        || transport - rate.force != Vec3::new(2., -2., 0.)
        || rate.torque != z.scale(-1.)
        || rate.torque.scale(-1.) != z
    {
        return Err("CX-098: world velocity or Euler sign".into());
    }
    let g =
        Se3::from_parts(So3::identity(), Vec3::new(1., 0., 0.)).map_err(|e| format!("{e:?}"))?;
    let moved = g.coadjoint_wrench(wrench(zero, z));
    let wrong = g.adjoint_twist(twist(zero, z));
    if moved.torque != Vec3::new(0., -1., 0.)
        || moved.force != z
        || wrong.angular != zero
        || wrong.linear != z
    {
        return Err("CX-099: lost moment arm".into());
    }
    let mirror = mat3_diag(&[ri(1), ri(-1), ri(1)]);
    let yaw = [ri(0), ri(0), ri(1)];
    let pitch = [ri(0), ri(1), ri(0)];
    if d1::parity_axial(&mirror, &yaw) != [ri(0), ri(0), ri(-1)]
        || d1::parity_axial(&mirror, &pitch) != pitch
        || mat3_vec(&mirror, &yaw) != yaw
        || mat3_vec(&mirror, &pitch) == pitch
    {
        return Err("CX-100: missing axial parity".into());
    }
    Ok(())
}

fn enclosure(row: &Counterexample, root: &Path) -> Result<(), String> {
    let t = fixture(root, row)?;
    let dims = t
        .get("outer_mm")
        .and_then(Value::as_array)
        .ok_or("outer_mm")?;
    let [x, y, z] = dims else {
        return Err("CX-101: expected three lengths".into());
    };
    let length = |v: &Value| v.as_int().map(|n| r(n, 1000)).ok_or("millimetres");
    let (x, y, z) = (length(&x.value)?, length(&y.value)?, length(&z.value)?);
    let rho = ri(t
        .get("density_kg_m3")
        .and_then(Value::as_int)
        .ok_or("density")?);
    let wall = r(
        t.get("comparison_wall_um")
            .and_then(Value::as_int)
            .ok_or("wall")?,
        1_000_000,
    );
    let full = d1::solid_box_pseudo_inertia(&x, &y, &z, &rho);
    let hollow = d1::box_shell_pseudo_inertia(&x, &y, &z, &wall, &rho);
    let (solid, shell) = (&full[3][3], &hollow[3][3]);
    // The ratio of 1-(1-t)^5 to 1-(1-t)^3 tends to 5/3.
    let ball = d1::spherical_shell_inertia_ratio(&ri(1), &ri(1));
    let thin = d1::spherical_shell_inertia_ratio(&ri(1), &r(1, 1_000_000));
    if t.get("model").and_then(Value::as_str) != Some("solid")
        || t.get("part_class").and_then(Value::as_str) != Some("enclosure")
        || t.get("fill_declared").and_then(Value::as_bool) != Some(false)
        || ball != r(2, 5)
        || &ball * &r(5, 3) != r(2, 3)
        || thin >= r(2, 3)
        || thin < r(666_665, 1_000_000)
        || solid != &r(324, 5)
        || shell != &r(34_495_875, 10_000_000)
        || !row.case.contains(&format!(
            "{:.1} kg solid versus {:.2} kg",
            solid.to_f64(),
            shell.to_f64()
        ))
        || !row
            .case
            .contains(&format!("factor of {:.1}", (solid / shell).to_f64()))
    {
        return Err(format!(
            "CX-101: enclosure masses {solid} and {shell} kg or undeclared fill"
        ));
    }
    Ok(())
}

fn holonomy() -> Result<(), String> {
    let x = [ri(1), ri(0), ri(0)];
    let y = [ri(0), ri(1), ri(0)];
    let curvature = d1::connection_curvature_so3(&vec3_zero(), &vec3_zero(), &x, &y);
    // The rational Cayley retraction agrees with exp through degree two.
    // Extract the antisymmetric z component of the actual commutator.
    let a = d1::cayley_so3(&[r(-1, 1000), ri(0), ri(0)]);
    let b = d1::cayley_so3(&[ri(0), r(-1, 1000), ri(0)]);
    let loop_r = mat3_mul(&mat3_mul(&a, &b), &mat3_transpose(&mat3_mul(&b, &a)));
    let measured = &(&loop_r[1][0] - &loop_r[0][1]) * &r(1, 2);
    let area = r(1, 1_000_000);
    let predicted = &(-&curvature[2]) * &area;
    let mutant = &curvature[2] * &area;
    if predicted != area
        || &predicted - &mutant != &ri(2) * &area
        || measured < r(999_998, 1_000_000_000_000)
        || measured > area
    {
        return Err(format!("CX-102: loop z={measured}, expected +ab"));
    }
    Ok(())
}

fn schedule(row: &Counterexample, root: &Path) -> Result<(), String> {
    let t = fixture(root, row)?;
    let read = |k| {
        t.get(k)
            .and_then(Value::as_int)
            .ok_or("CX-103: missing clock input")
    };
    let (physics, policy, steps) = (
        read("physics_hz")?,
        read("policy_hz")?,
        read("rounded_steps")?,
    );
    if (physics, policy, steps) != (400, 30, 13) {
        return Err("CX-103: inconsistent schedule".into());
    }
    let (mut a, mut b) = (physics, policy);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let base = physics / a * policy;
    let dt = base / physics;
    let tick = base / policy;
    let early = steps * dt;
    if (base, dt, early, tick, early + dt) != (1200, 3, 39, 40, 42)
        || r(1000 * tick, base) != r(100, 3)
        || r(1000 * early, base) != r(65, 2)
        || !row
            .case
            .contains(&format!("{:.2} Hz", r(base, early).to_f64()))
    {
        return Err("CX-103: rounding changed the clock".into());
    }
    Ok(())
}

fn sensor_laws() -> Result<(), String> {
    let force = &r(1, 5) / &r(10, 1000);
    let exposures = |impact, closed| {
        [0, 10].map(|start| {
            if start <= impact && (impact < start + 10 || (closed && impact == start + 10)) {
                force.clone()
            } else {
                ri(0)
            }
        })
    };
    let point_sample = |impact, instant| {
        if impact == instant {
            force.clone()
        } else {
            ri(0)
        }
    };
    if force != ri(20)
        || exposures(5, false) != [ri(20), ri(0)]
        || exposures(10, false) != [ri(0), ri(20)]
        || exposures(10, true) != [ri(20), ri(20)]
        || point_sample(5, 10) != ri(0)
    {
        return Err("CX-104: exposure must integrate each impulse once".into());
    }
    let commands = |arrival, stamp, by_stamp| {
        let gain = if (if by_stamp { stamp } else { arrival }) <= 20 {
            ri(2)
        } else {
            ri(1)
        };
        d6::docking_commands_for_gain(&gain, &r(1, 2))
    };
    let digest =
        |cmd: &(Rat, Rat, Rat)| hash_blob(format!("{},{},{}", cmd.0, cmd.1, cmd.2).as_bytes());
    let early = commands(19, 10, false);
    let late = commands(31, 10, false);
    let dock = d6::docking_simulate(&ri(2), &early.0, &early.1, &early.2);
    let missed = d6::docking_simulate(&ri(2), &late.0, &late.1, &late.2);
    if (dock.x3, dock.v3) != (ri(1), ri(0))
        || missed.x3 == ri(1)
        || digest(&late) == digest(&commands(31, 10, true))
        || digest(&early) != digest(&commands(20, 99, false))
        || digest(&late) != digest(&commands(31, 99, false))
    {
        return Err("CX-105: timestamp changed a past decision".into());
    }
    Ok(())
}

pub fn numbers(rows: &Counterexamples, root: &Path) -> Result<(), String> {
    check(rows, root)?;
    // Bind the computed witnesses to the numbers that the seeder copies
    // into each control's expected observation.
    for (id, facts) in [
        ("CX-098", ["(2,-2,0)", "(0,0,-1) to (0,0,1)"]),
        ("CX-099", ["p×f=(0,-1,0)", "gives (0,0,0)"]),
        ("CX-100", ["yaw e_z to -e_z", "pitch e_y to e_y"]),
        ("CX-101", ["2/3 in the thin-shell limit", "2/5 solid"]),
        ("CX-102", ["rotates by +ab", "predicts -ab"]),
        (
            "CX-103",
            ["between 39 and 42", "32.5 ms instead of 100/3 ms"],
        ),
        (
            "CX-104",
            [
                "0.2 N s inside a 10 ms window contributes 20 N",
                "OpensAt [a,b)",
            ],
        ),
        (
            "CX-105",
            [
                "decisions at 10, 20 and 30",
                "stamped 10 arrives at 19 or 31",
            ],
        ),
    ] {
        let row = rows.get(id).ok_or(id)?;
        if !facts.iter().all(|fact| row.case.contains(fact)) {
            return Err(format!(
                "{id}: catalogue disagrees with the numeric witness"
            ));
        }
    }
    frame_laws()?;
    enclosure(rows.get("CX-101").ok_or("CX-101")?, root)?;
    holonomy()?;
    schedule(rows.get("CX-103").ok_or("CX-103")?, root)?;
    sensor_laws()
}

const LAW: &str = "law:cx_conventions@host";
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: LAW,
        tier: base.tier(),
        site: Site::Host,
        gates: &[],
        controls: &[],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |ctx| {
            let root = &ctx.workspace_root;
            match Counterexamples::load(root)
                .map_err(|e| e.to_string())
                .and_then(|(rows, _)| numbers(&rows, root))
            {
                Ok(()) => Outcome::pass(Measured::exact(
                    "conventions",
                    IDS.len().to_string(),
                    "counterexamples",
                    "8",
                )),
                Err(why) => Outcome::fail(why),
            }
        },
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())?
        .with_extensions(&[FilterExtension {
            name: "cx_registry_conventions",
            prefix: "cx_registry_conventions",
            resolve: |suffix, args, _| {
                if !suffix.is_empty()
                    || (!args.is_empty() && args != ["cx_conventions", "cx_controls_have"])
                {
                    return Err(
                        "expected cx_registry_conventions cx_conventions cx_controls_have".into(),
                    );
                }
                Ok(FilterResolution {
                    entry_ids: vec![LAW.into()],
                    count_override: None,
                })
            },
        }])
}
