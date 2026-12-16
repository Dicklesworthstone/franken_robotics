//! N09-CX catalogue checks. Only the integrity of the catalogue is measured here.
use std::fmt::Write as _;
use std::fs;

use frob_conformance::counterexamples::{CxValidationOptions, extract_pilot_ids, validate};
use frob_conformance::tiers::{
    Budget, Entry, FilterExtension, FilterResolution, Measured, Milestone, Outcome, Site,
    TableError, TierTable,
};
use frob_core::testkit::registry::{ControlKind, Counterexample, Counterexamples, PlanCase};

pub const IDS: [&str; 3] = ["CX-016", "CX-017", "CX-018"];
pub const TABLE: &str = "docs/gauntlet/cx_doctrine.md";

pub fn render(rows: &[Counterexample]) -> String {
    let mut text = String::from(
        "# Doctrine counterexamples\n\n| CX | The tempting shortcut | The smallest case that breaks it | The rule it protects |\n|---|---|---|---|\n",
    );
    for id in IDS {
        if let Some(row) = rows.iter().find(|row| row.id == id) {
            writeln!(
                text,
                "| {id} | {} | {} | {} |",
                row.shortcut, row.case, row.rule
            )
            .unwrap();
        }
    }
    text
}

pub fn check(rows: &Counterexamples, opts: &CxValidationOptions<'_>) -> Result<usize, String> {
    let root = opts.root;
    let report = validate(rows, opts).map_err(|errors| format!("{errors:?}"))?;
    let chapter = report
        .chapters
        .iter()
        .find(|ch| ch.bead == "N09-CX")
        .ok_or("missing Doctrine chapter")?;
    if chapter.present != IDS.len()
        || rows
            .all()
            .iter()
            .any(|r| r.defined_in.starts_with("§9 ") && !IDS.contains(&r.id.as_str()))
    {
        return Err("§9 requires exactly CX-016 through CX-018".into());
    }
    let graph = fs::read_to_string(
        root.join("planning/fable/beads/integration/load_state/main/idmap.json"),
    )
    .map_err(|e| e.to_string())?;
    for (id, bead, kind, rules, pilots) in [
        (
            "CX-016",
            "N10a-02",
            ControlKind::PlantedInput,
            &["D-17", "GATE-GAUNT-09"][..],
            &["PILOT-PT-01"][..],
        ),
        (
            "CX-017",
            "N10a-07",
            ControlKind::Mutation,
            &["D-18", "BET-08", "GATE-SPARK-08"][..],
            &["PILOT-PT-15"][..],
        ),
        (
            "CX-018",
            "N10a-06",
            ControlKind::PlantedInput,
            &["D-19"][..],
            &["PILOT-PT-07", "PILOT-PT-17"][..],
        ),
    ] {
        let row = rows.get(id).ok_or_else(|| format!("missing {id}"))?;
        if row.id != id
            || !row.numeric
            || row.plan_case != PlanCase::Numbers
            || !row.case_supplied_by.is_empty()
            || !row.same_as.is_empty()
            || !row.defined_in.starts_with(&format!("§9 {}", rules[0]))
            || row.control_kind != kind
            || !row.label.starts_with("FACT ")
            || row.rerun.is_none()
            || extract_pilot_ids(&row.label) != pilots
        {
            return Err(format!(
                "{id} inconsistent type, doctrine rule or pilot list"
            ));
        }
        if row.rule_ids != rules {
            return Err(format!("{id} rule_ids must name {rules:?}"));
        }
        let [plant] = row.plant.as_slice() else {
            return Err(format!("{id} requires one plant"));
        };
        let prefix = format!("\"{bead}\":");
        if !plant.id.starts_with(&format!("{bead}:"))
            || !graph.lines().any(|line| line.trim().starts_with(&prefix))
        {
            return Err(format!("{id} plant does not resolve to {bead}"));
        }
    }
    let table = fs::read_to_string(root.join(TABLE)).map_err(|e| e.to_string())?;
    if table != render(rows.all()) {
        return Err(format!("{TABLE} differs from the doctrine catalogue"));
    }
    Ok(chapter.present)
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    const ENTRY: &str = "law:cx_doctrine@host";
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: ENTRY,
        tier: base.tier(),
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |ctx| {
            let root = &ctx.workspace_root;
            let count = Counterexamples::load(root)
                .map_err(|e| e.to_string())
                .and_then(|(rows, _)| check(&rows, &CxValidationOptions::for_root(root)));
            match count {
                Ok(n) => Outcome::pass(Measured::exact(
                    "doctrine_cases",
                    n.to_string(),
                    "rows",
                    "3",
                )),
                Err(why) => Outcome::fail(why),
            }
        },
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())?
        .with_extensions(&[FilterExtension {
            name: "cx_doctrine",
            prefix: "cx_doctrine",
            resolve: |suffix, args, _| {
                if !suffix.is_empty() || !args.is_empty() {
                    return Err("cx_doctrine takes no arguments".into());
                }
                Ok(FilterResolution {
                    entry_ids: vec![ENTRY.into()],
                    count_override: None,
                })
            },
        }])
}
