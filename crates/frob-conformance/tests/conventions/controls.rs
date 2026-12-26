//! Only compiled in the guarded debug build. Every planted subject runs
//! through the same checks as its unmodified counterpart. No registry writes.
use super::{Check, Outcome, ROWS, Subject, Test, geometry, root};
use frob_conformance::{control_runner::verify_synthetic_fixture, counterexamples::SeedMap};
use frob_core::testkit::registry::{Controls, Counterexamples};
use frob_lie::{
    Frame, LieError, Se3, Transform, Twist, TwistIn, Wrench,
    testkit::{MutationId, with_mutation},
};
use std::io::{self, Write};

const RAW: &str = "crates/frob-conformance/tests/conventions/fixtures/raw-angle";

fn failures(s: Subject, probe: Option<(usize, Test)>) -> Vec<(usize, String)> {
    let mut failed = Vec::new();
    for row in ROWS {
        if let Outcome::Fail(detail) = row.measure(s) {
            failed.push((row.number, detail));
        }
    }
    if let Some((n, test)) = probe
        && let Err(detail) = test(s)
    {
        failed.push((n, detail));
    }
    failed
}

fn observe(
    label: &str,
    plant: &str,
    nc: &str,
    subject: Subject,
    probe: Option<(usize, Test)>,
    expected: &[usize],
    cause: &str,
) -> Check {
    let failed = failures(subject, probe);
    let rows = failed.iter().map(|(n, _)| *n).collect::<Vec<_>>();
    let numbers = rows
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let detail = failed
        .iter()
        .map(|(n, reason)| format!("{n}: {reason}"))
        .collect::<Vec<_>>()
        .join(" | ");
    writeln!(
        io::stdout().lock(),
        "CONV_CONTROL\t{label}\t{plant}\t{nc}\t{numbers}\t{}",
        detail.replace(['\t', '\n', '\r'], " ")
    )
    .map_err(|e| e.to_string())?;
    if rows != expected || !detail.contains(cause) {
        return Err(format!(
            "{label} expected rows {expected:?} and {cause}, got {failed:?}"
        ));
    }
    Ok(())
}

// BD-047:cx-099. Change the use site, preserving the argument order but
// applying the motion map to the load in place of the inverse transpose.
fn motion_as_load(g: Se3, load: Wrench) -> Result<Wrench, LieError> {
    enum World {}
    enum Tool {}
    impl Frame for World {}
    impl Frame for Tool {}
    let moved = Transform::<World, Tool>::new(g)
        .twist_map()
        .apply(TwistIn::new(Twist::new(load.torque, load.force)))
        .raw();
    Ok(Wrench::new(moved.angular, moved.linear))
}

#[test]
fn conventions_controls() -> Check {
    let normal = Subject::default();
    let baseline = failures(normal, None);
    if !baseline.is_empty() {
        return Err(format!("unplanted battery failed: {baseline:?}"));
    }
    geometry::sagittal(normal)?;
    geometry::curvature(normal)?;
    with_mutation(MutationId::LinearFirst, |ops| {
        observe(
            "twist-swap",
            "N13-18:M5",
            "local",
            Subject { ops, ..normal },
            None,
            &[3, 5],
            "twist at",
        )
    })?;
    observe(
        "inverse-pose",
        "N13-01:inverse",
        "local",
        Subject {
            read_pose: Se3::inverse,
            ..normal
        },
        None,
        &[2],
        "R x + p",
    )?;
    with_mutation(MutationId::ReversedCoadjoint, |ops| {
        observe(
            "negated-dual",
            "N13-18:M1",
            "local",
            Subject { ops, ..normal },
            None,
            &[5],
            "free-body",
        )
    })?;
    verify_synthetic_fixture(&root(), &format!("{RAW}/src/lib.rs"))?;
    observe(
        "raw-angle",
        "N13-01:raw-angle",
        "local",
        Subject {
            extra_source: Some(RAW),
            ..normal
        },
        None,
        &[8],
        "RevoluteState::raw_angle_rad",
    )?;

    let (cases, _) = Counterexamples::load(&root()).map_err(|e| e.to_string())?;
    let (bindings, _) = SeedMap::load(&root()).map_err(|e| e.to_string())?;
    let (controls, _) = Controls::load(&root()).map_err(|e| e.to_string())?;
    for (id, target) in [
        ("CX-098", "N13-18:M1"),
        ("CX-099", "BD-047:cx-099"),
        ("CX-100", "N13-18:M4"),
        ("CX-102", "N13-18:M7"),
    ] {
        let case = cases.get(id).ok_or_else(|| format!("missing {id}"))?;
        if case.plant.len() != 1 || case.plant[0].id != target {
            return Err(format!("{id} no longer binds {target}"));
        }
        let nc = if let Some(nc) = bindings.get(id, target) {
            let control = controls.get(nc).ok_or_else(|| format!("missing {nc}"))?;
            if control.target != target || control.seed != id {
                return Err(format!("{nc} differs from {id} and {target}"));
            }
            nc
        } else {
            if controls.all().iter().any(|c| c.seed == id) {
                return Err(format!("missing seed mapping for {id}"));
            }
            "unseeded"
        };
        // Run the registered mechanism even before a stable NC is assigned.
        // The mirror and connection probes never promote the deferred rows.
        match target {
            "N13-18:M1" => with_mutation(MutationId::ReversedCoadjoint, |ops| {
                observe(
                    id,
                    target,
                    nc,
                    Subject { ops, ..normal },
                    None,
                    &[5],
                    "free-body",
                )
            })?,
            "BD-047:cx-099" => {
                if !frob_lie::planted::CATALOG.contains("cx-099") {
                    return Err("BD-047:cx-099 is absent from the Lie catalog".into());
                }
                let mut changed = normal;
                changed.ops.move_load = motion_as_load;
                observe(id, target, nc, changed, None, &[5], "moment arm")?;
            }
            "N13-18:M4" => with_mutation(MutationId::PolarAxis, |ops| {
                observe(
                    id,
                    target,
                    nc,
                    Subject { ops, ..normal },
                    Some((6, geometry::sagittal)),
                    &[6],
                    "axial yaw",
                )
            })?,
            "N13-18:M7" => with_mutation(MutationId::CurvatureSign, |ops| {
                observe(
                    id,
                    target,
                    nc,
                    Subject { ops, ..normal },
                    Some((11, geometry::curvature)),
                    &[11],
                    "curvature",
                )
            })?,
            other => return Err(format!("unknown plant {other}")),
        }
    }
    let after = failures(normal, None);
    if !after.is_empty() {
        return Err(format!("mutation leaked into the unplanted run: {after:?}"));
    }
    Ok(())
}
