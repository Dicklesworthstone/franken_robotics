#![forbid(unsafe_code)]

//! End-to-end verb-level tests for all six `mission.*` verbs (`RC2-24`, `BD-129`, `BD-130`,
//! `BD-133`, `BD-135`, `BD-140`):
//! - Acceptance 1: KA-023, 025, 026, 036, 098, 099, 103, 105, 205, 224 + stance `3/14 m`
//! - Acceptance 2: `frob-cert` offline verification accepts every emitted certificate and
//!   rejects 20 single-field mutations across `finite-game`, `alias-pair`, `lp-primal`, `lp-farkas`
//! - Acceptance 3: Reversing quantifiers flips the answer and changes `quantifier_echo`
//! - Acceptance 4: Both templates answer well under 10 s
//! - All three negative controls + budget stop + idempotency + out-of-range refusals

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_cert::audit_bytes_with_query;
use frob_cert::limits::COMPILED_LIMITS;
use frob_core::evidence::EvidenceClass;
use frob_core::proof::Ratio;
use frob_lemma::bundle::docking::{
    DockingBundleInput, DockingContext, DockingGame, ThresholdPolicy, write_docking_bundle,
};
use frob_verbs::dispatch::{
    CommonArgs, Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request,
};
use frob_verbs::envelope::{Tree, embedded_registry};
use frob_verbs::handlers::handler_table;
use frob_verbs::registry::{VERBS, lookup_input_schema};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("frob-mission-verbs-{tag}-{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn dispatch() -> InProcess {
    let registry = embedded_registry().expect("embedded refusal registry");
    let mut schemas = BTreeMap::new();
    for entry in &VERBS {
        if let Some(raw) = lookup_input_schema(entry.name) {
            schemas.insert(
                entry.name.to_owned(),
                InputSchema::compile_for(entry, raw, registry).expect("compile verb schema"),
            );
        }
    }
    InProcess::new(
        Pipeline::new(VERBS.to_vec(), schemas, registry.clone()),
        handler_table(),
    )
    .with_store_path(temp_dir("meter").join("ledger.db"))
}

fn call(d: &InProcess, verb: &str, args: Tree, key: Option<&str>) -> Tree {
    let mut req = Request::new(verb, args);
    if let Some(k) = key {
        req = req.with_common(CommonArgs {
            idempotency_key: Some(k.to_owned()),
            ..CommonArgs::default()
        });
    }
    let (_, env) = d
        .submit(&DispatchCx::new(), &req)
        .unwrap()
        .into_parts()
        .unwrap();
    env.tree().clone()
}

fn obj<const N: usize>(entries: [(&str, Tree); N]) -> Tree {
    Tree::Obj(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn s(v: &str) -> Tree {
    Tree::Str(v.to_owned())
}

fn str_arr(items: &[&str]) -> Tree {
    Tree::Arr(items.iter().map(|x| s(x)).collect())
}

fn verify_all_certificates(synth_env: &Tree) -> Vec<(String, PathBuf, PathBuf)> {
    assert_eq!(synth_env.get("ok").and_then(Tree::as_bool), Some(true));
    let res = synth_env.get("result").unwrap();
    assert_eq!(
        res.get("all_certificates_verified").and_then(Tree::as_bool),
        Some(true)
    );
    let certs = res.get("certificates").and_then(Tree::as_array).unwrap();
    let mut out = Vec::new();
    for c in certs {
        let kind = c.get("kind").and_then(Tree::as_str).unwrap().to_owned();
        let bp = PathBuf::from(c.get("bundle_path").and_then(Tree::as_str).unwrap());
        let qp = PathBuf::from(c.get("query_path").and_then(Tree::as_str).unwrap());
        let b_bytes = fs::read(&bp).unwrap();
        let q_bytes = fs::read(&qp).unwrap();
        let report = audit_bytes_with_query(&b_bytes, Some(&q_bytes), COMPILED_LIMITS, false);
        assert!(
            report.verdict.is_accept(),
            "offline frob-cert rejected emitted {kind} certificate {}: {:?}",
            bp.display(),
            report.verdict
        );
        out.push((kind, bp, qp));
    }
    out
}

fn new_and_synth(
    d: &InProcess,
    dir: &Path,
    tag: &str,
    template: &str,
    sets: &[&str],
    key: &str,
) -> (PathBuf, Tree) {
    let mpath = dir.join(format!("{tag}.fmission"));
    let new_env = call(
        d,
        "mission.new",
        obj([
            ("template", s(template)),
            ("set", str_arr(sets)),
            ("out", s(mpath.to_str().unwrap())),
        ]),
        None,
    );
    assert_eq!(
        new_env.get("ok").and_then(Tree::as_bool),
        Some(true),
        "mission.new failed for {tag}: {new_env:?}"
    );

    let chk_env = call(
        d,
        "mission.check",
        obj([("mission", s(mpath.to_str().unwrap()))]),
        None,
    );
    assert_eq!(chk_env.get("ok").and_then(Tree::as_bool), Some(true));

    let out_dir = dir.join(format!("store-{tag}"));
    let synth_env = call(
        d,
        "mission.synthesize",
        obj([
            ("mission", s(mpath.to_str().unwrap())),
            ("out_dir", s(out_dir.to_str().unwrap())),
        ]),
        Some(key),
    );
    (mpath, synth_env)
}

fn synth_args(path: &Path, store: &Path) -> Tree {
    obj([
        ("mission", s(path.to_str().unwrap())),
        ("out_dir", s(store.to_str().unwrap())),
    ])
}

fn assert_replay(first: &Tree, replay: &Tree, class: &str) {
    assert_eq!(first.get("ok"), Some(&Tree::Bool(true)), "{first:?}");
    assert_eq!(replay.get("ok"), Some(&Tree::Bool(true)), "{replay:?}");
    assert_ne!(first.get("idempotent_replay"), Some(&Tree::Bool(true)));
    assert_eq!(replay.get("idempotent_replay"), Some(&Tree::Bool(true)));
    let evidence = first.get("evidence").unwrap();
    assert_eq!(evidence.get("class").and_then(Tree::as_str), Some(class));
    assert_eq!(replay.get("evidence"), Some(evidence));
    let expected = first.get("result").unwrap();
    assert_eq!(
        expected.get("replayed_idempotent"),
        Some(&Tree::Bool(false))
    );
    assert_eq!(
        expected.get("all_certificates_verified"),
        Some(&Tree::Bool(class == "Certified"))
    );
    let actual = replay.get("result").unwrap();
    assert_eq!(actual.get("replayed_idempotent"), Some(&Tree::Bool(true)));
    assert_eq!(
        actual.as_object().unwrap().len(),
        expected.as_object().unwrap().len()
    );
    for (key, value) in expected.as_object().unwrap() {
        if key != "replayed_idempotent" {
            assert_eq!(actual.get(key), Some(value), "changed answer field {key}");
        }
    }
    for name in ["wall_ms", "cpu_core_s", "gpu_s"] {
        assert_eq!(
            replay.get("cost").unwrap().get(name).and_then(Tree::as_f64),
            Some(0.0),
            "{name}"
        );
    }
}

fn assert_mission_refusal(env: &Tree, code: &str) {
    assert_eq!(env.get("ok"), Some(&Tree::Bool(false)), "{env:?}");
    assert_eq!(
        env.get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Tree::as_str),
        Some(code),
        "{env:?}"
    );
    assert_ne!(env.get("idempotent_replay"), Some(&Tree::Bool(true)));
}

#[test]
fn exact_retries_preserve_audited_evidence_without_writes_or_admission() {
    let dir = temp_dir("replay");
    let ledger = dir.join("ledger.db");
    let d = dispatch().with_store_path(&ledger);
    for (tag, template, parameter) in [
        ("dock", "docking", "reading_error=1/4"),
        ("alias", "docking", "reading_error=5/16"),
        ("stance", "stance", "half_width=1/6..3/10"),
    ] {
        let (path, first) = new_and_synth(&d, &dir, tag, template, &[parameter], tag);
        let certs = verify_all_certificates(&first);
        assert!(!certs.is_empty());
        let store = dir.join(format!("store-{tag}"));
        let result = first.get("result").unwrap();
        let answer = PathBuf::from(result.get("answer_path").unwrap().as_str().unwrap());
        let mut files = vec![answer];
        files.extend(
            fs::read_dir(store.join("keys"))
                .unwrap()
                .map(|e| e.unwrap().path()),
        );
        for (_, bundle, query) in certs {
            files.extend([bundle, query]);
        }
        // Backdate even byte-identical files to expose a silent solver re-run.
        for path in &files {
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000))
                .unwrap();
        }
        let snapshot = || {
            files
                .iter()
                .map(|p| {
                    (
                        fs::metadata(p).unwrap().modified().unwrap(),
                        fs::read(p).unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let before = snapshot();
        #[cfg(feature = "meter")]
        let meter_state = || {
            (
                frob_verbs::envelope_meter::Meter::at(&ledger)
                    .total("adhoc")
                    .unwrap()
                    .rows,
                frob_chronicle::m0::open(&ledger)
                    .unwrap()
                    .latest_commit_seq()
                    .unwrap()
                    .as_u64(),
            )
        };
        #[cfg(feature = "meter")]
        let admitted = meter_state();
        for _ in 0..2 {
            let replay = call(
                &d,
                "mission.synthesize",
                synth_args(&path, &store),
                Some(tag),
            );
            assert_replay(&first, &replay, "Certified");
            verify_all_certificates(&replay);
        }
        assert_eq!(snapshot(), before, "{tag} rewrote stored evidence");
        #[cfg(feature = "meter")]
        {
            assert!(admitted.0 > 0);
            assert_eq!(meter_state(), admitted);
        }
    }
}

#[test]
fn replay_distinguishes_empty_and_partly_certified_budgets() {
    let d = dispatch();
    let dir = temp_dir("replay-budget");
    let (path, full) = new_and_synth(
        &d,
        &dir,
        "budget",
        "stance",
        &["half_width=1/6..3/10"],
        "full",
    );
    verify_all_certificates(&full);
    let store = dir.join("store-budget");
    for (budget, key, class) in [(0, "none", "Estimated"), (10, "partial", "Certified")] {
        let args = obj([
            ("mission", s(path.to_str().unwrap())),
            ("out_dir", s(store.to_str().unwrap())),
            ("budget_steps", Tree::Num(budget.to_string())),
        ]);
        let synth = |key| call(&d, "mission.synthesize", args.clone(), Some(key));
        assert_mission_refusal(&synth("full"), "FROB-REF-803");
        let first = synth(key);
        let r = first.get("result").unwrap();
        assert_eq!(r.get("budget_exhausted"), Some(&Tree::Bool(true)));
        assert!(!r.get("undecided").unwrap().as_array().unwrap().is_empty());
        assert_eq!(
            r.get("certificates")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty(),
            budget == 0
        );
        assert_ne!(
            r.get("answer_id"),
            full.get("result").unwrap().get("answer_id")
        );
        assert_replay(&first, &synth(key), class);
    }
    assert_replay(
        &full,
        &call(
            &d,
            "mission.synthesize",
            synth_args(&path, &store),
            Some("full"),
        ),
        "Certified",
    );
}

#[test]
fn replay_rejects_changed_or_missing_proofs_and_answer() {
    let d = dispatch();
    let dir = temp_dir("replay-tamper");
    let (path, first) = new_and_synth(&d, &dir, "fg", "docking", &["reading_error=1/4"], "fg");
    let (_, other) = new_and_synth(&d, &dir, "other", "docking", &["reading_error=0"], "other");
    let (_, bundle, query) = verify_all_certificates(&first).pop().unwrap();
    let (_, other_bundle, other_query) = verify_all_certificates(&other).pop().unwrap();
    let store = dir.join("store-fg");
    let retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&path, &store),
            Some("fg"),
        )
    };
    let answer = PathBuf::from(
        first
            .get("result")
            .unwrap()
            .get("answer_path")
            .unwrap()
            .as_str()
            .unwrap(),
    );
    let original_answer = fs::read_to_string(&answer).unwrap();
    let original_bundle = fs::read_to_string(&bundle).unwrap();
    let original_query = fs::read(&query).unwrap();
    let changed = original_bundle.replacen(r#""probe":"5/8""#, r#""probe":"1/2""#, 1);
    assert_ne!(original_bundle, changed);
    fs::write(&bundle, changed).unwrap();
    let rejected = retry();
    assert_mission_refusal(&rejected, "FROB-REF-819");
    assert!(
        rejected
            .get("refusal")
            .unwrap()
            .get("message")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("offline auditor")
    );

    // This other pair really passes the offline auditor, for a different
    // game with the same model and proof kind. It cannot replace ours.
    fs::copy(&other_bundle, &bundle).unwrap();
    fs::copy(&other_query, &query).unwrap();
    assert_mission_refusal(&retry(), "FROB-REF-819");
    fs::write(&bundle, &original_bundle).unwrap();
    assert_mission_refusal(&retry(), "FROB-REF-819");
    fs::write(&query, &original_query).unwrap();
    assert_replay(&first, &retry(), "Certified");

    let wrong = original_answer.replacen(r#""steps_used":3"#, r#""steps_used":2"#, 1);
    assert_ne!(wrong, original_answer);
    fs::write(&answer, wrong).unwrap();
    assert_mission_refusal(&retry(), "FROB-REF-819");
    fs::write(&answer, &original_answer).unwrap();
    for file in [&query, &bundle, &answer] {
        let saved = file.with_extension("saved");
        fs::rename(file, &saved).unwrap();
        assert_mission_refusal(&retry(), "FROB-REF-819");
        assert!(!file.exists(), "replay regenerated {}", file.display());
        fs::rename(saved, file).unwrap();
    }
    assert_replay(&first, &retry(), "Certified");
}

#[test]
fn replay_refuses_misdirected_receipts_and_unbacked_verification_flags() {
    use frob_core::id::hash_blob;
    let d = dispatch();
    let dir = temp_dir("replay-identity");
    let (path, first) = new_and_synth(
        &d,
        &dir,
        "none",
        "docking",
        &["gains=1,3/2,2", "reading_error=0"],
        "none",
    );
    let (_, other) = new_and_synth(
        &d,
        &dir,
        "other",
        "docking",
        &["reading_error=1/4"],
        "other",
    );
    let store = dir.join("store-none");
    let retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&path, &store),
            Some("none"),
        )
    };
    assert_replay(&first, &retry(), "Estimated");
    let receipt = fs::read_dir(store.join("keys"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let raw = fs::read_to_string(&receipt).unwrap();
    let path_of = |env: &Tree| {
        env.get("result")
            .unwrap()
            .get("answer_path")
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    };
    let answer = path_of(&first);
    let foreign = path_of(&other);
    let misdirected = raw.replace(&answer, &foreign);
    for broken in [
        misdirected,
        raw.replace(r#""key":"none""#, r#""key":"other""#),
        raw.replace("answer_digest", "obsolete_digest"),
        "{".to_owned(),
    ] {
        assert_ne!(broken, raw);
        fs::write(&receipt, broken).unwrap();
        assert_mission_refusal(&retry(), "FROB-REF-819");
    }

    // Even if someone updates the receipt hash along with the claim, a
    // Boolean cannot stand in for audited evidence.
    let stored = fs::read_to_string(&answer).unwrap();
    let edited = stored.replace(
        r#""all_certificates_verified":false"#,
        r#""all_certificates_verified":true"#,
    );
    assert_ne!(stored, edited);
    let updated = raw.replace(
        &hash_blob(stored.as_bytes()).to_hex(),
        &hash_blob(edited.as_bytes()).to_hex(),
    );
    assert_ne!(updated, raw);
    fs::write(&answer, edited).unwrap();
    fs::write(&receipt, updated).unwrap();
    assert_mission_refusal(&retry(), "FROB-REF-819");
}

#[test]
fn replay_requires_distinct_stance_endpoints_even_with_a_matching_receipt() {
    use frob_core::id::hash_blob;
    let d = dispatch();
    let dir = temp_dir("replay-endpoints");
    let (path, first) = new_and_synth(&d, &dir, "st", "stance", &["half_width=1/6..3/10"], "st");
    let store = dir.join("store-st");
    let result = first.get("result").unwrap();
    let answer = result.get("answer_path").unwrap().as_str().unwrap();
    let records = result.get("certificates").unwrap().as_array().unwrap();
    let lo = records[0].to_canonical().unwrap();
    let hi = records[1].to_canonical().unwrap();
    let lo_id = records[0].get("cell_id").unwrap().as_str().unwrap();
    let hi_id = records[1].get("cell_id").unwrap().as_str().unwrap();
    assert!(lo_id.ends_with("-lo") && hi_id.ends_with("-hi"));

    // Both copies would audit successfully in isolation. Together they
    // leave the upper endpoint of the reported interval unproved.
    let original = fs::read_to_string(answer).unwrap();
    let edited = original
        .replace(hi.as_str(), lo.as_str())
        .replace(hi_id, lo_id);
    assert_eq!(edited.matches(lo.as_str()).count(), 2);
    let receipt = fs::read_dir(store.join("keys"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let raw = fs::read_to_string(&receipt).unwrap();
    let updated = raw.replace(
        &hash_blob(original.as_bytes()).to_hex(),
        &hash_blob(edited.as_bytes()).to_hex(),
    );
    assert_ne!(updated, raw);
    fs::write(answer, edited).unwrap();
    fs::write(receipt, updated).unwrap();
    let replay = call(
        &d,
        "mission.synthesize",
        synth_args(&path, &store),
        Some("st"),
    );
    assert_mission_refusal(&replay, "FROB-REF-819");
}

#[test]
fn acceptance_1_all_ten_known_answers_and_stance_boundary_through_verbs() {
    let d = dispatch();
    let dir = temp_dir("ka10");

    // 1. KA-023: docking on-time, U=3/4, eps=0 -> included, probe=1/4, Certified finite-game.
    let (_, e23) = new_and_synth(
        &d,
        &dir,
        "ka023",
        "docking",
        &["command_bound=3/4"],
        "k-023",
    );
    let certs23 = verify_all_certificates(&e23);
    assert_eq!(certs23.len(), 1);
    assert_eq!(certs23[0].0, "finite-game");
    assert_eq!(
        e23.get("evidence")
            .and_then(|e| e.get("class"))
            .and_then(Tree::as_str),
        Some("Certified")
    );
    let r23 = e23.get("result").unwrap();
    let inc23 = r23.get("included").and_then(Tree::as_array).unwrap();
    assert_eq!(inc23.len(), 1);
    assert_eq!(
        inc23[0]
            .get("policy")
            .and_then(|p| p.get("probe"))
            .and_then(Tree::as_str),
        Some("1/4")
    );

    // Exercise mission.show and mission.separate on stored KA-023 answer.
    let ans23 = r23.get("answer_path").and_then(Tree::as_str).unwrap();
    let show23 = call(&d, "mission.show", obj([("answer", s(ans23))]), None);
    assert_eq!(show23.get("ok").and_then(Tree::as_bool), Some(true));
    let sep23 = call(&d, "mission.separate", obj([("answer", s(ans23))]), None);
    assert_eq!(sep23.get("ok").and_then(Tree::as_bool), Some(true));
    assert_eq!(
        sep23
            .get("result")
            .and_then(|r| r.get("separable_cells"))
            .and_then(Tree::as_array)
            .unwrap()
            .len(),
        1
    );

    // 2. KA-025 & KA-205: late packet (arrival=3) -> excluded, Certified alias-pair.
    let (_, e25) = new_and_synth(&d, &dir, "ka025", "docking", &["packet_arrival=3"], "k-025");
    let certs25 = verify_all_certificates(&e25);
    assert_eq!(certs25.len(), 1);
    assert_eq!(certs25[0].0, "alias-pair");
    let ans25 = e25
        .get("result")
        .and_then(|r| r.get("answer_path"))
        .and_then(Tree::as_str)
        .unwrap();
    let ref25 = call(&d, "mission.refute", obj([("answer", s(ans25))]), None);
    assert_eq!(
        ref25
            .get("result")
            .and_then(|r| r.get("has_refutations"))
            .and_then(Tree::as_bool),
        Some(true)
    );

    // 3. KA-026 & KA-036: third gain 33/32 at eps=1/64 -> excluded on (1, 33/32), error lb 1/65.
    let (_, e26) = new_and_synth(
        &d,
        &dir,
        "ka026",
        "docking",
        &["gains=1,33/32,2", "reading_error=1/64"],
        "k-026",
    );
    let certs26 = verify_all_certificates(&e26);
    assert_eq!(certs26[0].0, "alias-pair");
    let exc26 = e26
        .get("result")
        .and_then(|r| r.get("excluded"))
        .and_then(Tree::as_array)
        .unwrap();
    assert_eq!(
        exc26[0]
            .get("refutation")
            .and_then(|x| x.get("worst_case_position_error_lb_m"))
            .and_then(Tree::as_str),
        Some("1/65")
    );

    // 4. KA-098 & KA-105: reversed quantifiers on late packet flips excluded -> included!
    let (_, e98) = new_and_synth(
        &d,
        &dir,
        "ka098-rev",
        "docking",
        &[
            "packet_arrival=3",
            "quantifiers=forall-worlds-exists-policy",
        ],
        "k-098",
    );
    assert_eq!(e98.get("ok").and_then(Tree::as_bool), Some(true));
    assert_eq!(
        e98.get("result")
            .and_then(|r| r.get("included"))
            .and_then(Tree::as_array)
            .unwrap()
            .len(),
        1
    );
    assert_ne!(
        e25.get("result")
            .and_then(|r| r.get("quantifier_echo"))
            .and_then(Tree::as_str),
        e98.get("result")
            .and_then(|r| r.get("quantifier_echo"))
            .and_then(Tree::as_str)
    );

    // 5. KA-099: strict boundary U=3/4, eps=5/16 -> residual 0 -> excluded, shared reading 15/16.
    let (_, e99) = new_and_synth(
        &d,
        &dir,
        "ka099",
        "docking",
        &["command_bound=3/4", "reading_error=5/16"],
        "k-099",
    );
    verify_all_certificates(&e99);
    let exc99 = e99
        .get("result")
        .and_then(|r| r.get("excluded"))
        .and_then(Tree::as_array)
        .unwrap();
    assert_eq!(
        exc99[0]
            .get("refutation")
            .and_then(|x| x.get("separation_residual"))
            .and_then(Tree::as_str),
        Some("0")
    );
    assert_eq!(
        exc99[0]
            .get("refutation")
            .and_then(|x| x.get("shared_reading"))
            .and_then(Tree::as_str),
        Some("15/16")
    );

    // 6. KA-103 & KA-224: polarity checks through verbs.
    for (tag, sets, expect_included) in [
        (
            "ka103-base-inc",
            &["command_bound=3/4", "reading_error=1/4"][..],
            true,
        ),
        (
            "ka103-eps-down",
            &["command_bound=3/4", "reading_error=1/8"][..],
            true,
        ),
        (
            "ka103-u-up",
            &["command_bound=1", "reading_error=1/4"][..],
            true,
        ),
        (
            "ka103-base-exc",
            &["command_bound=3/4", "reading_error=3/8"][..],
            false,
        ),
        (
            "ka103-eps-up",
            &["command_bound=3/4", "reading_error=1/2"][..],
            false,
        ),
        (
            "ka103-u-down",
            &["command_bound=1/2", "reading_error=3/8"][..],
            false,
        ),
    ] {
        let (_, ev) = new_and_synth(&d, &dir, tag, "docking", sets, tag);
        verify_all_certificates(&ev);
        let inc_len = ev
            .get("result")
            .and_then(|r| r.get("included"))
            .and_then(Tree::as_array)
            .unwrap()
            .len();
        assert_eq!(
            inc_len == 1,
            expect_included,
            "KA-103 polarity failed on {tag}"
        );
    }

    // 7. NS-13 Stance family: exact boundary b = 3/14 m (closed included, open excluded),
    // certified by lp-primal + affine lp-farkas!
    let (_, est) = new_and_synth(
        &d,
        &dir,
        "stance-ns13",
        "stance",
        &["half_width=1/6..3/10"],
        "k-stance",
    );
    let certs_st = verify_all_certificates(&est);
    assert!(certs_st.iter().any(|(k, _, _)| k == "lp-primal"));
    assert!(certs_st.iter().any(|(k, _, _)| k == "lp-farkas"));
    let rst = est.get("result").unwrap();
    assert_eq!(
        rst.get("exact_boundary_m").and_then(Tree::as_str),
        Some("3/14")
    );
    assert_eq!(
        rst.get("boundary_included").and_then(Tree::as_bool),
        Some(true)
    );

    // Stance refute, show, separate.
    let ans_st = rst.get("answer_path").and_then(Tree::as_str).unwrap();
    let ref_st = call(&d, "mission.refute", obj([("answer", s(ans_st))]), None);
    assert_eq!(
        ref_st
            .get("result")
            .and_then(|r| r.get("exact_boundary_m"))
            .and_then(Tree::as_str),
        Some("3/14")
    );
    let sep_st = call(&d, "mission.separate", obj([("answer", s(ans_st))]), None);
    assert_eq!(
        sep_st
            .get("result")
            .and_then(|r| r.get("exact_boundary_m"))
            .and_then(Tree::as_str),
        Some("3/14")
    );

    // Deterministic solver work bounds (load-independent; wall-clock < 10 s per template is
    // enforced in `scripts/e2e/exact_missions.sh` so heavy debug-build CI load never flakes).
    for (label, env) in [("docking-ka023", &e23), ("stance-ns13", &est)] {
        let steps = env
            .get("result")
            .and_then(|r| r.get("steps_used"))
            .and_then(Tree::as_int53)
            .expect("steps_used integer");
        assert!(
            steps > 0 && steps <= 128,
            "{label} exceeded bounded solver work budget: steps_used={steps}"
        );
    }
}

#[test]
fn acceptance_2_and_negative_controls_mutations_idempotency_budget_and_refusals() {
    let d = dispatch();
    let dir = temp_dir("nc");

    // Generate all four certificate kinds (finite-game, alias-pair, lp-primal, lp-farkas).
    let (_, e_fg) = new_and_synth(&d, &dir, "fg", "docking", &["reading_error=1/4"], "k-fg");
    let (_, e_ap) = new_and_synth(&d, &dir, "ap", "docking", &["reading_error=5/16"], "k-ap");
    let (_, e_st) = new_and_synth(&d, &dir, "st", "stance", &["half_width=1/6..3/10"], "k-st");

    let c_fg = verify_all_certificates(&e_fg);
    let c_ap = verify_all_certificates(&e_ap);
    let c_st = verify_all_certificates(&e_st);

    let (_, fg_b, fg_q) = &c_fg[0];
    let (_, ap_b, ap_q) = &c_ap[0];
    let (_, pr_b, pr_q) = c_st.iter().find(|(k, _, _)| k == "lp-primal").unwrap();
    let (_, fk_b, fk_q) = c_st.iter().find(|(k, _, _)| k == "lp-farkas").unwrap();

    // 20 single-field mutations (5 per certificate kind) MUST ALL BE REJECTED by frob-cert!
    let mut_cases: [(&str, &PathBuf, &PathBuf, &str, &str); 20] = [
        (
            "fg-probe",
            fg_b,
            fg_q,
            "\"probe\":\"5/8\"",
            "\"probe\":\"1/2\"",
        ),
        (
            "fg-threshold",
            fg_b,
            fg_q,
            "\"threshold\":\"15/16\"",
            "\"threshold\":\"0\"",
        ),
        (
            "fg-bound",
            fg_b,
            fg_q,
            "\"command_bound\":\"3/4\"",
            "\"command_bound\":\"1/2\"",
        ),
        (
            "fg-auth",
            fg_b,
            fg_q,
            "\"execution_authorized\":false",
            "\"execution_authorized\":true",
        ),
        (
            "fg-class",
            fg_b,
            fg_q,
            "\"class\":\"Certified\"",
            "\"class\":\"Proved\"",
        ),
        (
            "ap-gain-a",
            ap_b,
            ap_q,
            "\"gain_a\":\"1\"",
            "\"gain_a\":\"3/2\"",
        ),
        (
            "ap-probe",
            ap_b,
            ap_q,
            "\"probe\":\"5/8\"",
            "\"probe\":\"1/2\"",
        ),
        (
            "ap-reading",
            ap_b,
            ap_q,
            "\"shared_reading\":\"15/16\"",
            "\"shared_reading\":\"0\"",
        ),
        (
            "ap-reason",
            ap_b,
            ap_q,
            "\"reason\":\"observation-overlap\"",
            "\"reason\":\"late-packet\"",
        ),
        (
            "ap-claim",
            ap_b,
            ap_q,
            "\"kind\":\"family-exclusion\"",
            "\"kind\":\"family-inclusion\"",
        ),
        (
            "pr-weight",
            pr_b,
            pr_q,
            "\"weight_newton\":\"400\"",
            "\"weight_newton\":\"401\"",
        ),
        (
            "pr-cap",
            pr_b,
            pr_q,
            "\"capacities_newton\":[\"160\"",
            "\"capacities_newton\":[\"100\"",
        ),
        (
            "pr-auth",
            pr_b,
            pr_q,
            "\"hardware_safety_signoff\":false",
            "\"hardware_safety_signoff\":true",
        ),
        (
            "pr-class",
            pr_b,
            pr_q,
            "\"class\":\"Certified\"",
            "\"class\":\"Proved\"",
        ),
        (
            "pr-schema",
            pr_b,
            pr_q,
            "\"frob.cert/1\"",
            "\"frob.cert/2\"",
        ),
        // Negative control #3: round one Farkas dual multiplier to a float!
        (
            "fk-float-dual",
            fk_b,
            fk_q,
            "\"multipliers\":[\"0\",\"1/2\",\"1/2\"]",
            "\"multipliers\":[\"0\",0.5,\"1/2\"]",
        ),
        (
            "fk-closed-boundary",
            fk_b,
            fk_q,
            "\"closed\":[false,true]",
            "\"closed\":[true,true]",
        ),
        (
            "fk-bad-dual",
            fk_b,
            fk_q,
            "\"multipliers\":[\"0\",\"1/2\",\"1/2\"]",
            "\"multipliers\":[\"0\",\"1/2\",\"1/3\"]",
        ),
        (
            "fk-auth",
            fk_b,
            fk_q,
            "\"sim_to_real_certified\":false",
            "\"sim_to_real_certified\":true",
        ),
        (
            "fk-class",
            fk_b,
            fk_q,
            "\"class\":\"Certified\"",
            "\"class\":\"Proved\"",
        ),
    ];
    for (name, bp, qp, before, after) in mut_cases {
        let raw = fs::read_to_string(bp).unwrap();
        assert!(
            raw.contains(before),
            "mutation `{name}` needle `{before}` missing in {}",
            bp.display()
        );
        let mutated = raw.replacen(before, after, 1);
        let q_bytes = fs::read(qp).unwrap();
        let rep =
            audit_bytes_with_query(mutated.as_bytes(), Some(&q_bytes), COMPILED_LIMITS, false);
        assert!(
            rep.verdict.is_reject(),
            "mutation `{name}` was NOT rejected by frob-cert: {:?}",
            rep.verdict
        );
    }

    // Negative control #1: claim a losing docking cell (eps=5/16) as winning -> frob-cert REJECTS!
    let fake_win = write_docking_bundle(&DockingBundleInput {
        context: DockingContext {
            model: "docking:three-tick-rail-1d".into(),
            class: EvidenceClass::Certified,
        },
        game: DockingGame {
            gains: vec![Ratio::one(), Ratio::from_int(2)],
            command_bound: Ratio::new(3, 4).unwrap(),
            reading_error: Ratio::new(5, 16).unwrap(),
            packet_arrival_time: Ratio::one(),
        },
        policy: ThresholdPolicy {
            probe: Ratio::new(5, 8).unwrap(),
            threshold: Ratio::new(15, 16).unwrap(),
            without_packet: [Ratio::zero(); 2],
            reading_le: [Ratio::new(-1, 4).unwrap(), Ratio::new(-3, 8).unwrap()],
            reading_gt: [Ratio::new(-3, 4).unwrap(), Ratio::new(1, 8).unwrap()],
        },
    })
    .unwrap();
    let fake_rep = audit_bytes_with_query(
        &fake_win.bundle_bytes,
        Some(&fake_win.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    assert!(
        fake_rep.verdict.is_reject(),
        "losing cell claimed winning must be rejected"
    );

    // Negative control #2: merge observations on feasible docking -> becomes impossible!
    let (_, e_merged) = new_and_synth(
        &d,
        &dir,
        "merged",
        "docking",
        &[
            "command_bound=3/4",
            "reading_error=0",
            "merge_observations=true",
        ],
        "k-merged",
    );
    verify_all_certificates(&e_merged);
    assert!(
        e_merged
            .get("result")
            .and_then(|r| r.get("included"))
            .and_then(Tree::as_array)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        e_merged
            .get("result")
            .and_then(|r| r.get("excluded"))
            .and_then(Tree::as_array)
            .unwrap()
            .len(),
        1
    );

    // Idempotency: repeating same key + same mission returns replayed_idempotent == true;
    // reusing same key with a DIFFERENT mission returns FROB-REF-803!
    let mpath_fg = dir.join("fg.fmission");
    let store_fg = dir.join("store-fg");
    let replay = call(
        &d,
        "mission.synthesize",
        obj([
            ("mission", s(mpath_fg.to_str().unwrap())),
            ("out_dir", s(store_fg.to_str().unwrap())),
        ]),
        Some("k-fg"),
    );
    assert_eq!(replay.get("ok").and_then(Tree::as_bool), Some(true));
    assert_eq!(
        replay
            .get("result")
            .and_then(|r| r.get("replayed_idempotent"))
            .and_then(Tree::as_bool),
        Some(true)
    );

    let mpath_ap = dir.join("ap.fmission");
    let conflict = call(
        &d,
        "mission.synthesize",
        obj([
            ("mission", s(mpath_ap.to_str().unwrap())),
            ("out_dir", s(store_fg.to_str().unwrap())),
        ]),
        Some("k-fg"),
    );
    assert_eq!(conflict.get("ok").and_then(Tree::as_bool), Some(false));
    assert_eq!(
        conflict
            .get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Tree::as_str),
        Some("FROB-REF-803")
    );

    // Out-of-range refusal (`command_bound=2` -> FROB-REF-802, never clamped).
    let bad = call(
        &d,
        "mission.new",
        obj([
            ("template", s("docking")),
            ("set", str_arr(&["command_bound=2"])),
        ]),
        None,
    );
    assert_eq!(bad.get("ok").and_then(Tree::as_bool), Some(false));
    assert_eq!(
        bad.get("refusal")
            .and_then(|r| r.get("code"))
            .and_then(Tree::as_str),
        Some("FROB-REF-802")
    );

    // Budget stop returns certified cells + undecided remainder honestly.
    let m_st = dir.join("st.fmission");
    let store_budget = dir.join("store-budget");
    let bud = call(
        &d,
        "mission.synthesize",
        obj([
            ("mission", s(m_st.to_str().unwrap())),
            ("out_dir", s(store_budget.to_str().unwrap())),
            ("budget_steps", Tree::Num("10".to_owned())),
        ]),
        Some("k-budget"),
    );
    assert_eq!(bud.get("ok").and_then(Tree::as_bool), Some(true));
    let bud_r = bud.get("result").unwrap();
    assert_eq!(
        bud_r.get("budget_exhausted").and_then(Tree::as_bool),
        Some(true)
    );
    assert!(
        !bud_r
            .get("undecided")
            .and_then(Tree::as_array)
            .unwrap()
            .is_empty()
    );
    verify_all_certificates(&bud);

    // Regression 1: 3-gain feasible docking `{1, 3/2, 2}`, U=3/4, eps=0 MUST NOT be marked
    // certified (finite-game/1 only certifies 2-branch policies) -> kept honestly in undecided!
    let (_, e3g) = new_and_synth(
        &d,
        &dir,
        "three-gain-uncertifiable",
        "docking",
        &["gains=1,3/2,2", "command_bound=3/4", "reading_error=0"],
        "k-3g",
    );
    assert_eq!(e3g.get("ok").and_then(Tree::as_bool), Some(true));
    assert_eq!(
        e3g.get("evidence")
            .and_then(|e| e.get("class"))
            .and_then(Tree::as_str),
        Some("Estimated")
    );
    let r3g = e3g.get("result").unwrap();
    assert!(
        r3g.get("included")
            .and_then(Tree::as_array)
            .unwrap()
            .is_empty(),
        "uncertifiable 3-gain policy must not appear in certified included list"
    );
    assert_eq!(
        r3g.get("undecided").and_then(Tree::as_array).unwrap().len(),
        1
    );
    assert_eq!(
        r3g.get("all_certificates_verified").and_then(Tree::as_bool),
        Some(false)
    );

    // Regression 2a: singleton `{3/4}`, U in [1/2, 3/4], eps=0 splits at exact U=2/3;
    // `[2/3, 3/4]` is certified by finite-game at U=2/3, `[1/2, 2/3)` is NOT falsely included!
    let (_, esing) = new_and_synth(
        &d,
        &dir,
        "singleton-u-split",
        "docking",
        &["gains=3/4", "command_bound=1/2..3/4", "reading_error=0"],
        "k-sing",
    );
    let csing = verify_all_certificates(&esing);
    assert_eq!(csing.len(), 1);
    assert_eq!(csing[0].0, "finite-game");
    let rsing = esing.get("result").unwrap();
    let inc_s = rsing.get("included").and_then(Tree::as_array).unwrap();
    assert_eq!(inc_s.len(), 1);
    assert_eq!(
        inc_s[0]
            .get("interval")
            .and_then(|iv| iv.get("bracket"))
            .and_then(Tree::as_str),
        Some("[2/3, 3/4]")
    );
    let und_s = rsing.get("undecided").and_then(Tree::as_array).unwrap();
    assert_eq!(und_s.len(), 1);
    assert_eq!(
        und_s[0]
            .get("interval")
            .and_then(|iv| iv.get("bracket"))
            .and_then(Tree::as_str),
        Some("[1/2, 2/3)")
    );

    // Regression 2b: multi-gain `{3/4, 1}`, U in [1/2, 3/4], eps=0 splits at exact U=2/3
    // with BOTH cells certified by frob-cert (`alias-pair` on `[1/2, 2/3)`, `finite-game` on `[2/3, 3/4]`)!
    let (_, emul) = new_and_synth(
        &d,
        &dir,
        "multi-u-lower-bound",
        "docking",
        &["gains=3/4,1", "command_bound=1/2..3/4", "reading_error=0"],
        "k-mul",
    );
    let cmul = verify_all_certificates(&emul);
    assert_eq!(cmul.len(), 2);
    assert!(cmul.iter().any(|(k, _, _)| k == "finite-game"));
    assert!(cmul.iter().any(|(k, _, _)| k == "alias-pair"));
    let rmul = emul.get("result").unwrap();
    assert_eq!(
        rmul.get("included").and_then(Tree::as_array).unwrap()[0]
            .get("interval")
            .and_then(|iv| iv.get("bracket"))
            .and_then(Tree::as_str),
        Some("[2/3, 3/4]")
    );
    assert_eq!(
        rmul.get("excluded").and_then(Tree::as_array).unwrap()[0]
            .get("interval")
            .and_then(|iv| iv.get("bracket"))
            .and_then(Tree::as_str),
        Some("[1/2, 2/3)")
    );

    // Regression 3 (MistyBirch #54538): open lower U boundary `(7/10, 1]` at `eps = 3/10`
    // splits cleanly into certified excluded `[1/2, 7/10]`, honest undecided `(7/10, 17/20)`,
    // and certified uniform included `[17/20, 1]` (zero false witnesses at interior U = 3/4!).
    let (_, euopen) = new_and_synth(
        &d,
        &dir,
        "open-u-lower-boundary",
        "docking",
        &["command_bound=1/2..1", "reading_error=3/10"],
        "k-uopen",
    );
    let cuopen = verify_all_certificates(&euopen);
    assert_eq!(cuopen.len(), 2);
    assert!(cuopen.iter().any(|(k, _, _)| k == "finite-game"));
    assert!(cuopen.iter().any(|(k, _, _)| k == "alias-pair"));
    let ruopen = euopen.get("result").unwrap();
    assert_eq!(
        ruopen.get("excluded").and_then(Tree::as_array).unwrap()[0]
            .get("interval")
            .and_then(|iv| iv.get("bracket"))
            .and_then(Tree::as_str),
        Some("[1/2, 7/10]")
    );
    assert_eq!(
        ruopen.get("undecided").and_then(Tree::as_array).unwrap()[0]
            .get("interval")
            .and_then(|iv| iv.get("bracket"))
            .and_then(Tree::as_str),
        Some("(7/10, 17/20)")
    );
    assert_eq!(
        ruopen.get("included").and_then(Tree::as_array).unwrap()[0]
            .get("interval")
            .and_then(|iv| iv.get("bracket"))
            .and_then(Tree::as_str),
        Some("[17/20, 1]")
    );
}
