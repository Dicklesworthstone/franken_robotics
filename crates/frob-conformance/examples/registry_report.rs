#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Registry report CLI example for `frob-conformance` (`N28cp2-01`, `N19c-27`, ADR-GAUNT-01, BD-025).
//!
//! Subcommands:
//!   obligations [--chapter <28|ATEL|...>] [--registry <path>] [--repo-root <dir>]
//!               [--verify-bounds] [--json]
//!   invariants  [--section habitat] [--registry <path>] [--repo-root <dir>]
//!               [--milestone-exit <M0..M8>] [--json]
//!   controls    [--chapter <n|all>] [--repo-root <dir>] [--json]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

use frob_conformance::alloc::{AllocationLedger, RegistryKind};
use frob_conformance::control_runner::history::{ControlHistoryEntry, load_history};
use frob_conformance::counterexamples::{PLAN_TIME_CX_CHAPTERS, cx_number, is_cx_obligation};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::invariants::{
    INVARIANTS_PATH, InvariantsRegistry, audit_habitat, discover_workspace_test_symbols,
    parse_milestone_num,
};
use frob_conformance::obligations::{
    OBLIGATIONS_PATH, ObligationRegistry, ObligationsReport, bounds,
};
use frob_core::canon::{self, Canonical};
use frob_core::testkit::registry::{
    Control, ControlKind, ControlState, Controls, Counterexample, Counterexamples,
};

struct ErrorReport<'a> {
    errors: &'a [String],
}

impl Canonical for ErrorReport<'_> {
    fn write(&self, w: frob_core::canon::Value<'_>) -> Result<(), frob_core::canon::CanonError> {
        w.object(|o| {
            o.array("errors", |a| {
                for msg in self.errors {
                    a.push_str(msg);
                }
                Ok(())
            })?;
            o.bool("ok", false)?;
            Ok(())
        })
    }
}

fn emit_errors(as_json: bool, errors: &[String]) -> ! {
    if as_json {
        let out = canon::to_canonical(&ErrorReport { errors })
            .map(|b| b.as_str().to_owned())
            .unwrap_or_else(|_| "{\"ok\":false}".to_owned());
        println!("{out}");
    } else {
        for err in errors {
            eprintln!("registry_report: {err}");
        }
    }
    process::exit(3);
}

fn default_repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

fn run_obligations(args: &[String]) {
    let mut chapter: Option<String> = None;
    let mut registry_path: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut verify_bounds = false;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--chapter" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report obligations: --chapter requires a value");
                    process::exit(2);
                }
                chapter = Some(args[i].clone());
            }
            "--registry" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report obligations: --registry requires a path");
                    process::exit(2);
                }
                registry_path = Some(PathBuf::from(&args[i]));
            }
            "--repo-root" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report obligations: --repo-root requires a directory");
                    process::exit(2);
                }
                repo_root = Some(PathBuf::from(&args[i]));
            }
            "--verify-bounds" => verify_bounds = true,
            "--json" => as_json = true,
            other => {
                eprintln!("registry_report obligations: unknown argument `{other}`");
                process::exit(2);
            }
        }
        i += 1;
    }

    let root = repo_root.unwrap_or_else(default_repo_root);

    let reg = match registry_path {
        Some(ref p) => ObligationRegistry::from_path(p, Some(&root)),
        None => {
            let candidate = root.join(OBLIGATIONS_PATH);
            ObligationRegistry::from_path(&candidate, Some(&root))
        }
    };
    let reg = match reg {
        Ok(r) => r,
        Err(err) => emit_errors(as_json, &[err.to_string()]),
    };

    if verify_bounds && let Err(errs) = bounds::verify_atelier_inventory_and_bounds(&reg) {
        emit_errors(as_json, &errs);
    }

    let report = ObligationsReport::from_registry(&reg, chapter.as_deref());
    if as_json {
        match report.to_canonical_json() {
            Ok(json) => println!("{json}"),
            Err(err) => emit_errors(true, &[format!("canonical JSON error: {err}")]),
        }
    } else {
        println!(
            "obligations (schema={}, chapter={}, rows={}):",
            report.schema,
            report.chapter.unwrap_or("all"),
            report.rows.len()
        );
        for row in &report.rows {
            let due_s = row.due.milestones().join(",");
            println!(
                "  {} | status={} | due={} | gate={}",
                row.id,
                row.status,
                due_s,
                if row.gate.is_empty() {
                    "-"
                } else {
                    row.gate.as_str()
                }
            );
        }
    }
}

fn run_invariants(args: &[String]) {
    let mut section = "habitat".to_owned();
    let mut registry_path: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut milestone_exit: Option<u8> = None;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--section" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report invariants: --section requires a value");
                    process::exit(2);
                }
                section = args[i].clone();
            }
            "--registry" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report invariants: --registry requires a path");
                    process::exit(2);
                }
                registry_path = Some(PathBuf::from(&args[i]));
            }
            "--repo-root" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report invariants: --repo-root requires a directory");
                    process::exit(2);
                }
                repo_root = Some(PathBuf::from(&args[i]));
            }
            "--milestone-exit" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report invariants: --milestone-exit requires M0..M8");
                    process::exit(2);
                }
                let Some(m) = parse_milestone_num(&args[i]) else {
                    eprintln!(
                        "registry_report invariants: invalid --milestone-exit `{}` (expected M0..M8)",
                        args[i]
                    );
                    process::exit(2);
                };
                milestone_exit = Some(m);
            }
            "--json" => as_json = true,
            other => {
                eprintln!("registry_report invariants: unknown argument `{other}`");
                process::exit(2);
            }
        }
        i += 1;
    }

    if section != "habitat" {
        eprintln!("registry_report invariants: unsupported section `{section}` (expected habitat)");
        process::exit(2);
    }

    let root = repo_root.unwrap_or_else(default_repo_root);
    let path = registry_path.unwrap_or_else(|| root.join(INVARIANTS_PATH));
    let raw_bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(err) => emit_errors(
            as_json,
            &[format!("cannot read `{}`: {err}", path.display())],
        ),
    };
    let digest = frob_core::id::hash_blob(&raw_bytes).to_hex();
    let reg = match InvariantsRegistry::from_bytes(&raw_bytes) {
        Ok(r) => r,
        Err(err) => emit_errors(as_json, &[err.to_string()]),
    };
    let ws_tests = discover_workspace_test_symbols(&root);
    let path_str = path.to_string_lossy().into_owned();
    let report = audit_habitat(&reg, &path_str, &digest, &ws_tests, &root, milestone_exit);

    if as_json {
        match report.to_canonical_json() {
            Ok(json) => println!("{json}"),
            Err(err) => emit_errors(true, &[format!("canonical JSON error: {err}")]),
        }
    } else {
        println!(
            "invariants (section=habitat, total={}, bound={}, pending={}, downgraded={}, failed={}):",
            report.rows.len(),
            report.bound_count,
            report.pending_count,
            report.downgraded_count,
            report.failed_count
        );
        for row in &report.rows {
            println!(
                "  {} | status={} | class={} | passed={} | downgrade={}",
                row.id,
                row.status,
                row.class,
                row.passed,
                row.downgrade.as_deref().unwrap_or("none")
            );
        }
    }

    if !report.ok {
        process::exit(3);
    }
}

const fn control_kind_str(kind: ControlKind) -> &'static str {
    match kind {
        ControlKind::Mutation => "mutation",
        ControlKind::PlantedInput => "planted-input",
        ControlKind::PlantedDesign => "planted-design",
        ControlKind::PlantedWorld => "planted-world",
        ControlKind::Aa => "a-a",
    }
}

struct ControlItemReport {
    all_gates_valid: bool,
    caught: bool,
    date: String,
    gates: Vec<String>,
    id: String,
    kind: String,
    planting_bead: String,
    session: String,
    state: String,
}

struct EntryControlsReport {
    controls: Vec<ControlItemReport>,
    defined_in: String,
    id: String,
    slug: String,
}

struct ControlsReport {
    chapter: String,
    entries: Vec<EntryControlsReport>,
    ok: bool,
    schema: String,
    total_caught: usize,
    total_controls: usize,
    total_entries: usize,
    total_obligations: usize,
    total_pending: usize,
    total_stale: usize,
    unknown_gates: Vec<String>,
}

impl Canonical for ControlsReport {
    fn write(&self, w: frob_core::canon::Value<'_>) -> Result<(), frob_core::canon::CanonError> {
        w.object(|o| {
            o.str("chapter", &self.chapter)?;
            o.object("counts", |co| {
                co.int53("caught", self.total_caught as i64)?;
                co.int53("controls", self.total_controls as i64)?;
                co.int53("entries", self.total_entries as i64)?;
                co.int53("obligations", self.total_obligations as i64)?;
                co.int53("pending", self.total_pending as i64)?;
                co.int53("stale", self.total_stale as i64)?;
                Ok(())
            })?;
            o.array("entries", |arr| {
                for entry in &self.entries {
                    arr.push_object(|eo| {
                        eo.array("controls", |carr| {
                            for c in &entry.controls {
                                carr.push_object(|co| {
                                    co.bool("all_gates_valid", c.all_gates_valid)?;
                                    co.array("gates", |ga| {
                                        for g in &c.gates {
                                            ga.push_str(g);
                                        }
                                        Ok(())
                                    })?;
                                    co.str("id", &c.id)?;
                                    co.str("kind", &c.kind)?;
                                    co.object("last_seen", |lo| {
                                        lo.bool("caught", c.caught)?;
                                        lo.str("date", &c.date)?;
                                        lo.str("session", &c.session)?;
                                        Ok(())
                                    })?;
                                    co.str("planting_bead", &c.planting_bead)?;
                                    co.str("state", &c.state)?;
                                    Ok(())
                                })?;
                            }
                            Ok(())
                        })?;
                        eo.str("defined_in", &entry.defined_in)?;
                        eo.str("id", &entry.id)?;
                        eo.str("slug", &entry.slug)?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.bool("ok", self.ok)?;
            o.str("schema", &self.schema)?;
            o.array("unknown_gates", |ug| {
                for g in &self.unknown_gates {
                    ug.push_str(g);
                }
                Ok(())
            })?;
            Ok(())
        })
    }
}

fn planting_bead_from_plant_id(plant_id: &str) -> String {
    plant_id
        .split_once(':')
        .map_or_else(String::new, |(bead, _)| bead.trim().to_owned())
}

fn cx_matches_chapter(
    chapter_num: u32,
    cx: &Counterexample,
    late_cx_owners: &BTreeMap<u64, String>,
) -> bool {
    let target_bead = format!("N{chapter_num:02}-CX");
    if let Some(n) = cx_number(&cx.id) {
        if let Some(ch) = PLAN_TIME_CX_CHAPTERS
            .iter()
            .find(|c| n >= c.start && n <= c.end)
        {
            return ch.bead == target_bead;
        }
        if let Some(owner) = late_cx_owners.get(&n) {
            return owner == &target_bead;
        }
    }
    let sec_dot = format!("§{chapter_num}.");
    let sec_exact = format!("§{chapter_num}");
    cx.defined_in.starts_with(&sec_dot) || cx.defined_in == sec_exact
}

fn build_control_item(
    ctrl: &Control,
    planting_bead: String,
    gates_reg: &GateRegistry,
    latest_hist: &BTreeMap<&str, &ControlHistoryEntry>,
    unknown_gates: &mut BTreeSet<String>,
) -> ControlItemReport {
    let mut all_valid = !ctrl.gate.is_empty();
    for g in &ctrl.gate {
        if !gates_reg.is_control_target(g) {
            all_valid = false;
            unknown_gates.insert(g.clone());
        }
    }
    let (mut caught, mut session, mut date) = match &ctrl.last_seen {
        Some(ls) => (ls.caught, ls.session.clone(), ls.date.clone()),
        None => (false, String::new(), String::new()),
    };
    let hist = latest_hist.get(ctrl.id.as_str()).copied();
    if !caught
        && let Some(h) = hist
        && h.outcome == "caught"
    {
        caught = true;
        session = h.session.clone();
        date = h.date.clone();
    }
    let state = if caught {
        "caught".to_owned()
    } else if ctrl.state == ControlState::Obligation {
        "obligation".to_owned()
    } else if hist.is_some_and(|h| h.outcome == "stale") {
        "stale".to_owned()
    } else {
        "pending".to_owned()
    };
    ControlItemReport {
        all_gates_valid: all_valid,
        caught,
        date,
        gates: ctrl.gate.clone(),
        id: ctrl.id.clone(),
        kind: control_kind_str(ctrl.kind).to_owned(),
        planting_bead,
        session,
        state,
    }
}

fn run_controls(args: &[String]) {
    let mut chapter: Option<String> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--chapter" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report controls: --chapter requires a value");
                    process::exit(2);
                }
                chapter = Some(args[i].clone());
            }
            "--repo-root" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report controls: --repo-root requires a directory");
                    process::exit(2);
                }
                repo_root = Some(PathBuf::from(&args[i]));
            }
            "--json" => as_json = true,
            other => {
                eprintln!("registry_report controls: unknown argument `{other}`");
                process::exit(2);
            }
        }
        i += 1;
    }

    let chapter_num: Option<u32> = match chapter.as_deref() {
        None | Some("all") => None,
        Some(raw) => match raw.trim().parse::<u32>() {
            Ok(n) => Some(n),
            Err(_) => {
                eprintln!(
                    "registry_report controls: invalid --chapter `{raw}` (expected integer or `all`)"
                );
                process::exit(2);
            }
        },
    };

    let root = repo_root.unwrap_or_else(default_repo_root);
    let (cxs, _) = match Counterexamples::load(&root) {
        Ok(v) => v,
        Err(err) => emit_errors(as_json, &[err.to_string()]),
    };
    let (controls, _) = match Controls::load(&root) {
        Ok(v) => v,
        Err(err) => emit_errors(as_json, &[err.to_string()]),
    };
    let gates_reg = match GateRegistry::load(&root) {
        Ok(v) => v,
        Err(err) => emit_errors(as_json, &[err.to_string()]),
    };
    let history = load_history(&root).unwrap_or_default();
    let mut latest_hist: BTreeMap<&str, &ControlHistoryEntry> = BTreeMap::new();
    for h in &history {
        latest_hist.insert(h.id.as_str(), h);
    }

    let mut late_cx_owners: BTreeMap<u64, String> = BTreeMap::new();
    if let Ok(Some(ledger)) = AllocationLedger::load_optional(&root) {
        for blk in &ledger.blocks {
            if blk.registry == RegistryKind::Cx
                && let (Some(first), Some(last)) = (blk.first, blk.last)
            {
                for n in first..=last {
                    late_cx_owners.insert(n, blk.owner.clone());
                }
            }
        }
    }

    let mut unknown_gates: BTreeSet<String> = BTreeSet::new();
    let mut entries: Vec<EntryControlsReport> = Vec::new();

    for cx in cxs.all() {
        if let Some(ch) = chapter_num
            && !cx_matches_chapter(ch, cx, &late_cx_owners)
        {
            continue;
        }
        let matching: Vec<&Control> = controls
            .all()
            .iter()
            .filter(|c| c.seed == cx.id || cx.slug.as_deref() == Some(c.seed.as_str()))
            .collect();

        let mut item_controls = Vec::new();
        if !matching.is_empty() {
            for (idx, ctrl) in matching.iter().enumerate() {
                let pbead = cx
                    .plant
                    .get(idx)
                    .or_else(|| cx.plant.first())
                    .map(|p| planting_bead_from_plant_id(&p.id))
                    .unwrap_or_default();
                item_controls.push(build_control_item(
                    ctrl,
                    pbead,
                    &gates_reg,
                    &latest_hist,
                    &mut unknown_gates,
                ));
            }
        } else {
            let is_obl = is_cx_obligation(cx);
            for plant in &cx.plant {
                let pbead = planting_bead_from_plant_id(&plant.id);
                let mut pgates: Vec<String> = plant.gates.clone().unwrap_or_else(|| {
                    cx.rule_ids
                        .iter()
                        .filter(|r| {
                            r.starts_with("GATE-")
                                || r.starts_with("INT-")
                                || r.starts_with("KILL-")
                        })
                        .cloned()
                        .collect()
                });
                pgates.sort();
                pgates.dedup();
                let mut all_valid = !pgates.is_empty();
                for g in &pgates {
                    if !gates_reg.is_control_target(g) {
                        all_valid = false;
                        unknown_gates.insert(g.clone());
                    }
                }
                item_controls.push(ControlItemReport {
                    all_gates_valid: all_valid,
                    caught: false,
                    date: String::new(),
                    gates: pgates,
                    id: "unseeded".to_owned(),
                    kind: control_kind_str(plant.kind.unwrap_or(cx.control_kind)).to_owned(),
                    planting_bead: pbead,
                    session: String::new(),
                    state: if is_obl {
                        "obligation".to_owned()
                    } else {
                        "pending".to_owned()
                    },
                });
            }
        }

        entries.push(EntryControlsReport {
            controls: item_controls,
            defined_in: cx.defined_in.clone(),
            id: cx.id.clone(),
            slug: cx.slug.clone().unwrap_or_default(),
        });
    }

    if chapter_num.is_none() || chapter_num == Some(37) {
        let mut by_safe_seed: BTreeMap<String, Vec<&Control>> = BTreeMap::new();
        for ctrl in controls.all() {
            if ctrl.seed.starts_with("SAFE-X") {
                by_safe_seed
                    .entry(ctrl.seed.clone())
                    .or_default()
                    .push(ctrl);
            }
        }
        for (seed, ctrls) in by_safe_seed {
            let item_controls = ctrls
                .into_iter()
                .map(|c| {
                    build_control_item(
                        c,
                        String::new(),
                        &gates_reg,
                        &latest_hist,
                        &mut unknown_gates,
                    )
                })
                .collect();
            entries.push(EntryControlsReport {
                controls: item_controls,
                defined_in: "§37".to_owned(),
                id: seed,
                slug: String::new(),
            });
        }
    }

    let mut total_controls = 0usize;
    let mut total_caught = 0usize;
    let mut total_pending = 0usize;
    let mut total_stale = 0usize;
    let mut total_obligations = 0usize;
    for e in &entries {
        for c in &e.controls {
            total_controls += 1;
            match c.state.as_str() {
                "caught" => total_caught += 1,
                "stale" => total_stale += 1,
                "obligation" => total_obligations += 1,
                _ => total_pending += 1,
            }
        }
    }

    let unknown_vec: Vec<String> = unknown_gates.into_iter().collect();
    let ok = unknown_vec.is_empty();
    let report = ControlsReport {
        chapter: chapter_num.map_or_else(|| "all".to_owned(), |n| n.to_string()),
        total_entries: entries.len(),
        entries,
        ok,
        schema: "frob.gauntlet.controls-report/1".to_owned(),
        total_caught,
        total_controls,
        total_obligations,
        total_pending,
        total_stale,
        unknown_gates: unknown_vec,
    };

    if as_json {
        match canon::to_canonical(&report) {
            Ok(bytes) => println!("{}", bytes.as_str()),
            Err(err) => emit_errors(true, &[format!("canonical JSON error: {err}")]),
        }
    } else {
        println!(
            "controls (chapter={}, entries={}, controls={}, caught={}, pending={}, stale={}, obligations={}):",
            report.chapter,
            report.total_entries,
            report.total_controls,
            report.total_caught,
            report.total_pending,
            report.total_stale,
            report.total_obligations
        );
        for e in &report.entries {
            for c in &e.controls {
                println!(
                    "  {} | ctrl={} | state={} | bead={} | gates={}",
                    e.id,
                    c.id,
                    c.state,
                    if c.planting_bead.is_empty() {
                        "-"
                    } else {
                        c.planting_bead.as_str()
                    },
                    c.gates.join(",")
                );
            }
        }
    }

    if !report.ok {
        process::exit(3);
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!("usage: registry_report <obligations|invariants|controls> [options]");
        process::exit(2);
    };
    match sub {
        "obligations" => run_obligations(&args[1..]),
        "invariants" => run_invariants(&args[1..]),
        "controls" => run_controls(&args[1..]),
        other => {
            eprintln!(
                "registry_report: unknown subcommand `{other}` (expected `obligations`, `invariants`, or `controls`)"
            );
            process::exit(2);
        }
    }
}
