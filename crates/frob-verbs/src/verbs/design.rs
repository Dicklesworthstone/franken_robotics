//! RC2-10 file verbs. The CLI and MCP share exactly this handler table.
#![allow(clippy::result_large_err)]
#[path = "design/check.rs"]
mod check;
#[path = "design/files.rs"]
mod files;

use super::documents;
use crate::{
    dispatch::{
        DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest,
        in_process::FnHandler,
    },
    envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, Tree},
    operator::argument_fields,
};
#[cfg(feature = "referee")]
pub(super) use check::real;
#[cfg(feature = "referee")]
pub(super) use files::{External, retained, supplied};
pub(super) use files::{Opened, open};
use frob_core::{
    evidence::{
        ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
    },
    id::hash_blob,
    refusal::{Repair, RetryPolicy},
};
use frob_design::{
    Design, DesignError, Family,
    document::{
        Change, Geometry, Kind, LEG_SERVO_KP, LEG_SERVO_KV, Measures, WHEEL_ROTOR_KG_M2_PER_N_M,
        WHEEL_SERVO_FULL_TORQUE_RAD_S, svg,
    },
};
use std::{path::Path, sync::Arc, time::Instant};

type Result<T, E = HandlerFault> = std::result::Result<T, E>;

pub(super) fn register(table: &mut HandlerTable) {
    // The crate-status generator reads top-level literal registrations.
    table.register("design.templates", Arc::new(FnHandler(execute)));
    table.register("design.new", Arc::new(FnHandler(execute)));
    table.register("design.edit", Arc::new(FnHandler(execute)));
    table.register("design.diff", Arc::new(FnHandler(execute)));
    table.register("design.import", Arc::new(FnHandler(execute)));
    table.register("design.check", Arc::new(FnHandler(execute)));
    table.register("design.view", Arc::new(FnHandler(execute)));
}

fn unmapped(e: impl ToString) -> HandlerFault {
    HandlerFault::Unmapped(e.to_string())
}

pub(super) fn refuse(e: DesignError) -> HandlerFault {
    let mut fields = argument_fields(&e.field, &e.to_string());
    fields.observed = e.observed;
    fields.required = e.required;
    fields.retry = RetryPolicy::AfterChange;
    fields.repairs = vec![Repair::new(format!(
        "Check {} with frob design templates --json, then supply {}.",
        e.field, fields.required
    ))];
    HandlerFault::Refused {
        code: e.code.into(),
        fields,
    }
}

fn bad(arg: &str, got: &str, want: &str) -> HandlerFault {
    refuse(DesignError::new("FROB-REF-802", arg, got, want))
}

fn not_linked(arg: &str, mechanism: &str) -> HandlerFault {
    let mut fields = argument_fields(arg, &format!("not-linked: {mechanism}"));
    fields.observed = mechanism.into();
    fields.required = format!("a build with {mechanism}");
    fields.repairs = vec![Repair::new(if mechanism == "referee" {
        "Use a build with the referee feature."
    } else {
        "Use frob design view <design> --as json instead."
    })];
    HandlerFault::Refused {
        code: if mechanism == "referee" {
            "FROB-REF-790"
        } else {
            "FROB-REF-724"
        }
        .into(),
        fields,
    }
}

fn text(x: impl ToString) -> Tree {
    Tree::Str(x.to_string())
}
fn number(x: impl ToString) -> Tree {
    Tree::Num(x.to_string())
}
fn obj<const N: usize>(pairs: [(&str, Tree); N]) -> Tree {
    Tree::Obj(pairs.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
fn strings(list: &[String]) -> Tree {
    Tree::Arr(list.iter().map(text).collect())
}

fn templates() -> Tree {
    let rows = Family::ALL.into_iter().map(|f| {
        let params = f.parameters().map(|p| {
            let (unit, choices) = match p.kind {
                Kind::Quantity(u) => (text(u), Tree::Arr(Vec::new())),
                Kind::Choice(c) => (Tree::Null, Tree::Arr(c.iter().map(text).collect())),
                Kind::Count(ns) => (text("1"), Tree::Arr(ns.iter().map(number).collect())),
                Kind::Component => (Tree::Null, Tree::Arr(vec![text("ideal")])),
            };
            let range = p
                .range
                .map_or(Tree::Null, |(a, b)| Tree::Arr(vec![text(a), text(b)]));
            obj([
                ("name", text(p.name)),
                ("default", text(p.default)),
                ("unit", unit),
                ("range", range),
                ("choices", choices),
            ])
        });
        let mut row = vec![
            ("name".into(), text(f.name())),
            ("parameters".into(), Tree::Arr(params.collect())),
        ];
        if f == Family::Legged {
            row.push((
                "position_servo".into(),
                obj([
                    ("kp_nm_per_rad", number(LEG_SERVO_KP)),
                    ("kv_nm_s_per_rad", number(LEG_SERVO_KV)),
                    ("torque_limit_nm", Tree::Null),
                ]),
            ));
        } else {
            row.push((
                "speed_servo".into(),
                obj([
                    (
                        "full_torque_error_rad_s",
                        number(WHEEL_SERVO_FULL_TORQUE_RAD_S),
                    ),
                    ("rotor_kg_m2_per_n_m", number(WHEEL_ROTOR_KG_M2_PER_N_M)),
                ]),
            ));
        }
        Tree::Obj(row)
    });
    obj([("templates", Tree::Arr(rows.collect()))])
}

fn assignments(req: &ResolvedRequest) -> Result<Vec<(String, String)>> {
    let set = req.args.get("set").and_then(Tree::as_array);
    pairs(set.unwrap_or_default())
}

fn pairs(set: &[Tree]) -> Result<Vec<(String, String)>> {
    let mut result: Vec<(String, String)> = Vec::new();
    for arg in set {
        let s = arg
            .as_str()
            .ok_or_else(|| bad("set", "non-text", "field=value"))?;
        if let Some((k, v)) = s.split_once('=') {
            result.push((k.into(), v.into()));
        } else if let Some((key, last)) = result.last_mut()
            && matches!(key.as_str(), "sensors" | "motor_card")
        {
            // The CLI also accepts comma-separated array values, so that it parts the lists of these two fields.
            last.push(',');
            last.push_str(s);
        } else {
            return Err(bad("set", s, "field=value"));
        }
    }
    Ok(result)
}

fn changes(items: &[Change]) -> Tree {
    Tree::Arr(
        items
            .iter()
            .map(|c| {
                obj([
                    ("field", text(&c.field)),
                    ("before", c.before.as_deref().map_or(Tree::Null, text)),
                    ("after", c.after.as_deref().map_or(Tree::Null, text)),
                ])
            })
            .collect(),
    )
}

fn measures(g: &Geometry) -> Tree {
    let m = Measures::from(g);
    obj([
        ("mass_kg", number(m.mass.value())),
        (
            "center_of_mass_m",
            Tree::Arr(m.center_of_mass.iter().map(|v| number(v.value())).collect()),
        ),
        ("reach_m", number(m.reach.value())),
        ("stance_m2", number(m.stance.value())),
        (
            "chassis_inertia_kg_m2",
            g.chassis_inertia.map_or(Tree::Null, |a| {
                Tree::Arr(a.into_iter().map(number).collect())
            }),
        ),
    ])
}

pub(super) fn contacts(design: &Design) -> Result<Tree> {
    Ok(Tree::Arr(
        design
            .contacts()
            .map_err(refuse)?
            .into_iter()
            .map(|(link, role)| obj([("link", text(link)), ("kind", text(role.label()))]))
            .collect(),
    ))
}

fn description(file: &Opened) -> Result<Vec<(String, Tree)>> {
    let d = &file.design;
    let mut fields = vec![
        ("design_id".into(), text(d.id().map_err(refuse)?)),
        ("contacts".into(), contacts(d)?),
        ("contacts_guessed".into(), Tree::Bool(d.source().is_some())),
        (
            "loss".into(),
            strings(d.source().map_or(&[][..], |s| s.loss.as_slice())),
        ),
        ("assumptions".into(), strings(&file.assumptions)),
    ];
    // Preserve the authored document and its id if this loader has a
    // different account of the same verified source and assets.
    if let Some(current) = file.current_loss() {
        fields.push(("current_loss".into(), strings(current)));
    }
    Ok(fields)
}

#[cfg(feature = "referee")]
pub(super) fn metadata(file: &Opened) -> Result<Tree> {
    Ok(Tree::Obj(description(file)?))
}

fn facts(file: &Opened, g: &Geometry) -> Result<Vec<(String, Tree)>> {
    let mut fields = description(file)?;
    fields.push(("measures".into(), measures(g)));
    Ok(fields)
}

fn compare(a: Opened, b: Opened) -> Result<Tree> {
    let (left, right) = (a.geometry()?, b.geometry()?);
    let (before, after) = (measures(&left), measures(&right));
    let mut moved = Vec::new();
    for (key, one) in before.as_object().unwrap_or_default() {
        if let Some(two) = after.get(key)
            && !one.same_value(two)
        {
            moved.push(obj([
                ("field", text(key)),
                ("before", one.clone()),
                ("after", two.clone()),
            ]));
        }
    }
    Ok(obj([
        ("baseline", Tree::Obj(facts(&a, &left)?)),
        ("candidate", Tree::Obj(facts(&b, &right)?)),
        ("changes", changes(&a.design.diff(&b.design))),
        ("derived", Tree::Arr(moved)),
    ]))
}

fn answer(req: &ResolvedRequest, root: &Path) -> Result<Tree> {
    let arg = |key: &str| {
        req.args
            .get(key)
            .and_then(Tree::as_str)
            .ok_or_else(|| bad(key, "missing", "a string"))
    };
    let read = |k: &str| open(root, arg(k)?, k);
    let mut file = match req.verb.as_str() {
        "design.templates" => return Ok(templates()),
        "design.new" => Opened::new(
            Design::new(Family::parse(arg("template")?).map_err(refuse)?).map_err(refuse)?,
        ),
        "design.edit" => read("design")?,
        "design.check" => {
            let task = req.args.get("mission").and_then(Tree::as_str);
            return check::check(root, arg("design")?, &read("design")?, task);
        }
        "design.diff" => return compare(read("baseline")?, read("candidate")?),
        "design.import" => {
            let imported = read("source")?;
            if imported.design.source().is_none() {
                return Err(bad("source", "template", "an MJCF or URDF robot file"));
            }
            imported
        }
        "design.view" => {
            let view = req.args.get("as").and_then(Tree::as_str).unwrap_or("svg");
            if view == "sexpr" {
                return Err(not_linked("as", "BD-057 S-expression view"));
            }
            let file = read("design")?;
            let g = file.geometry()?;
            let body = match view {
                "svg" => svg(&g),
                "json" => file
                    .design
                    .canonical_bytes()
                    .map_err(refuse)?
                    .as_str()
                    .into(),
                _ => return Err(bad("as", view, "svg or json")),
            };
            let mut result = facts(&file, &g)?;
            result.extend([
                ("text".into(), text(body)),
                ("view".into(), text(view)),
                ("canonical".into(), Tree::Bool(view == "json")),
            ]);
            return Ok(Tree::Obj(result));
        }
        _ => return Err(bad("verb", &req.verb, "a design file verb")),
    };
    let mut result = Vec::new();
    if req.verb != "design.import" {
        let pairs = assignments(req)?;
        let edits = pairs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect::<Vec<_>>();
        if req.verb == "design.edit" && edits.is_empty() {
            return Err(bad("set", "empty", "at least one assignment"));
        }
        let (after, diff) = file.design.edited(&edits).map_err(refuse)?;
        if req.verb == "design.edit" {
            result.push((
                "parent_id".to_owned(),
                text(file.design.id().map_err(refuse)?),
            ));
            result.push(("changes".to_owned(), changes(&diff)));
        }
        file.design = after;
    }
    let out = arg("out")?;
    if !out.ends_with(".fbot") {
        return Err(bad("out", out, "a .fbot file"));
    }
    let bytes = file.design.canonical_bytes().map_err(refuse)?;
    result.extend(facts(&file, &file.geometry()?)?);
    result.push((
        "document".to_owned(),
        Tree::parse(bytes.as_bytes()).map_err(unmapped)?,
    ));
    result.push(("out_path".to_owned(), text(out)));
    #[cfg(feature = "referee")]
    let assets = file.external.as_ref().map(|f| &f.assets);
    #[cfg(not(feature = "referee"))]
    let assets = None;
    documents::publish(root, out, bytes.as_bytes(), assets)?;
    Ok(Tree::Obj(result))
}

fn execute(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope> {
    let started = Instant::now();
    cx.checkpoint().map_err(unmapped)?;
    let body = answer(req, Path::new("."))?;
    let digest = hash_blob(body.to_canonical().map_err(unmapped)?.as_bytes());
    // The check computes in floating point, everything else here in exact decimals.
    let checked = req.verb == "design.check";
    let product = ClaimProduct::estimated(
        ClaimKind::DesignComparison,
        InputRef::new(digest, "/result"),
        Scope::default(),
        TierMeet::Static,
        if checked {
            DetClass::D2PerBackend
        } else {
            DetClass::D0Exact
        },
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence =
        EvidenceBlock::from_claim_product(&product, &format!("m:{digest}")).map_err(unmapped)?;
    let mut cost = Cost::ZERO;
    cost.wall_ms = started.elapsed().as_millis() as u64;
    let findings = body.get("findings").and_then(Tree::as_array);
    let finish = if checked && findings.is_some_and(|f| !f.is_empty()) {
        Envelope::completed_with_findings
    } else {
        Envelope::completed
    };
    finish(
        &req.verb,
        JsonBody::from_term(&body).map_err(unmapped)?,
        evidence,
        cost,
    )
    .map_err(unmapped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_that_the_command_line_parted_is_one_value_again() {
        let read = |raw: &str| {
            let set: Vec<Tree> = raw.split(',').map(text).collect();
            pairs(&set).map_err(|fault| match fault {
                HandlerFault::Refused { code, .. } => code,
                HandlerFault::Unmapped(why) => why,
            })
        };
        let pair = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        assert_eq!(
            read("motor_card=front_left:hub-motor,front_right:hub-motor,battery=li-ion-24v"),
            Ok(vec![
                pair("motor_card", "front_left:hub-motor,front_right:hub-motor"),
                pair("battery", "li-ion-24v"),
            ])
        );
        assert_eq!(
            read("sensors=imu,encoder"),
            Ok(vec![pair("sensors", "imu,encoder")])
        );
        // Every other field has one value.
        assert_eq!(read("track=80mm,90mm"), Err("FROB-REF-802".to_owned()));
        assert_eq!(read("hub-motor"), Err("FROB-REF-802".to_owned()));
    }
}
