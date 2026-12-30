//! Missions as files (RC2-22): `task.new` writes one from a template, and `task.check` says what a file asks of a run and
//! what in it judges nothing.
#![allow(clippy::result_large_err)]

use super::{
    documents,
    scene::{answer, assignment, bad, number, object, text, unmapped},
};
use crate::{
    dispatch::{
        DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest,
        in_process::FnHandler,
    },
    envelope::{Envelope, HandlerFault, Tree},
    operator::argument_fields,
};
use frob_core::refusal::Repair;
use frob_spec::task::{TaskError, TaskSpec, template};
use std::{path::Path, sync::Arc, time::Instant};

/// How the name of a mission file ends.
const SUFFIX: &str = ".ftask";

pub(super) fn register(table: &mut HandlerTable) {
    table.register("task.check", Arc::new(FnHandler(check)));
    table.register("task.new", Arc::new(FnHandler(new)));
}

fn refuse(argument: &str, e: &TaskError) -> HandlerFault {
    let mut fields = argument_fields(argument, &e.to_string());
    fields.observed = format!("{}: {}", e.field, e.observed);
    fields.required.clone_from(&e.required);
    fields.repairs = vec![Repair::new(
        "Start from frob task new --template NAME, and change its values with --set or in the file.",
    )];
    HandlerFault::Refused {
        code: "FROB-REF-802".into(),
        fields,
    }
}

/// What a mission asks for, and what in it will not work as its author may expect.
fn report(spec: &TaskSpec) -> Result<(Vec<(String, Tree)>, bool), HandlerFault> {
    let document = spec.canonical_bytes().map_err(unmapped)?;
    let document = Tree::parse(&document).map_err(|e| unmapped(e.message))?;
    let written = document.get("requirements").and_then(Tree::as_array);
    let written = written.unwrap_or_default().iter();
    let rows = written.zip(&spec.requirements).map(|(row, r)| {
        let mut row = row.as_object().unwrap_or_default().to_vec();
        row.push(("what".to_owned(), text(r.signal().what)));
        Tree::Obj(row)
    });
    let course = if !spec.goes() {
        "stands"
    } else if spec.world.path_m.is_empty() {
        "to-the-goal"
    } else {
        "path"
    };

    let mut findings = Vec::new();
    let mut find = |code: &str, field: &str, message: String| {
        findings.push(object([
            ("code", text(code)),
            ("field", text(field)),
            ("message", text(message)),
        ]));
    };
    for (i, r) in spec.requirements.iter().enumerate() {
        let field = format!("requirements.{}", i + 1);
        let (name, signal) = (&r.name, r.signal());
        if let Some(always) = r.foregone(spec.horizon_s()) {
            let holds = if always { "holds" } else { "fails" };
            let bound = signal.unit.write(r.bound);
            let message = format!(
                "{name} {holds} in every run, because {} never gets past {bound}",
                signal.name
            );
            find("judges-nothing", &field, message);
        }
        if let Some(needs) = signal.needs {
            let message = format!(
                "nobody can judge {name}, and a run that meets everything else stays unknown: {} needs {needs}",
                signal.name
            );
            find("not-judged", &field, message);
        }
    }
    if let Err(e) = spec.world.check_run(spec.horizon_s()) {
        find("cannot-run", &e.field, e.to_string());
    }
    let any = !findings.is_empty();

    let members = [
        ("name", text(&spec.name)),
        ("task_id", text(spec.task_id().map_err(unmapped)?)),
        ("run_id", text(spec.run_id().map_err(unmapped)?)),
        ("horizon_s", number(spec.horizon_s())),
        ("course", text(course)),
        ("requirements", Tree::Arr(rows.collect())),
        ("findings", Tree::Arr(findings)),
        ("document", document),
    ];
    let members = members.map(|(k, v)| (k.to_owned(), v));
    Ok((members.into(), any))
}

fn check(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint().map_err(unmapped)?;
    check_at(req, Path::new("."))
}

fn check_at(req: &ResolvedRequest, root: &Path) -> Result<Envelope, HandlerFault> {
    let started = Instant::now();
    let path = req.args.get("task").and_then(Tree::as_str);
    let path = path.unwrap_or_default();
    if !path.ends_with(SUFFIX) {
        return Err(bad("task", path, "a relative path to a .ftask file"));
    }
    let file = documents::read_from(&documents::project(root, "task")?, path, "task")?;
    let spec = TaskSpec::read(file.as_bytes()).map_err(|e| refuse("task", &e))?;
    let (members, findings) = report(&spec)?;
    answer(&req.verb, members, findings, started)
}

fn new(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint().map_err(unmapped)?;
    new_at(req, Path::new("."))
}

fn new_at(req: &ResolvedRequest, root: &Path) -> Result<Envelope, HandlerFault> {
    let started = Instant::now();
    let string = |name| req.args.get(name).and_then(Tree::as_str);
    let out = string("out").unwrap_or_default();
    if !out.ends_with(SUFFIX) {
        return Err(bad("out", out, "a .ftask file"));
    }
    let template = template::find(string("template").unwrap_or_default());
    let template = template.map_err(|e| refuse("template", &e))?;
    let set = req.args.get("set").and_then(Tree::as_array);
    let set = set.unwrap_or_default().iter().map(|word| {
        let word = word.as_str();
        assignment("set", word.ok_or_else(|| bad("set", "not text", "text"))?)
    });
    let set = set.collect::<Result<Vec<_>, _>>()?;
    let spec = template.with(&set).map_err(|e| refuse("set", &e))?;
    let (mut members, _) = report(&spec)?;
    let bytes = spec.canonical_bytes().map_err(unmapped)?;
    documents::publish(root, out, &bytes, None)?;
    members.push(("out_path".to_owned(), text(out)));
    answer(&req.verb, members, false, started)
}

#[cfg(test)]
#[path = "task_tests.rs"]
mod tests;
