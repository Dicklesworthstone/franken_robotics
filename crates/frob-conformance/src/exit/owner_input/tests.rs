//! Unit tests of the owner-input calendar. They read the committed registers, change them in memory
//! or in a scratch tree of their own, and never write to the workspace.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use crate::exit::open::{SIX_THAT_MATTER_IN_DUE_ORDER, render_open_toml, take_default};
use crate::exit::review::ChecksTable;

fn parse(text: &str) -> Result<OpenRegister, OpenLoadError> {
    let opts = LoadOptions {
        verify_records: false,
        verify_decision_beads: false,
        verify_lock: false,
        current_milestone: None,
        previous: None,
    };
    open::parse_and_validate_bytes(text.as_bytes(), OPEN_PATH, None, &opts)
}

fn live() -> OpenRegister {
    let path = open::workspace_root().join(OPEN_PATH);
    parse(&fs::read_to_string(path).expect("read open.toml")).expect("the committed calendar loads")
}

/// Write a changed register and read it back, as `open_questions default` does.
fn reload(reg: &OpenRegister) -> Result<OpenRegister, OpenLoadError> {
    parse(&render_open_toml(reg))
}

fn live_gates() -> Register {
    let path = open::workspace_root().join(GATES_PATH);
    parse_register_bytes(&fs::read(path).expect("read gates.toml"), GATES_PATH)
        .expect("the committed gate register parses")
}

/// Change one part of one gate; the rest of the register stays as committed.
fn with_part(gates: &mut Register, id: &str, change: impl FnOnce(&mut Part)) {
    let gate = gates.gates.iter_mut().find(|g| g.id == id);
    change(&mut gate.expect("gate is registered").parts[0]);
}

fn set_status(reg: &mut OpenRegister, id: &str, status: OpenStatus) {
    let at = reg.id_to_index[id];
    reg.rows[at].status = status;
}

/// A tree with the committed registers and decision records, for the checks that read files.
fn scratch(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let base = std::env::var_os("BIG_SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join(format!("frob-owner-input/{tag}-{nanos}-{n}"));
    let live = open::workspace_root();
    for sub in ["registries", "docs/adr"] {
        fs::create_dir_all(dir.join(sub)).expect("create scratch tree");
        for entry in fs::read_dir(live.join(sub)).expect("list the committed folder") {
            let from = entry.expect("entry").path();
            if let (true, Some(name)) = (from.is_file(), from.file_name()) {
                fs::copy(&from, dir.join(sub).join(name)).expect("copy");
            }
        }
    }
    dir
}

fn ids(blocks: &[CheckBlock]) -> Vec<&str> {
    blocks.iter().map(|b| b.id.as_str()).collect()
}

#[test]
fn default_effect_closed_set() {
    let mut reg = live();
    for row in &reg.owner_input {
        assert!(!row.default_text(&reg).is_empty(), "{}", row.question());
    }
    let at = reg.id_to_index["OPEN-HAB-4"];
    reg.rows[at].default = "Assume the catalogue price".to_owned();
    let err = reload(&reg).expect_err("a default never adds a claim");
    assert_eq!(err.reason, HarnessReason::OpenDefaultAddsClaim);
    assert_eq!(err.row.as_deref(), Some("OPEN-HAB-4"));
}

#[test]
fn calendar_has_the_rows_of_every_milestone() {
    let reg = live();
    let count = |m| reg.owner_input.iter().filter(|r| r.milestone == m).count();
    assert_eq!(Milestone::ALL.map(count), [6, 3, 13, 9, 6, 6, 2, 3, 2]);
    // Writing and reading back changes nothing, so taking a default keeps the calendar.
    assert_eq!(
        reload(&reg).expect("round trip").owner_input,
        reg.owner_input
    );
}

#[test]
fn due_question_blocks() {
    let root = scratch("due");
    let at = |m| evaluate(&root, m).expect("the check runs");

    let silent = at(Milestone::M0);
    let block = silent.blocks.iter().find(|b| b.id == "OPEN-SPARK-1");
    let block = block.expect("a silent question blocks its deadline's exit");
    assert!(block.reason.starts_with("open-decided-by-silence: "));
    assert!(
        ids(&at(Milestone::M2).blocks).contains(&"OPEN-SPARK-1"),
        "and every exit after it"
    );
    assert!(
        !ids(&silent.blocks).contains(&"OPEN-SPARK-5"),
        "a question due at M2 does not block M0"
    );

    take_default(&root, "OPEN-SPARK-1", Milestone::M0).expect("take the default");
    for exit in [Milestone::M0, Milestone::M2] {
        assert!(!ids(&at(exit).blocks).contains(&"OPEN-SPARK-1"), "{exit}");
    }
}

#[test]
fn owner_rows_have_calendar_row() {
    let without = |at: Option<Milestone>| {
        let mut reg = live();
        reg.owner_input
            .retain(|r| r.question_id() != Some("OPEN-SPARK-5"));
        reg.owner_input.extend(at.map(|milestone| OwnerInputRow {
            milestone,
            subject: Subject::Question("OPEN-SPARK-5".to_owned()),
            ask: "Asked".to_owned(),
            cost_of_default: "Cost".to_owned(),
            page: String::new(),
        }));
        reload(&reg)
    };
    for never_or_late in [None, Some(Milestone::M3)] {
        let err = without(never_or_late).expect_err("the question was not asked in time");
        assert_eq!(
            (err.rule, err.reason),
            (CALENDAR_RULE, HarnessReason::OpenRuleBroken)
        );
        assert_eq!(err.row.as_deref(), Some("OPEN-SPARK-5"));
    }
    without(Some(Milestone::M2)).expect("asked at its deadline");

    let reg = live();
    let open_rows = reg.rows.iter().filter(|r| {
        r.owner == OWNER
            && r.status == OpenStatus::Open
            && matches!(r.deadline, Deadline::Milestone(_))
    });
    for row in open_rows {
        assert!(
            reg.owner_input
                .iter()
                .any(|r| r.question_id() == Some(&row.id)),
            "{}",
            row.id
        );
    }
}

#[test]
fn default_behind_not_run_gate_named() {
    let mut reg = live();
    let mut gates = live_gates();
    let named = |reg: &OpenRegister, gates: &Register| {
        defaults_behind_gates(reg, gates, Milestone::M3)
            .into_iter()
            .filter(|w| w.id == "OPEN-TENFOLD-4")
            .collect::<Vec<_>>()
    };
    assert!(
        named(&reg, &gates).is_empty(),
        "an open question has no default in force"
    );

    set_status(&mut reg, "OPEN-TENFOLD-4", OpenStatus::Defaulted);
    let found = named(&reg, &gates);
    assert_eq!(found.len(), 1);
    assert!(found[0].text.starts_with("open-default-blocks-exit: "));
    assert!(found[0].text.contains("GATE-TENFOLD-06"));

    // Every stratum not run is not a record, with or without a reason.
    with_part(&mut gates, "GATE-TENFOLD-06", |part| {
        part.scope = Some("device strata".to_owned());
        part.detail = Some("above the default compute class".to_owned());
    });
    assert_eq!(named(&reg, &gates).len(), 1);

    // The strata that fit the default class were measured and the others say why they did not run.
    let gate = gates.gates.iter_mut().find(|g| g.id == "GATE-TENFOLD-06");
    let gate = gate.expect("registered");
    let mut cpu = gate.parts[0].clone();
    cpu.scope = Some("cpu strata".to_owned());
    cpu.status = Status::NoClaim;
    cpu.measured = "pooled ratio 1.4, interval 1.1 to 1.8".to_owned();
    gate.parts.push(cpu);
    assert!(named(&reg, &gates).is_empty());

    with_part(&mut gates, "GATE-TENFOLD-06", |part| part.detail = None);
    assert_eq!(
        named(&reg, &gates).len(),
        1,
        "a stratum without a reason is not a record"
    );
}

#[test]
fn defaulted_reports_removed_capability() {
    let root = scratch("removed");
    assert!(
        capabilities_removed(&root, Milestone::M3)
            .expect("reads")
            .iter()
            .all(|e| e.source != "OPEN-CORTEX-1")
    );
    take_default(&root, "OPEN-CORTEX-1", Milestone::M3).expect("take the default");
    let removed = capabilities_removed(&root, Milestone::M3).expect("reads");
    let entry = removed.iter().find(|e| e.source == "OPEN-CORTEX-1");
    let entry = entry.expect("a default in force is listed");
    assert!(
        entry.lost.to_lowercase().contains("family policies"),
        "{}",
        entry.lost
    );
    assert!(!entry.fallback.is_empty());
    assert!(
        capabilities_removed(&root, Milestone::M2)
            .expect("reads")
            .iter()
            .all(|e| e.source != "OPEN-CORTEX-1"),
        "it is not due at M2"
    );
    let section = evaluate(&root, Milestone::M3).expect("runs").section;
    let line = section
        .lines()
        .find(|l| l.starts_with("- `OPEN-CORTEX-1`"))
        .expect("listed");
    assert!(line.contains("defaulted") && line.contains(&entry.lost));
    assert!(
        capabilities_removed(&root.join("docs"), Milestone::M3)
            .expect("no register, no defaults")
            .is_empty()
    );
}

#[test]
fn claim_after_default_refused() {
    let mut reg = live();
    set_status(&mut reg, "OPEN-SPARK-1", OpenStatus::Defaulted);
    let clean = live_gates();
    assert!(refused_claims(&reg, &clean, Milestone::M8).is_empty());

    let id = "GATE-TENFOLD-06";
    let device_pass = |part: &mut Part| {
        part.status = Status::Pass;
        part.scope = Some("cuda".to_owned());
        part.measured = "ratio 3.4, exploratory".to_owned();
    };
    let mut gates = clean.clone();
    with_part(&mut gates, id, device_pass);
    let blocks = refused_claims(&reg, &gates, Milestone::M3);
    assert_eq!(ids(&blocks), [id]);
    assert!(blocks[0].reason.starts_with("open-default-adds-claim: "));
    assert!(blocks[0].reason.contains("OPEN-SPARK-1"));
    assert!(
        refused_claims(&reg, &gates, Milestone::M2).is_empty(),
        "a part of M3 is not read at M2"
    );

    // The same result on the CPU, and the device result after the owner's answer, both stand.
    with_part(&mut gates, id, |part| part.scope = Some("cpu".to_owned()));
    assert!(refused_claims(&reg, &gates, Milestone::M3).is_empty());
    with_part(&mut gates, id, device_pass);
    set_status(&mut reg, "OPEN-SPARK-1", OpenStatus::Decided);
    assert!(refused_claims(&reg, &gates, Milestone::M3).is_empty());

    // Silence never allows more than the default.
    set_status(&mut reg, "OPEN-SPARK-1", OpenStatus::Open);
    assert_eq!(refused_claims(&reg, &gates, Milestone::M3).len(), 1);
}

#[test]
fn result_under_a_labelling_default_carries_the_label() {
    let mut reg = live();
    set_status(&mut reg, "OPEN-SPARK-1", OpenStatus::Defaulted);
    let mut gates = live_gates();
    let id = "GATE-TENFOLD-06";
    let record = |measured: &'static str| {
        move |part: &mut Part| {
            part.status = Status::NoClaim;
            part.command = "bench --backend metal".to_owned();
            part.measured = measured.to_owned();
        }
    };
    with_part(&mut gates, id, record("ratio 3.4"));
    let blocks = refused_claims(&reg, &gates, Milestone::M3);
    assert_eq!(ids(&blocks), [id]);
    assert!(
        blocks[0].reason.contains("`exploratory`"),
        "{}",
        blocks[0].reason
    );
    with_part(&mut gates, id, record("ratio 3.4 (Exploratory)"));
    assert!(refused_claims(&reg, &gates, Milestone::M3).is_empty());
}

#[test]
fn asked_one_milestone_ahead() {
    let reg = live();
    let lines = asked_now_lines(&reg, Milestone::M2);
    assert_eq!(lines[0], "Asked now (owner input of M3):");
    let text = lines.join("\n");
    for row in &reg.owner_input {
        let listed = text.contains(&format!("`{}` [", row.question()));
        assert_eq!(
            listed,
            pages(&reg, Milestone::M3)
                .iter()
                .flatten()
                .any(|r| r.question() == row.question()),
            "{}",
            row.question()
        );
    }
    assert_eq!(asked_at_exit(Milestone::M8), None);
    assert!(asked_now_lines(&reg, Milestone::M8)[0].contains("nothing"));
}

#[test]
fn tombstone_not_reused() {
    let mut reg = live();
    let closed = reg.rows.iter().find(|r| r.status == OpenStatus::Closed);
    let mut again = closed.expect("a closed question").clone();
    again.question = "A second question under a retired identifier".to_owned();
    again.status = OpenStatus::Open;
    let id = again.id.clone();
    reg.rows.push(again);
    let err = reload(&reg).expect_err("a retired identifier is never reused");
    assert_eq!(err.reason, HarnessReason::OpenIdReused);
    assert_eq!(err.row.as_deref(), Some(id.as_str()));
}

#[test]
fn calendar_copies_nothing() {
    let text = render_open_toml(&live());
    let row = "question = \"OPEN-SPARK-1\"\n";
    let plant = |extra: &str| {
        let at = text.rfind(row).expect("a calendar row") + row.len();
        parse(&format!("{}{extra}{}", &text[..at], &text[at..]))
    };
    plant("").expect("unchanged");
    for field in [
        "default = \"GPU results count in full\"\n",
        "blocks = [\"GATE-SPARK-01\"]\n",
        "deadline = \"M4\"\n",
        "status = \"decided\"\n",
    ] {
        let err = plant(field).expect_err("the calendar holds no copy");
        assert_eq!(
            (err.rule, err.reason),
            (CALENDAR_RULE, HarnessReason::OpenRuleBroken)
        );
        assert_eq!(err.row.as_deref(), Some("OPEN-SPARK-1"));
    }
    assert_eq!(
        plant("owners = \"x\"\n")
            .expect_err("an unknown field")
            .rule,
        CALENDAR_RULE
    );

    let mut reg = live();
    let known = reg.owner_input[0].clone();
    reg.owner_input[0].subject = Subject::Question("OPEN-NOPE-9".to_owned());
    let err = reload(&reg).expect_err("no such question");
    assert_eq!(err.row.as_deref(), Some("OPEN-NOPE-9"));
    reg.owner_input[0] = known.clone();
    reg.owner_input.push(known);
    reload(&reg).expect_err("one milestone lists a question once");

    // The printed default is the question's own, and follows it.
    let mut reg = live();
    let at = reg.id_to_index["OPEN-SPARK-1"];
    assert!(render_calendar_markdown(&reg).contains(&reg.rows[at].default));
    reg.rows[at].default = "GPU results are refused".to_owned();
    assert!(render_calendar_markdown(&reg).contains("| GPU results are refused |"));
}

#[test]
fn six_that_matter_order() {
    let reg = live();
    let first = |id: &str| {
        let rows = reg
            .owner_input
            .iter()
            .filter(|r| r.question_id() == Some(id));
        rows.map(|r| r.milestone.as_str())
            .min()
            .expect("in the calendar")
    };
    let due: Vec<&str> = SIX_THAT_MATTER_IN_DUE_ORDER[..5]
        .iter()
        .map(|q| first(q.id))
        .collect();
    assert_eq!(due, ["M0", "M0", "M1", "M2", "M3"]);
    let last = SIX_THAT_MATTER_IN_DUE_ORDER[5].id;
    assert_eq!(last, "OPEN-PROG-1");
    assert!(
        pages(&reg, Milestone::M7)
            .iter()
            .flatten()
            .any(|r| r.question_id() == Some(last)),
        "asked again before the pins are frozen"
    );
}

#[test]
fn grouped_row_prints_each_default() {
    let reg = live();
    let group = ["OPEN-HAB-1", "OPEN-HAB-4", "OPEN-SKEL-2", "OPEN-FOUNDRY-2"];
    let page = pages(&reg, Milestone::M3)
        .into_iter()
        .find(|p| p.len() == 4);
    let page = page.expect("the four sources are one page");
    assert_eq!(
        page.iter()
            .filter_map(|r| r.question_id())
            .collect::<Vec<_>>(),
        group
    );

    let printed = render_calendar_markdown(&reg);
    let line = printed
        .lines()
        .find(|l| l.starts_with("| M3 |") && l.contains(group[0]));
    let line = line.expect("one table row for the page");
    let cells: Vec<&str> = line.split(" | ").collect();
    for id in group {
        let default = &reg.resolve(id).expect("registered").default;
        assert!(cells[2].contains(&format!("{id}: {default}")), "{id}");
    }
    let foundry = cells[2].split("OPEN-FOUNDRY-2: ").nth(1).expect("printed");
    assert!(foundry.contains("Card references and no prices"));
    assert!(!foundry.contains("prices labelled"));
}

#[test]
fn unreadable_registers_block_and_a_missing_one_is_an_error() {
    let root = scratch("unreadable");
    fs::write(
        root.join(GATES_PATH),
        "schema = \"frob.gates/1\"\n[[gate]]\n",
    )
    .expect("write");
    let payload = evaluate(&root, Milestone::M0).expect("the check still runs");
    assert!(ids(&payload.blocks).contains(&CHECK_ID));
    fs::write(
        root.join(OPEN_PATH),
        "schema = \"frob.open/1\"\nstray = 1\n",
    )
    .expect("write");
    let payload = evaluate(&root, Milestone::M0).expect("the check still runs");
    assert_eq!(ids(&payload.blocks), [CHECK_ID]);
    evaluate(&root.join("docs"), Milestone::M0).expect_err("no register to check");
}

#[test]
fn calendar_subcommand_contract() {
    let root = scratch("cli");
    let run = |root: &Path, args: &[&str]| {
        let mut argv = vec!["calendar".to_owned()];
        argv.extend(args.iter().map(ToString::to_string));
        argv.extend(["--root".to_owned(), root.display().to_string()]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = open::run_cli(&argv, &mut out, &mut err).map_or_else(|c| c, |()| 0);
        (code, String::from_utf8(out).expect("utf-8"), err)
    };
    let (code, out, _) = run(&root, &["M0", "--json"]);
    assert_eq!((code, out.lines().count()), (0, 1));
    let payload = AttachedCheckPayload::parse_json(&out, CHECK_ID).expect("the runner's contract");
    assert_eq!(
        (payload.check.as_str(), payload.milestone.as_str()),
        (CHECK_ID, "M0")
    );
    assert!(ids(&payload.blocks).contains(&"OPEN-SPARK-1"));
    assert_eq!(payload, evaluate(&root, Milestone::M0).expect("runs"));

    let (code, out, err) = run(&root.join("docs"), &["M0", "--json"]);
    assert!(code != 0 && out.is_empty() && !err.is_empty());
    for bad in [&["--json"][..], &["M9", "--json"], &["M0", "M1"]] {
        assert_eq!(run(&root, bad).0, 2, "{bad:?}");
    }

    let checks = ChecksTable::load(&open::workspace_root().join("scripts/exit/checks.toml"));
    let checks = checks.expect("the committed table loads");
    let entry = checks.checks.iter().find(|e| e.id == CHECK_ID);
    assert_eq!(
        entry.expect("registered").command,
        "cargo run -p frob-conformance --example open_questions -- calendar"
    );
}
