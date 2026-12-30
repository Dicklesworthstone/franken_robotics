//! `--mission` of `frob sim run` and `frob eval run`: one robot or several in the worlds of a mission, and what every answer
//! about a mission says.

use super::{
    Asked, Lab, bad_input, engine,
    eval_compare::profile_tree,
    input::{MOST_CELLS, Named},
    mission::WORLD,
    run::{Ran, counts_tree, existing, ready, rows},
};
use crate::{
    dispatch::{HandlerContext, Preflight, ResolvedRequest},
    envelope::{HandlerFault, Tree},
    handlers::sim_run::stack_guard::{num, object, text},
};
use frob_arena::cells::{Counts, Margin, Record, cross};
use frob_core::fork::WorldAddr;
use std::path::Path;

/// A whole number of the request. The schema has checked its sign.
pub(super) fn whole(req: &ResolvedRequest, name: &str) -> Option<u64> {
    let value = req.args.get(name)?.as_int53()?;
    u64::try_from(value).ok()
}

pub(super) fn run_seed(req: &ResolvedRequest, name: &str) -> Result<u64, HandlerFault> {
    let seed = req.args.get(name).and_then(Tree::as_str).unwrap_or("0");
    seed.parse()
        .map_err(|_| bad_input(name, seed, "a decimal u64 string"))
}

/// One name, or a list of them.
pub(super) fn names(req: &ResolvedRequest, name: &str) -> Vec<String> {
    let given = req.args.get(name);
    let all = given.map(|given| given.as_array().unwrap_or(std::slice::from_ref(given)));
    let all = all.unwrap_or_default().iter();
    all.filter_map(|name| Some(name.as_str()?.to_owned()))
        .collect()
}

pub(in crate::handlers) fn prepare(
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    prepare_at(req, ctx.meter().path(), Path::new("."))
}

pub(super) fn prepare_at(
    req: &ResolvedRequest,
    ledger: &Path,
    root: &Path,
) -> Result<Preflight, HandlerFault> {
    engine()?;
    let string = |name| req.args.get(name).and_then(Tree::as_str);
    let own = |name| string(name).map(str::to_owned);
    let sim = req.verb == "sim.run";
    let alone = sim && string("tier") != Some("batch-cpu");
    let run_seed = run_seed(req, if sim { "seed" } else { "run_seed" })?;
    let robots = if req.args.get("designs").is_some() {
        "designs"
    } else {
        "design"
    };

    let mut lab = Lab::new(root);
    let named = lab.mission(string("mission").unwrap_or_default())?;
    let names = names(req, robots);
    let given = whole(req, "worlds_per_design").or(whole(req, "worlds"));
    let usual = named.study.worlds.filter(|_| !alone);
    let count = given.or(usual).unwrap_or(1);
    let most = if alone {
        1
    } else {
        MOST_CELLS / names.len().max(1) as u64
    };
    let worlds = match whole(req, "world_addr") {
        Some(world) => world..world.saturating_add(1),
        None if count > most => {
            let argument = if robots == "designs" {
                "worlds_per_design"
            } else {
                "worlds"
            };
            let required = if alone {
                "1 on this tier; --tier batch-cpu and frob eval run take more".to_owned()
            } else {
                format!("at most {most}, which makes {MOST_CELLS} cells")
            };
            return Err(bad_input(argument, &count.to_string(), &required));
        }
        None => 0..count,
    };
    let longest_step_s = lab.longest_step_s(&names)?;
    let mut each = Vec::with_capacity(names.len());
    for name in &names {
        let asked = Asked {
            // The mission states these itself, and says so to a request that states them again.
            scene: own("scene"),
            task: own("task"),
            seconds: own("seconds"),
            controller: own("controller"),
            hold: own("hold"),
            mission: own("mission"),
            contact_profile: own("contact_profile"),
            longest_step_s,
            ..Asked::of(name, run_seed, 0..1)
        };
        each.extend(lab.add(&asked)?);
    }
    let places = worlds.map(|i| (WORLD.to_owned(), WorldAddr::new(run_seed, i, 0)));
    let cells = cross(&each, &places.collect::<Vec<_>>());

    let ids = each.iter().map(|cell| text(&cell.design));
    let question = object([
        ("mission", text(&named.task_id)),
        ("designs", Tree::Arr(ids.collect())),
    ]);
    let inputs = (existing(ledger)?, lab, cells);
    ready(req, ledger, inputs, question, move |ran| {
        let first = &ran.cells[0];
        let laws = &ran.lab.mission_of(first)?.laws;
        let members = [
            ("mission", mission(&named)),
            ("run_seed", text(run_seed)),
            (
                "contact_profile",
                profile_tree(super::profile(&first.profile)?, super::step(first)?.0, laws),
            ),
            ("designs", designs(ran, &names)),
            ("rows", rows(ran, alone)),
        ];
        Ok(members.map(|(k, v)| (k.to_owned(), v)).into())
    })
}

/// What an answer says about its mission. The run id is the one in the addresses of the cells: missions that differ only
/// in their name or in their study have the same.
pub(super) fn mission(named: &Named) -> Tree {
    let mut members = vec![
        ("name".to_owned(), text(&named.name)),
        ("task_id".to_owned(), text(&named.task_id)),
        ("run_id".to_owned(), text(&named.run_id)),
    ];
    let study = [
        ("target_rate", named.study.target_rate),
        ("error_level", named.study.error_level),
    ];
    for (name, value) in study {
        members.extend(value.map(|v| (name.to_owned(), num(v))));
    }
    Tree::Obj(members)
}

/// Cell `i` holds design `i % names.len()`.
fn designs(ran: &Ran, names: &[String]) -> Tree {
    let rows = names.iter().enumerate().map(|(i, name)| {
        let records = || ran.progress.records.iter().skip(i).step_by(names.len());
        let counts: Counts = records().map(Option::as_ref).collect();
        object([
            ("design", text(name)),
            ("design_id", text(&ran.cells[i].design)),
            ("counts", counts_tree(&counts)),
            ("completed_share", counts.success().map_or(Tree::Null, num)),
            ("requirements", requirements(records().flatten())),
        ])
    });
    Tree::Arr(rows.collect())
}

/// How each requirement came out over these runs, and its least margin among them.
pub(super) fn requirements<'a>(records: impl Iterator<Item = &'a Record>) -> Tree {
    const TRUTHS: [&str; 3] = ["satisfied", "violated", "unknown"];
    // In the order of the mission, which every record keeps.
    let mut rows: Vec<(&str, [u64; 3], Option<f64>)> = Vec::new();
    for margin in records.flat_map(|record| &record.margins) {
        let name = margin.requirement.as_str();
        let at = rows.iter().position(|row| row.0 == name);
        let at = at.unwrap_or_else(|| {
            rows.push((name, [0; 3], None));
            rows.len() - 1
        });
        let (_, counts, least) = &mut rows[at];
        for (count, truth) in counts.iter_mut().zip(TRUTHS) {
            *count += u64::from(truth == margin.truth);
        }
        *least = (*least).into_iter().chain(margin.margin).reduce(f64::min);
    }
    let rows = rows.into_iter().map(|(name, counts, least)| {
        let mut row = vec![("requirement".to_owned(), text(name))];
        let counts = TRUTHS.into_iter().zip(counts);
        row.extend(counts.map(|(truth, n)| (truth.to_owned(), num(n))));
        row.push(("least_margin".to_owned(), least.map_or(Tree::Null, num)));
        Tree::Obj(row)
    });
    Tree::Arr(rows.collect())
}

/// The requirement with the least margin: the one that failed, or that came nearest to it.
pub(super) fn decided(record: &Record) -> Option<&Margin> {
    let known = record.margins.iter().filter(|m| m.margin.is_some());
    known.min_by(|a, b| f64::total_cmp(&a.margin.unwrap_or(0.), &b.margin.unwrap_or(0.)))
}

pub(super) fn margin(m: &Margin) -> Tree {
    let mut row = vec![
        ("requirement".to_owned(), text(&m.requirement)),
        ("truth".to_owned(), text(&m.truth)),
        ("basis".to_owned(), text(&m.basis)),
    ];
    row.extend(m.margin.map(|v| ("margin".to_owned(), num(v))));
    if let Some((step, distance)) = m.decided {
        row.push(("step".to_owned(), num(step)));
        row.push(("distance".to_owned(), num(distance)));
        row.push(("unit".to_owned(), text(&m.unit)));
    }
    Tree::Obj(row)
}
