#![deny(unsafe_code)]
//! N38a-13. Exercise the public G1 entry point, registry reader, gate and
//! canonical receipt together. Numbers 502–507 are local to this scratch set.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, evaluate_control_default, paired_lower_bound_95,
};
use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, GauntletReceipt, Measured, Milestone,
    Outcome, ReceiptError, RunError, RunOptions, SelectError, Site, Tier, TierRunOutput, TierTable,
    builtins, g1::GATE, read_and_verify_receipt, run_tier, stance,
};
use frob_core::testkit::registry::{Controls, KNOWN_ANSWERS_PATH, KnownAnswers};

#[path = "support/adopted.rs"]
mod adopted;

fn scratch() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("g1-{}-{stamp}-{n}", std::process::id()));
    fs::create_dir_all(root.join("docs/derivations")).unwrap();
    root
}

fn period(_: &mut Ctx) -> Outcome {
    let seconds = std::f64::consts::TAU / 9.81_f64.sqrt();
    Outcome::pass(Measured::exact(
        "pendulum",
        seconds.to_string(),
        "s",
        "period at L=1 m",
    ))
}

fn paired(ctx: &mut Ctx) -> Outcome {
    let a = [2., 4., 6., 8., 10., 12., 14., 16., 18., 20.];
    let b = [3., 6., 9., 12., 15., 18., 21., 24., 27., 30.];
    let value = if ctx.site == Site::Host {
        paired_lower_bound_95(&a, &b).unwrap().to_string()
    } else {
        // Independent exact certificate for KA-807, zero log-ratio variance.
        if a.iter().zip(b).any(|(x, y)| 3. * x != 2. * y) {
            return Outcome::fail("nonconstant ratio");
        }
        "3/2".into()
    };
    Outcome::pass(Measured::exact("paired_95", value, "ratio", "== 1.5"))
}

fn wrong(_: &mut Ctx) -> Outcome {
    let (a, b, c) = builtins::evaluate_docking_grid_exact();
    Outcome::pass(Measured::exact(
        "docking_grid_561",
        format!("{a}/{b}/{}", c - 1),
        "cells",
        "== 344/217/9",
    ))
}

fn check_grid(ctx: &mut Ctx, run: fn(&mut Ctx) -> Outcome) -> ControlRunOutcome {
    use frob_core::testkit::registry::{KaStatus, KnownAnswers, Observed, assert_ka};
    let Outcome::Pass {
        measured: Some(m), ..
    } = run(ctx)
    else {
        return ControlRunOutcome::Stale;
    };
    let (ka, _) = KnownAnswers::load(&ctx.workspace_root).unwrap();
    let row = ka.all().iter().find(|r| r.id == "KA-501").unwrap();
    let counts = ["admitted", "excluded", "boundary"]
        .into_iter()
        .zip(m.value.split('/'))
        .map(|(name, value)| (name.to_string(), value.parse().unwrap()))
        .collect();
    match assert_ka(row, "host", Observed::Counts(counts)).status {
        KaStatus::Fail => ControlRunOutcome::Caught,
        KaStatus::Pass => ControlRunOutcome::Missed,
        KaStatus::Obligation(_) => ControlRunOutcome::Stale,
    }
}

fn mutant(ctx: &mut Ctx) -> ControlRunOutcome {
    check_grid(ctx, wrong)
}
fn clean(ctx: &mut Ctx) -> ControlRunOutcome {
    check_grid(ctx, builtins::run_docking_grid_host)
}

fn entry(id: &'static str, site: Site, run: fn(&mut Ctx) -> Outcome) -> Entry {
    Entry {
        id,
        site,
        run,
        tier: Tier::G1KnownAnswers,
        milestone: Milestone::M1,
        gates: &[GATE],
        controls: &["NC-0001"],
        budget: Budget::DEFAULT,
        target_count: None,
    }
}

#[derive(Default)]
struct Suite {
    entries: Vec<Entry>,
    seventh: Option<bool>,
    drop_derivation: bool,
    missed: bool,
    stale: bool,
}

impl Suite {
    fn six() -> Self {
        Self {
            entries: vec![
                entry(
                    "ka:KA-501@host",
                    Site::Host,
                    builtins::run_docking_grid_host,
                ),
                entry(
                    "ka:KA-502@host",
                    Site::Host,
                    builtins::run_level_series_host,
                ),
                entry("ka:KA-503@host", Site::Host, period),
                entry(
                    "ka:KA-504@host",
                    Site::Host,
                    builtins::run_level_series_host,
                ),
                entry("ka:KA-505@auditor", Site::Auditor, paired),
                entry("ka:KA-505@host", Site::Host, paired),
            ],
            ..Self::default()
        }
    }

    fn bound() -> Self {
        let mut s = Self::six();
        s.entries.push(entry("ka:KA-506@host", Site::Host, paired));
        s
    }

    fn registry(&self, root: &Path) {
        let path = root.join(KNOWN_ANSWERS_PATH);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut data = String::from("schema = \"frob.gauntlet.known-answers/1\"\n");
        for n in 501..=if self.seventh.is_some() { 507 } else { 506 } {
            let deriv = format!("docs/derivations/{n}.md");
            if n != 501 || !self.drop_derivation {
                let key = if n == 507 && self.seventh == Some(true) {
                    "conditional_on = \"BD-031: escape-hatch\"\n"
                } else {
                    ""
                };
                fs::write(
                    root.join(&deriv),
                    format!("+++\nrows = [\"KA-{n}\"]\n{key}+++\nAnalytic fixture {n}.\n"),
                )
                .unwrap();
            }
            let truth = match n {
                501 => r#"kind="counts", value={admitted=344,excluded=217,boundary=9}"#,
                502 | 504 => r#"kind="rational", value="25/501""#,
                503 => r#"kind="real", value="2.0060666807106475""#,
                _ => r#"kind="rational", value="1.5""#,
            };
            let sites = if n == 505 {
                r#""auditor","host""#
            } else {
                r#""host""#
            };
            let tolerance = if n == 503 { "to-set" } else { "exact" };
            let ctrl = if n == 504 {
                r#"text="none stated",nc=[]"#
            } else {
                r#"text="drop the last docking boundary",nc=["NC-0001"]"#
            };
            data.push_str(&format!(
                r#"
[[ka]]
id="KA-{n}"
section="§20.16"
owner="GATE-GAUNT-02"
fixture="analytic-{n}"
case="analytic-{n}"
truth={{ {truth} }}
tolerance={{kind="{tolerance}"}}
tier="G1"
sites=[{sites}]
control={{ {ctrl} }}
derivation="{deriv}"
label="DESIGN"
due="M1"
"#
            ));
        }
        fs::write(path, data).unwrap();
    }

    fn run(&self, filter: &str) -> TierRunOutput {
        let root = scratch();
        self.registry(&root);
        let mut opts = RunOptions::for_scratch(root.clone(), root.join("receipts"));
        opts.filter = Some(filter.into());
        opts.milestone = Milestone::M1;
        let mut table = TierTable::new(Tier::G1KnownAnswers, &self.entries).unwrap();
        if !self.stale {
            table = table.with_controls(&[ControlSpec {
                id: "NC-0001",
                gate: GATE,
                run: if self.missed { clean } else { mutant },
            }]);
        }
        let out = run_tier(&table, &opts).unwrap();
        let (decoded, digest) = read_and_verify_receipt(&out.receipt_path).unwrap();
        assert_eq!(decoded, out.receipt);
        assert_eq!(digest, out.receipt_hash);
        assert_eq!(out.receipt.gates[0].id, GATE);
        out
    }
}

// The receipt writer and reader are independent trust boundaries. Use the
// generic canonical encoder to present a well-formed forgery to the reader.
fn reject_forgery(receipt: &GauntletReceipt) {
    let rejected = |e: ReceiptError| {
        assert!(
            matches!(&e, ReceiptError::InvalidField { field, .. }
            if field == "counts.known_answers"),
            "{e}"
        );
    };
    rejected(receipt.to_canonical_bytes().unwrap_err());
    let bytes = frob_core::canon::to_canonical(receipt).unwrap();
    rejected(GauntletReceipt::from_canonical_bytes(bytes.as_bytes()).unwrap_err());
}

#[test]
fn account_counts() {
    let run = Suite::six().run("due:M1");
    let a = run.receipt.counts.known_answers.unwrap();
    assert_eq!(
        (
            a.due,
            a.eligible,
            a.passed,
            a.failed,
            a.obligations,
            a.unbound
        ),
        (6, 4, 3, 0, 2, 1)
    );
    assert_eq!((a.obligation_tolerance, a.obligation_control), (1, 1));
    assert_eq!(
        (a.controls_run, a.controls_caught, a.controls_missed),
        (1, 1, 0)
    );
    assert_eq!(run.receipt.entries.len(), 7);
    for (name, value) in a.metrics() {
        assert!(run.text_summary.contains(&format!("{name}={value}")));
    }
    let mut tampered = run.receipt;
    tampered.counts.known_answers.as_mut().unwrap().passed += 1;
    reject_forgery(&tampered);
}

#[test]
fn unbound_fails_gate() {
    let run = Suite::six().run("due:M1");
    assert!(run.has_failure);
    assert_eq!(run.receipt.gates[0].line, "fail");
    assert!(
        run.text_summary
            .lines()
            .any(|l| l.contains("ka:KA-506@host") && l.contains("unbound"))
    );
}

#[test]
fn obligation_never_passes() {
    let run = Suite::six().run("ka:KA-503");
    let e = &run.receipt.entries[0];
    assert_eq!(e.outcome, "obligation");
    assert!(e.first_diff.as_ref().unwrap().contains("tolerance"));
    let seconds: f64 = e.measured.as_ref().unwrap().value.parse().unwrap();
    assert!((seconds - 2.0060666807106475).abs() < 1e-12);
    assert_eq!(run.receipt.counts.pass, 0);
}

#[test]
fn control_missed_fails_row() {
    let mut suite = Suite::bound();
    suite.missed = true;
    let run = suite.run("ka:KA-501");
    assert!(run.has_failure);
    let e = &run.receipt.entries[0];
    assert_eq!(e.measured.as_ref().unwrap().value, "344/217/9");
    assert_eq!(e.outcome, "control-missed");
    let a = run.receipt.counts.known_answers.unwrap();
    assert_eq!((a.controls_missed, a.failed, a.passed), (1, 1, 0));
    assert_eq!(run.receipt.gates[0].line, "fail");
    writeln!(
        std::io::stdout(),
        "CAUGHT mutant-not-caught KA-501 control-missed"
    )
    .unwrap();
}

#[test]
fn stale_control_is_not_credit() {
    let mut suite = Suite::six();
    suite.stale = true;
    let run = suite.run("ka:KA-501");
    assert_eq!(run.receipt.controls[0].outcome, ControlRunOutcome::Stale);
    assert!(run.has_failure);
}

#[test]
fn drop_derivation() {
    let mut suite = Suite::bound();
    assert_eq!(suite.run("ka:KA-501").receipt.counts.pass, 1);
    suite.drop_derivation = true;
    let run = suite.run("ka:KA-501");
    let a = run.receipt.counts.known_answers.unwrap();
    assert_eq!(
        (a.obligation_derivation, a.obligations, a.passed),
        (1, 1, 0)
    );
    assert_eq!(run.receipt.entries[0].outcome, "obligation");
    assert_eq!(
        run.receipt.entries[0].measured.as_ref().unwrap().value,
        "344/217/9"
    );
    writeln!(
        std::io::stdout(),
        "CAUGHT drop-derivation KA-501 obligation"
    )
    .unwrap();
}

#[test]
fn widened_tolerance_rejected_before_dispatch() {
    let suite = Suite::six();
    let root = scratch();
    suite.registry(&root);
    let path = root.join(KNOWN_ANSWERS_PATH);
    let widened = fs::read_to_string(&path).unwrap().replacen(
        r#"tolerance={kind="exact"}"#,
        r#"tolerance={kind="abs",value=1000}"#,
        1,
    );
    fs::write(path, widened).unwrap();
    let mut opts = RunOptions::for_scratch(root.clone(), root.join("receipts"));
    opts.filter = Some("due:M1".into());
    let table = TierTable::new(Tier::G1KnownAnswers, &suite.entries).unwrap();
    let err = run_tier(&table, &opts).unwrap_err().to_string();
    assert!(
        err.contains("KA-501") && err.contains("cannot widen"),
        "{err}"
    );
    assert!(!opts.receipts_dir.exists());
}

#[test]
fn wrong_value_overrides_carrier_pass() {
    let mut suite = Suite::bound();
    suite.entries[0].run = wrong;
    let run = suite.run("ka:KA-501");
    assert!(run.has_failure);
    assert_eq!(run.receipt.entries[0].outcome, "fail");
    assert!(run.text_summary.contains("observed=344/217/8"));
}

#[test]
fn two_sites_two_outcomes() {
    let mut suite = Suite::six();
    let run = suite.run("ka:KA-505");
    assert_eq!(run.receipt.counts.known_answers.unwrap().passed, 1);
    let outcomes: Vec<_> = run
        .receipt
        .entries
        .iter()
        .map(|e| (e.site, e.measured.as_ref().unwrap().value.as_str()))
        .collect();
    assert_eq!(outcomes, [(Site::Host, "1.5"), (Site::Auditor, "3/2")]);
    assert_eq!(
        run.text_summary
            .lines()
            .filter(|l| l.contains("ka:KA-505@"))
            .count(),
        2
    );
    let auditor = suite.run("site:auditor");
    assert_eq!(auditor.receipt.entries, run.receipt.entries[1..]);
    assert_eq!(auditor.receipt.gates[0].reduced, Some(true));
    suite.entries.retain(|e| e.site != Site::Auditor);
    let partial = suite.run("ka:KA-505");
    assert!(partial.has_failure);
    assert_eq!(partial.receipt.entries[0].outcome, "pass");
    assert_eq!(partial.receipt.entries[1].outcome, "unbound");
}

#[test]
fn m3_requires_zero_obligations() {
    let suite = Suite::bound();
    let m1 = suite.run("due:M1");
    let m3 = suite.run("due:M3");
    assert_eq!(m1.receipt.counts, m3.receipt.counts);
    assert_eq!(
        m1.receipt
            .counts
            .known_answers
            .unwrap()
            .obligations_due_by_m3,
        2
    );
    assert_eq!(m1.receipt.gates[0].line, "pass");
    assert_eq!(m3.receipt.gates[0].line, "fail");
    assert!(!m1.has_failure && m3.has_failure);
}

#[test]
fn skip_on_required_site_blocks() {
    let mut suite = Suite::bound();
    suite
        .entries
        .iter_mut()
        .find(|e| e.site == Site::Auditor)
        .unwrap()
        .run = |_| Outcome::Skipped {
        why: "auditor unavailable".into(),
    };
    let run = suite.run("due:M1");
    let a = run.receipt.counts.known_answers.unwrap();
    assert_eq!((a.skipped_sites, a.failed, a.unbound), (1, 1, 0));
    assert!(run.has_failure);
}

#[test]
fn conditional_row_not_run() {
    let mut suite = Suite::six();
    suite.seventh = Some(true);
    let closed = suite.run("due:M1");
    let a = closed.receipt.counts.known_answers.unwrap();
    assert_eq!(
        (a.due, a.passed, a.obligations, a.unbound, a.conditional),
        (7, 3, 2, 1, 1)
    );
    assert!(
        closed
            .text_summary
            .contains("not-run: conditional (BD-031: escape-hatch)")
    );
    assert_eq!(
        closed.receipt.gates,
        Suite::six().run("due:M1").receipt.gates
    );
    suite.entries.push(entry("ka:KA-507@host", Site::Host, |_| {
        panic!("conditional ran")
    }));
    assert_eq!(suite.run("due:M1").receipt.entries, closed.receipt.entries);
    suite.entries.pop();
    suite.seventh = Some(false);
    let opened = suite.run("ka:KA-507");
    assert!(opened.has_failure);
    assert_eq!(opened.receipt.entries[0].outcome, "unbound");
}

#[test]
fn order_and_single_row_replay() {
    let mut suite = Suite::six();
    let original = suite.run("due:M1").receipt.without_run_ephemera();
    suite.entries.reverse();
    let reversed = suite.run("due:M1").receipt.without_run_ephemera();
    assert_eq!(original, reversed);
    let singles: Vec<_> = (501..=506)
        .flat_map(|id| suite.run(&format!("ka:KA-{id}")).receipt.entries)
        .collect();
    assert_eq!(original.entries, singles);
    assert_eq!(original.counts, suite.run("ch:20").receipt.counts);
    assert_eq!(
        original.counts,
        suite.run("gate:GATE-GAUNT-02").receipt.counts
    );
}

#[test]
fn forged_gate_and_duplicate_site_rejected() {
    let mut r = Suite::six().run("due:M1").receipt;
    let original = r.to_canonical_bytes().unwrap();
    assert_eq!(
        GauntletReceipt::from_canonical_bytes(original.as_bytes()).unwrap(),
        r
    );
    r.gates[0].line = "pass".to_owned();
    reject_forgery(&r);
    r.gates[0].line = "fail".to_owned();
    r.entries[1] = r.entries[0].clone();
    reject_forgery(&r);
}

#[test]
fn registered_stance_boundaries_and_controls() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let table = stance::extend(builtins::g1_table().unwrap()).unwrap();
    let peers = [stance::extend_parity(builtins::g2_table().unwrap()).unwrap()];
    let mut opts = RunOptions::for_scratch(root, scratch());
    opts.milestone = Milestone::M1;
    opts.filter = Some("gate:GATE-GAUNT-08".into());
    let run = frob_conformance::tiers::runner::run_with_peers(&table, &peers, &opts).unwrap();
    let (decoded, _) = read_and_verify_receipt(&run.receipt_path).unwrap();
    assert_eq!(decoded, run.receipt);
    let stance = decoded
        .entries
        .iter()
        .filter(|e| e.id.starts_with("ka:bd042-ka-"))
        .map(|e| {
            assert_eq!(e.outcome, "pass", "{}", run.text_summary);
            assert!(e.synthetic);
            e.id.as_str()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        stance,
        [
            "ka:bd042-ka-157@auditor",
            "ka:bd042-ka-158@auditor",
            "ka:bd042-ka-159@host",
            "ka:bd042-ka-160@auditor",
            "ka:bd042-ka-624@host",
            "ka:bd042-ka-624@auditor",
            "ka:bd042-ka-625@host",
            "ka:bd042-ka-626@host",
            "ka:bd042-ka-658@host",
        ]
    );
    for nc in ["NC-0431", "NC-0432", "NC-0544", "NC-0545"] {
        let mut controls = decoded.controls.iter().filter(|c| c.id == nc);
        assert_eq!(
            controls.next().unwrap().outcome,
            ControlRunOutcome::Caught,
            "{nc}"
        );
        assert!(controls.next().is_none(), "repeated control {nc}");
    }
    assert!(
        run.text_summary
            .contains("PILOT-PT-01 recorded HiGHS checks")
    );
    opts.filter = Some("ka:KA-779".into());
    let closed = run_tier(&table, &opts).unwrap();
    assert_eq!(closed.receipt.counts.known_answers.unwrap().conditional, 1);
    assert!(closed.text_summary.contains("BD-031: escape-hatch"));
}

#[test]
fn adopted_exact_hosts_reach_milestone_receipts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let (known, _) = KnownAnswers::load(&root).unwrap();
    let table = adopted::extend(builtins::g1_table().unwrap()).unwrap();
    let mut opts = RunOptions::for_scratch(root, scratch());
    for (key, due, nc, marker) in [
        ("KA-845", Milestone::M0, "NC-0563", "(1/2, 1/2, 0)"),
        (
            "KA-838",
            Milestone::M1,
            "NC-0573",
            "45 strata and 324 transitions",
        ),
        (
            "KA-842",
            Milestone::M1,
            "NC-0564",
            "[2%, 100%]; verdict: no preference",
        ),
        ("KA-846", Milestone::M8, "NC-0571", "[1/10, 1]"),
    ] {
        opts.filter = Some(format!("ka:{key}"));
        if due > Milestone::M0 {
            opts.milestone = Milestone::M0;
            assert!(matches!(
                run_tier(&table, &opts),
                Err(RunError::Selection(SelectError::EmptySelection { .. }))
            ));
        }
        opts.milestone = due;
        let run = run_tier(&table, &opts).unwrap();
        let (decoded, _) = read_and_verify_receipt(&run.receipt_path).unwrap();
        assert_eq!(decoded, run.receipt);
        let counts = decoded.counts.known_answers.unwrap();
        assert_eq!(
            (
                counts.due,
                counts.eligible,
                counts.passed,
                counts.controls_missed
            ),
            (1, 1, 1, 0),
            "{}",
            run.text_summary
        );
        let [entry] = decoded.entries.as_slice() else {
            panic!("expected one site on {key}")
        };
        assert_eq!(entry.id, format!("ka:{key}@host"));
        assert_eq!(entry.site, Site::Host);
        assert_eq!(entry.outcome, "pass");
        assert!(entry.synthetic);
        let measured = entry.measured.as_ref().unwrap();
        let row = known.get(key).unwrap();
        assert_eq!(measured.name, row.fixture);
        assert_eq!(Some(measured.value.as_str()), row.truth.value.as_str());
        assert!(measured.value.contains(marker));
        let mut controls = decoded.controls.iter().filter(|c| c.id == nc);
        assert_eq!(controls.next().unwrap().outcome, ControlRunOutcome::Caught);
        assert!(controls.next().is_none());
    }
}

#[test]
fn physical_hosts_measure_both_cards_without_claiming_referee_results() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let (known, _) = KnownAnswers::load(&root).unwrap();
    let table = adopted::extend(builtins::g1_table().unwrap()).unwrap();
    for (key, nc, unit) in [
        ("KA-836", "NC-0572", "W,K,s"),
        ("KA-840", "NC-0574", "mm,N·m"),
    ] {
        let mut opts = RunOptions::for_scratch(root.clone(), scratch());
        opts.milestone = Milestone::M1;
        opts.filter = Some(format!("ka:{key}"));
        let run = run_tier(&table, &opts).unwrap();
        let (decoded, _) = read_and_verify_receipt(&run.receipt_path).unwrap();
        let counts = decoded.counts.known_answers.unwrap();
        assert_eq!(
            (
                counts.due,
                counts.passed,
                counts.unbound,
                counts.controls_missed
            ),
            (1, 0, 1, 0),
            "{}",
            run.text_summary
        );
        assert_eq!(decoded.entries.len(), 2);
        let at = |site| decoded.entries.iter().find(|e| e.site == site).unwrap();
        let host = at(Site::Host);
        assert_eq!(host.outcome, "pass", "{}", run.text_summary);
        assert!(host.synthetic);
        assert_eq!(
            host.determinism,
            Some(frob_core::evidence::DetClass::D0Exact)
        );
        let measured = host.measured.as_ref().unwrap();
        let row = known.get(key).unwrap();
        assert_eq!(measured.name, row.fixture);
        assert_eq!(measured.unit, unit);
        assert_eq!(Some(measured.value.as_str()), row.truth.value.as_str());
        assert_eq!(at(Site::Referee).outcome, "unbound");
        assert!(at(Site::Referee).measured.is_none());
        assert!(
            decoded
                .controls
                .iter()
                .any(|c| c.id == nc && c.outcome == ControlRunOutcome::Caught)
        );
    }
}

#[test]
fn calibration_host_cannot_supply_the_referee_observation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let table = adopted::extend(builtins::g1_table().unwrap()).unwrap();
    let mut opts = RunOptions::for_scratch(root, scratch());
    opts.milestone = Milestone::M3;
    opts.filter = Some("ka:KA-849".into());
    let run = run_tier(&table, &opts).unwrap();
    let (decoded, _) = read_and_verify_receipt(&run.receipt_path).unwrap();
    let counts = decoded.counts.known_answers.unwrap();
    assert_eq!((counts.due, counts.passed, counts.unbound), (1, 0, 1));
    assert_eq!(decoded.entries.len(), 2);
    let at = |site| decoded.entries.iter().find(|e| e.site == site).unwrap();
    assert_eq!(at(Site::Host).outcome, "pass", "{}", run.text_summary);
    assert!(
        at(Site::Host)
            .measured
            .as_ref()
            .unwrap()
            .value
            .contains("(0, −0.01, 0) m")
    );
    assert_eq!(at(Site::Referee).outcome, "unbound");
    assert!(at(Site::Referee).measured.is_none());
    assert!(
        decoded
            .controls
            .iter()
            .any(|c| c.id == "NC-0567" && c.outcome == ControlRunOutcome::Caught)
    );
}

#[test]
fn adopted_shortcuts_must_produce_the_registered_defect() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let (controls, _) = Controls::load(&root).unwrap();
    let config = ControlRunnerConfig::new(root, Milestone::M8);
    for (id, witness) in [
        ("NC-0563", "d/dv₁=[1, 0, 0] vs [1/2, 1/2, 0]"),
        (
            "NC-0564",
            "discarding 98 unresolved trials prefers candidate",
        ),
        (
            "NC-0572",
            "reference at 25 °C 34.08 s, frozen 39.92 s vs 33.49 s",
        ),
        ("NC-0573", "(27, 162) vs (45, 324)"),
        (
            "NC-0574",
            "60/75 mm: torque only [true, true] vs coupled [false, true]",
        ),
        ("NC-0567", "y=1/100 vs -1/100 m"),
        ("NC-0571", "1/20 and 19/20: [true, false] vs [false, true]"),
    ] {
        let mut c = controls.get(id).unwrap().clone();
        let ControlEval::Failed { observed } = evaluate_control_default(&c, &c.gate[0], &config)
        else {
            panic!("{id} did not catch its shortcut")
        };
        assert!(observed.contains(witness), "{observed}");
        c.expect = "mismatch: unrelated shortcut".into();
        assert!(matches!(
            evaluate_control_default(&c, &c.gate[0], &config),
            ControlEval::Stale { .. }
        ));
        c.expect.clone_from(&controls.get(id).unwrap().expect);
        c.target.push_str("_wrong");
        assert!(matches!(
            evaluate_control_default(&c, &c.gate[0], &config),
            ControlEval::Stale { .. }
        ));
    }
}
