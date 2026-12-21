#![deny(unsafe_code)]

//! Milestone exit query, blocking rules, load table, and deterministic report suite
//! (`N40-04`, §40.6, §40.1 rules 5/6/8, §38.13, `GATE-GAUNT-01`, `GATE-GAUNT-10`).
//!
//! Run unit tests:
//!   `cargo test -p frob-conformance exit::`
//!   `cargo test -p frob-conformance --test exit`
//! Generate report(s) for a milestone (honors `FROB_EXIT_ROOT`, `FROB_EXIT_MILESTONE=M2`,
//! `FROB_EXIT_ALL=1`, `FROB_EXIT_COMMIT`, `FROB_EXIT_VARIANT`, `FROB_EXIT_BASELINE`):
//!   `FROB_EXIT_MILESTONE=M2 cargo test -p frob-conformance --test exit -- --ignored report --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::control_runner::ControlHistoryEntry;
use frob_conformance::exit::{
    EXPECTED_ADMISSION_LOAD, EXPECTED_CONVERGENCE_LOAD, EXPECTED_CONVERGENCE_PRINTED_TABLE,
    EXPECTED_EXIT_REREAD_COUNTS, EXPECTED_KILL_LOAD, ExitQueryError, ExitQueryOptions, ExitVerdict,
    PROGRAM_OMITTED_PARTS, STEP5_LATER_PARTS, VariantGateEntry, VariantRecord, compute_load_table,
    query_exit_in_memory, query_exit_tree, render_json, render_markdown, validate_exit_report_json,
    write_exit_report,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::pilots::{PilotResult, PilotSite, PilotStatus, load_register};
use frob_conformance::register::kill::{
    Amendment, AmendmentField, KillDecision, KillMode, KillOutcome,
};
use frob_conformance::register::milestones::{MILESTONES_PATH, MilestoneId, MilestoneRegistry};
use frob_conformance::register::row::{Claim, Recorded, Status};
use frob_conformance::register::validate::{GateRow, Kind, Part, Register, parse_register_bytes};
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{Control, ControlKind, ControlState, Controls, LastSeen};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn active_root() -> PathBuf {
    for var in ["FROB_EXIT_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    repo_root()
}

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n40-04")
        .join(format!("exit-{label}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn load_live_register() -> Register {
    let root = repo_root();
    let bytes = fs::read(root.join(GATES_PATH)).expect("read live registries/gates.toml");
    parse_register_bytes(&bytes, GATES_PATH).expect("parse live registries/gates.toml")
}

fn load_live_milestones() -> MilestoneRegistry {
    MilestoneRegistry::load(&repo_root().join(MILESTONES_PATH))
        .expect("load live registries/milestones.toml")
}

// ============================================================================
// CLI entrypoint (`--ignored report`)
// ============================================================================

#[test]
#[ignore = "CLI exit-report generator invoked explicitly by exit_query.sh via --ignored report"]
#[allow(clippy::print_stdout)]
fn report() {
    let root = active_root();
    let all = env::var("FROB_EXIT_ALL").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let milestones: Vec<String> = if all {
        MilestoneId::ALL
            .iter()
            .map(|m| m.as_str().to_owned())
            .collect()
    } else {
        let ms = env::var("FROB_EXIT_MILESTONE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                let args: Vec<String> = env::args().collect();
                args.windows(2)
                    .find_map(|w| (w[0] == "--milestone").then(|| w[1].clone()))
            })
            .unwrap_or_else(|| "M0".to_owned());
        vec![ms]
    };

    let variant = env::var("FROB_EXIT_VARIANT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|p| VariantRecord::load(Path::new(&p)).expect("load variant record"));
    let baseline = env::var("FROB_EXIT_BASELINE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|p| {
            let bytes = fs::read(Path::new(&p)).expect("read baseline gates.toml");
            parse_register_bytes(&bytes, &p).expect("parse baseline gates.toml")
        });
    let exit_commit = env::var("FROB_EXIT_COMMIT")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let require_ready = env::var("FROB_EXIT_REQUIRE_READY")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let opts = ExitQueryOptions {
        root: Some(&root),
        exit_commit,
        variant: variant.as_ref(),
        baseline_register: baseline.as_ref(),
        ..ExitQueryOptions::default()
    };

    for ms in milestones {
        let rep = query_exit_tree(&root, &ms, &opts)
            .unwrap_or_else(|e| panic!("query_exit_tree({ms}) failed: {e}"));
        let written = write_exit_report(&root, &rep)
            .unwrap_or_else(|e| panic!("write_exit_report({ms}) failed: {e}"));
        let reasons: Vec<&str> = rep.blocking.iter().map(|b| b.reason.as_str()).collect();
        println!(
            "exit_report: milestone={} verdict={} due={} kills={} passed={} blocking={} register_digest={} json_blake3={} md_blake3={} receipt={} reasons={}",
            rep.milestone.as_str(),
            rep.verdict.as_str(),
            rep.due.len(),
            rep.kills.len(),
            rep.passed_count(),
            rep.blocking.len(),
            rep.register_digest,
            written.json_blake3,
            written.markdown_blake3,
            written.receipt_path.display(),
            reasons.join(","),
        );
        if require_ready && rep.verdict != ExitVerdict::ExitReady {
            panic!(
                "exit_report({}) verdict={} blocking={} reasons={}",
                rep.milestone.as_str(),
                rep.verdict.as_str(),
                rep.blocking.len(),
                reasons.join(","),
            );
        }
    }
}

// ============================================================================
// Unit test module `exit::` (`cargo test -p frob-conformance exit::`)
// ============================================================================

mod exit {
    use super::*;

    fn mk_control(id: &str, gate: &str, caught_session: Option<&str>) -> Control {
        Control {
            id: id.to_owned(),
            seed: "CX-001".to_owned(),
            gate: vec![gate.to_owned()],
            kind: ControlKind::Mutation,
            target: "frob-core::syn".to_owned(),
            defect: "synthetic defect".to_owned(),
            expect: "fails check 1".to_owned(),
            last_seen: caught_session.map(|s| LastSeen {
                caught: true,
                session: s.to_owned(),
                date: "2026-12-15".to_owned(),
            }),
            feature: Some("syn-mut".to_owned()),
            fixture: None,
            due: None,
            permanent: false,
            state: ControlState::Runnable,
            removed_check: None,
            registered: None,
        }
    }

    fn mk_controls(ctrls: Vec<Control>) -> Controls {
        let toml = frob_conformance::controls::serialize_controls_file(&ctrls);
        Controls::parse_str(&toml, "controls.toml").expect("parse synthetic controls")
    }

    fn mk_part(milestone: &str, status: Status) -> Part {
        Part {
            milestone: milestone.to_owned(),
            scope: None,
            status,
            measured: if status == Status::Pass {
                "0.95".to_owned()
            } else {
                String::new()
            },
            commit: "commit-abc123".to_owned(),
            command: "cargo test -p frob-conformance".to_owned(),
            receipt: if status == Status::Pass {
                "blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned()
            } else {
                String::new()
            },
            fingerprint: "host-x86_64".to_owned(),
            seed: "0".to_owned(),
            evidence: if status == Status::Pass {
                vec![
                    "blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                        .to_owned(),
                ]
            } else {
                Vec::new()
            },
            recorded: Recorded {
                date: "2026-12-15".to_owned(),
                session: "sess-reviewer".to_owned(),
                implemented_by: "sess-implementer".to_owned(),
            },
            detail: None,
            kill_gate: None,
            fallback: None,
            open_question: None,
        }
    }

    fn mk_measured_gate(
        id: &str,
        kind: Kind,
        claim: Claim,
        milestone: &str,
        parts: Vec<Part>,
    ) -> GateRow {
        GateRow {
            id: id.to_owned(),
            kind: Some(kind),
            section: "§40".to_owned(),
            consumers: Vec::new(),
            sources: Vec::new(),
            recurring: false,
            needs: frob_conformance::register::validate::Needs::Simulator,
            blocks_exit: true,
            claim: Some(claim),
            claim_id: Some(format!("clm:{}", "a".repeat(64))),
            threshold: Some(">= 0.80".to_owned()),
            milestone: Some(milestone.to_owned()),
            tier: vec!["G0:host".to_owned()],
            controls: vec!["NC-0001".to_owned()],
            parts,
            admission: Default::default(),
            kill: Default::default(),
        }
    }

    fn mk_kill_gate(
        id: &str,
        decided: &str,
        mode: KillMode,
        reads: Vec<&str>,
        reread: Vec<&str>,
        decisions: Vec<KillDecision>,
    ) -> GateRow {
        let mut g = GateRow {
            id: id.to_owned(),
            kind: Some(Kind::Kill),
            section: "§40".to_owned(),
            consumers: Vec::new(),
            sources: Vec::new(),
            recurring: false,
            needs: frob_conformance::register::validate::Needs::Simulator,
            blocks_exit: true,
            claim: None,
            claim_id: None,
            threshold: None,
            milestone: None,
            tier: Vec::new(),
            controls: Vec::new(),
            parts: Vec::new(),
            admission: Default::default(),
            kill: Default::default(),
        };
        g.kill.trigger = Some("measured < 0.50".to_owned());
        g.kill.fallback = Some("Conservative baseline fallback".to_owned());
        g.kill.decided = Some(decided.to_owned());
        g.kill.mode = mode;
        g.kill.reads = reads.into_iter().map(str::to_owned).collect();
        g.kill.reread = reread.into_iter().map(str::to_owned).collect();
        g.kill.decisions = decisions;
        g
    }

    fn mk_decision(outcome: KillOutcome, adr: &str, exit: Option<&str>) -> KillDecision {
        KillDecision {
            outcome,
            adr: adr.to_owned(),
            date: "2026-12-15".to_owned(),
            session: "sess-reviewer".to_owned(),
            receipts: vec![
                "blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    .to_owned(),
            ],
            exit: exit.map(str::to_owned),
            scope: None,
            reading: None,
            deferred_to: None,
            reason: None,
            fallback_form: None,
        }
    }

    fn live_opts<'a>() -> ExitQueryOptions<'a> {
        let mut ev = BTreeSet::new();
        ev.insert(
            "blake3:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
        );
        let mut adrs = BTreeSet::new();
        adrs.insert("docs/adr/ADR-TEST-01.md".to_owned());
        adrs.insert("docs/adr/ADR-LEMMA-M6.md".to_owned());
        adrs.insert("ADR-LEMMA-M6".to_owned());
        ExitQueryOptions {
            exit_commit: Some("commit-abc123".to_owned()),
            live_evidence: Some(ev),
            live_adrs: Some(adrs),
            ..ExitQueryOptions::default()
        }
    }

    // ------------------------------------------------------------------------
    // 1. due_counts_match_load_table (27 numbers + printed-table 315 + GATE-LEMMA-03 M2)
    // ------------------------------------------------------------------------
    #[test]
    fn due_counts_match_load_table() {
        let reg = load_live_register();
        let lt = compute_load_table(&reg);

        assert_eq!(lt.admission, EXPECTED_ADMISSION_LOAD);
        assert_eq!(lt.admission_sum(), 41);
        assert_eq!(lt.convergence, EXPECTED_CONVERGENCE_LOAD);
        assert_eq!(lt.convergence_sum(), 325);
        assert_eq!(
            lt.convergence_printed_table,
            EXPECTED_CONVERGENCE_PRINTED_TABLE
        );
        assert_eq!(lt.convergence_printed_sum(), 315);
        assert_eq!(lt.kill_plan, EXPECTED_KILL_LOAD);
        assert_eq!(lt.kill_plan_sum(), 113);

        // Removing the ten later parts of N40-02 step 5 yields the plan's printed 315-part table.
        let mut reg_no_ten = reg.clone();
        for &(gid, later_ms) in STEP5_LATER_PARTS {
            if let Some(g) = reg_no_ten.get_mut(gid) {
                g.parts
                    .retain(|p| !later_ms.contains(&p.milestone.as_str()));
            }
        }
        let lt_no_ten = compute_load_table(&reg_no_ten);
        assert_eq!(lt_no_ten.convergence, [11, 59, 80, 77, 49, 25, 7, 0, 7]);
        assert_eq!(lt_no_ten.convergence_sum(), 315);

        // Removing ONLY GATE-LEMMA-03's M2 part lowers M2 alone from 81 to 80.
        let mut reg_no_lemma_m2 = reg;
        if let Some(g) = reg_no_lemma_m2.get_mut("GATE-LEMMA-03") {
            g.parts.retain(|p| p.milestone != "M2");
        }
        let lt_m2 = compute_load_table(&reg_no_lemma_m2);
        assert_eq!(lt_m2.convergence, [11, 60, 80, 81, 51, 26, 7, 0, 8]);
    }

    // ------------------------------------------------------------------------
    // 2. kill_decisions_sum_113 (Σ = 113; KILL-MCP counted twice; RC-61 catches 112)
    // ------------------------------------------------------------------------
    #[test]
    fn kill_decisions_sum_113() {
        let reg = load_live_register();
        let lt = compute_load_table(&reg);
        assert_eq!(lt.kill_plan, [2, 4, 14, 28, 30, 18, 9, 0, 8]);
        assert_eq!(lt.kill_plan_sum(), 113);

        // Verify KILL-MCP is the single row counted twice in the compiled plan table (M0 + M1).
        let mcp = reg.get("KILL-MCP").expect("KILL-MCP present");
        assert_eq!(mcp.kill.decided.as_deref(), Some("M0"));
        assert!(mcp.kill.reread.iter().any(|r| r == "M1"));

        // RC-61 negative control: clearing KILL-MCP's reread drops the sum from 113 to 112!
        let mut reg_rc61 = reg;
        reg_rc61
            .get_mut("KILL-MCP")
            .expect("KILL-MCP")
            .kill
            .reread
            .clear();
        let lt_rc61 = compute_load_table(&reg_rc61);
        assert_eq!(lt_rc61.kill_plan_sum(), 112);
        assert_eq!(lt_rc61.kill_plan[1], 3);
    }

    // ------------------------------------------------------------------------
    // 3. reread_entries_counted_apart (0,0,0,3,1,0,2,0,0; KILL-POOL blocks M3;
    //    per-scope counts once; `introduce` appears in 3rd count only)
    // ------------------------------------------------------------------------
    #[test]
    fn reread_entries_counted_apart() {
        let mut reg = load_live_register();
        let lt = compute_load_table(&reg);
        assert_eq!(lt.kill_exit_reread, EXPECTED_EXIT_REREAD_COUNTS);
        assert_eq!(lt.kill_exit_reread, [0, 0, 0, 3, 1, 0, 2, 0, 0]);
        assert_eq!(lt.kill_plan, EXPECTED_KILL_LOAD);

        // KILL-POOL with no M3 entry blocks at M3 exit (`kill-decision-missing`).
        let ctrls = Controls::default();
        let opts = ExitQueryOptions::default();
        let rep_m3 =
            query_exit_in_memory("M3", &reg, None, &ctrls, &[], None, &opts).expect("query M3");
        let pool = rep_m3
            .kills
            .iter()
            .find(|k| k.gate_id == "KILL-POOL")
            .expect("KILL-POOL due at M3");
        assert!(pool.blocks, "KILL-POOL missing M3 entry must block");
        assert_eq!(
            pool.blocking_reason.as_deref(),
            Some("kill-decision-missing")
        );

        // Per-scope row with two entries at one exit counts ONCE in the load table.
        let mut d1 = mk_decision(KillOutcome::NotFired, "docs/adr/ADR-TEST-01.md", Some("M6"));
        d1.scope = Some("backend:cuda".to_owned());
        let mut d2 = mk_decision(KillOutcome::NotFired, "docs/adr/ADR-TEST-01.md", Some("M6"));
        d2.scope = Some("backend:metal".to_owned());
        if let Some(hc) = reg.get_mut("KILL-HARDCONTACT") {
            hc.kill.decisions.push(d1);
            hc.kill.decisions.push(d2);
        }
        let lt_scoped = compute_load_table(&reg);
        assert_eq!(
            lt_scoped.kill_exit_reread, EXPECTED_EXIT_REREAD_COUNTS,
            "per-scope row with 2 entries at M6 must still count once"
        );

        // A row entered by an `introduce` amendment appears ONLY in the third count (`kill_introduced`).
        let before_intro_m4 = lt_scoped.kill_introduced[4];
        let before_plan_m4 = lt_scoped.kill_plan[4];
        let before_reread_m4 = lt_scoped.kill_exit_reread[4];
        let new_kill = mk_kill_gate(
            "KILL-SYN-INTRO",
            "M4",
            KillMode::Exit,
            vec![],
            vec![],
            vec![],
        );
        reg.gates.push(new_kill);
        reg.amendments.push(Amendment {
            id: "AMD-SYN-INTRO".to_owned(),
            gate: "KILL-SYN-INTRO".to_owned(),
            field: AmendmentField::Introduce,
            old: String::new(),
            new: "{ trigger = \"t\", fallback = \"f\", decided = \"M4\", mode = \"exit\", reads = [] }"
                .to_owned(),
            reason: "synthetic introduced kill".to_owned(),
            date: "2026-12-15".to_owned(),
            commit: "commit-abc123".to_owned(),
        });
        let lt_intro = compute_load_table(&reg);
        assert_eq!(lt_intro.kill_introduced[4], before_intro_m4 + 1);
        assert_eq!(lt_intro.kill_plan[4], before_plan_m4);
        assert_eq!(lt_intro.kill_exit_reread[4], before_reread_m4);
    }

    // ------------------------------------------------------------------------
    // 4. recurring_due_every_exit (+ older commit reported stale!)
    // ------------------------------------------------------------------------
    #[test]
    fn recurring_due_every_exit() {
        let reg = load_live_register();
        let ctrls = Controls::default();
        let opts = ExitQueryOptions::default();

        for ms in MilestoneId::ALL {
            let m = ms.as_str();
            let rep = query_exit_in_memory(m, &reg, None, &ctrls, &[], None, &opts).expect("query");
            let due_ids: BTreeSet<&str> = rep.due.iter().map(|d| d.gate_id.as_str()).collect();
            assert!(
                due_ids.contains("GATE-GAUNT-01"),
                "GATE-GAUNT-01 must be due at {m}"
            );
            if ms.index() >= 1 {
                for gid in ["GATE-GROUND-01", "GATE-SAFE-01", "GATE-TENFOLD-09"] {
                    assert!(due_ids.contains(gid), "{gid} must be due at {m}");
                }
            }
        }

        // Stale recurring part recorded at an older commit blocks with `recurring-stale`.
        let mut g = mk_measured_gate(
            "GATE-GAUNT-01",
            Kind::Convergence,
            Claim::KnownAnswer,
            "M0",
            vec![mk_part("M0", Status::Pass)],
        );
        g.recurring = true;
        g.parts[0].commit = "commit-older-000".to_owned();
        let syn_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![g],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let ctrls_ok = mk_controls(vec![mk_control(
            "NC-0001",
            "GATE-GAUNT-01",
            Some("sess-reviewer"),
        )]);
        let rep_m1 = query_exit_in_memory("M1", &syn_reg, None, &ctrls_ok, &[], None, &live_opts())
            .expect("query M1 stale recurring");
        let rec = rep_m1
            .due
            .iter()
            .find(|d| d.gate_id == "GATE-GAUNT-01")
            .expect("GATE-GAUNT-01 due at M1");
        assert!(rec.blocks, "recurring part at older commit must block");
        assert_eq!(rec.printed_status, "stale");
        assert_eq!(rec.blocking_reason.as_deref(), Some("recurring-stale"));
    }

    // ------------------------------------------------------------------------
    // 5. program_rows_govern (7 ten-fold parts omitted from gates-by-exit table)
    // ------------------------------------------------------------------------
    #[test]
    fn program_rows_govern() {
        let reg = load_live_register();
        let ctrls = Controls::default();
        let opts = ExitQueryOptions::default();

        for &(gid, ms) in PROGRAM_OMITTED_PARTS {
            let rep =
                query_exit_in_memory(ms, &reg, None, &ctrls, &[], None, &opts).expect("query");
            assert!(
                rep.due.iter().any(|d| d.gate_id == gid),
                "program row {gid} must be in due({ms})"
            );
        }
    }

    // ------------------------------------------------------------------------
    // 6. blocking_table (14 fixtures, one per row of Step 4's blocking table)
    // ------------------------------------------------------------------------
    #[test]
    fn blocking_table() {
        let ctrls_caught = mk_controls(vec![mk_control(
            "NC-0001",
            "GATE-SYN-01",
            Some("sess-reviewer"),
        )]);
        let ctrls_uncaught = mk_controls(vec![mk_control("NC-0001", "GATE-SYN-01", None)]);
        let opts = live_opts();

        // Row 1: valid `pass` (caught control, session != implementer, evidence resolves) -> non-blocking.
        let r1_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SYN-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M0",
                vec![mk_part("M0", Status::Pass)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r1 = query_exit_in_memory("M0", &r1_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 1");
        assert!(
            r1.is_exit_ready(),
            "row 1 valid pass must not block: {:?}",
            r1.blocking
        );
        assert_eq!(r1.due[0].printed_status, "pass");

        // Row 2: `pass` with uncaught control -> void, printed `not run`, blocks.
        let r2 = query_exit_in_memory("M0", &r1_reg, None, &ctrls_uncaught, &[], None, &opts)
            .expect("row 2");
        assert!(!r2.is_exit_ready());
        assert_eq!(r2.due[0].printed_status, "not run");
        assert!(r2.has_blocking_reason("control-not-caught"));

        // Row 3: `killed` with fired kill decision + ADR -> non-blocking, prints fallback.
        let mut g3 = mk_measured_gate(
            "GATE-SYN-01",
            Kind::Convergence,
            Claim::KnownAnswer,
            "M0",
            vec![mk_part("M0", Status::Killed)],
        );
        g3.parts[0].kill_gate = Some("KILL-SYN-01".to_owned());
        let kg3 = mk_kill_gate(
            "KILL-SYN-01",
            "M0",
            KillMode::Exit,
            vec!["GATE-SYN-01"],
            vec![],
            vec![mk_decision(
                KillOutcome::Fired,
                "docs/adr/ADR-TEST-01.md",
                Some("M0"),
            )],
        );
        let r3_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![g3, kg3],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r3 = query_exit_in_memory("M0", &r3_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 3");
        assert!(
            r3.is_exit_ready(),
            "row 3 fired kill must not block: {:?}",
            r3.blocking
        );
        assert!(
            r3.due[0]
                .printed_status
                .contains("Conservative baseline fallback")
        );

        // Row 3b (AC6): `fail` whose reading kill gate has fired with an ADR -> non-blocking, prints fallback.
        let mut r3b_reg = r3_reg.clone();
        r3b_reg.gates[0].parts[0].status = Status::Fail;
        r3b_reg.gates[0].parts[0].kill_gate = None;
        let r3b = query_exit_in_memory("M0", &r3b_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 3b fail with fired kill");
        assert!(
            r3b.is_exit_ready(),
            "row 3b fail backed by fired kill + ADR must not block: {:?}",
            r3b.blocking
        );
        assert!(
            r3b.due[0]
                .printed_status
                .contains("Conservative baseline fallback")
        );

        // Row 4: `fail` on convergence gate read by kill gate, decision not recorded -> blocks.
        let g4 = mk_measured_gate(
            "GATE-SYN-01",
            Kind::Convergence,
            Claim::KnownAnswer,
            "M0",
            vec![mk_part("M0", Status::Fail)],
        );
        let kg4 = mk_kill_gate(
            "KILL-SYN-01",
            "M0",
            KillMode::Exit,
            vec!["GATE-SYN-01"],
            vec![],
            vec![],
        );
        let r4_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![g4, kg4],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r4 = query_exit_in_memory("M0", &r4_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 4");
        assert!(!r4.is_exit_ready());
        assert!(r4.has_blocking_reason("kill-decision-missing"));

        // Row 5: `fail` on convergence gate whose kill gate is `not-fired` -> blocks, printed `partial`.
        let mut r5_reg = r4_reg.clone();
        r5_reg.gates[1].kill.decisions.push(mk_decision(
            KillOutcome::NotFired,
            "docs/adr/ADR-TEST-01.md",
            Some("M0"),
        ));
        let r5 = query_exit_in_memory("M0", &r5_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 5");
        assert!(!r5.is_exit_ready());
        assert_eq!(r5.due[0].printed_status, "partial");
        assert!(r5.has_blocking_reason("gap-fail-partial"));

        // Row 6: `fail` on convergence gate that NO kill gate reads -> blocks `gate-failed`.
        let r6_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SYN-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M0",
                vec![mk_part("M0", Status::Fail)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r6 = query_exit_in_memory("M0", &r6_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 6");
        assert!(!r6.is_exit_ready());
        assert!(r6.has_blocking_reason("gate-failed"));

        // Row 7: `not-run` -> blocks without variant, non-blocking with variant.
        let r7_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SYN-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M0",
                vec![mk_part("M0", Status::NotRun)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r7_blk = query_exit_in_memory("M0", &r7_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 7 blocked");
        assert!(!r7_blk.is_exit_ready());
        assert!(r7_blk.has_blocking_reason("not-run"));

        let var = VariantRecord {
            id: "VAR-TEST".to_owned(),
            name: "no-GPU".to_owned(),
            milestone: "M0".to_owned(),
            adr: "docs/adr/ADR-TEST-01.md".to_owned(),
            gates: vec![VariantGateEntry {
                gate_id: "GATE-SYN-01".to_owned(),
                reason: "CPU-only host".to_owned(),
            }],
        };
        let mut opts_var = opts.clone();
        opts_var.variant = Some(&var);
        let r7_var = query_exit_in_memory("M0", &r7_reg, None, &ctrls_caught, &[], None, &opts_var)
            .expect("row 7 variant");
        assert!(r7_var.is_exit_ready());
        assert_eq!(r7_var.due[0].printed_status, "not run (variant: no-GPU)");

        // Row 8: `blocked` -> blocks.
        let mut p8 = mk_part("M0", Status::Blocked);
        p8.open_question = Some("OQ-01".to_owned());
        let r8_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SYN-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M0",
                vec![p8],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r8 = query_exit_in_memory("M0", &r8_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 8");
        assert!(!r8.is_exit_ready());
        assert!(r8.has_blocking_reason("blocked"));

        // Row 9: `no-claim` on a Reality gate -> non-blocking.
        let r9_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SYN-01",
                Kind::Convergence,
                Claim::Reality,
                "M0",
                vec![mk_part("M0", Status::NoClaim)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r9 = query_exit_in_memory("M0", &r9_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 9");
        assert!(r9.is_exit_ready());
        assert_eq!(r9.due[0].printed_status, "no-claim");

        // Row 10: Sibling admission gate (`blocks_exit = false`) in `fail` -> printed, non-blocking.
        let mut g10 = mk_measured_gate(
            "INT-FTUI-01",
            Kind::Admission,
            Claim::Parity,
            "M3",
            vec![mk_part("M3", Status::Fail)],
        );
        g10.blocks_exit = false;
        let r10_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![g10],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r10 = query_exit_in_memory("M3", &r10_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 10");
        assert!(r10.is_exit_ready());
        assert_eq!(r10.due.len(), 1);

        // Row 11: Kill decision due with no outcome -> blocks.
        let r11_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_kill_gate(
                "KILL-SYN-01",
                "M0",
                KillMode::Exit,
                vec![],
                vec![],
                vec![],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r11 = query_exit_in_memory("M0", &r11_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 11");
        assert!(!r11.is_exit_ready());
        assert!(r11.has_blocking_reason("kill-decision-missing"));

        // Row 12: Early pass recorded during M4 satisfies M5 part -> non-blocking.
        let r12_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SYN-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M5",
                vec![mk_part("M4", Status::Pass)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r12 = query_exit_in_memory("M5", &r12_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 12");
        assert!(r12.is_exit_ready());

        // Row 13: Part moved later with no ADR -> blocks `moved-later-without-adr`.
        let r13_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SYN-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M0",
                vec![mk_part("M1", Status::NotRun)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r13 = query_exit_in_memory("M0", &r13_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 13");
        assert!(!r13.is_exit_ready());
        assert!(r13.has_blocking_reason("moved-later-without-adr"));

        // Row 14: Pilot part without result -> blocks `pilot-result-missing`.
        let mut p14 = mk_part("M3", Status::NotRun);
        p14.scope = Some("pilot: PILOT-C-32".to_owned());
        let r14_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-AUGUR-09",
                Kind::Convergence,
                Claim::DesignComparison,
                "M3",
                vec![p14],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let r14 = query_exit_in_memory("M3", &r14_reg, None, &ctrls_caught, &[], None, &opts)
            .expect("row 14");
        assert!(!r14.is_exit_ready());
        assert!(r14.has_blocking_reason("pilot-result-missing"));
        assert_ne!(r14.due[0].printed_status, "pass");
        assert!(r14.due[0].disposition_slot.is_none());
    }

    // ------------------------------------------------------------------------
    // 7. pilot_part_read_from_pilot_record (GATE-AUGUR-09 M3 + PILOT-C-32)
    // ------------------------------------------------------------------------
    #[test]
    fn pilot_part_read_from_pilot_record() {
        let ws = scratch_dir("pilot_part");
        let real_pilots = load_register(&repo_root()).expect("load live pilots.toml");
        let reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![{
                let mut p = mk_part("M3", Status::NotRun);
                p.scope = Some("pilot: PILOT-C-32".to_owned());
                mk_measured_gate(
                    "GATE-AUGUR-09",
                    Kind::Convergence,
                    Claim::DesignComparison,
                    "M3",
                    vec![p],
                )
            }],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };

        // 1. PILOT-C-32 holding NO result -> blocks at M3 with `pilot-result-missing`.
        // Ensure a `PILOT-C-32` record exists even before the Augur pilot bead populates
        // `pilots.toml`, with an empty `results` vec for step 1.
        let mut pilots_empty = real_pilots.clone();
        if let Some(p) = pilots_empty.get_mut("PILOT-C-32") {
            p.results.clear();
        } else {
            let mut syn = pilots_empty
                .pilots
                .first()
                .expect("live pilots.toml must contain at least one pilot record")
                .clone();
            syn.id = "PILOT-C-32".to_owned();
            syn.results.clear();
            pilots_empty.pilots.push(syn);
        }
        let mut anc = BTreeSet::new();
        anc.insert("commit-pilot-01".to_owned());
        let opts = ExitQueryOptions {
            root: Some(&ws),
            exit_commit: Some("commit-exit-01".to_owned()),
            ancestor_commits: Some(anc),
            ..ExitQueryOptions::default()
        };
        let rep_missing = query_exit_in_memory(
            "M3",
            &reg,
            None,
            &Controls::default(),
            &[],
            Some(&pilots_empty),
            &opts,
        )
        .expect("query missing pilot result");
        assert!(!rep_missing.is_exit_ready());
        assert!(rep_missing.has_blocking_reason("pilot-result-missing"));
        assert_ne!(rep_missing.due[0].printed_status, "pass");
        assert!(rep_missing.due[0].disposition_slot.is_none());

        // 2. Result whose receipt is ABSENT from `receipts/pilots/` -> blocks.
        let receipt_body = b"{\"schema\":\"frob.pilot-receipt/1\",\"pilot\":\"PILOT-C-32\"}\n";
        let receipt_hex = hash_blob(receipt_body).to_hex();
        let mut pilots_with_res = pilots_empty;
        let sample_res = PilotResult {
            date: "2026-12-15".to_owned(),
            ledger_seq: Some("1".to_owned()),
            protocol_blake3:
                "blake3:0000000000000000000000000000000000000000000000000000000000000000".to_owned(),
            site: PilotSite::Host,
            environment: "host".to_owned(),
            commands: vec!["pilot".to_owned()],
            values: Vec::new(),
            verdict: PilotStatus::FalsifierRejected,
            limits: Vec::new(),
            receipt: format!("blake3:{receipt_hex}"),
            synthetic: true,
            decisive_note: None,
            bead: None,
            commit: Some("commit-pilot-01".to_owned()),
            hardware_fingerprint: None,
            seed: Some("0".to_owned()),
            archive_revision: None,
            archive_digest: None,
        };
        pilots_with_res
            .get_mut("PILOT-C-32")
            .expect("PILOT-C-32 record must be present")
            .results
            .push(sample_res.clone());
        let rep_absent_file = query_exit_in_memory(
            "M3",
            &reg,
            None,
            &Controls::default(),
            &[],
            Some(&pilots_with_res),
            &opts,
        )
        .expect("query absent receipt file");
        assert!(!rep_absent_file.is_exit_ready());
        assert!(rep_absent_file.has_blocking_reason("pilot-result-missing"));
        assert_ne!(rep_absent_file.due[0].printed_status, "pass");

        // 3. Commit the receipt under `receipts/pilots/<hash>.json` -> non-blocking,
        //    printed `pilot: falsifier-rejected`, counted in M3 convergence, NEVER `pass`!
        let rec_dir = ws.join("receipts/pilots");
        fs::create_dir_all(&rec_dir).expect("mkdir receipts/pilots");
        fs::write(rec_dir.join(format!("{receipt_hex}.json")), receipt_body)
            .expect("write receipt");

        let rep_ok = query_exit_in_memory(
            "M3",
            &reg,
            None,
            &Controls::default(),
            &[],
            Some(&pilots_with_res),
            &opts,
        )
        .expect("query resolving pilot result");
        assert!(
            rep_ok.is_exit_ready(),
            "resolving pilot part must not block: {:?}",
            rep_ok.blocking
        );
        assert_eq!(rep_ok.due[0].printed_status, "pilot: falsifier-rejected");
        assert_ne!(rep_ok.due[0].printed_status, "pass");
        assert!(rep_ok.due[0].disposition_slot.is_none());
        assert_eq!(rep_ok.load_table.convergence[3], 1);
    }

    // ------------------------------------------------------------------------
    // 8. gap_fail_blocks_and_prints_partial (GATE-LEMMA-01 65% vs 80%/50% + ADR move M5->M6)
    // ------------------------------------------------------------------------
    #[test]
    fn gap_fail_blocks_and_prints_partial() {
        let mut p_fail = mk_part("M5", Status::Fail);
        p_fail.measured = "65%".to_owned();
        let g = mk_measured_gate(
            "GATE-LEMMA-01",
            Kind::Convergence,
            Claim::Proof,
            "M5",
            vec![p_fail],
        );
        let kg = mk_kill_gate(
            "KILL-LEMMA",
            "M5",
            KillMode::Exit,
            vec!["GATE-LEMMA-01"],
            vec![],
            vec![mk_decision(
                KillOutcome::NotFired,
                "docs/adr/ADR-TEST-01.md",
                Some("M5"),
            )],
        );
        let mut reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![g, kg],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let ctrls = mk_controls(vec![mk_control(
            "NC-0001",
            "GATE-LEMMA-01",
            Some("sess-reviewer"),
        )]);
        let opts = live_opts();

        let rep_m5 = query_exit_in_memory("M5", &reg, None, &ctrls, &[], None, &opts)
            .expect("query M5 gap fail");
        assert!(!rep_m5.is_exit_ready());
        assert_eq!(rep_m5.due[0].printed_status, "partial");
        assert!(rep_m5.has_blocking_reason("gap-fail-partial"));

        // Move the part to M6 by an ADR amendment -> NOT due at M5, due at M6!
        reg.gates[0].parts[0].milestone = "M6".to_owned();
        reg.amendments.push(Amendment {
            id: "docs/adr/ADR-LEMMA-M6.md".to_owned(),
            gate: "GATE-LEMMA-01".to_owned(),
            field: AmendmentField::Decided,
            old: "M5".to_owned(),
            new: "M6".to_owned(),
            reason: "Move GATE-LEMMA-01 repair cycle to M6 per ADR-LEMMA-M6".to_owned(),
            date: "2026-12-15".to_owned(),
            commit: "commit-abc123".to_owned(),
        });

        let rep_m5_after = query_exit_in_memory("M5", &reg, None, &ctrls, &[], None, &opts)
            .expect("query M5 after ADR move");
        assert!(
            !rep_m5_after
                .due
                .iter()
                .any(|d| d.gate_id == "GATE-LEMMA-01"),
            "GATE-LEMMA-01 must not be due at M5 after ADR move"
        );
        assert!(rep_m5_after.is_exit_ready());

        let rep_m6 = query_exit_in_memory("M6", &reg, None, &ctrls, &[], None, &opts)
            .expect("query M6 after ADR move");
        assert!(
            rep_m6.due.iter().any(|d| d.gate_id == "GATE-LEMMA-01"),
            "GATE-LEMMA-01 must be due at M6"
        );
    }

    // ------------------------------------------------------------------------
    // 9. void_pass_prints_not_run (session == implementer -> `not run` + `self-certified`)
    // ------------------------------------------------------------------------
    #[test]
    fn void_pass_prints_not_run() {
        let mut p = mk_part("M0", Status::Pass);
        p.recorded.session = "sess-same".to_owned();
        p.recorded.implemented_by = "sess-same".to_owned();
        let reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SYN-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M0",
                vec![p],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let ctrls = mk_controls(vec![mk_control(
            "NC-0001",
            "GATE-SYN-01",
            Some("sess-same"),
        )]);
        let rep = query_exit_in_memory("M0", &reg, None, &ctrls, &[], None, &live_opts())
            .expect("query void pass");
        assert!(!rep.is_exit_ready());
        assert_eq!(rep.due[0].printed_status, "not run");
        assert_eq!(
            rep.due[0].blocking_reason.as_deref(),
            Some("self-certified")
        );
        assert!(rep.has_blocking_reason("self-certified"));
    }

    // ------------------------------------------------------------------------
    // 10. no_claim_is_a_record (GATE-HAB-03 no-claim at M5 OK; GATE-FOUNDRY-01 -> load error)
    // ------------------------------------------------------------------------
    #[test]
    fn no_claim_is_a_record() {
        let reg_ok = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-HAB-03",
                Kind::Convergence,
                Claim::Reality,
                "M5",
                vec![mk_part("M5", Status::NoClaim)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let rep = query_exit_in_memory(
            "M5",
            &reg_ok,
            None,
            &Controls::default(),
            &[],
            None,
            &live_opts(),
        )
        .expect("no-claim on Reality gate must load");
        assert!(rep.is_exit_ready());
        assert_eq!(rep.due[0].printed_status, "no-claim");

        let reg_bad = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-FOUNDRY-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M5",
                vec![mk_part("M5", Status::NoClaim)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let err = query_exit_in_memory(
            "M5",
            &reg_bad,
            None,
            &Controls::default(),
            &[],
            None,
            &live_opts(),
        )
        .expect_err("no-claim on non-Reality gate must fail load");
        assert!(
            matches!(err, ExitQueryError::LoadError { ref reason, .. } if reason == "no-claim-on-non-reality"),
            "expected no-claim-on-non-reality load error, got {err:?}"
        );
    }

    // ------------------------------------------------------------------------
    // 11. sibling_gate_never_blocks (INT-FTUI-01 fail at M3 -> listed, not blocking)
    // ------------------------------------------------------------------------
    #[test]
    fn sibling_gate_never_blocks() {
        let mut g = mk_measured_gate(
            "INT-FTUI-01",
            Kind::Admission,
            Claim::Parity,
            "M3",
            vec![mk_part("M3", Status::Fail)],
        );
        g.blocks_exit = false;
        let reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![g],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let rep = query_exit_in_memory(
            "M3",
            &reg,
            None,
            &Controls::default(),
            &[],
            None,
            &live_opts(),
        )
        .expect("query sibling gate");
        assert!(rep.is_exit_ready(), "sibling gate must never block");
        assert!(
            rep.due
                .iter()
                .any(|d| d.gate_id == "INT-FTUI-01" && !d.blocks)
        );
    }

    // ------------------------------------------------------------------------
    // 12. early_pass_allowed (GATE-FOUNDRY-01 pass recorded during M4 satisfies M5)
    // ------------------------------------------------------------------------
    #[test]
    fn early_pass_allowed() {
        let reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-FOUNDRY-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M5",
                vec![mk_part("M4", Status::Pass)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let ctrls = mk_controls(vec![mk_control(
            "NC-0001",
            "GATE-FOUNDRY-01",
            Some("sess-reviewer"),
        )]);
        let rep = query_exit_in_memory("M5", &reg, None, &ctrls, &[], None, &live_opts())
            .expect("query M5 early pass");
        assert!(
            rep.is_exit_ready(),
            "early M4 pass must satisfy M5: {:?}",
            rep.blocking
        );
        assert_eq!(rep.due[0].printed_status, "pass");
    }

    // ------------------------------------------------------------------------
    // 13. variant_not_run_listed (no-GPU variant naming GATE-SPARK-03)
    // ------------------------------------------------------------------------
    #[test]
    fn variant_not_run_listed() {
        let reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SPARK-03",
                Kind::Convergence,
                Claim::Performance,
                "M2",
                vec![mk_part("M2", Status::NotRun)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let opts = live_opts();

        // Without variant -> blocks.
        let rep_blk =
            query_exit_in_memory("M2", &reg, None, &Controls::default(), &[], None, &opts)
                .expect("query without variant");
        assert!(!rep_blk.is_exit_ready());

        // With parsed TOML no-GPU variant -> non-blocking, printed `not run (variant: no-GPU)`.
        let variant_toml = r#"schema = "frob.exit-variant/1"
id = "VAR-M2-NOGPU"
name = "no-GPU"
milestone = "M2"
adr = "docs/adr/ADR-M2-NOGPU.md"

[[gate]]
id = "GATE-SPARK-03"
reason = "GPU hardware absent on M2 host-only exit"
"#;
        let variant =
            VariantRecord::parse_str(variant_toml, "variant.toml").expect("parse variant TOML");
        let mut opts_var = opts;
        opts_var.variant = Some(&variant);
        let rep_var =
            query_exit_in_memory("M2", &reg, None, &Controls::default(), &[], None, &opts_var)
                .expect("query with variant");
        assert!(rep_var.is_exit_ready());
        assert_eq!(rep_var.due[0].printed_status, "not run (variant: no-GPU)");
        assert_eq!(rep_var.variants_excluded.len(), 1);
        let md = render_markdown(&rep_var);
        assert!(md.contains("Variant-Excluded Gates"));
        assert!(md.contains("not run (variant: no-GPU)"));
    }

    // ------------------------------------------------------------------------
    // 14. never_failed_controls_counted (3 controls, 1 with no catch -> count 1)
    // ------------------------------------------------------------------------
    #[test]
    fn never_failed_controls_counted() {
        let ctrls = mk_controls(vec![
            mk_control("NC-0001", "GATE-SYN-01", Some("sess-1")),
            mk_control("NC-0002", "GATE-SYN-01", None),
            mk_control("NC-0003", "GATE-SYN-01", None),
        ]);
        // NC-0002 is caught in control_history.ndjson; NC-0003 has NEVER failed its gate!
        let history = vec![ControlHistoryEntry {
            id: "NC-0002".to_owned(),
            gate: "GATE-SYN-01".to_owned(),
            receipt: "blake3:1111".to_owned(),
            outcome: "caught".to_owned(),
            commit: "commit-abc123".to_owned(),
            session: "sess-1".to_owned(),
            date: "2026-12-15".to_owned(),
        }];
        let reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![mk_measured_gate(
                "GATE-SYN-01",
                Kind::Convergence,
                Claim::KnownAnswer,
                "M0",
                vec![mk_part("M0", Status::NotRun)],
            )],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let rep = query_exit_in_memory("M0", &reg, None, &ctrls, &history, None, &live_opts())
            .expect("query never-failed controls");
        assert_eq!(rep.never_failed_controls_count, 1);
        assert_eq!(rep.never_failed_control_ids, vec!["NC-0003".to_owned()]);
    }

    // ------------------------------------------------------------------------
    // 15. Metamorphic invariance (row permutation, early pass monotonicity),
    //     byte-level determinism, JSON schema validation, and seeded live register
    //     having 9 `not-ready` verdicts with 0 passed rows.
    // ------------------------------------------------------------------------
    #[test]
    fn metamorphic_determinism_and_seeded_live_not_ready() {
        let reg = load_live_register();
        let ms_reg = load_live_milestones();
        let ctrls = Controls::load(&repo_root()).expect("load live controls").0;
        let opts = ExitQueryOptions {
            root: Some(&repo_root()),
            exit_commit: Some("commit-fixed-d0".to_owned()),
            ..ExitQueryOptions::default()
        };

        // Seeded live register: every exit M0..M8 is `not-ready` and 0 rows print as `pass`;
        // GATE-GROUND-10 appears in unscheduled section from M5 onward and never blocks.
        for ms in MilestoneId::ALL {
            let m = ms.as_str();
            let rep = query_exit_in_memory(m, &reg, Some(&ms_reg), &ctrls, &[], None, &opts)
                .expect("query live exit");
            assert_eq!(
                rep.verdict,
                ExitVerdict::NotReady,
                "seeded live register must be not-ready at {m}"
            );
            assert_eq!(
                rep.passed_count(),
                0,
                "seeded live register must print 0 rows as passed at {m}"
            );
            let json_out = render_json(&rep);
            validate_exit_report_json(&json_out).expect("JSON validates against frob.exitreport/1");
            if ms.index() >= 5 {
                assert!(
                    rep.unscheduled
                        .iter()
                        .any(|u| u.gate_id == "GATE-GROUND-10"),
                    "GATE-GROUND-10 must appear in unscheduled at {m}"
                );
                assert!(
                    !rep.blocking.iter().any(|b| b.gate_id == "GATE-GROUND-10"),
                    "GATE-GROUND-10 must never block at {m}"
                );
            }
        }

        // Metamorphic relation 1: reversing (permuting) register rows gives byte-identical MD & JSON!
        let mut permuted = reg.clone();
        permuted.gates.reverse();
        permuted.amendments.reverse();
        let rep_a = query_exit_in_memory("M2", &reg, Some(&ms_reg), &ctrls, &[], None, &opts)
            .expect("query M2 normal");
        let rep_b = query_exit_in_memory("M2", &permuted, Some(&ms_reg), &ctrls, &[], None, &opts)
            .expect("query M2 permuted");
        assert_eq!(render_markdown(&rep_a), render_markdown(&rep_b));
        assert_eq!(render_json(&rep_a), render_json(&rep_b));

        // Metamorphic relation 2: adding a passing early part never turns `exit-ready` into `not-ready`.
        let ctrls_ok = mk_controls(vec![
            mk_control("NC-0001", "GATE-SYN-01", Some("sess-reviewer")),
            mk_control("NC-0002", "GATE-SYN-02", Some("sess-reviewer")),
        ]);
        let g1 = mk_measured_gate(
            "GATE-SYN-01",
            Kind::Convergence,
            Claim::KnownAnswer,
            "M0",
            vec![mk_part("M0", Status::Pass)],
        );
        let base_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![g1.clone()],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let rep_ready =
            query_exit_in_memory("M0", &base_reg, None, &ctrls_ok, &[], None, &live_opts())
                .expect("ready base");
        assert!(rep_ready.is_exit_ready());

        let mut g2 = mk_measured_gate(
            "GATE-SYN-02",
            Kind::Convergence,
            Claim::KnownAnswer,
            "M1",
            vec![mk_part("M0", Status::Pass)],
        );
        g2.controls = vec!["NC-0002".to_owned()];
        let ext_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: vec![g1, g2],
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let rep_ext =
            query_exit_in_memory("M0", &ext_reg, None, &ctrls_ok, &[], None, &live_opts())
                .expect("ready with early pass");
        assert!(rep_ext.is_exit_ready());

        // File-write determinism (same commit -> identical bytes & receipt digest).
        let ws = scratch_dir("write_determinism");
        let w1 = write_exit_report(&ws, &rep_ready).expect("write 1");
        let w2 = write_exit_report(&ws, &rep_ready).expect("write 2");
        assert_eq!(w1.markdown_blake3, w2.markdown_blake3);
        assert_eq!(w1.json_blake3, w2.json_blake3);
        assert_eq!(w1.receipt_blake3, w2.receipt_blake3);
    }

    // ------------------------------------------------------------------------
    // 16. nexar_nine_parts_exit_query (OliveOriole 2026-12-11 review comment)
    //     Exercises all 9 Nexar parts (GATE-WM-01 M0/M1/M2, GATE-WM-02 M6,
    //     GATE-WM-03 M2, GATE-WSP-01 M0, GATE-WSP-02 M0, GATE-WSP-03 M1/M3),
    //     8 proposed dependency edges + M7->M4, independent kill disposition
    //     (KILL-WM-NATIVE via BET-WM-01, KILL-WSP-BRICK via BET-WSP-01),
    //     edge removal -> lost owner path, omitting each part -> exit hold,
    //     stale wrong-milestone PASS, absent controls, wrong receipt class,
    //     and failing conditional bet retaining its stop rule.
    // ------------------------------------------------------------------------
    #[test]
    fn nexar_nine_parts_exit_query() {
        let live = load_live_register();
        let ms_reg = load_live_milestones();

        // 1. Confirm M7 depends on M4 in live milestones.toml!
        let m7 = ms_reg.row(MilestoneId::M7);
        assert!(
            m7.needs.contains(&MilestoneId::M4),
            "M7 must retain dependency on M4"
        );

        // 2. Verify all 9 Nexar parts + independent kill rows are present in live due sets.
        let expected_nine: [(&str, &str, &str); 9] = [
            ("GATE-WM-01", "M0", "UWM-02"),
            ("GATE-WM-01", "M1", "UWM-03"),
            ("GATE-WM-01", "M2", "UWM-04"),
            ("GATE-WM-02", "M6", "UWM-10"),
            ("GATE-WM-03", "M2", "UWM-05"),
            ("GATE-WSP-01", "M0", "UWSP-02"),
            ("GATE-WSP-02", "M0", "UWSP-03"),
            ("GATE-WSP-03", "M1", "UWSP-04"),
            ("GATE-WSP-03", "M3", "BET-WSP-01"),
        ];
        let ctrls_empty = Controls::default();
        let opts_empty = ExitQueryOptions::default();
        for &(gid, ms, owner) in &expected_nine {
            let rep = query_exit_in_memory(
                ms,
                &live,
                Some(&ms_reg),
                &ctrls_empty,
                &[],
                None,
                &opts_empty,
            )
            .expect("query live nexar part");
            let found = rep
                .due
                .iter()
                .find(|d| d.gate_id == gid && d.milestone == ms)
                .unwrap_or_else(|| panic!("expected {gid}@{ms} (owner {owner}) in live due set"));
            assert!(
                found.scope.as_deref().unwrap_or("").contains(owner),
                "expected {gid}@{ms} scope to cite responsible key `{owner}`, got {:?}",
                found.scope
            );
        }
        // Independent kill dispositions: KILL-WM-NATIVE at M6 (BET-WM-01) and KILL-WSP-BRICK at M3.
        let rep_m6 = query_exit_in_memory(
            "M6",
            &live,
            Some(&ms_reg),
            &ctrls_empty,
            &[],
            None,
            &opts_empty,
        )
        .expect("M6 live");
        assert!(rep_m6.kills.iter().any(|k| k.gate_id == "KILL-WM-NATIVE"));
        let rep_m3 = query_exit_in_memory(
            "M3",
            &live,
            Some(&ms_reg),
            &ctrls_empty,
            &[],
            None,
            &opts_empty,
        )
        .expect("M3 live");
        assert!(rep_m3.kills.iter().any(|k| k.gate_id == "KILL-WSP-BRICK"));

        // 3. Proposed dependency edges covering the 9 parts + removing each edge loses owner path.
        let proposed_edges: [(&str, &str); 8] = [
            ("BD-044", "UWM-02"),
            ("BD-044", "UWSP-03"),
            ("BD-147", "UWM-03"),
            ("BD-147", "UWSP-04"),
            ("BD-224", "UWM-04"),
            ("BD-224", "UWM-05"),
            ("BD-319", "BET-WSP-01"),
            ("BD-427", "UWM-10"),
        ];
        // Plus existing UWSP-03 -> UWSP-02 transitive edge and M7 -> M4.
        let reachable = |removed_idx: Option<usize>, from: &str, target: &str| -> bool {
            let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            adj.entry("UWSP-03").or_default().push("UWSP-02");
            adj.entry("M7").or_default().push("M4");
            for (i, &(u, v)) in proposed_edges.iter().enumerate() {
                if removed_idx != Some(i) {
                    adj.entry(u).or_default().push(v);
                }
            }
            let mut visited = BTreeSet::new();
            let mut stack = vec![from];
            while let Some(cur) = stack.pop() {
                if cur == target {
                    return true;
                }
                if visited.insert(cur)
                    && let Some(nxts) = adj.get(cur)
                {
                    stack.extend(nxts.iter().copied());
                }
            }
            false
        };
        let exit_owner_pairs: [(&str, &str); 9] = [
            ("BD-044", "UWM-02"),
            ("BD-044", "UWSP-02"),
            ("BD-044", "UWSP-03"),
            ("BD-147", "UWM-03"),
            ("BD-147", "UWSP-04"),
            ("BD-224", "UWM-04"),
            ("BD-224", "UWM-05"),
            ("BD-319", "BET-WSP-01"),
            ("BD-427", "UWM-10"),
        ];
        for &(exit_bead, owner) in &exit_owner_pairs {
            assert!(
                reachable(None, exit_bead, owner),
                "with all 8 edges, {exit_bead} must reach {owner}"
            );
        }
        for (i, edge) in proposed_edges.iter().enumerate() {
            let any_lost = exit_owner_pairs
                .iter()
                .any(|&(exit_bead, owner)| !reachable(Some(i), exit_bead, owner));
            assert!(
                any_lost,
                "removing proposed edge {edge:?} must lose at least one owner path"
            );
        }

        // 4. With reachable owners, omitting one actual part at a time forces an exit hold
        //    (`not-ready`), including multi-part GATE-WM-01 and GATE-WSP-03!
        let ws = scratch_dir("nexar_nine");
        let good_receipt_body =
            b"{\"schema\":\"frob.gauntlet.receipt/1\",\"claim\":\"known-answer\",\"dirty_tree\":false}\n";
        let good_hex = hash_blob(good_receipt_body).to_hex();
        let wrong_class_body =
            b"{\"schema\":\"frob.gauntlet.receipt/1\",\"claim\":\"performance\",\"dirty_tree\":false}\n";
        let wrong_hex = hash_blob(wrong_class_body).to_hex();
        let rec_dir = ws.join("receipts/gates");
        fs::create_dir_all(&rec_dir).expect("mkdir receipts/gates");
        fs::write(rec_dir.join(format!("{good_hex}.json")), good_receipt_body).expect("write good");
        fs::write(rec_dir.join(format!("{wrong_hex}.json")), wrong_class_body)
            .expect("write wrong");

        let mk_pass = |ms: &str, scope: &str| -> Part {
            let mut p = mk_part(ms, Status::Pass);
            p.scope = Some(scope.to_owned());
            p.receipt = format!("blake3:{good_hex}");
            p.evidence = vec![format!("blake3:{good_hex}")];
            p
        };

        let mut nexar_ctrls = Vec::new();
        let mut nexar_gates = Vec::new();
        for (idx, &(gid, ms, owner)) in expected_nine.iter().enumerate() {
            let cid = format!("NC-{:04}", 800 + idx);
            nexar_ctrls.push(mk_control(&cid, gid, Some("sess-reviewer")));
            if let Some(existing) = nexar_gates.iter_mut().find(|g: &&mut GateRow| g.id == gid) {
                existing.controls.push(cid);
                existing.parts.push(mk_pass(ms, owner));
            } else {
                let mut g = mk_measured_gate(
                    gid,
                    Kind::Convergence,
                    Claim::KnownAnswer,
                    ms,
                    vec![mk_pass(ms, owner)],
                );
                g.controls = vec![cid];
                nexar_gates.push(g);
            }
        }
        let full_nexar_reg = Register {
            schema: "frob.gates/1".to_owned(),
            retired_ids: Vec::new(),
            gates: nexar_gates,
            amendments: Vec::new(),
            fallback_exits: Vec::new(),
            has_register_layer_fields: true,
        };
        let ctrls_nexar = mk_controls(nexar_ctrls);
        let opts_ws = ExitQueryOptions {
            root: Some(&ws),
            exit_commit: Some("commit-abc123".to_owned()),
            baseline_register: Some(&full_nexar_reg),
            ..ExitQueryOptions::default()
        };

        // First confirm the full 9-part Nexar register IS exit-ready at M0, M1, M2, M3, M6.
        for ms in ["M0", "M1", "M2", "M3", "M6"] {
            let rep_ok = query_exit_in_memory(
                ms,
                &full_nexar_reg,
                Some(&ms_reg),
                &ctrls_nexar,
                &[],
                None,
                &opts_ws,
            )
            .expect("query full nexar exit");
            assert!(
                rep_ok.is_exit_ready(),
                "full Nexar register must be exit-ready at {ms}: {:?}",
                rep_ok.blocking
            );
        }

        // Omitting each of the 9 parts one at a time holds its milestone exit (`not-ready`)!
        for &(gid, ms, _owner) in &expected_nine {
            let mut omitted = full_nexar_reg.clone();
            if let Some(g) = omitted.get_mut(gid) {
                g.parts.retain(|p| p.milestone != ms);
            }
            let rep = query_exit_in_memory(
                ms,
                &omitted,
                Some(&ms_reg),
                &ctrls_nexar,
                &[],
                None,
                &opts_ws,
            )
            .expect("query omitted part");
            assert!(
                !rep.is_exit_ready() && rep.has_blocking_reason("moved-later-without-adr"),
                "omitting {gid}@{ms} must hold exit {ms}: {:?}",
                rep.blocking
            );
        }

        // 5. Stale wrong-milestone PASS: GATE-WM-01 passing M0 does NOT pass M1 when M1 is not-run!
        let mut wrong_ms_reg = full_nexar_reg.clone();
        if let Some(wm1) = wrong_ms_reg.get_mut("GATE-WM-01") {
            for p in &mut wm1.parts {
                if p.milestone == "M1" {
                    p.status = Status::NotRun;
                }
            }
        }
        let rep_wrong_ms = query_exit_in_memory(
            "M1",
            &wrong_ms_reg,
            Some(&ms_reg),
            &ctrls_nexar,
            &[],
            None,
            &opts_ws,
        )
        .expect("query wrong-milestone pass");
        assert!(!rep_wrong_ms.is_exit_ready());
        assert!(
            rep_wrong_ms
                .blocking
                .iter()
                .any(|b| b.gate_id == "GATE-WM-01" && b.reason == "not-run")
        );

        // 6. Absent controls -> `pass-without-control`.
        let mut no_ctrl_reg = full_nexar_reg.clone();
        no_ctrl_reg
            .get_mut("GATE-WSP-01")
            .expect("GATE-WSP-01")
            .controls
            .clear();
        let rep_no_ctrl = query_exit_in_memory(
            "M0",
            &no_ctrl_reg,
            Some(&ms_reg),
            &ctrls_nexar,
            &[],
            None,
            &opts_ws,
        )
        .expect("query absent controls");
        assert!(!rep_no_ctrl.is_exit_ready());
        assert!(
            rep_no_ctrl
                .blocking
                .iter()
                .any(|b| b.gate_id == "GATE-WSP-01" && b.reason == "pass-without-control")
        );

        // 7. Wrong receipt class (`performance` receipt cited for `known-answer` gate) -> `wrong-receipt-class`.
        let mut bad_class_reg = full_nexar_reg.clone();
        if let Some(wsp2) = bad_class_reg.get_mut("GATE-WSP-02") {
            wsp2.parts[0].receipt = format!("blake3:{wrong_hex}");
            wsp2.parts[0].evidence = vec![format!("blake3:{wrong_hex}")];
        }
        let rep_bad_class = query_exit_in_memory(
            "M0",
            &bad_class_reg,
            Some(&ms_reg),
            &ctrls_nexar,
            &[],
            None,
            &opts_ws,
        )
        .expect("query wrong receipt class");
        assert!(!rep_bad_class.is_exit_ready());
        assert!(
            rep_bad_class
                .blocking
                .iter()
                .any(|b| b.gate_id == "GATE-WSP-02" && b.reason == "wrong-receipt-class")
        );

        // 8. Failing conditional bet retains its milestone stop rule in the report!
        let mut fail_bet_reg = full_nexar_reg.clone();
        if let Some(wm2) = fail_bet_reg.get_mut("GATE-WM-02") {
            wm2.parts[0].status = Status::Fail;
        }
        let rep_fail_bet = query_exit_in_memory(
            "M6",
            &fail_bet_reg,
            Some(&ms_reg),
            &ctrls_nexar,
            &[],
            None,
            &opts_ws,
        )
        .expect("query failing conditional bet");
        assert!(!rep_fail_bet.is_exit_ready());
        assert!(
            !rep_fail_bet.stop_rule.trim().is_empty(),
            "failing conditional bet exit report must retain milestone stop rule"
        );
    }
}
