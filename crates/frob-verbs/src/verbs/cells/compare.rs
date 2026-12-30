//! `frob eval compare --design a --design b --design c`: any number of robots over the same worlds of one mission or of the
//! sill task, one cell for each robot in each world, and a ranking of them.

use super::{
    Asked, Lab, SILL, bad_input, engine,
    eval_compare::{ALPHA, LIPS_MM, STARTS, TASK, profile_tree, unavailable, world_at},
    input::Named,
    mission::WORLD,
    run::{Ran, counts_tree, existing, ready},
    study, unmapped,
};
use crate::{
    dispatch::{HandlerContext, Preflight, ResolvedRequest},
    envelope::{HandlerFault, Tree},
    handlers::sim_run::stack_guard::{num, object, text},
};
use frob_arena::cells::{Answer, Counts, Ranking, Status, cross, rank};
use frob_core::fork::WorldAddr;
use frob_fsim::referee::sill::{self, HORIZON_S};
use std::path::Path;

/// One world of each design is a cell, and the plan may not have more cells than an hour can run.
const MOST_WORLDS: u64 = 4096;

const STATISTIC: &str = "ONS betting e-process on the paired success, the leader against every other design, two-sided at 2 alpha / (k (k - 1))";

/// Where the designs meet, and what success is there.
enum Meet {
    /// Whether the carts start against the sill or before it.
    Sill(&'static str),
    Mission(Named),
}

/// What the request asks for, apart from its cells.
struct Question {
    /// As the request names them.
    names: Vec<String>,
    ids: Vec<String>,
    meet: Meet,
    run_seed: u64,
    worlds: u64,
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
    for name in ["baseline", "candidate", "world"] {
        if req.args.get(name).is_some() {
            let required = "none beside --design, which names every design and runs every world";
            return Err(bad_input(name, "given", required));
        }
    }
    if req.args.get("scene").is_some() {
        return Err(unavailable(
            "scene",
            "given",
            "a mission, which states its world",
        ));
    }
    let mut lab = Lab::new(root);
    let meet = match (string("mission"), string("task")) {
        (Some(path), _) => Meet::Mission(lab.mission(path)?),
        (None, Some(TASK)) => {
            let start = string("start").unwrap_or(STARTS[0]);
            let known = STARTS.into_iter().find(|s| *s == start);
            Meet::Sill(known.ok_or_else(|| bad_input("start", start, &STARTS.join(" or ")))?)
        }
        (None, Some(other)) => return Err(unavailable("task", other, TASK)),
        (None, None) => {
            let required = "a mission, or --task sill-crossing: either says what success is";
            return Err(bad_input("mission", "none", required));
        }
    };
    let run_seed = study::run_seed(req, "run_seed")?;
    let usual = match &meet {
        Meet::Sill(_) => None,
        Meet::Mission(named) => named.study.worlds,
    };
    let worlds = study::whole(req, "worlds").or(usual).unwrap_or(1);
    if !(1..=MOST_WORLDS).contains(&worlds) {
        let required = format!("1 to {MOST_WORLDS}");
        return Err(bad_input("worlds", &worlds.to_string(), &required));
    }
    let names = study::names(req, "design");
    if names.len() < 2 {
        let required = "two designs or more";
        return Err(bad_input("design", &names.join(", "), required));
    }

    let own = |name| string(name).map(str::to_owned);
    let longest_step_s = match &meet {
        Meet::Sill(_) => f64::INFINITY,
        Meet::Mission(_) => lab.longest_step_s(&names)?,
    };
    let mut each = Vec::with_capacity(names.len());
    for name in &names {
        let first = match &meet {
            Meet::Sill(start) => Asked::sill(name, start, run_seed, 0..1),
            Meet::Mission(_) => Asked {
                mission: own("mission"),
                task: own("task"),
                start: own("start"),
                ..Asked::of(name, run_seed, 0..1)
            },
        };
        each.extend(lab.add(&Asked {
            controller: own("controller"),
            contact_profile: own("contact_profile"),
            longest_step_s,
            ..first
        })?);
    }
    let ids: Vec<String> = each.iter().map(|cell| cell.design.clone()).collect();
    for (i, id) in ids.iter().enumerate() {
        if let Some(first) = ids[..i].iter().position(|other| other == id) {
            let observed = format!("{} and {}, which are one design", names[first], names[i]);
            return Err(bad_input("design", &observed, "designs that differ"));
        }
    }
    let world = match &meet {
        Meet::Sill(start) => format!("{SILL}/{start}"),
        Meet::Mission(_) => WORLD.to_owned(),
    };
    let places = (0..worlds).map(|i| (world.clone(), WorldAddr::new(run_seed, i, 0)));
    let cells = cross(&each, &places.collect::<Vec<_>>());

    let question = Question {
        names,
        ids,
        meet,
        run_seed,
        worlds,
    };
    let named = question.named();
    let inputs = (existing(ledger)?, lab, cells);
    ready(req, ledger, inputs, named, move |ran| question.answer(ran))
}

impl Question {
    /// The part of a result's name that its cells do not say.
    fn named(&self) -> Tree {
        let success = match &self.meet {
            Meet::Sill(_) => TASK,
            Meet::Mission(named) => &named.task_id,
        };
        object([
            ("success", text(success)),
            ("statistic", text(STATISTIC)),
            ("alpha", num(ALPHA)),
            ("designs", Tree::Arr(self.ids.iter().map(text).collect())),
        ])
    }

    /// What success is called in the answer.
    const fn success(&self) -> &'static str {
        match self.meet {
            Meet::Sill(_) => "crossed",
            Meet::Mission(_) => "completed",
        }
    }

    /// Whether design `i` made it in each world, and nothing where its cell was not run. A cell that the engine gave up on
    /// is one that the design did not make it in.
    fn made(&self, ran: &Ran, i: usize) -> Vec<Option<bool>> {
        let records = ran.progress.records.iter().skip(i).step_by(self.ids.len());
        let made = records.map(|r| r.as_ref().map(|r| r.status == Status::Completed));
        made.collect()
    }

    fn answer(&self, ran: &Ran) -> Result<Vec<(String, Tree)>, HandlerFault> {
        let made: Vec<_> = (0..self.ids.len()).map(|i| self.made(ran, i)).collect();
        let ranking = rank(&made, ALPHA).ok_or_else(|| unmapped("no ranking of these designs"))?;
        let profile = super::profile(&ran.cells[0].profile)?;
        let (laws, mut members) = match &self.meet {
            Meet::Sill(start) => {
                let own = vec![
                    ("task", text(TASK)),
                    ("start", text(start)),
                    ("horizon_s", num(HORIZON_S)),
                    ("by_lip", self.by_lip(&made, start)),
                ];
                (&sill::LAWS[..], own)
            }
            Meet::Mission(named) => {
                let laws = &ran.lab.mission_of(&ran.cells[0])?.laws;
                (&laws[..], vec![("mission", study::mission(named))])
            }
        };
        members.extend([
            ("tier", text("referee")),
            ("run_seed", text(self.run_seed)),
            ("worlds", num(self.worlds)),
            (
                "contact_profile",
                profile_tree(profile, super::step(&ran.cells[0])?.0, laws),
            ),
            ("designs", self.designs(ran)?),
            ("ranking", self.ranking(&ranking)),
            ("rows", self.rows(ran)),
        ]);
        let members = members.into_iter();
        Ok(members.map(|(k, v)| (k.to_owned(), v)).collect())
    }

    fn designs(&self, ran: &Ran) -> Result<Tree, HandlerFault> {
        let k = self.ids.len();
        let rows = (0..k).map(|i| {
            let records = || ran.progress.records.iter().skip(i).step_by(k);
            let counts: Counts = records().map(Option::as_ref).collect();
            let share = format!("{}_share", self.success());
            let mut row = vec![
                ("design".to_owned(), text(&self.names[i])),
                ("design_id".to_owned(), text(&self.ids[i])),
                ("counts".to_owned(), counts_tree(&counts)),
                (share, counts.success().map_or(Tree::Null, num)),
            ];
            match &self.meet {
                Meet::Sill(_) => {
                    let cart = ran.lab.cart_of(&ran.cells[i])?;
                    row.push(("front_radius_m".to_owned(), num(cart.front_radius_m)));
                    row.push(("mass_kg".to_owned(), num(cart.mass_kg)));
                }
                Meet::Mission(_) => {
                    let all = study::requirements(records().flatten());
                    row.push(("requirements".to_owned(), all));
                }
            }
            Ok(Tree::Obj(row))
        });
        Ok(Tree::Arr(rows.collect::<Result<_, HandlerFault>>()?))
    }

    fn ranking(&self, ranking: &Ranking) -> Tree {
        let duels = ranking.duels.iter().map(|duel| {
            object([
                ("other", text(&self.names[duel.other])),
                ("leader_only", num(duel.leader_only)),
                ("other_only", num(duel.other_only)),
                ("e_leader", num(duel.e_leader)),
                ("e_other", num(duel.e_other)),
                (
                    "answer",
                    text(match duel.answer {
                        Answer::LeaderBetter => "leader",
                        Answer::OtherBetter => "other",
                        Answer::Inconclusive => "inconclusive",
                    }),
                ),
            ])
        });
        let order = ranking.order.iter().map(|&i| {
            object([
                ("design", text(&self.names[i])),
                (self.success(), num(ranking.successes[i])),
            ])
        });
        object([
            ("order", Tree::Arr(order.collect())),
            ("worlds_used", num(ranking.worlds)),
            ("leader", text(&self.names[ranking.leader()])),
            (
                "leader_better_than_all",
                Tree::Bool(ranking.leader_better_than_all()),
            ),
            ("duels", Tree::Arr(duels.collect())),
            ("alpha", num(ALPHA)),
            ("level_of_a_duel", num(ranking.level)),
            ("threshold", num(ranking.threshold)),
            ("statistic", text(STATISTIC)),
        ])
    }

    /// Where each design crosses: for every height of the sill, the worlds that the ranking counts, and how many of them
    /// each design crossed.
    fn by_lip(&self, crossed: &[Vec<Option<bool>>], start: &str) -> Tree {
        let mut lips: Vec<_> = LIPS_MM
            .iter()
            .map(|&lip| (lip, 0u64, vec![0u64; crossed.len()]))
            .collect();
        for world in 0..self.worlds {
            let (_, height) = world_at(self.run_seed, world, start);
            let here = crossed
                .iter()
                .map(|worlds| worlds.get(world as usize).copied().flatten());
            let Some(here) = here.collect::<Option<Vec<bool>>>() else {
                break;
            };
            if let Some((_, worlds, counts)) = lips.iter_mut().find(|(lip, ..)| *lip == height) {
                *worlds += 1;
                for (count, crossed) in counts.iter_mut().zip(here) {
                    *count += u64::from(crossed);
                }
            }
        }
        let rows = lips.into_iter().map(|(lip, worlds, counts)| {
            object([
                ("lip_mm", num(lip)),
                ("worlds", num(worlds)),
                ("crossed", Tree::Arr(counts.into_iter().map(num).collect())),
            ])
        });
        Tree::Arr(rows.collect())
    }

    /// One row for each world with what was drawn for it, and a cell for each design in the order of the request.
    fn rows(&self, ran: &Ran) -> Tree {
        let k = self.ids.len();
        let rows = (0..self.worlds).map(|world| {
            let from = world as usize * k;
            let mut row = vec![("world".to_owned(), num(world))];
            match &self.meet {
                Meet::Sill(start) => {
                    let (drawn, lip) = world_at(self.run_seed, world, start);
                    let drawn = [
                        ("lip_mm", num(lip)),
                        ("mu", num(drawn.mu)),
                        ("payload_kg", num(drawn.payload_kg)),
                        ("payload_x_m", num(drawn.payload_x_m)),
                    ];
                    row.extend(drawn.map(|(k, v)| (k.to_owned(), v)));
                }
                Meet::Mission(_) => {
                    row.push(("drawn".to_owned(), ran.lab.drawn(&ran.cells[from])));
                }
            }
            let cells = (from..from + k).map(|i| {
                let record = ran.progress.records[i].as_ref();
                let status = record.map_or("not-run", |r| r.status.name());
                let mut cell = vec![
                    ("cell".to_owned(), text(ran.progress.ids[i])),
                    ("status".to_owned(), text(status)),
                ];
                let decided = record.and_then(study::decided);
                cell.extend(decided.map(|m| ("decided".to_owned(), study::margin(m))));
                Tree::Obj(cell)
            });
            row.push(("cells".to_owned(), Tree::Arr(cells.collect())));
            Tree::Obj(row)
        });
        Tree::Arr(rows.collect())
    }
}
