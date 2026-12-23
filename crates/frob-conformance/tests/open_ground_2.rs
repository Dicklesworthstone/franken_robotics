//! N30b-26. An optional bench can change the evidence for a cell, never an exit.

use std::fs;

use frob_conformance::exit::open::{
    Deadline, DecidedByKind, DefaultEffect, Milestone, OpenStatus, load_register, workspace_root,
};
use frob_conformance::exit::{ExitQueryOptions, query_exit_in_memory};
use frob_conformance::kill::fsim::parse_iso_date;
use frob_conformance::register::milestones::{MILESTONES_PATH, MilestoneId, MilestoneRegistry};
use frob_conformance::register::row::Claim;
use frob_conformance::register::validate::{self, GateRow, Needs};
use frob_core::testkit::registry::Controls;

const QUESTION: &str = "OPEN-GROUND-2";
const ADR: &str = "docs/adr/ADR-PROG-07-bench-hardware.md";
const OPTIONS: &str = "docs/decisions/OPEN-GROUND-2.md";
const IMPORT: &str = "GATE-GROUND-10";
const PACKAGES: [&str; 6] = ["A", "B", "C", "D", "E", "F"];

#[test]
fn default_is_none() {
    let register = load_register(&workspace_root()).expect("load open questions");
    let row = register.resolve(QUESTION).expect(QUESTION);
    assert_eq!(row.decision_bead, "N30b-26");
    assert_eq!(row.decided_by.kind, DecidedByKind::Owner);
    assert!(row.decided_by.reference.contains("ADR-PROG-07"));
    assert!(row.owner.contains("Project lead"));
    assert_eq!(row.asked_at, Some(Milestone::M4));
    assert_eq!(row.deadline, Deadline::Milestone(Milestone::M5));
    assert!(row.is_non_blocking());
    assert_eq!(row.default, "None; Reality stays `no-claim`");
    assert_eq!(row.default_effect, DefaultEffect::RemovesClaim);
}

fn reads_real_run(gate: &GateRow) -> bool {
    let reads = |s: &str| {
        let s = s.to_ascii_lowercase();
        s.contains("gate-ground-10")
            || s.contains("ground_first_record")
            || (s.contains("bench") && (s.contains("real") || s.contains("--bundle")))
    };
    gate.kill.reads.iter().any(|id| reads(id))
        || gate.parts.iter().any(|part| {
            reads(&part.receipt) || reads(&part.command) || part.evidence.iter().any(|e| reads(e))
        })
}

#[test]
fn packages_never_block_milestones() {
    let root = workspace_root();
    let gates = validate::load(&root.join("registries/gates.toml")).expect("load gate register");
    let lane = gates.get(IMPORT).expect(IMPORT);
    assert_eq!(lane.claim, Some(Claim::Reality));
    assert_eq!(lane.needs, Needs::ImportLane);
    // N40-02 uses M5 for first display. An exit obligation would need a scheduled part.
    assert!(lane.parts.is_empty());
    for gate in gates.gates.iter().filter(|g| g.id != IMPORT) {
        assert!(!reads_real_run(gate), "{} reads real bench data", gate.id);
    }
    let milestones = MilestoneRegistry::load(&root.join(MILESTONES_PATH)).expect("load milestones");
    let (controls, _) = Controls::load(&root).expect("load controls");
    let options = ExitQueryOptions {
        root: Some(&root),
        ..ExitQueryOptions::default()
    };
    for ms in MilestoneId::ALL {
        assert!(!lane.is_due_at(ms.as_str()));
        let report = query_exit_in_memory(
            ms.as_str(),
            &gates,
            Some(&milestones),
            &controls,
            &[],
            None,
            &options,
        )
        .expect("query exit");
        assert_eq!(
            report.unscheduled.iter().any(|g| g.gate_id == IMPORT),
            ms.index() >= 5
        );
        assert!(!report.blocking.iter().any(|g| g.gate_id == IMPORT));
    }

    let mut planted = gates.get("GATE-GROUND-06").expect("band gate").clone();
    assert!(planted.is_due_at("M5"));
    planted.parts[0].command = "scripts/e2e/ground_bench_ef.sh".into();
    assert!(
        !reads_real_run(&planted),
        "the synthetic dry run is allowed"
    );
    planted.parts[0].command.push_str(" --bundle path");
    assert!(reads_real_run(&planted));
    planted.parts[0].command.clear();
    planted.parts[0].evidence.push("bench/E/real/result".into());
    assert!(reads_real_run(&planted));
    let mut kill = gates.get("KILL-GROUND").expect("Ground kill").clone();
    kill.kill.reads.push(IMPORT.into());
    assert!(reads_real_run(&kill));

    // These Beads exercise --bundle on twins. A returned bundle is never required for close.
    for key in ["N30b-38", "N30b-39", "N30b-40"] {
        let file = root.join(format!("planning/fable/beads/defs/U30b/{key}.md"));
        let spec = fs::read_to_string(file).expect("read package acceptance");
        let (_, criteria) = spec.split_once("## Acceptance criteria").expect(key);
        let (criteria, _) = criteria.split_once("## Test plan").expect(key);
        let text = criteria.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            text.contains("closes at M5") && text.contains("dry-run log"),
            "{key}"
        );
        assert!(text.contains("whatever OPEN-GROUND-2 decides"), "{key}");
        assert!(
            text.contains("never as a condition of this bead's close")
                || text.contains("never this bead's close"),
            "{key}"
        );
    }
}

fn rows(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().filter_map(|line| {
        let line = line.trim().strip_prefix('|')?.strip_suffix('|')?;
        Some(line.split('|').map(str::trim).collect())
    })
}

fn priced(cell: &str) -> bool {
    let assumed = cell.strip_prefix("`assumed` ");
    let quote = cell
        .strip_prefix("[quote](")
        .and_then(|s| s.split_once(") "))
        .filter(|(source, _)| !source.trim().is_empty())
        .map(|(_, price)| price);
    assumed
        .or(quote)
        .is_some_and(|s| s.bytes().any(|b| b.is_ascii_digit()))
}

fn check_options(text: &str) -> Result<(), String> {
    let mut table = rows(text);
    let header = table.next().ok_or("missing options table")?;
    if header
        != [
            "Option",
            "Rig",
            "Measures",
            "Completion condition",
            "What becomes sayable",
            "What stays `no-claim`",
            "Fields eligible for `measured`",
            "Cost band",
            "Lead time",
        ]
    {
        return Err("missing options column".into());
    }
    let separator = table.next().ok_or("missing separator")?;
    if separator.len() != header.len() || separator.iter().any(|s| !s.contains("---")) {
        return Err("invalid table separator".into());
    }
    let none = table.next().ok_or("missing default")?;
    if none.len() != header.len() || none[0] != "None" || none[7] != "0 episodes, 0 parts, 0 days" {
        return Err("default must acquire nothing".into());
    }
    let outcomes = [
        "held-out trajectory",
        "friction interval",
        "A/B ranking",
        "tolerance audit",
        "band",
        "ranking reversal",
    ];
    for (package, outcome) in PACKAGES.into_iter().zip(outcomes) {
        let cells = table.next().ok_or_else(|| format!("missing {package}"))?;
        if cells.len() != header.len()
            || cells[0] != package
            || cells.iter().any(|s| matches!(*s, "" | "-" | "—" | "TBD"))
            || !cells[3].contains(outcome)
        {
            return Err(format!("incomplete option {package}"));
        }
        if !priced(cells[7])
            || !priced(cells[8])
            || !cells[7].contains("episodes")
            || !cells[7].contains("days")
            || !(cells[8].contains("weeks") || cells[8].contains("days"))
        {
            return Err(format!(
                "missing cost or lead time provenance for {package}"
            ));
        }
    }
    if table.next().is_some() {
        return Err("unexpected option".into());
    }
    Ok(())
}

#[test]
fn options_file_has_six_packages() {
    let text = fs::read_to_string(workspace_root().join(OPTIONS)).expect(OPTIONS);
    check_options(&text).expect("six costed choices");
    for answer in ["20 real pairs", "0.0251", "0.0084", "0.0035"] {
        assert!(text.contains(answer), "missing value example {answer}");
    }
    for cell in rows(&text)
        .flatten()
        .filter(|s| s.starts_with("`assumed` "))
    {
        let unlabelled = text.replacen(cell, cell.trim_start_matches("`assumed` "), 1);
        assert!(
            check_options(&unlabelled).is_err(),
            "accepted {cell} without a source"
        );
    }
    assert!(check_options(&text.replace("| F |", "| E |")).is_err());
    assert!(priced("[quote](supplier-offer.md) 4 days"));
    assert!(!priced("4 days"));
}

// The decision has a field/value table and one funding row per package. A signature
// here is a required field. Only the owner/reviewer can authenticate it.
fn check_record(text: &str, status: OpenStatus) -> Result<(), String> {
    let table: Vec<_> = rows(text).collect();
    let entry = |key: &str, width: usize| {
        let mut matches = table.iter().filter(|r| r.first() == Some(&key));
        let row = matches.next().ok_or_else(|| format!("missing {key}"))?;
        if matches.next().is_some()
            || row.len() != width
            || row
                .iter()
                .any(|s| matches!(*s, "" | "-" | "—" | "TBD" | "pending"))
        {
            return Err(format!("invalid or duplicate row for {key}"));
        }
        Ok(row.as_slice())
    };
    let choice = entry("Choice", 2)?[1];
    let date = entry("Date", 2)?[1];
    entry("Project lead sign-off", 2)?;
    if !text.contains(QUESTION)
        || !text.contains(OPTIONS)
        || !date.is_ascii()
        || parse_iso_date(date).is_none()
    {
        return Err("missing question, options or decision date".into());
    }
    let mut funded = false;
    for key in PACKAGES {
        let row = entry(key, 4)?;
        match row[1] {
            "yes" if row[2] != "none" && row[3] != "none" => funded = true,
            "no" => {}
            _ => return Err(format!("ambiguous funding for {key}")),
        }
    }
    match (status, choice, funded) {
        (OpenStatus::Defaulted | OpenStatus::Decided, "none", false) => Ok(()),
        (OpenStatus::Decided, "acquire", true) => {
            entry("Budget", 2)?;
            entry("Operator", 2)?;
            Ok(())
        }
        (OpenStatus::Decided, "defer", false) => {
            let review = entry("Review date", 2)?[1];
            if !review.is_ascii() || parse_iso_date(review).is_none() || review <= date {
                return Err("deferral needs a future review date".into());
            }
            Ok(())
        }
        _ => Err("funding conflicts with the decision or register".into()),
    }
}

#[test]
fn record_lists_funded_real_runs() {
    let root = workspace_root();
    let register = load_register(&root).expect("load open questions");
    let row = register.resolve(QUESTION).expect(QUESTION);
    let path = root.join(ADR);
    if row.status == OpenStatus::Open {
        // A pending question cannot authorize any run. Never manufacture an owner record.
        assert!(row.adr.is_empty() && row.decision_digest.is_empty());
        assert!(!path.try_exists().expect("check for unregistered decision"));
    } else {
        assert_eq!(row.adr, ADR);
        check_record(&fs::read_to_string(path).expect(ADR), row.status).expect("signed decision");
    }

    // Exercise all three outcomes even before the M4 packet goes to the owner.
    let none = format!(
        "# Synthetic {QUESTION}\n{OPTIONS}\n\
        | Choice | none |\n| Project lead sign-off | synthetic example |\n| Date | 2026-12-10 |\n\
        | A | no | none | all |\n| B | no | none | all |\n| C | no | none | all |\n\
        | D | no | none | all |\n| E | no | none | all |\n| F | no | none | all |"
    );
    check_record(&none, OpenStatus::Defaulted).expect("default funds nothing");
    assert!(check_record(&none.replace("| F |", "| A |"), OpenStatus::Defaulted).is_err());
    assert!(
        check_record(
            &none.replace("synthetic example", ""),
            OpenStatus::Defaulted
        )
        .is_err()
    );
    let funded = none.replace("A | no | none | all", "A | yes | unit dynamics | contact");
    assert!(check_record(&funded, OpenStatus::Defaulted).is_err());
    let acquire = funded.replace("Choice | none", "Choice | acquire");
    assert!(check_record(&acquire, OpenStatus::Decided).is_err());
    let acquire = format!("{acquire}\n| Budget | 4 days |\n| Operator | synthetic operator |");
    check_record(&acquire, OpenStatus::Decided).expect("named funded subset");
    assert!(
        check_record(
            &acquire.replace("unit dynamics", "none"),
            OpenStatus::Decided
        )
        .is_err()
    );
    assert!(check_record(&acquire.replace("contact", ""), OpenStatus::Decided).is_err());
    assert!(check_record(&acquire, OpenStatus::Defaulted).is_err());
    let defer = none.replace("Choice | none", "Choice | defer");
    assert!(check_record(&defer, OpenStatus::Decided).is_err());
    let defer = format!("{defer}\n| Review date | 2027-02-01 |");
    check_record(&defer, OpenStatus::Decided).expect("dated deferral");
    assert!(
        check_record(
            &defer.replace("2027-02-01", "2026-12-01"),
            OpenStatus::Decided
        )
        .is_err()
    );
}
