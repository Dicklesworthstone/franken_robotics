//! BD-380. Bind a G1 run to the Linux checker outputs, before recording either gate.
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_conformance::admission::{RecordInput, parse_input_json};
use frob_conformance::control_runner::{
    ControlLine, ControlStatus, DRIVERS, verify_synthetic_fixture,
};
use frob_conformance::reasons::workspace_root;
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, TierTable,
};
use frob_core::testkit::registry::Control;

const CORE: &str = "INT-FLN-01";
const PORT: &str = "INT-FLN-02";
const REJECTIONS: [(&str, &str, &str); 6] = [
    (CORE, "NC-2693", "transport: byte-flipped payload"),
    (PORT, "NC-2694", "policy: sorry"),
    (PORT, "NC-2695", "policy: axiom"),
    (PORT, "NC-2696", "kernel: type mismatch"),
    (PORT, "NC-2697", "policy: native_decide"),
    (PORT, "NC-2698", "environment-mismatch"),
];

fn input(dir: &Path, gate: &str) -> Result<RecordInput, String> {
    let bytes = fs::read(dir.join(gate).join("input.json")).map_err(|e| e.to_string())?;
    parse_input_json(&bytes).map_err(|e| e.to_string())
}

fn caught(input: &RecordInput, id: &str, reason: &str) -> bool {
    let fact = format!("control.{id}");
    input.controls.iter().any(|c| c.id == id && c.caught)
        && input
            .facts_reread
            .iter()
            .any(|f| f.fact == fact && f.value == reason)
}

fn control(row: &Control) -> ControlLine {
    let gate = row.gate.first().map_or("", String::as_str);
    let line = |status, observed: String| {
        ControlLine::new(row, gate, status, observed, "BD-380 compiled proof control")
    };
    let Some(dir) = env::var_os("FROB_LEAN_ADMISSION") else {
        return line(ControlStatus::Obligation, "missing Linux results".into());
    };
    let root = workspace_root();
    if let Err(err) = verify_synthetic_fixture(&root, row.fixture.as_deref().unwrap_or_default()) {
        return line(ControlStatus::Stale, err);
    }
    let result = Command::new("python3")
        .current_dir(root)
        .args(["-B", "lean/tools/admission.py", "control", gate])
        .arg(dir)
        .arg(&row.id)
        .output();
    match result {
        Ok(out) if out.status.success() => {
            let observed = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            let status = if row.expect == format!("check fails with {observed}")
                && REJECTIONS.contains(&(gate, row.id.as_str(), observed.as_str()))
            {
                ControlStatus::Caught
            } else {
                ControlStatus::CaughtUnexpected
            };
            line(status, observed)
        }
        Ok(out) => line(
            ControlStatus::Stale,
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ),
        Err(err) => line(ControlStatus::Stale, err.to_string()),
    }
}

fn run(ctx: &Ctx, gate: &str) -> Outcome {
    let Some(dir) = env::var_os("FROB_LEAN_ADMISSION").map(PathBuf::from) else {
        return Outcome::Obligation {
            reason: format!("{gate} needs a measured Linux run of scripts/e2e/lean_admission.sh"),
        };
    };
    // Re-read the actual capsules, independent checker diagnostics and custody
    // hashes. Never grant a receipt on the strength of the input booleans alone.
    let status = Command::new("python3")
        .current_dir(&ctx.workspace_root)
        .args(["-B", "lean/tools/admission.py", "validate", gate])
        .arg(&dir)
        .output();
    match status {
        Err(err) => return Outcome::fail(format!("{gate}: {err}")),
        Ok(output) if !output.status.success() => {
            return Outcome::fail(format!(
                "{gate}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(_) => {}
    }
    let data = match input(&dir, gate) {
        Ok(data) => data,
        Err(err) => return Outcome::fail(format!("{gate}: {err}")),
    };
    if !data
        .covers
        .tool
        .as_ref()
        .is_some_and(|t| t.name == "fln" && t.is_pinned())
        || data.measured.len() != 6
        || data.measured.iter().any(|m| {
            !m.value
                .is_some_and(|value| m.relation.satisfied(value, m.threshold))
        })
    {
        return Outcome::fail(format!("{gate}: missing tool pin or measurement"));
    }
    for (owner, id, reason) in REJECTIONS {
        if gate == owner && !caught(&data, id, reason) {
            return Outcome::fail(format!("{gate}: {id} expected {reason}"));
        }
    }
    let Some(digest) = data
        .facts_reread
        .iter()
        .find(|f| f.fact == "capsule_sha256")
    else {
        return Outcome::fail(format!("{gate}: missing verified capsule digest"));
    };
    Outcome::pass(Measured::exact(
        "verified capsule",
        &digest.value,
        "sha256",
        "two identical seals and a semantic replay",
    ))
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    DRIVERS.register("lean", control);
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    entries.extend([
        Entry {
            id: "admission:INT-FLN-01@host",
            tier,
            site: Site::Host,
            gates: &[CORE],
            controls: &["NC-2693"],
            milestone: Milestone::M5,
            budget: Budget::DEFAULT,
            target_count: None,
            run: |ctx| run(ctx, CORE),
        },
        Entry {
            id: "admission:INT-FLN-02@host",
            tier,
            site: Site::Host,
            gates: &[PORT],
            controls: &["NC-2694", "NC-2695", "NC-2696", "NC-2697", "NC-2698"],
            milestone: Milestone::M5,
            budget: Budget::DEFAULT,
            target_count: None,
            run: |ctx| run(ctx, PORT),
        },
    ]);
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
