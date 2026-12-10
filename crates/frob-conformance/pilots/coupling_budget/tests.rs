#![deny(unsafe_code)]

//! Unit, property, negative-control, metamorphic, and register tests for the `N25e-01`
//! exact-rational coupling-budget pilot (`PILOT-COUPLING-01`, `GATE-AUGUR-25`, `KILL-COUPLING`).
//!
//! Run as `cargo test -p frob-conformance --test pilot_coupling_budget`.
//! Known-answer tags cited: `augur-late-01`, `augur-late-02`.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use frob_conformance::coupling_budget::{
    BudgetMode, KA_TAG_CHAIN, KA_TAG_REVERSAL, PILOT_ID, PROTOCOL_PATH, Rat, append_identical_step,
    evaluate_fixture, fixture_one_ten_step_chain, fixture_zero_reversal, generate_seeded_fixture,
    planted_mean_vs_max_fixture, planted_unpreserved_feature_fixture, r_mul, rat, relabel_states,
    render_pilot_json, render_pilot_report_markdown, run_negative_controls, run_pilot,
    scale_reward, total_variation, validate_fixture,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::pilots::{
    PilotTier, WorkspacePackages, complete as pilots_complete, fundable_bead_in, load_register,
};
use frob_conformance::reasons::workspace_root;
use frob_core::id::hash_blob;

#[test]
fn tv_two_outcome() {
    // Known-answer tag `augur-late-01`: TV of (99/100, 1/100) and (1/100, 99/100) is 49/50.
    let p = [rat(99, 100), rat(1, 100)];
    let q = [rat(1, 100), rat(99, 100)];
    let tv = total_variation(&p, &q);
    assert_eq!(tv, rat(49, 50), "{KA_TAG_REVERSAL}: exact TV must be 49/50");

    let f0 = fixture_zero_reversal();
    assert_eq!(f0.ka_tag.as_deref(), Some(KA_TAG_REVERSAL));
    validate_fixture(&f0, 1000).expect("fixture 0 valid");
    let eval = evaluate_fixture(&f0, BudgetMode::ExactMax);
    assert_eq!(eval.sum_eps, rat(49, 50));
    assert_eq!(eval.p_a, rat(99, 100));
    assert_eq!(eval.chance_lb, rat(1, 100));
    assert_eq!(eval.p_b, rat(1, 100));
    assert_eq!(eval.chance_slack, Rat::zero());
    assert!(!eval.chance_violated);
    assert!(!eval.exp_violated);
    assert_eq!(
        eval.claim_transported,
        Some(false),
        "{KA_TAG_REVERSAL}: claim >= 0.95 must NOT be transported"
    );
}

#[test]
fn tv_identical_is_zero() {
    let p = [rat(1, 10), rat(3, 10), rat(6, 10)];
    assert_eq!(total_variation(&p, &p), Rat::zero());
    let u = [rat(1, 4), rat(1, 4), rat(1, 4), rat(1, 4)];
    assert_eq!(total_variation(&u, &u), Rat::zero());
}

#[test]
fn chain_ten_steps_budget() {
    // Known-answer tag `augur-late-02`: 10 steps at 3/1000 give 3/100, P_A = 99/100,
    // transported bound 24/25 (0.96), exact P_B strictly above 24/25.
    let f1 = fixture_one_ten_step_chain();
    assert_eq!(f1.ka_tag.as_deref(), Some(KA_TAG_CHAIN));
    validate_fixture(&f1, 1000).expect("fixture 1 valid");
    let eval = evaluate_fixture(&f1, BudgetMode::ExactMax);
    assert_eq!(eval.step_eps.len(), 10);
    for (t, eps) in eval.step_eps.iter().enumerate() {
        assert_eq!(
            *eps,
            rat(3, 1000),
            "{KA_TAG_CHAIN}: step {t} budget must be 3/1000"
        );
    }
    assert_eq!(eval.sum_eps, rat(3, 100));
    assert_eq!(eval.p_a, rat(99, 100));
    assert_eq!(eval.chance_lb, rat(24, 25));
    assert!(
        eval.p_b > rat(24, 25),
        "{KA_TAG_CHAIN}: exact P_B ({}) must be >= 24/25",
        eval.p_b
    );
    assert!(!eval.chance_violated);
    assert!(!eval.exp_violated);
}

#[test]
fn bound_is_never_above_truth_on_seed_grid() {
    let report = run_pilot(0, 200, BudgetMode::ExactMax, false, "blake3:test");
    assert_eq!(report.summary.fixture_count, 200);
    assert_eq!(
        report.summary.chance_violations, 0,
        "zero chance-bound violations across 200 fixtures"
    );
    assert_eq!(
        report.summary.expectation_violations, 0,
        "zero expectation-bound violations across 200 fixtures"
    );
    assert_eq!(report.summary.total_violations, 0);
    assert!(!report.summary.falsifier_holds);
    assert_eq!(report.summary.verdict, "falsifier-rejected");
    assert!(report.summary.all_controls_caught);

    for fx in &report.fixtures {
        assert!(
            fx.chance_lb <= fx.p_b,
            "seed {} chance LB {} exceeded exact P_B {}",
            fx.seed,
            fx.chance_lb,
            fx.p_b
        );
        assert!(
            fx.exp_abs_diff <= fx.exp_bound,
            "seed {} |E_B - E_A| {} exceeded B*sum_eps {}",
            fx.seed,
            fx.exp_abs_diff,
            fx.exp_bound
        );
    }

    // Ceiling slack counts must be monotone: count(<0.01) <= count(<0.02) <= count(<0.05) <= 200.
    assert!(report.summary.budget_below_0_01_count <= report.summary.budget_below_0_02_count);
    assert!(report.summary.budget_below_0_02_count <= report.summary.budget_below_0_05_count);
    assert!(report.summary.budget_below_0_05_count <= 200);
    assert!(
        report.summary.budget_below_0_01_count > 0,
        "seeded grid must cover low-budget fixtures (< 0.01) as well as high-budget ones"
    );
    assert!(
        report.summary.budget_below_0_05_count < 200,
        "seeded grid must cover high-budget fixtures (>= 0.05) as well as low-budget ones"
    );
}

#[test]
fn mean_instead_of_max_is_caught() {
    // Planted T=1 two-pair fixture from N25e-01 Test Plan:
    // (a, b) reached with TV=1/2, (a', b') unreached with TV=0; P_A=1, P_B=1/2.
    let fx = planted_mean_vs_max_fixture();
    validate_fixture(&fx, 1000).expect("planted mean-vs-max fixture valid");

    let sound = evaluate_fixture(&fx, BudgetMode::ExactMax);
    assert_eq!(sound.sum_eps, rat(1, 2));
    assert_eq!(sound.p_a, Rat::one());
    assert_eq!(sound.p_b, rat(1, 2));
    assert_eq!(sound.chance_lb, rat(1, 2));
    assert_eq!(sound.chance_slack, Rat::zero());
    assert!(!sound.chance_violated, "exact max holds with equality");

    let mutant = evaluate_fixture(&fx, BudgetMode::MutantMeanOverRelated);
    assert_eq!(mutant.sum_eps, rat(1, 4));
    assert_eq!(mutant.chance_lb, rat(3, 4));
    assert!(
        mutant.chance_violated,
        "mean mutant LB 3/4 > P_B 1/2 must be caught as violation"
    );
}

#[test]
fn universal_label_is_caught() {
    let f0 = fixture_zero_reversal();
    let mutant = evaluate_fixture(&f0, BudgetMode::MutantUniversalZero);
    assert_eq!(mutant.sum_eps, Rat::zero());
    assert_eq!(mutant.chance_lb, rat(99, 100));
    assert_eq!(mutant.p_b, rat(1, 100));
    assert!(
        mutant.chance_violated,
        "universal-label mutant LB 99/100 > P_B 1/100 must be caught"
    );
}

#[test]
fn unpreserved_feature_is_caught() {
    let fx = planted_unpreserved_feature_fixture();
    validate_fixture(&fx, 1000).expect("unpreserved fixture valid");
    assert!(!fx.accept.is_label_preserved());

    let eval = evaluate_fixture(&fx, BudgetMode::ExactMax);
    assert_eq!(eval.sum_eps, Rat::zero());
    assert_eq!(eval.p_a, Rat::one());
    assert_eq!(eval.p_b, Rat::zero());
    assert_eq!(eval.chance_lb, Rat::one());
    assert!(
        eval.chance_violated,
        "unpreserved state feature LB 1 > P_B 0 must be caught"
    );

    let controls = run_negative_controls();
    assert_eq!(controls.len(), 3);
    assert!(controls.iter().all(|c| c.caught && c.violations >= 1));
}

#[test]
fn metamorphic_relations_hold() {
    // 1. State relabelling leaves every number unchanged across diverse seeds.
    for seed in [0u64, 1, 2, 7, 19, 42, 99, 150] {
        let fx = generate_seeded_fixture(seed);
        let na = fx.labels_a.len();
        let nb = fx.labels_b.len();
        // Reverse permutation on S_A and cyclic shift on S_B.
        let perm_a: Vec<usize> = (0..na).rev().collect();
        let perm_b: Vec<usize> = (0..nb).map(|i| (i + 1) % nb).collect();
        let rel = relabel_states(&fx, &perm_a, &perm_b);
        validate_fixture(&rel, 1000).expect("relabelled fixture valid");

        let e1 = evaluate_fixture(&fx, BudgetMode::ExactMax);
        let e2 = evaluate_fixture(&rel, BudgetMode::ExactMax);
        assert_eq!(e1.sum_eps, e2.sum_eps, "seed {seed} relabel sum_eps");
        assert_eq!(e1.p_a, e2.p_a, "seed {seed} relabel p_a");
        assert_eq!(e1.p_b, e2.p_b, "seed {seed} relabel p_b");
        assert_eq!(e1.chance_lb, e2.chance_lb, "seed {seed} relabel chance_lb");
        assert_eq!(e1.e_a, e2.e_a, "seed {seed} relabel e_a");
        assert_eq!(e1.e_b, e2.e_b, "seed {seed} relabel e_b");
        assert_eq!(e1.exp_bound, e2.exp_bound, "seed {seed} relabel exp_bound");
    }

    // 2. Appending a step with identical kernels adds exact 0 to the budget.
    for seed in [0u64, 1, 5, 23, 77] {
        let fx = generate_seeded_fixture(seed);
        let ext = append_identical_step(&fx);
        validate_fixture(&ext, 1000).expect("extended fixture valid");
        let e1 = evaluate_fixture(&fx, BudgetMode::ExactMax);
        let e2 = evaluate_fixture(&ext, BudgetMode::ExactMax);
        assert_eq!(e2.step_eps.last(), Some(&Rat::zero()));
        assert_eq!(
            e1.sum_eps, e2.sum_eps,
            "seed {seed} identical step must add 0 to budget"
        );
    }

    // 3. Scaling reward by c scales E_A, E_B, |E_B - E_A|, and exp_bound by c.
    let c = rat(7, 3);
    for seed in [0u64, 1, 8, 31, 120] {
        let fx = generate_seeded_fixture(seed);
        let scaled = scale_reward(&fx, &c);
        let e1 = evaluate_fixture(&fx, BudgetMode::ExactMax);
        let e2 = evaluate_fixture(&scaled, BudgetMode::ExactMax);
        assert_eq!(e2.e_a, r_mul(&e1.e_a, &c));
        assert_eq!(e2.e_b, r_mul(&e1.e_b, &c));
        assert_eq!(e2.exp_abs_diff, r_mul(&e1.exp_abs_diff, &c));
        assert_eq!(e2.exp_bound, r_mul(&e1.exp_bound, &c));
        assert_eq!(e2.exp_slack, r_mul(&e1.exp_slack, &c));
    }
}

#[test]
fn d0_json_and_report_byte_identical() {
    let r1 = run_pilot(0, 200, BudgetMode::ExactMax, false, "blake3:test");
    let r2 = run_pilot(0, 200, BudgetMode::ExactMax, false, "blake3:test");
    let (j1, h1) = render_pilot_json(&r1);
    let (j2, h2) = render_pilot_json(&r2);
    assert_eq!(j1, j2, "D0 JSON must be byte-identical across runs");
    assert_eq!(h1, h2, "D0 BLAKE3 digest must be identical across runs");

    let m1 = render_pilot_report_markdown(&r1, &h1);
    let m2 = render_pilot_report_markdown(&r2, &h2);
    assert_eq!(m1, m2, "D0 Markdown report must be byte-identical");
}

#[test]
fn pilot_coupling_01_registered_complete_and_fundable() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load live pilots.toml");
    let gates = GateRegistry::load(&root).expect("load live registries/gates.toml");
    let ws = WorkspacePackages::load(&root);

    let rec = reg
        .pilots
        .iter()
        .find(|p| p.id == PILOT_ID)
        .expect("PILOT-COUPLING-01 must exist in pilots.toml");
    assert_eq!(rec.bead, "N25e-01");
    assert_eq!(rec.tier, PilotTier::F);
    assert_eq!(rec.work_package, "WP-66");
    assert_eq!(rec.integrated_gate.as_deref(), Some("GATE-AUGUR-25"));
    assert_eq!(rec.fallback.kill_gate, "KILL-COUPLING");
    assert_eq!(rec.ceiling.value, "none on speed");
    assert_eq!(
        rec.gated_beads,
        vec![
            "N25e-02".to_owned(),
            "N25e-03".to_owned(),
            "N25e-05".to_owned()
        ]
    );
    assert!(gates.is_kill_gate("KILL-COUPLING"));

    // Verify frozen protocol file BLAKE3 matches registration.
    let proto_bytes = fs::read(root.join(PROTOCOL_PATH)).expect("read PILOT-COUPLING-01.md");
    let expected_proto_hex = rec
        .protocol
        .blake3
        .strip_prefix("blake3:")
        .unwrap_or(&rec.protocol.blake3);
    assert_eq!(hash_blob(&proto_bytes).to_hex(), expected_proto_hex);

    // `pilots::complete` must emit zero `gated_beads` warning for PILOT-COUPLING-01.
    let comp = pilots_complete().expect("pilots::complete");
    assert!(
        !comp.warnings.iter().any(|w| w.pilot_id == PILOT_ID),
        "PILOT-COUPLING-01 must not trigger any gated_beads warning: {:?}",
        comp.warnings
    );

    // Verify appended [[pilot.result]] chronology, receipt BLAKE3, report citation, and funding.
    assert!(
        !rec.results.is_empty(),
        "PILOT-COUPLING-01 must carry an appended [[pilot.result]]"
    );
    let res = rec.last_result().expect("last result");
    assert_eq!(res.protocol_blake3, rec.protocol.blake3);
    assert!(res.date >= rec.protocol.frozen);
    let reg_seq: u64 = rec.protocol.ledger_seq.trim().parse().expect("reg seq");
    let res_seq: u64 = res
        .ledger_seq
        .as_deref()
        .expect("res seq")
        .trim()
        .parse()
        .expect("res seq int");
    assert!(res_seq > reg_seq);

    let rcpt_hex = res.receipt.strip_prefix("blake3:").unwrap_or(&res.receipt);
    let rcpt_path = root.join(format!("receipts/pilots/{rcpt_hex}.json"));
    let rcpt_bytes = fs::read(&rcpt_path).expect("read committed coupling-budget receipt");
    assert_eq!(hash_blob(&rcpt_bytes).to_hex(), rcpt_hex);

    // Report must exist and match fresh D0 generation from the pilot.
    let fresh = run_pilot(0, 200, BudgetMode::ExactMax, false, &rec.protocol.blake3);
    let (fresh_json, fresh_hex) = render_pilot_json(&fresh);
    assert_eq!(
        fresh_hex, rcpt_hex,
        "committed receipt must be D0 byte-identical to fresh run"
    );
    assert_eq!(fresh_json.as_bytes(), rcpt_bytes.as_slice());

    let report_path = root.join("docs/pilots/coupling_budget.md");
    let report_text =
        fs::read_to_string(&report_path).expect("read docs/pilots/coupling_budget.md");
    assert_eq!(
        report_text,
        render_pilot_report_markdown(&fresh, &fresh_hex),
        "docs/pilots/coupling_budget.md must match fresh D0 generation"
    );
    assert!(report_text.contains("KILL-COUPLING"));
    assert!(report_text.contains("no violated bound"));

    // All three gated beads (N25e-02, N25e-03, N25e-05) must now be Fundable!
    for bead in ["N25e-02", "N25e-03", "N25e-05"] {
        let funding = fundable_bead_in(&reg, bead, None, Some(&gates), Some(&root), None, &ws);
        assert!(
            funding.fundable,
            "PILOT-COUPLING-01 passing must make {bead} Fundable, got {funding:?}"
        );
    }
}

#[test]
fn cli_binary_end_to_end_and_mutants() {
    let bin = env!("CARGO_BIN_EXE_pilot-coupling-budget");
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = base.join(format!("frob-n25e01-cli-{nanos}"));
    fs::create_dir_all(&dir).expect("create cli scratch dir");

    let json1 = dir.join("run1.json");
    let md1 = dir.join("run1.md");
    let nd1 = dir.join("run1.ndjson");
    let json2 = dir.join("run2.json");
    let md2 = dir.join("run2.md");

    let t0 = Instant::now();
    let out1 = Command::new(bin)
        .args([
            "--seeds",
            "0..200",
            "--assert-sound",
            "--out-json",
            json1.to_str().expect("utf8"),
            "--out-report",
            md1.to_str().expect("utf8"),
            "--ndjson",
            nd1.to_str().expect("utf8"),
        ])
        .output()
        .expect("run pilot-coupling-budget run1");
    let elapsed = t0.elapsed();
    assert!(
        out1.status.success(),
        "run1 must exit 0, stderr={}",
        String::from_utf8_lossy(&out1.stderr)
    );
    assert!(
        elapsed.as_secs() < 60,
        "200-fixture pilot must finish under 60s on one core, took {elapsed:?}"
    );

    let out2 = Command::new(bin)
        .args([
            "--seeds",
            "0..200",
            "--assert-sound",
            "--out-json",
            json2.to_str().expect("utf8"),
            "--out-report",
            md2.to_str().expect("utf8"),
        ])
        .output()
        .expect("run pilot-coupling-budget run2");
    assert!(out2.status.success(), "run2 must exit 0");

    assert_eq!(
        out1.stdout, out2.stdout,
        "CLI summary JSON must be D0 identical"
    );
    assert_eq!(
        fs::read(&json1).expect("read json1"),
        fs::read(&json2).expect("read json2"),
        "pilot_coupling_budget.json must be D0 byte-identical across runs"
    );
    assert_eq!(
        fs::read(&md1).expect("read md1"),
        fs::read(&md2).expect("read md2"),
        "coupling_budget.md must be D0 byte-identical across runs"
    );
    let nd_text = fs::read_to_string(&nd1).expect("read ndjson");
    assert_eq!(
        nd_text.lines().count(),
        200,
        "NDJSON must contain 200 fixture rows"
    );

    // All three negative-control mutants must exit 3 and write violation dumps.
    for mutant in [
        "mean-instead-of-max",
        "universal-label",
        "unpreserved-feature",
    ] {
        let dump_dir = dir.join(format!("dumps-{mutant}"));
        let mj = dir.join(format!("{mutant}.json"));
        let mr = dir.join(format!("{mutant}.md"));
        let mn = dir.join(format!("{mutant}.ndjson"));
        let mout = Command::new(bin)
            .args([
                "--seeds",
                "0..10",
                "--mutant",
                mutant,
                "--assert-sound",
                "--out-json",
                mj.to_str().expect("utf8"),
                "--out-report",
                mr.to_str().expect("utf8"),
                "--ndjson",
                mn.to_str().expect("utf8"),
                "--dump-dir",
                dump_dir.to_str().expect("utf8"),
            ])
            .output()
            .expect("run mutant");
        assert_eq!(
            mout.status.code(),
            Some(3),
            "mutant {mutant} must exit 3 under --assert-sound, stdout={}, stderr={}",
            String::from_utf8_lossy(&mout.stdout),
            String::from_utf8_lossy(&mout.stderr)
        );
        let dumps: Vec<_> = fs::read_dir(&dump_dir)
            .expect("dump dir must exist")
            .filter_map(Result::ok)
            .collect();
        assert!(
            !dumps.is_empty(),
            "mutant {mutant} must emit at least one violation fixture dump"
        );
    }

    // --dump-dir must still write violation dumps when --ndjson, --out-json, and --out-report are omitted,
    // without creating default clean-run JSON/report files in the working directory.
    let mutant_cwd = dir.join("mutant-cwd");
    let dump_only_dir = dir.join("dumps-no-ndjson");
    fs::create_dir_all(&mutant_cwd).expect("create mutant cwd");
    let mout = Command::new(bin)
        .current_dir(&mutant_cwd)
        .args([
            "--seeds",
            "0..2",
            "--mutant",
            "universal-label",
            "--assert-sound",
            "--dump-dir",
            dump_only_dir.to_str().expect("utf8"),
        ])
        .output()
        .expect("run mutant without ndjson");
    assert_eq!(mout.status.code(), Some(3));
    let dump_only_files: Vec<_> = fs::read_dir(&dump_only_dir)
        .expect("dump_only_dir must exist even without --ndjson")
        .filter_map(Result::ok)
        .collect();
    assert!(
        !dump_only_files.is_empty(),
        "--dump-dir must write dumps even when --ndjson is omitted"
    );
    assert!(
        !mutant_cwd.join("pilot_coupling_budget.json").exists()
            && !mutant_cwd.join("docs/pilots/coupling_budget.md").exists(),
        "mutant runs without explicit --out-json/--out-report must not write default clean-run outputs"
    );
}

#[test]
fn cli_seeds_only_writes_default_json_and_report_and_no_write_suppresses() {
    let bin = env!("CARGO_BIN_EXE_pilot-coupling-budget");
    let root = workspace_root();
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let ac1_cwd = base.join(format!("frob-n25e01-ac1-{nanos}"));
    let no_write_cwd = base.join(format!("frob-n25e01-nowrite-{nanos}"));
    fs::create_dir_all(&ac1_cwd).expect("create ac1 cwd");
    fs::create_dir_all(&no_write_cwd).expect("create no_write cwd");

    // AC1: seeds-only invocation writes both default outputs in <60s on one core.
    let t0 = Instant::now();
    let ac1 = Command::new(bin)
        .current_dir(&ac1_cwd)
        .args(["--seeds", "0..200"])
        .output()
        .expect("run seeds-only pilot-coupling-budget");
    let elapsed = t0.elapsed();
    assert!(
        ac1.status.success(),
        "seeds-only command must exit 0, stderr={}",
        String::from_utf8_lossy(&ac1.stderr)
    );
    assert!(
        elapsed.as_secs() < 60,
        "seeds-only 200-fixture run must finish under 60s, took {elapsed:?}"
    );

    let default_json = ac1_cwd.join("pilot_coupling_budget.json");
    let default_report = ac1_cwd.join("docs/pilots/coupling_budget.md");
    assert!(
        default_json.is_file(),
        "seeds-only run must write pilot_coupling_budget.json"
    );
    assert!(
        default_report.is_file(),
        "seeds-only run must write docs/pilots/coupling_budget.md"
    );

    let reg = load_register(&root).expect("load pilots.toml");
    let rec = reg
        .pilots
        .iter()
        .find(|p| p.id == PILOT_ID)
        .expect("PILOT-COUPLING-01");
    let rcpt_hex = rec
        .last_result()
        .expect("last result")
        .receipt
        .strip_prefix("blake3:")
        .expect("blake3 prefix");
    let committed_json = fs::read(root.join(format!("receipts/pilots/{rcpt_hex}.json")))
        .expect("read committed receipt");
    let committed_report =
        fs::read(root.join("docs/pilots/coupling_budget.md")).expect("read committed report");
    assert_eq!(
        fs::read(&default_json).expect("read default json"),
        committed_json,
        "seeds-only pilot_coupling_budget.json must be D0 byte-identical to committed receipt"
    );
    assert_eq!(
        fs::read(&default_report).expect("read default report"),
        committed_report,
        "seeds-only docs/pilots/coupling_budget.md must be D0 byte-identical to tracked report"
    );

    // --no-write must suppress both default outputs as well as optional --dump-dir / --ndjson.
    let no_write_nd = no_write_cwd.join("should_not_exist.ndjson");
    let no_write_dumps = no_write_cwd.join("should_not_exist_dumps");
    let nw = Command::new(bin)
        .current_dir(&no_write_cwd)
        .args([
            "--seeds",
            "0..10",
            "--no-write",
            "--ndjson",
            no_write_nd.to_str().expect("utf8"),
            "--dump-dir",
            no_write_dumps.to_str().expect("utf8"),
        ])
        .output()
        .expect("run pilot-coupling-budget --no-write");
    assert!(
        nw.status.success(),
        "--no-write must exit 0, stderr={}",
        String::from_utf8_lossy(&nw.stderr)
    );
    assert!(
        !no_write_cwd.join("pilot_coupling_budget.json").exists(),
        "--no-write must not create pilot_coupling_budget.json"
    );
    assert!(
        !no_write_cwd.join("docs/pilots/coupling_budget.md").exists(),
        "--no-write must not create docs/pilots/coupling_budget.md"
    );
    assert!(
        !no_write_nd.exists() && !no_write_dumps.exists(),
        "--no-write must not create --ndjson or --dump-dir files"
    );

    // Mutant run under --no-write: violations DO occur (fixture 0 under universal-label),
    // yet --no-write must suppress explicit --out-json, --out-report, --ndjson, AND --dump-dir.
    let no_write_mut_cwd = base.join(format!("frob-n25e01-nowrite-mut-{nanos}"));
    fs::create_dir_all(&no_write_mut_cwd).expect("create no_write_mut cwd");
    let mut_out_json = no_write_mut_cwd.join("explicit_out.json");
    let mut_out_report = no_write_mut_cwd.join("explicit_out.md");
    let mut_nd = no_write_mut_cwd.join("explicit_out.ndjson");
    let mut_dumps = no_write_mut_cwd.join("explicit_dumps");
    let nw_mut = Command::new(bin)
        .current_dir(&no_write_mut_cwd)
        .args([
            "--seeds",
            "0..2",
            "--mutant",
            "universal-label",
            "--assert-sound",
            "--no-write",
            "--out-json",
            mut_out_json.to_str().expect("utf8"),
            "--out-report",
            mut_out_report.to_str().expect("utf8"),
            "--ndjson",
            mut_nd.to_str().expect("utf8"),
            "--dump-dir",
            mut_dumps.to_str().expect("utf8"),
        ])
        .output()
        .expect("run mutant pilot-coupling-budget --no-write");
    assert_eq!(
        nw_mut.status.code(),
        Some(3),
        "mutant --assert-sound --no-write must still exit 3 on violation, stderr={}",
        String::from_utf8_lossy(&nw_mut.stderr)
    );
    assert!(
        !mut_out_json.exists()
            && !mut_out_report.exists()
            && !mut_nd.exists()
            && !mut_dumps.exists()
            && !no_write_mut_cwd.join("pilot_coupling_budget.json").exists()
            && !no_write_mut_cwd
                .join("docs/pilots/coupling_budget.md")
                .exists(),
        "--no-write must suppress all explicit and default writes even when violations occur"
    );
}

#[test]
fn validate_fixture_rejects_malformed_inputs() {
    let base = fixture_zero_reversal();
    assert!(validate_fixture(&base, 1000).is_ok());

    // Both init_a and init_b out of bounds simultaneously must be rejected (not None == None).
    let mut oob_inits = base.clone();
    oob_inits.init_a = 99;
    oob_inits.init_b = 99;
    assert!(validate_fixture(&oob_inits, 1000).is_err());

    // Label index >= num_labels must be rejected.
    let mut bad_label = base.clone();
    bad_label.labels_a[0] = bad_label.num_labels;
    assert!(validate_fixture(&bad_label, 1000).is_err());

    // Wrong reward step_weights length must be rejected before exact_expected_reward can panic.
    let mut short_weights = base.clone();
    short_weights.reward.step_weights.pop();
    assert!(validate_fixture(&short_weights, 1000).is_err());

    // Non-positive max_den must be rejected.
    assert!(validate_fixture(&base, 0).is_err());
}

#[test]
#[should_panic(expected = "bijection")]
fn relabel_states_rejects_non_bijection() {
    let base = fixture_zero_reversal();
    let _ = relabel_states(&base, &[0, 0, 1], &[0, 1, 2]);
}
