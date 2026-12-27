#![forbid(unsafe_code)]
#![cfg(feature = "handlers")]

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
use frob_verbs::envelope::{Tree, embedded_registry, envelope_schema};
use frob_verbs::handlers::handler_table;
use frob_verbs::registry::{VERBS, lookup, lookup_input_schema};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("frob-mission-verbs-{tag}-{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn pipeline() -> Pipeline {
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
    Pipeline::new(VERBS.to_vec(), schemas, registry.clone())
}

fn dispatch() -> InProcess {
    InProcess::new(pipeline(), handler_table()).with_store_path(temp_dir("meter").join("ledger.db"))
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
    new_and_synth_with_budget(d, dir, tag, template, sets, key, None)
}

fn new_and_synth_with_budget(
    d: &InProcess,
    dir: &Path,
    tag: &str,
    template: &str,
    sets: &[&str],
    key: &str,
    budget_steps: Option<i64>,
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
    let mut entries = vec![
        ("mission".to_owned(), s(mpath.to_str().unwrap())),
        ("out_dir".to_owned(), s(out_dir.to_str().unwrap())),
    ];
    if let Some(limit) = budget_steps {
        entries.push(("budget_steps".to_owned(), Tree::Num(limit.to_string())));
    }
    let synth_env = call(d, "mission.synthesize", Tree::Obj(entries), Some(key));
    (mpath, synth_env)
}

fn synth_args(path: &Path, store: &Path) -> Tree {
    synth_args_with_budget(path, store, None)
}

fn synth_args_with_budget(path: &Path, store: &Path, budget_steps: Option<i64>) -> Tree {
    let mut entries = vec![
        ("mission".to_owned(), s(path.to_str().unwrap())),
        ("out_dir".to_owned(), s(store.to_str().unwrap())),
    ];
    if let Some(limit) = budget_steps {
        entries.push(("budget_steps".to_owned(), Tree::Num(limit.to_string())));
    }
    Tree::Obj(entries)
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
fn synthesis_preflight_reserves_the_store_without_creating_files() {
    use frob_verbs::dispatch::{HandlerContext, Preflight};

    let dir = temp_dir("preflight");
    let mission = dir.join("input.fmission");
    let created = call(
        &dispatch(),
        "mission.new",
        obj([
            ("template", s("stance")),
            ("out", s(mission.to_str().unwrap())),
        ]),
        None,
    );
    assert_eq!(created.get("ok"), Some(&Tree::Bool(true)));
    let pipeline = pipeline();
    let table = handler_table();
    let handler = table.get("mission.synthesize").unwrap();
    let ctx = HandlerContext {
        refusals: pipeline.refusals(),
        store_path: None,
    };
    let store = dir.join("nested").join("proofs");
    for existing in [&dir, &store] {
        fs::create_dir_all(existing).unwrap();
        let request = Request::new("mission.synthesize", synth_args(&mission, &store)).with_common(
            CommonArgs {
                idempotency_key: Some("pending".to_owned()),
                ..CommonArgs::default()
            },
        );
        let resolved = pipeline.prepare(&request).unwrap().unwrap();
        let pending = handler.preflight(&resolved, &ctx).unwrap();
        assert!(matches!(pending, Preflight::Prepared(_)));
        let other = fs::File::open(existing).unwrap();
        assert!(matches!(
            other.try_lock(),
            Err(fs::TryLockError::WouldBlock)
        ));
        // Admission can fail or be cancelled without ever invoking the solver.
        drop(pending);
        other.try_lock().unwrap();
        if existing == &dir {
            assert!(!dir.join("nested").exists());
        } else {
            assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
        }
    }
}

#[cfg(unix)]
#[test]
#[allow(clippy::print_stderr)] // Show the root-only skip in libtest's captured output.
fn synthesis_traverses_unlistable_ancestors_but_must_lock_the_store() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let dir = temp_dir("traverse");
    let passage = dir.join("passage");
    fs::create_dir(&passage).unwrap();
    let metadata = fs::metadata(&passage).unwrap();
    if metadata.uid() == 0 {
        // Root can still open mode 0311 directories for reading.
        eprintln!("SKIP mode 0311 traversal check requires a non-root user");
        return;
    }
    let d = dispatch();
    let mission = dir.join("input.fmission");
    let created = call(
        &d,
        "mission.new",
        obj([
            ("template", s("stance")),
            ("out", s(mission.to_str().unwrap())),
        ]),
        None,
    );
    assert_eq!(created.get("ok"), Some(&Tree::Bool(true)));
    fs::set_permissions(&passage, fs::Permissions::from_mode(0o311)).unwrap();
    assert_eq!(
        fs::File::open(&passage).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    let store = passage.join("proofs");
    let synth = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&mission, &store),
            Some("traverse"),
        )
    };
    let first = synth();
    let replay = synth();
    let blocked = call(
        &d,
        "mission.synthesize",
        synth_args(&mission, &passage),
        Some("unreadable-store"),
    );
    fs::set_permissions(&passage, metadata.permissions()).unwrap();
    assert_replay(&first, &replay, "Certified");
    verify_all_certificates(&replay);
    assert_mission_refusal(&blocked, "FROB-REF-990");
    assert!(!passage.join("keys").exists());
}

#[test]
fn concurrent_synthesis_has_one_admission_per_key_even_across_ledgers() {
    let dir = temp_dir("overlap");
    let mission = dir.join("input.fmission");
    let created = call(
        &dispatch(),
        "mission.new",
        obj([
            ("template", s("stance")),
            ("set", str_arr(&["half_width=1/6..3/10"])),
            ("out", s(mission.to_str().unwrap())),
        ]),
        None,
    );
    assert_eq!(created.get("ok"), Some(&Tree::Bool(true)));
    for changed in [false, true] {
        let store = dir.join(format!("case-{changed}")).join("proofs");
        if changed {
            fs::create_dir_all(&store).unwrap();
        }
        let ledgers = [0, 1].map(|i| dir.join(format!("client-{changed}-{i}.db")));
        let clients = [0, 1].map(|i| dispatch().with_store_path(&ledgers[i]));
        let start = std::sync::Barrier::new(2);
        let run = |i: usize| {
            let mut args = synth_args(&mission, &store);
            if changed && i == 1 {
                args = obj([
                    ("mission", s(mission.to_str().unwrap())),
                    ("out_dir", s(store.to_str().unwrap())),
                    ("budget_steps", Tree::Num("0".to_owned())),
                ]);
            }
            start.wait();
            call(&clients[i], "mission.synthesize", args, Some("shared"))
        };
        let answers = std::thread::scope(|scope| {
            let first = scope.spawn(|| run(0));
            let second = run(1);
            [first.join().unwrap(), second]
        });
        let winner = answers
            .iter()
            .position(|e| {
                e.get("result").and_then(|r| r.get("replayed_idempotent"))
                    == Some(&Tree::Bool(false))
            })
            .expect("one client must have run");
        let other = 1 - winner;
        assert_eq!(answers[winner].get("ok"), Some(&Tree::Bool(true)));
        if changed {
            assert_mission_refusal(&answers[other], "FROB-REF-803");
        } else {
            assert_replay(&answers[winner], &answers[other], "Certified");
            verify_all_certificates(&answers[other]);
        }
        #[cfg(feature = "meter")]
        {
            assert!(ledgers[winner].is_file());
            assert!(!ledgers[other].exists(), "second admission opened a ledger");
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

fn rewrite_answer_and_receipt(store: &Path, path: &str, edited: &str) -> (PathBuf, String) {
    use frob_core::id::hash_blob;

    let before = fs::read_to_string(path).unwrap();
    assert_ne!(before, edited);
    let mut receipts = fs::read_dir(store.join("keys")).unwrap();
    let receipt = receipts.next().unwrap().unwrap().path();
    assert!(receipts.next().is_none());
    let raw = fs::read_to_string(&receipt).unwrap();
    let updated = raw.replacen(
        &hash_blob(before.as_bytes()).to_hex(),
        &hash_blob(edited.as_bytes()).to_hex(),
        1,
    );
    assert_ne!(updated, raw);
    fs::write(path, edited).unwrap();
    fs::write(&receipt, &updated).unwrap();
    (receipt, updated)
}

// Make the receipt agree with the edited answer, so rejection must come
// from inspecting the evidence. Refusal must leave the files untouched.
fn assert_inconsistent_answer(
    store: &Path,
    path: &str,
    edited: &str,
    retry: impl FnOnce() -> Tree,
    expected: &str,
) {
    let (receipt, updated) = rewrite_answer_and_receipt(store, path, edited);
    let refused = retry();
    assert_mission_refusal(&refused, "FROB-REF-819");
    assert_eq!(
        refused.get("refusal").unwrap().get("observed"),
        Some(&s(expected))
    );
    assert_eq!(fs::read_to_string(path).unwrap(), edited);
    assert_eq!(fs::read_to_string(receipt).unwrap(), updated);
}

#[test]
fn replay_checks_the_offered_query_even_when_all_metadata_matches() {
    // In each case both bundles independently audit as Certified. The receiver
    // keeps its correct role, ID, paths and claim kind. Replace just the proof
    // and query along with their metadata, including the receipt's digest.
    let d = dispatch();
    let dir = temp_dir("replay-offered-query");
    for (tag, template, target, donor, dst, src) in [
        (
            "upper",
            "stance",
            "half_width=1/6..3/10",
            "half_width=1/6..3/10",
            1,
            0,
        ),
        (
            "lower",
            "stance",
            "half_width=1/6..3/10",
            "half_width=1/6..3/10",
            0,
            1,
        ),
        (
            "affine",
            "stance",
            "half_width=1/6..3/10",
            "half_width=1/5..3/10",
            2,
            2,
        ),
        ("fixed", "stance", "half_width=1/6", "half_width=1/5", 0, 0),
        (
            "policy",
            "docking",
            "reading_error=1/4",
            "reading_error=0",
            0,
            0,
        ),
        (
            "alias",
            "docking",
            "reading_error=5/16",
            "reading_error=3/8",
            0,
            0,
        ),
    ] {
        let (path, original) = new_and_synth(&d, &dir, tag, template, &[target], tag);
        let other = format!("{tag}-other");
        let (_, offered) = new_and_synth(&d, &dir, &other, template, &[donor], &other);
        let store = dir.join(format!("store-{tag}"));
        let retry = || {
            call(
                &d,
                "mission.synthesize",
                synth_args(&path, &store),
                Some(tag),
            )
        };
        assert_replay(&original, &retry(), "Certified");
        let proofs = verify_all_certificates(&original);
        let donors = verify_all_certificates(&offered);
        let (kind, bundle, query) = &proofs[dst];
        let (other_kind, other_bundle, other_query) = &donors[src];
        assert_eq!(kind, other_kind);
        let foreign = fs::read(other_bundle).unwrap();
        let foreign_query = fs::read(other_query).unwrap();
        let requested_query = fs::read(query).unwrap();
        assert_ne!(requested_query, foreign_query, "{tag}");
        assert!(
            !audit_bytes_with_query(&foreign, Some(&requested_query), COMPILED_LIMITS, false)
                .verdict
                .is_accept()
        );
        fs::write(bundle, &foreign).unwrap();
        fs::write(query, &foreign_query).unwrap();

        let result = original.get("result").unwrap();
        let path = result.get("answer_path").unwrap().as_str().unwrap();
        let before = fs::read_to_string(path).unwrap();
        let record = &result.get("certificates").unwrap().as_array().unwrap()[dst];
        let replacement = &offered
            .get("result")
            .unwrap()
            .get("certificates")
            .unwrap()
            .as_array()
            .unwrap()[src];
        let Tree::Obj(mut changed) = record.clone() else {
            panic!("certificate record")
        };
        for (key, value) in &mut changed {
            if matches!(
                key.as_str(),
                "bundle_digest" | "query_digest" | "merkle_root" | "recomputed"
            ) {
                *value = replacement.get(key).unwrap().clone();
            }
        }
        let old = record.to_canonical().unwrap();
        let new = Tree::Obj(changed).to_canonical().unwrap();
        assert_eq!(before.matches(old.as_str()).count(), 1);
        let after = before.replacen(old.as_str(), new.as_str(), 1);
        assert_inconsistent_answer(
            &store,
            path,
            &after,
            retry,
            "audited proof does not cover the recorded mission cell",
        );
        assert_eq!(fs::read(bundle).unwrap(), foreign);
        assert_eq!(fs::read(query).unwrap(), foreign_query);
    }
}

#[test]
fn replay_accepts_varying_shift_command_and_observation_cells() {
    let d = dispatch();
    let dir = temp_dir("replay-varying-axis");
    for (tag, template, params) in [
        (
            "shift",
            "stance",
            &["half_width=3/10", "center_shift_x=-1/10..1/10"][..],
        ),
        (
            "all-excluded",
            "stance",
            &["half_width=3/10", "center_shift_x=1/20..1/10"],
        ),
        (
            "asymmetric",
            "stance",
            &[
                "half_width=1/6..3/10",
                "px=-50..45",
                "py=-27..32",
                "center_shift_x=1/50",
                "capacity=159,160,162,163",
            ],
        ),
        (
            "authority",
            "docking",
            &["command_bound=1/2..1", "reading_error=3/10"],
        ),
        ("range", "docking", &["reading_error=0..1/2"]),
        (
            "open-authority",
            "docking",
            &["gains=3/4,1", "command_bound=1/2..3/4", "reading_error=0"],
        ),
        ("end-cut", "stance", &["half_width=1/6..3/14"]),
        ("late", "docking", &["packet_arrival=2"]),
        ("merged", "docking", &["merge_observations=true"]),
        (
            "single-merged",
            "docking",
            &["gains=1", "merge_observations=true", "reading_error=0..1/2"],
        ),
        ("point-stance", "stance", &["half_width=3/10"]),
    ] {
        let (path, answer) = new_and_synth(&d, &dir, tag, template, params, tag);
        assert!(!verify_all_certificates(&answer).is_empty(), "{tag}");
        let replay = call(
            &d,
            "mission.synthesize",
            synth_args(&path, &dir.join(format!("store-{tag}"))),
            Some(tag),
        );
        assert_replay(&answer, &replay, "Certified");
    }
}

#[test]
fn replay_requires_exact_coverage_including_undecided_cells() {
    let d = dispatch();
    let dir = temp_dir("replay-partition");
    let (path, first) = new_and_synth(
        &d,
        &dir,
        "cells",
        "docking",
        &["command_bound=1/2..1", "reading_error=3/10"],
        "cells",
    );
    let store = dir.join("store-cells");
    let retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&path, &store),
            Some("cells"),
        )
    };
    assert_replay(&first, &retry(), "Certified");
    let result = first.get("result").unwrap();
    let path = result.get("answer_path").unwrap().as_str().unwrap();
    let original = fs::read_to_string(path).unwrap();
    let remainder = result.get("undecided").unwrap().as_array().unwrap()[0]
        .to_canonical()
        .unwrap();
    let remainder = remainder.as_str();
    assert_eq!(original.matches(remainder).count(), 1);
    for altered in [
        String::new(),
        remainder
            .replace("(7/10, 17/20)", "[7/10, 17/20)")
            .replace(r#""lo_closed":false"#, r#""lo_closed":true"#),
        remainder
            .replace("(7/10, 17/20)", "(7/10, 4/5)")
            .replace(r#""hi":"17/20""#, r#""hi":"4/5""#),
        remainder.replace("dock-u-open-boundary", "dock-u-excluded"),
        remainder.replace(r#""status":"undecided""#, r#""status":"included""#),
    ] {
        let edited = original.replacen(remainder, &altered, 1);
        assert_ne!(edited, original);
        assert_inconsistent_answer(
            &store,
            path,
            &edited,
            retry,
            "inconsistent cells or certificate references",
        );
    }
}

#[test]
fn replay_binds_the_width_boundary_to_the_proved_cells() {
    let d = dispatch();
    let dir = temp_dir("replay-boundary");
    let (mission, first) = new_and_synth(
        &d,
        &dir,
        "width",
        "stance",
        &["half_width=1/6..3/10"],
        "width",
    );
    let store = dir.join("store-width");
    let retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&mission, &store),
            Some("width"),
        )
    };
    assert_replay(&first, &retry(), "Certified");
    let result = first.get("result").unwrap();
    let path = result.get("answer_path").unwrap().as_str().unwrap();
    let original = fs::read_to_string(path).unwrap();
    for edited in [
        original.replace(
            r#""exact_boundary_m":"3/14""#,
            r#""exact_boundary_m":"1/5""#,
        ),
        original.replace(
            r#""boundary_included":true"#,
            r#""boundary_included":false"#,
        ),
    ] {
        assert_ne!(edited, original);
        assert_inconsistent_answer(
            &store,
            path,
            &edited,
            retry,
            "inconsistent cells or certificate references",
        );
    }
}

#[test]
fn replay_checks_the_whole_winning_probe_set() {
    let d = dispatch();
    let dir = temp_dir("replay-probe-set");
    for (tag, params, count) in [
        ("single", &["gains=1", "reading_error=1/4"][..], 1),
        ("touching", &["gains=1,2", "reading_error=1/4"], 1),
        (
            "split",
            &["gains=2,3", "command_bound=1", "reading_error=1/16"],
            2,
        ),
    ] {
        let (mission, first) = new_and_synth(&d, &dir, tag, "docking", params, tag);
        let store = dir.join(format!("store-{tag}"));
        let retry = || {
            call(
                &d,
                "mission.synthesize",
                synth_args(&mission, &store),
                Some(tag),
            )
        };
        assert_replay(&first, &retry(), "Certified");
        let result = first.get("result").unwrap();
        let path = result.get("answer_path").unwrap().as_str().unwrap();
        let original = fs::read_to_string(path).unwrap();
        let policy = result.get("included").unwrap().as_array().unwrap()[0]
            .get("policy")
            .unwrap();
        let intervals = policy.get("winning_probe_intervals").unwrap();
        let pieces = intervals.as_array().unwrap();
        assert_eq!(pieces.len(), count);
        let forged = if tag == "touching" {
            // At p = 1/2 the two readings can both be 3/4. Keep the
            // certified probe (5/8) in the set while adding a losing one.
            assert_eq!(policy.get("probe"), Some(&s("5/8")));
            assert_eq!(pieces[0].get("lo_closed"), Some(&Tree::Bool(false)));
            vec![obj([
                ("bracket", s("[1/2, 5/8]")),
                ("lo", s("1/2")),
                ("hi", s("5/8")),
                ("lo_closed", Tree::Bool(true)),
                ("hi_closed", Tree::Bool(true)),
            ])]
        } else {
            // Drop a whole piece. In the split case the proved positive
            // probe remains in the other piece.
            pieces[1..].to_vec()
        };
        let edited = original.replacen(
            intervals.to_canonical().unwrap().as_str(),
            Tree::Arr(forged).to_canonical().unwrap().as_str(),
            1,
        );
        assert_inconsistent_answer(
            &store,
            path,
            &edited,
            retry,
            "audited proof does not cover the recorded mission cell",
        );
        assert_eq!(verify_all_certificates(&first).len(), 1);
    }
}

#[test]
fn replay_rejects_docking_outputs_that_disagree_with_the_auditor() {
    let d = dispatch();
    let dir = temp_dir("replay-recorded-output");
    for (tag, parameter, group, changes) in [
        (
            "win",
            "reading_error=1/4",
            "included",
            [
                (
                    r#""commands":["-1/4","-3/8"]"#,
                    r#""commands":["0","-3/8"]"#,
                ),
                (r#""terminal_position":"1""#, r#""terminal_position":"0""#),
                (r#""separation_margin":"1/8""#, r#""separation_margin":"1""#),
                (r#""max_reading":"15/16""#, r#""max_reading":"1""#),
                (
                    r#""reading_interval":["3/8","7/8"]"#,
                    r#""reading_interval":["0","7/8"]"#,
                ),
            ],
        ),
        (
            "lose",
            "reading_error=5/16",
            "excluded",
            [
                (
                    r#""separation_residual":"0""#,
                    r#""separation_residual":"1""#,
                ),
                (
                    r#""worst_case_position_error_lb_m":"0""#,
                    r#""worst_case_position_error_lb_m":"1/3""#,
                ),
                (r#""witness_probe":"5/8""#, r#""witness_probe":"0""#),
                (
                    r#""reading_interval_a":["5/16","15/16"]"#,
                    r#""reading_interval_a":["0","15/16"]"#,
                ),
                (
                    r#""reading_interval_b":["15/16","25/16"]"#,
                    r#""reading_interval_b":["15/16","2"]"#,
                ),
            ],
        ),
    ] {
        let (mission, first) = new_and_synth(&d, &dir, tag, "docking", &[parameter], tag);
        let store = dir.join(format!("store-{tag}"));
        let retry = || {
            call(
                &d,
                "mission.synthesize",
                synth_args(&mission, &store),
                Some(tag),
            )
        };
        assert_replay(&first, &retry(), "Certified");
        let result = first.get("result").unwrap();
        let path = result.get("answer_path").unwrap().as_str().unwrap();
        let original = fs::read_to_string(path).unwrap();
        let cell = result.get(group).unwrap().as_array().unwrap()[0]
            .to_canonical()
            .unwrap();
        for (old, new) in changes {
            let altered = cell.as_str().replacen(old, new, 1);
            let edited = original.replacen(cell.as_str(), &altered, 1);
            assert_ne!(edited, original);
            assert_inconsistent_answer(
                &store,
                path,
                &edited,
                retry,
                "audited proof does not cover the recorded mission cell",
            );
            verify_all_certificates(&first);
        }
    }
}

const PER_LOAD_WIDTH_SETS: [&str; 8] = [
    "half_length=1/3",
    "half_width=1/20..1/4",
    "weight=400",
    "capacity=250,50,250,50",
    "floor=0",
    "px=-10..10",
    "py=15..45",
    "quantifiers=forall-loads-exists-stance",
];

const PER_LOAD_SHIFT_SETS: [&str; 7] = [
    "half_width=1/4",
    "center_shift_x=-1/2..0",
    "capacity=250,250,50,50",
    "floor=0",
    "px=-50..50",
    "py=-10..10",
    "quantifiers=forall-loads-exists-stance",
];

const PER_LOAD_POINT_INC_SETS: [&str; 6] = [
    "half_width=1/10",
    "capacity=250,50,250,50",
    "floor=0",
    "px=-10..10",
    "py=20..30",
    "quantifiers=forall-loads-exists-stance",
];

const PER_LOAD_EXC_WIDTH_SETS: [&str; 8] = [
    "half_length=1/3",
    "half_width=1/5..1/4",
    "weight=400",
    "capacity=250,50,250,50",
    "floor=0",
    "px=-10..10",
    "py=20..30",
    "quantifiers=forall-loads-exists-stance",
];

const PER_LOAD_EXC_SHIFT_SETS: [&str; 7] = [
    "half_width=1/4",
    "center_shift_x=0..1/4",
    "capacity=250,250,50,50",
    "floor=0",
    "px=20..30",
    "py=-10..10",
    "quantifiers=forall-loads-exists-stance",
];

const PER_LOAD_POINT_EXC_SETS: [&str; 6] = [
    "half_width=1/4",
    "capacity=250,50,250,50",
    "floor=0",
    "px=-10..10",
    "py=20..30",
    "quantifiers=forall-loads-exists-stance",
];

const PER_LOAD_INCONSISTENT: &str = "inconsistent cells or certificate references";
const READER_INCONSISTENT: &str = "inconsistent stored mission answer";

fn assert_show_and_separate_refuse(
    d: &InProcess,
    store: &Path,
    path: &str,
    edited: &str,
    code: &str,
    observed: &str,
) {
    let (receipt, updated) = rewrite_answer_and_receipt(store, path, edited);
    for verb in ["mission.show", "mission.separate", "mission.refute"] {
        let refused = call(d, verb, obj([("answer", s(path))]), None);
        assert_mission_refusal(&refused, code);
        assert_eq!(
            refused.get("refusal").unwrap().get("observed"),
            Some(&s(observed)),
            "{verb} unexpected observed: {refused:?}"
        );
    }
    assert_eq!(fs::read_to_string(path).unwrap(), edited);
    assert_eq!(fs::read_to_string(receipt).unwrap(), updated);
}

fn assert_show_separate_and_replay_refuse(
    d: &InProcess,
    store: &Path,
    path: &str,
    edited: &str,
    reader: (&str, &str),
    retry: impl FnOnce() -> Tree,
    replay: (&str, &str),
) {
    let (receipt, updated) = rewrite_answer_and_receipt(store, path, edited);
    for verb in ["mission.show", "mission.separate", "mission.refute"] {
        let refused = call(d, verb, obj([("answer", s(path))]), None);
        assert_mission_refusal(&refused, reader.0);
        assert_eq!(
            refused.get("refusal").unwrap().get("observed"),
            Some(&s(reader.1)),
            "{verb} unexpected observed: {refused:?}"
        );
    }
    let refused_replay = retry();
    assert_mission_refusal(&refused_replay, replay.0);
    assert_eq!(
        refused_replay.get("refusal").unwrap().get("observed"),
        Some(&s(replay.1)),
        "replay unexpected observed: {refused_replay:?}"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), edited);
    assert_eq!(fs::read_to_string(receipt).unwrap(), updated);
}

fn canonical_json(tree: &Tree) -> String {
    tree.to_canonical().unwrap().as_str().to_owned()
}

fn replace_once(haystack: &str, old: &Tree, new: &Tree) -> String {
    let old_s = canonical_json(old);
    let new_s = canonical_json(new);
    assert_eq!(haystack.matches(old_s.as_str()).count(), 1);
    haystack.replacen(old_s.as_str(), new_s.as_str(), 1)
}

fn set_field(entry: &Tree, field: &str, value: Tree) -> Tree {
    let Tree::Obj(mut pairs) = entry.clone() else {
        panic!("expected JSON object");
    };
    let slot = pairs
        .iter_mut()
        .find(|(k, _)| k == field)
        .expect("field present");
    slot.1 = value;
    Tree::Obj(pairs)
}

fn insert_field(entry: &Tree, field: &str, value: Tree) -> Tree {
    let Tree::Obj(mut pairs) = entry.clone() else {
        panic!("expected JSON object");
    };
    assert!(!pairs.iter().any(|(k, _)| k == field));
    pairs.push((field.to_owned(), value));
    Tree::Obj(pairs)
}

type StoreSnapshot = Vec<(SystemTime, Vec<u8>)>;

fn backdate_store(store: &Path, answer_path: &str) -> (Vec<PathBuf>, StoreSnapshot) {
    let mut files = vec![PathBuf::from(answer_path)];
    files.extend(
        fs::read_dir(store.join("keys"))
            .unwrap()
            .map(|e| e.unwrap().path()),
    );
    for file in &files {
        fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000))
            .unwrap();
    }
    let before = files
        .iter()
        .map(|p| {
            (
                fs::metadata(p).unwrap().modified().unwrap(),
                fs::read(p).unwrap(),
            )
        })
        .collect();
    (files, before)
}

fn read_store_snapshot(files: &[PathBuf]) -> StoreSnapshot {
    files
        .iter()
        .map(|p| {
            (
                fs::metadata(p).unwrap().modified().unwrap(),
                fs::read(p).unwrap(),
            )
        })
        .collect()
}

fn assert_per_load_stance_quantifiers(body: &Tree) {
    assert_eq!(
        body.get("quantifiers").and_then(Tree::as_str),
        Some("forall-loads-exists-stance")
    );
    assert!(
        body.get("quantifier_echo")
            .and_then(Tree::as_str)
            .is_some_and(|echo| echo.starts_with("REVERSED quantifiers (per-payload stance):")),
        "missing reversed stance quantifier_echo in {body:?}"
    );
}

#[cfg(feature = "meter")]
fn ledger_state(ledger: &Path) -> (u64, u64) {
    (
        frob_verbs::envelope_meter::Meter::at(ledger)
            .total("adhoc")
            .unwrap()
            .rows,
        frob_chronicle::m0::open(ledger)
            .unwrap()
            .latest_commit_seq()
            .unwrap()
            .as_u64(),
    )
}

#[test]
fn replay_per_world_stance_inclusion_retains_witnesses_and_rejects_tampering() {
    use frob_mission::rat::parse_ratio;

    let dir = temp_dir("replay-per-world-inc");
    let ledger = dir.join("ledger.db");
    let d = dispatch().with_store_path(&ledger);

    for (tag, sets, distinct_check) in [
        (
            "per-load-width",
            &PER_LOAD_WIDTH_SETS[..],
            Some(("chosen_half_width_m", 1usize)),
        ),
        (
            "per-load-shift",
            &PER_LOAD_SHIFT_SETS[..],
            Some(("chosen_center_shift_x_m", 2usize)),
        ),
        ("per-load-point-inc", &PER_LOAD_POINT_INC_SETS[..], None),
    ] {
        let (mission, first) = new_and_synth(&d, &dir, tag, "stance", sets, tag);
        let store = dir.join(format!("store-{tag}"));
        let result = first.get("result").unwrap();
        assert_per_load_stance_quantifiers(result);
        assert_eq!(result.get("exact_boundary_m"), Some(&Tree::Null));
        assert_eq!(result.get("boundary_included"), Some(&Tree::Null));
        assert_eq!(result.get("budget_exhausted"), Some(&Tree::Bool(false)));
        assert!(
            result
                .get("steps_used")
                .and_then(Tree::as_int53)
                .is_some_and(|n| (4..=2048).contains(&n))
        );
        assert!(
            result
                .get("certificates")
                .and_then(Tree::as_array)
                .unwrap()
                .is_empty()
        );
        let inc = result.get("included").and_then(Tree::as_array).unwrap();
        assert_eq!(inc.len(), 1);
        assert!(
            result
                .get("excluded")
                .and_then(Tree::as_array)
                .unwrap()
                .is_empty()
        );
        assert!(
            result
                .get("undecided")
                .and_then(Tree::as_array)
                .unwrap()
                .is_empty()
        );
        let cell = &inc[0];
        assert_eq!(
            cell.get("id").and_then(Tree::as_str),
            Some("stance-per-load-included")
        );
        assert!(cell.get("witness_half_width_m").is_none());
        assert!(cell.get("witness_center_shift_x_m").is_none());
        assert!(cell.get("vertices").is_none());
        let witnesses_tree = cell.get("per_load_witnesses").unwrap();
        let witnesses = witnesses_tree.as_array().unwrap();
        assert_eq!(witnesses.len(), 4);
        if let Some((field, other_idx)) = distinct_check {
            let v0 = parse_ratio(witnesses[0].get(field).unwrap().as_str().unwrap()).unwrap();
            let v_other =
                parse_ratio(witnesses[other_idx].get(field).unwrap().as_str().unwrap()).unwrap();
            assert!(
                v_other < v0,
                "{tag}: expected distinct {field}, got {v_other} vs {v0}"
            );
        } else {
            for w in witnesses {
                assert_eq!(w.get("chosen_half_width_m"), Some(&s("1/10")));
                assert_eq!(w.get("chosen_center_shift_x_m"), Some(&s("0")));
            }
        }

        let answer_path = result.get("answer_path").unwrap().as_str().unwrap();
        let saved = Tree::parse(fs::read(answer_path).unwrap().as_slice()).unwrap();
        assert_per_load_stance_quantifiers(&saved);
        assert_eq!(
            saved.get("included").unwrap().as_array().unwrap()[0].get("per_load_witnesses"),
            Some(witnesses_tree)
        );

        let shown = call(&d, "mission.show", obj([("answer", s(answer_path))]), None);
        assert_eq!(shown.get("ok"), Some(&Tree::Bool(true)));
        let show_res = shown.get("result").unwrap();
        assert_per_load_stance_quantifiers(show_res);
        let show_cell = &show_res.get("included").unwrap().as_array().unwrap()[0];
        assert_eq!(show_cell.get("per_load_witnesses"), Some(witnesses_tree));
        assert!(show_cell.get("witness_half_width_m").is_none());

        let separated = call(
            &d,
            "mission.separate",
            obj([("answer", s(answer_path))]),
            None,
        );
        assert_eq!(separated.get("ok"), Some(&Tree::Bool(true)));
        let sep_res = separated.get("result").unwrap();
        assert_per_load_stance_quantifiers(sep_res);
        let sep_cell = &sep_res.get("separable_cells").unwrap().as_array().unwrap()[0];
        assert_eq!(sep_cell.get("per_load_witnesses"), Some(witnesses_tree));
        assert!(sep_cell.get("witness_half_width_m").is_none());

        let (files, before) = backdate_store(&store, answer_path);
        #[cfg(feature = "meter")]
        let admitted = ledger_state(&ledger);
        let retry = || {
            call(
                &d,
                "mission.synthesize",
                synth_args(&mission, &store),
                Some(tag),
            )
        };
        let replayed = retry();
        assert_replay(&first, &replayed, "Estimated");
        assert_per_load_stance_quantifiers(replayed.get("result").unwrap());
        assert_eq!(
            read_store_snapshot(&files),
            before,
            "{tag} rewrote stored evidence on replay"
        );
        #[cfg(feature = "meter")]
        assert_eq!(ledger_state(&ledger), admitted);

        // Matching-receipt tamper controls -> FROB-REF-819 without writes or meter charges.
        let original = fs::read_to_string(answer_path).unwrap();
        let mut edits = Vec::new();
        if let Some((field, other_idx)) = distinct_check {
            let mut same_geom = witnesses.to_vec();
            same_geom[other_idx] = set_field(
                &same_geom[other_idx],
                field,
                witnesses[0].get(field).unwrap().clone(),
            );
            edits.push(replace_once(
                &original,
                witnesses_tree,
                &Tree::Arr(same_geom),
            ));
        }
        if tag == "per-load-width" {
            let mut duplicated = witnesses.to_vec();
            duplicated[1] = witnesses[0].clone();
            edits.push(replace_once(
                &original,
                witnesses_tree,
                &Tree::Arr(duplicated),
            ));
            edits.push(replace_once(
                &original,
                witnesses_tree,
                &Tree::Arr(witnesses[..3].to_vec()),
            ));
            let mut bad_force = witnesses.to_vec();
            let mut forces = bad_force[0]
                .get("forces_newton")
                .unwrap()
                .as_array()
                .unwrap()
                .to_vec();
            forces[0] = if forces[0] == s("0") { s("1") } else { s("0") };
            bad_force[0] = set_field(&bad_force[0], "forces_newton", Tree::Arr(forces));
            edits.push(replace_once(
                &original,
                witnesses_tree,
                &Tree::Arr(bad_force),
            ));
            let mut bad_torque = witnesses.to_vec();
            bad_torque[0] = set_field(&bad_torque[0], "support_torque", str_arr(&["0", "0", "0"]));
            edits.push(replace_once(
                &original,
                witnesses_tree,
                &Tree::Arr(bad_torque),
            ));
            let mut stray_witness = witnesses.to_vec();
            stray_witness[0] = insert_field(&stray_witness[0], "extra", s("1"));
            edits.push(replace_once(
                &original,
                witnesses_tree,
                &Tree::Arr(stray_witness),
            ));
            edits.push(replace_once(
                &original,
                cell,
                &set_field(cell, "id", s("stance-custom")),
            ));
            edits.push(replace_once(
                &original,
                cell,
                &insert_field(cell, "reason", s("stray")),
            ));
            edits.push(canonical_json(&set_field(
                &saved,
                "steps_used",
                Tree::Num("3".to_owned()),
            )));
            edits.push(canonical_json(&set_field(
                &saved,
                "steps_used",
                Tree::Num("2049".to_owned()),
            )));
            edits.push(canonical_json(&set_field(
                &saved,
                "steps_used",
                Tree::Num("1000000".to_owned()),
            )));
            edits.push(canonical_json(&insert_field(
                &saved,
                "evidence",
                obj([("class", s("Certified"))]),
            )));
            edits.push(canonical_json(&insert_field(
                &saved,
                "replayed_idempotent",
                Tree::Bool(false),
            )));
            edits.push(canonical_json(&set_field(
                &saved,
                "all_certificates_verified",
                Tree::Bool(true),
            )));
            edits.push(canonical_json(&set_field(
                &saved,
                "certificates",
                Tree::Arr(vec![obj([("cell_id", s("forged"))])]),
            )));
        } else if tag == "per-load-point-inc" {
            let mut off_point = witnesses.to_vec();
            off_point[0] = set_field(&off_point[0], "chosen_half_width_m", s("1/5"));
            edits.push(replace_once(
                &original,
                witnesses_tree,
                &Tree::Arr(off_point),
            ));
        }
        for edited in edits {
            assert_inconsistent_answer(&store, answer_path, &edited, retry, PER_LOAD_INCONSISTENT);
        }
        if tag == "per-load-width" {
            // Extra /authorization keys refuse consistently with FROB-REF-816 across
            // replay, show, and separate without touching stored files or meter ledger.
            let extra_auth = canonical_json(&set_field(
                &saved,
                "authorization",
                insert_field(
                    saved.get("authorization").unwrap(),
                    "override",
                    Tree::Bool(true),
                ),
            ));
            assert_show_separate_and_replay_refuse(
                &d,
                &store,
                answer_path,
                &extra_auth,
                ("FROB-REF-816", "extra:override"),
                retry,
                ("FROB-REF-816", "extra:override"),
            );
        }
        #[cfg(feature = "meter")]
        assert_eq!(ledger_state(&ledger), admitted);
    }
}

#[test]
fn replay_per_world_stance_exclusion_verifies_farkas_and_rejects_tampering() {
    let d = dispatch();
    let dir = temp_dir("replay-per-world-exc");

    for (tag, sets, expected_mode) in [
        (
            "per-load-exc-b",
            &PER_LOAD_EXC_WIDTH_SETS[..],
            "affine-rhs-interval",
        ),
        ("per-load-exc-dx", &PER_LOAD_EXC_SHIFT_SETS[..], "fixed"),
        ("per-load-point-exc", &PER_LOAD_POINT_EXC_SETS[..], "fixed"),
    ] {
        let (mission, first) = new_and_synth(&d, &dir, tag, "stance", sets, tag);
        let store = dir.join(format!("store-{tag}"));
        let retry = || {
            call(
                &d,
                "mission.synthesize",
                synth_args(&mission, &store),
                Some(tag),
            )
        };
        let replayed = retry();
        assert_replay(&first, &replayed, "Estimated");
        let result = first.get("result").unwrap();
        assert_per_load_stance_quantifiers(result);
        assert_per_load_stance_quantifiers(replayed.get("result").unwrap());
        assert!(
            result
                .get("included")
                .and_then(Tree::as_array)
                .unwrap()
                .is_empty()
        );
        assert!(
            result
                .get("undecided")
                .and_then(Tree::as_array)
                .unwrap()
                .is_empty()
        );
        assert_eq!(result.get("budget_exhausted"), Some(&Tree::Bool(false)));
        assert!(
            result
                .get("steps_used")
                .and_then(Tree::as_int53)
                .is_some_and(|n| (1..=2048).contains(&n))
        );
        let exc_cell = &result.get("excluded").and_then(Tree::as_array).unwrap()[0];
        assert_eq!(
            exc_cell.get("id").and_then(Tree::as_str),
            Some("stance-per-load-excluded")
        );
        assert_eq!(
            exc_cell.get("farkas_mode").and_then(Tree::as_str),
            Some(expected_mode)
        );
        let answer_path = result.get("answer_path").unwrap().as_str().unwrap();
        let refuted = call(
            &d,
            "mission.refute",
            obj([("answer", s(answer_path))]),
            None,
        );
        assert_eq!(refuted.get("ok"), Some(&Tree::Bool(true)));
        let ref_res = refuted.get("result").unwrap();
        assert_per_load_stance_quantifiers(ref_res);
        assert_eq!(ref_res.get("has_refutations"), Some(&Tree::Bool(true)));
        let separated = call(
            &d,
            "mission.separate",
            obj([("answer", s(answer_path))]),
            None,
        );
        assert_eq!(separated.get("ok"), Some(&Tree::Bool(true)));
        let sep_res = separated.get("result").unwrap();
        assert_per_load_stance_quantifiers(sep_res);
        assert_eq!(
            sep_res
                .get("blocked_cells")
                .and_then(Tree::as_array)
                .unwrap()
                .len(),
            1
        );

        let original = fs::read_to_string(answer_path).unwrap();
        let saved = Tree::parse(original.as_bytes()).unwrap();
        let mut edits = vec![
            replace_once(
                &original,
                exc_cell,
                &set_field(exc_cell, "multipliers", str_arr(&["1", "0", "0"])),
            ),
            replace_once(
                &original,
                exc_cell,
                &set_field(exc_cell, "id", s("stance-custom")),
            ),
            replace_once(
                &original,
                exc_cell,
                &insert_field(exc_cell, "reason", s("stray")),
            ),
            canonical_json(&set_field(&saved, "steps_used", Tree::Num("0".to_owned()))),
            canonical_json(&set_field(
                &saved,
                "steps_used",
                Tree::Num("2049".to_owned()),
            )),
            canonical_json(&set_field(
                &saved,
                "steps_used",
                Tree::Num("1000000".to_owned()),
            )),
            canonical_json(&insert_field(
                &saved,
                "evidence",
                obj([("class", s("Certified"))]),
            )),
        ];
        if expected_mode == "affine-rhs-interval" {
            let bad_gap = set_field(
                exc_cell,
                "gap",
                set_field(exc_cell.get("gap").unwrap(), "at_lower_v", s("0")),
            );
            let bad_v = set_field(
                exc_cell,
                "v_interval",
                obj([
                    ("bracket", s("[4, 9/2]")),
                    ("lo", s("4")),
                    ("hi", s("9/2")),
                    ("lo_closed", Tree::Bool(true)),
                    ("hi_closed", Tree::Bool(true)),
                ]),
            );
            let third_field = set_field(
                exc_cell,
                "gap",
                insert_field(exc_cell.get("gap").unwrap(), "at_middle_v", s("1")),
            );
            edits.extend([
                replace_once(&original, exc_cell, &bad_gap),
                replace_once(&original, exc_cell, &third_field),
                replace_once(&original, exc_cell, &bad_v),
                replace_once(
                    &original,
                    exc_cell,
                    &set_field(exc_cell, "farkas_mode", s("fixed")),
                ),
                replace_once(
                    &original,
                    exc_cell,
                    &set_field(exc_cell, "failing_load_corner", str_arr(&["999", "999"])),
                ),
            ]);
        } else {
            edits.push(replace_once(
                &original,
                exc_cell,
                &set_field(exc_cell, "gap", s("0")),
            ));
        }
        for edited in edits {
            assert_inconsistent_answer(&store, answer_path, &edited, retry, PER_LOAD_INCONSISTENT);
        }
    }
}

#[test]
fn replay_per_world_stance_budget_undecided_and_stop_reasons() {
    let d = dispatch();
    let dir = temp_dir("replay-per-world-und");

    // 1. Explicit budget_steps = 0 and budget_steps = 1 both replay cleanly as Estimated
    //    with exact solver ID and user-budget stop reason.
    for (tag, limit) in [("per-load-und-0", 0i64), ("per-load-und-1", 1i64)] {
        let (mission, first) = new_and_synth_with_budget(
            &d,
            &dir,
            tag,
            "stance",
            &PER_LOAD_WIDTH_SETS,
            tag,
            Some(limit),
        );
        let store = dir.join(format!("store-{tag}"));
        let retry = || {
            call(
                &d,
                "mission.synthesize",
                synth_args_with_budget(&mission, &store, Some(limit)),
                Some(tag),
            )
        };
        let replayed = retry();
        assert_replay(&first, &replayed, "Estimated");
        let res = first.get("result").unwrap();
        assert_per_load_stance_quantifiers(res);
        assert_per_load_stance_quantifiers(replayed.get("result").unwrap());
        assert_eq!(res.get("budget_exhausted"), Some(&Tree::Bool(true)));
        assert_eq!(res.get("steps_used").and_then(Tree::as_int53), Some(limit));
        assert!(
            res.get("included")
                .and_then(Tree::as_array)
                .unwrap()
                .is_empty()
        );
        assert!(
            res.get("excluded")
                .and_then(Tree::as_array)
                .unwrap()
                .is_empty()
        );
        let und_cell = &res.get("undecided").and_then(Tree::as_array).unwrap()[0];
        assert_eq!(
            und_cell.get("id").and_then(Tree::as_str),
            Some("stance-per-load-undecided")
        );
        assert_eq!(
            und_cell.get("reason").and_then(Tree::as_str),
            Some("step budget exhausted during exact rational LP simplex")
        );

        let path = res.get("answer_path").unwrap().as_str().unwrap();
        let orig = fs::read_to_string(path).unwrap();
        let saved = Tree::parse(orig.as_bytes()).unwrap();
        let shrunk = set_field(
            und_cell,
            "interval",
            obj([
                ("bracket", s("[1/20, 1/5]")),
                ("lo", s("1/20")),
                ("hi", s("1/5")),
                ("lo_closed", Tree::Bool(true)),
                ("hi_closed", Tree::Bool(true)),
            ]),
        );
        let mut edits = vec![
            replace_once(&orig, und_cell, &shrunk),
            replace_once(
                &orig,
                und_cell,
                &set_field(und_cell, "id", s("stance-custom")),
            ),
            replace_once(
                &orig,
                und_cell,
                &set_field(und_cell, "reason", s("arbitrary stop reason")),
            ),
            replace_once(&orig, und_cell, &insert_field(und_cell, "gap", s("1"))),
            canonical_json(&set_field(&saved, "budget_exhausted", Tree::Bool(false))),
            canonical_json(&set_field(
                &saved,
                "steps_used",
                Tree::Num((limit + 1).to_string()),
            )),
        ];
        if limit == 0 {
            edits.push(canonical_json(&insert_field(
                &saved,
                "evidence",
                obj([("class", s("Certified"))]),
            )));
        }
        if limit == 1 {
            edits.push(canonical_json(&set_field(
                &saved,
                "steps_used",
                Tree::Num("0".to_owned()),
            )));
            edits.push(replace_once(
                &orig,
                und_cell,
                &set_field(
                    und_cell,
                    "reason",
                    s("exact rational LP simplex iteration limit reached"),
                ),
            ));
        }
        for edited in edits {
            assert_inconsistent_answer(&store, path, &edited, retry, PER_LOAD_INCONSISTENT);
        }
    }

    let make_undecided = |base: &Tree, reason: &str, steps: i64| -> String {
        let und = obj([
            ("id", s("stance-per-load-undecided")),
            ("parameter", s("half_width_m")),
            (
                "interval",
                obj([
                    ("bracket", s("[1/20, 1/4]")),
                    ("lo", s("1/20")),
                    ("hi", s("1/4")),
                    ("lo_closed", Tree::Bool(true)),
                    ("hi_closed", Tree::Bool(true)),
                ]),
            ),
            ("reason", s(reason)),
        ]);
        let doc = set_field(base, "included", Tree::Arr(vec![]));
        let doc = set_field(&doc, "undecided", Tree::Arr(vec![und]));
        let doc = set_field(&doc, "budget_exhausted", Tree::Bool(true));
        canonical_json(&set_field(&doc, "steps_used", Tree::Num(steps.to_string())))
    };

    // 2. Unlimited budget: synthetic structural compatibility cases for the internal
    //    512-iteration simplex cap (a valid 3x5 stance LP has <= 90 vertices by
    //    McMullen's UBT, so the real solver does not produce this outcome; replay
    //    preserves compatibility on 512..=2048 and rejects < 512, > 2048, or any
    //    user-budget exhaustion reason when budget_steps is None).
    let (mission, first) = new_and_synth(
        &d,
        &dir,
        "per-load-unbounded",
        "stance",
        &PER_LOAD_WIDTH_SETS,
        "per-load-unbounded",
    );
    let store = dir.join("store-per-load-unbounded");
    let retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&mission, &store),
            Some("per-load-unbounded"),
        )
    };
    let path = first
        .get("result")
        .unwrap()
        .get("answer_path")
        .unwrap()
        .as_str()
        .unwrap();
    let saved = Tree::parse(fs::read(path).unwrap().as_slice()).unwrap();
    for synthetic_simplex_steps in [512i64, 2048i64] {
        let synthetic_compat = make_undecided(
            &saved,
            "exact rational LP simplex iteration limit reached",
            synthetic_simplex_steps,
        );
        rewrite_answer_and_receipt(&store, path, &synthetic_compat);
        let simplex_replay = retry();
        assert_eq!(simplex_replay.get("ok"), Some(&Tree::Bool(true)));
        assert_eq!(
            simplex_replay.get("idempotent_replay"),
            Some(&Tree::Bool(true))
        );
        assert_eq!(
            simplex_replay
                .get("evidence")
                .and_then(|e| e.get("class"))
                .and_then(Tree::as_str),
            Some("Estimated")
        );
        assert_per_load_stance_quantifiers(simplex_replay.get("result").unwrap());
    }

    for forged in [
        make_undecided(
            &saved,
            "exact rational LP simplex iteration limit reached",
            511,
        ),
        make_undecided(
            &saved,
            "exact rational LP simplex iteration limit reached",
            0,
        ),
        make_undecided(
            &saved,
            "exact rational LP simplex iteration limit reached",
            2049,
        ),
        make_undecided(
            &saved,
            "exact rational LP simplex iteration limit reached",
            1_000_000,
        ),
        make_undecided(
            &saved,
            "step budget exhausted during exact rational LP simplex",
            0,
        ),
        make_undecided(
            &saved,
            "step budget exhausted during exact rational LP simplex",
            512,
        ),
        make_undecided(
            &saved,
            "step budget exhausted during exact rational LP simplex",
            2047,
        ),
    ] {
        assert_inconsistent_answer(&store, path, &forged, retry, PER_LOAD_INCONSISTENT);
    }

    // 3. Explicit user budgets >= 2048: user-budget exhaustion is mechanically
    //    impossible (4 corners * 512 iters never requests a 2049th step), and
    //    no branch may exceed 2048 even when budget_steps > 2048.
    for (tag, limit) in [
        ("per-load-cap-2048", 2048i64),
        ("per-load-cap-5000", 5000i64),
    ] {
        let (cap_mission, cap_first) = new_and_synth_with_budget(
            &d,
            &dir,
            tag,
            "stance",
            &PER_LOAD_WIDTH_SETS,
            tag,
            Some(limit),
        );
        let cap_store = dir.join(format!("store-{tag}"));
        let cap_retry = || {
            call(
                &d,
                "mission.synthesize",
                synth_args_with_budget(&cap_mission, &cap_store, Some(limit)),
                Some(tag),
            )
        };
        assert_replay(&cap_first, &cap_retry(), "Estimated");
        let cap_path = cap_first
            .get("result")
            .unwrap()
            .get("answer_path")
            .unwrap()
            .as_str()
            .unwrap();
        let cap_saved = Tree::parse(fs::read(cap_path).unwrap().as_slice()).unwrap();
        for forged in [
            make_undecided(
                &cap_saved,
                "step budget exhausted during exact rational LP simplex",
                limit,
            ),
            make_undecided(
                &cap_saved,
                "step budget exhausted during exact rational LP simplex",
                2047,
            ),
            make_undecided(
                &cap_saved,
                "exact rational LP simplex iteration limit reached",
                2049,
            ),
            canonical_json(&set_field(
                &cap_saved,
                "steps_used",
                Tree::Num("2049".to_owned()),
            )),
        ] {
            assert_inconsistent_answer(
                &cap_store,
                cap_path,
                &forged,
                cap_retry,
                PER_LOAD_INCONSISTENT,
            );
        }
    }
}

#[test]
fn show_and_separate_verify_resealed_per_world_stance_self_consistency() {
    let d = dispatch();
    let dir = temp_dir("show-sep-consistency");

    // 1. Honest joint docking, joint stance (full + budget=0), and per-world stance
    //    positives remain accepted by both mission.show and mission.separate.
    let (_, dock_env) = new_and_synth(
        &d,
        &dir,
        "honest-dock",
        "docking",
        &["command_bound=3/4"],
        "honest-dock",
    );
    let (_, joint_st_env) = new_and_synth(
        &d,
        &dir,
        "honest-joint-st",
        "stance",
        &["half_width=1/6..3/10"],
        "honest-joint-st",
    );
    let (_, joint_b0_env) = new_and_synth_with_budget(
        &d,
        &dir,
        "honest-joint-b0",
        "stance",
        &["half_width=1/6..3/10"],
        "honest-joint-b0",
        Some(0),
    );
    for env in [&dock_env, &joint_st_env, &joint_b0_env] {
        let ans = env
            .get("result")
            .unwrap()
            .get("answer_path")
            .unwrap()
            .as_str()
            .unwrap();
        for verb in ["mission.show", "mission.separate", "mission.refute"] {
            let resp = call(&d, verb, obj([("answer", s(ans))]), None);
            assert_eq!(resp.get("ok"), Some(&Tree::Bool(true)), "{verb}: {resp:?}");
        }
    }
    let joint_st_ans = joint_st_env
        .get("result")
        .unwrap()
        .get("answer_path")
        .unwrap()
        .as_str()
        .unwrap();
    let joint_sep = call(
        &d,
        "mission.separate",
        obj([("answer", s(joint_st_ans))]),
        None,
    );
    assert_eq!(
        joint_sep
            .get("result")
            .unwrap()
            .get("separable_cells")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .get("witness_half_width_m"),
        Some(&s("3/14"))
    );

    // 2. Per-world width inclusion: test genuinely resealed authorization tampers,
    //    shape/quantifier tampers, common-design impersonation, flattened width, and
    //    real cross-mission witness splices (different weight, load box, half-length).
    let (_, width_env) = new_and_synth(
        &d,
        &dir,
        "reader-width",
        "stance",
        &PER_LOAD_WIDTH_SETS,
        "reader-width",
    );
    let width_store = dir.join("store-reader-width");
    let width_res = width_env.get("result").unwrap();
    let width_path = width_res.get("answer_path").unwrap().as_str().unwrap();
    let width_orig = fs::read_to_string(width_path).unwrap();
    let width_saved = Tree::parse(width_orig.as_bytes()).unwrap();
    let width_cell = &width_res.get("included").unwrap().as_array().unwrap()[0];
    let width_witnesses_tree = width_cell.get("per_load_witnesses").unwrap();
    let width_witnesses = width_witnesses_tree.as_array().unwrap();
    let width_refute = call(&d, "mission.refute", obj([("answer", s(width_path))]), None);
    assert_eq!(width_refute.get("ok"), Some(&Tree::Bool(true)));
    let width_ref_res = width_refute.get("result").unwrap();
    assert_per_load_stance_quantifiers(width_ref_res);
    assert_eq!(
        width_ref_res.get("has_refutations"),
        Some(&Tree::Bool(false))
    );
    assert_eq!(
        width_ref_res.get("excluded_count").and_then(Tree::as_int53),
        Some(0)
    );

    // Real donor missions for genuine cross-mission physical splices.
    let (_, donor_weight_env) = new_and_synth(
        &d,
        &dir,
        "donor-weight",
        "stance",
        &[
            "half_length=1/3",
            "half_width=1/20..1/4",
            "weight=420",
            "capacity=250,100,250,100",
            "floor=0",
            "px=-10..10",
            "py=15..45",
            "quantifiers=forall-loads-exists-stance",
        ],
        "donor-weight",
    );
    let (_, donor_box_env) = new_and_synth(
        &d,
        &dir,
        "donor-box",
        "stance",
        &[
            "half_length=1/3",
            "half_width=1/20..1/4",
            "weight=400",
            "capacity=250,50,250,50",
            "floor=0",
            "px=-10..10",
            "py=15..40",
            "quantifiers=forall-loads-exists-stance",
        ],
        "donor-box",
    );
    let (_, donor_len_env) = new_and_synth(
        &d,
        &dir,
        "donor-len",
        "stance",
        &[
            "half_length=1/2",
            "half_width=1/20..1/4",
            "weight=400",
            "capacity=250,50,250,50",
            "floor=0",
            "px=-10..10",
            "py=15..45",
            "quantifiers=forall-loads-exists-stance",
        ],
        "donor-len",
    );
    let first_witness = |env: &Tree| -> Tree {
        env.get("result")
            .unwrap()
            .get("included")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .get("per_load_witnesses")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .clone()
    };

    // Authorization tampers -> FROB-REF-816.
    let extra_auth = canonical_json(&set_field(
        &width_saved,
        "authorization",
        insert_field(
            width_saved.get("authorization").unwrap(),
            "override",
            Tree::Bool(true),
        ),
    ));
    assert_show_and_separate_refuse(
        &d,
        &width_store,
        width_path,
        &extra_auth,
        "FROB-REF-816",
        "extra:override",
    );
    let true_auth = canonical_json(&set_field(
        &width_saved,
        "authorization",
        set_field(
            width_saved.get("authorization").unwrap(),
            "execution_authorized",
            Tree::Bool(true),
        ),
    ));
    assert_show_and_separate_refuse(
        &d,
        &width_store,
        width_path,
        &true_auth,
        "FROB-REF-816",
        "true:execution_authorized",
    );

    // Common-design impersonation: replace per_load_witnesses with joint stance fields.
    let fake_vertices: Vec<Tree> = width_witnesses
        .iter()
        .map(|w| {
            obj([
                ("first_moment", w.get("first_moment").unwrap().clone()),
                ("support_torque", w.get("support_torque").unwrap().clone()),
                ("forces_newton", w.get("forces_newton").unwrap().clone()),
            ])
        })
        .collect();
    let impersonated_cell = obj([
        ("id", s("stance-per-load-included")),
        ("parameter", s("half_width_m")),
        ("interval", width_cell.get("interval").unwrap().clone()),
        (
            "witness_half_width_m",
            width_witnesses[0]
                .get("chosen_half_width_m")
                .unwrap()
                .clone(),
        ),
        (
            "witness_center_shift_x_m",
            width_witnesses[0]
                .get("chosen_center_shift_x_m")
                .unwrap()
                .clone(),
        ),
        ("vertices", Tree::Arr(fake_vertices)),
        ("certificate_ids", Tree::Arr(vec![])),
    ]);
    let mut flat_width = width_witnesses.to_vec();
    flat_width[1] = set_field(
        &flat_width[1],
        "chosen_half_width_m",
        width_witnesses[0]
            .get("chosen_half_width_m")
            .unwrap()
            .clone(),
    );
    let mut shifted_fixed_dx = width_witnesses.to_vec();
    shifted_fixed_dx[0] = set_field(&shifted_fixed_dx[0], "chosen_center_shift_x_m", s("1/100"));
    let mut neg_force = width_witnesses.to_vec();
    let mut neg_forces = neg_force[0]
        .get("forces_newton")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    neg_forces[0] = s("-10");
    neg_force[0] = set_field(&neg_force[0], "forces_newton", Tree::Arr(neg_forces));
    let mut impossible_inc_corner = width_witnesses.to_vec();
    impossible_inc_corner[0] = set_field(
        &set_field(
            &impossible_inc_corner[0],
            "first_moment",
            str_arr(&["999", "45"]),
        ),
        "support_torque",
        str_arr(&["45", "-999", "0"]),
    );
    let mut dup_corner = width_witnesses.to_vec();
    dup_corner[1] = width_witnesses[0].clone();
    let splice_corner0 = |donor: &Tree| -> String {
        let mut spliced = width_witnesses.to_vec();
        spliced[0] = first_witness(donor);
        replace_once(&width_orig, width_witnesses_tree, &Tree::Arr(spliced))
    };

    for bad in [
        canonical_json(&insert_field(
            &width_saved,
            "evidence",
            obj([("class", s("Certified"))]),
        )),
        canonical_json(&set_field(
            &width_saved,
            "all_certificates_verified",
            Tree::Bool(true),
        )),
        canonical_json(&set_field(
            &width_saved,
            "quantifier_echo",
            joint_st_env
                .get("result")
                .unwrap()
                .get("quantifier_echo")
                .unwrap()
                .clone(),
        )),
        canonical_json(&set_field(
            &width_saved,
            "steps_used",
            Tree::Num("2049".to_owned()),
        )),
        replace_once(&width_orig, width_cell, &impersonated_cell),
        replace_once(&width_orig, width_witnesses_tree, &Tree::Arr(flat_width)),
        replace_once(
            &width_orig,
            width_witnesses_tree,
            &Tree::Arr(shifted_fixed_dx),
        ),
        replace_once(&width_orig, width_witnesses_tree, &Tree::Arr(neg_force)),
        replace_once(
            &width_orig,
            width_witnesses_tree,
            &Tree::Arr(impossible_inc_corner),
        ),
        replace_once(&width_orig, width_witnesses_tree, &Tree::Arr(dup_corner)),
        splice_corner0(&donor_weight_env),
        splice_corner0(&donor_box_env),
        splice_corner0(&donor_len_env),
    ] {
        assert_show_and_separate_refuse(
            &d,
            &width_store,
            width_path,
            &bad,
            "FROB-REF-802",
            READER_INCONSISTENT,
        );
    }

    // 3. Per-world shift inclusion: flattening chosen_center_shift_x_m breaks shared half_length_m.
    let (_, shift_env) = new_and_synth(
        &d,
        &dir,
        "reader-shift",
        "stance",
        &PER_LOAD_SHIFT_SETS,
        "reader-shift",
    );
    let shift_store = dir.join("store-reader-shift");
    let shift_res = shift_env.get("result").unwrap();
    let shift_path = shift_res.get("answer_path").unwrap().as_str().unwrap();
    let shift_orig = fs::read_to_string(shift_path).unwrap();
    let shift_witnesses_tree = shift_res.get("included").unwrap().as_array().unwrap()[0]
        .get("per_load_witnesses")
        .unwrap();
    let shift_witnesses = shift_witnesses_tree.as_array().unwrap();
    let mut flat_shift = shift_witnesses.to_vec();
    flat_shift[2] = set_field(
        &flat_shift[2],
        "chosen_center_shift_x_m",
        shift_witnesses[0]
            .get("chosen_center_shift_x_m")
            .unwrap()
            .clone(),
    );
    let flat_shift_json = replace_once(&shift_orig, shift_witnesses_tree, &Tree::Arr(flat_shift));
    assert_show_and_separate_refuse(
        &d,
        &shift_store,
        shift_path,
        &flat_shift_json,
        "FROB-REF-802",
        READER_INCONSISTENT,
    );

    // 4. Per-world affine exclusion: altering a positive gap endpoint, forging an
    //    impossible failing load corner, zeroing Farkas multipliers, or attaching a
    //    forged certificate must be rejected by show, separate, and refute.
    let (_, exc_env) = new_and_synth(
        &d,
        &dir,
        "reader-exc",
        "stance",
        &PER_LOAD_EXC_WIDTH_SETS,
        "reader-exc",
    );
    let exc_store = dir.join("store-reader-exc");
    let exc_res = exc_env.get("result").unwrap();
    let exc_path = exc_res.get("answer_path").unwrap().as_str().unwrap();
    let exc_refute = call(&d, "mission.refute", obj([("answer", s(exc_path))]), None);
    assert_eq!(exc_refute.get("ok"), Some(&Tree::Bool(true)));
    let exc_ref_res = exc_refute.get("result").unwrap();
    assert_per_load_stance_quantifiers(exc_ref_res);
    assert_eq!(exc_ref_res.get("has_refutations"), Some(&Tree::Bool(true)));
    assert_eq!(
        exc_ref_res.get("excluded_count").and_then(Tree::as_int53),
        Some(1)
    );
    let exc_orig = fs::read_to_string(exc_path).unwrap();
    let exc_saved = Tree::parse(exc_orig.as_bytes()).unwrap();
    let exc_cell = &exc_res.get("excluded").unwrap().as_array().unwrap()[0];
    let exc_gap = exc_cell.get("gap").unwrap();
    let bumped_lo = if exc_gap.get("at_lower_v") == Some(&s("1")) {
        s("2")
    } else {
        s("1")
    };
    let bad_exc_gap = replace_once(
        &exc_orig,
        exc_cell,
        &set_field(exc_cell, "gap", set_field(exc_gap, "at_lower_v", bumped_lo)),
    );
    let third_gap_field = replace_once(
        &exc_orig,
        exc_cell,
        &set_field(
            exc_cell,
            "gap",
            insert_field(exc_gap, "at_middle_v", s("1")),
        ),
    );
    let bad_exc_corner = replace_once(
        &exc_orig,
        exc_cell,
        &set_field(exc_cell, "failing_load_corner", str_arr(&["999", "999"])),
    );
    let zero_exc_multipliers = replace_once(
        &exc_orig,
        exc_cell,
        &set_field(exc_cell, "multipliers", str_arr(&["0", "0", "0"])),
    );
    let forged_exc_cert = canonical_json(&set_field(
        &set_field(
            &exc_saved,
            "excluded",
            Tree::Arr(vec![set_field(
                exc_cell,
                "certificate_id",
                s("forged-cert"),
            )]),
        ),
        "certificates",
        Tree::Arr(vec![obj([("cell_id", s("forged-cert"))])]),
    ));
    for bad in [
        bad_exc_gap,
        third_gap_field,
        bad_exc_corner,
        zero_exc_multipliers,
        forged_exc_cert,
    ] {
        assert_show_and_separate_refuse(
            &d,
            &exc_store,
            exc_path,
            &bad,
            "FROB-REF-802",
            READER_INCONSISTENT,
        );
    }

    // 5. Per-world undecided: honest budget=0 passes, invalid stop reason or impossible
    //    step totals are rejected by show, separate, and refute.
    let (_, und_env) = new_and_synth_with_budget(
        &d,
        &dir,
        "reader-und",
        "stance",
        &PER_LOAD_WIDTH_SETS,
        "reader-und",
        Some(0),
    );
    let und_store = dir.join("store-reader-und");
    let und_res = und_env.get("result").unwrap();
    let und_path = und_res.get("answer_path").unwrap().as_str().unwrap();
    for verb in ["mission.show", "mission.separate", "mission.refute"] {
        let ok = call(&d, verb, obj([("answer", s(und_path))]), None);
        assert_eq!(ok.get("ok"), Some(&Tree::Bool(true)));
    }
    let und_orig = fs::read_to_string(und_path).unwrap();
    let und_saved = Tree::parse(und_orig.as_bytes()).unwrap();
    let und_cell = &und_res.get("undecided").unwrap().as_array().unwrap()[0];
    let bad_reason = replace_once(
        &und_orig,
        und_cell,
        &set_field(und_cell, "reason", s("arbitrary stop reason")),
    );
    let impossible_budget_steps = canonical_json(&set_field(
        &und_saved,
        "steps_used",
        Tree::Num("2048".to_owned()),
    ));
    let simplex_cell = set_field(
        und_cell,
        "reason",
        s("exact rational LP simplex iteration limit reached"),
    );
    let simplex_base = set_field(&und_saved, "undecided", Tree::Arr(vec![simplex_cell]));
    let low_simplex = canonical_json(&set_field(
        &simplex_base,
        "steps_used",
        Tree::Num("511".to_owned()),
    ));
    let high_simplex = canonical_json(&set_field(
        &simplex_base,
        "steps_used",
        Tree::Num("2049".to_owned()),
    ));
    for bad in [
        bad_reason,
        impossible_budget_steps,
        low_simplex,
        high_simplex,
    ] {
        assert_show_and_separate_refuse(
            &d,
            &und_store,
            und_path,
            &bad,
            "FROB-REF-802",
            READER_INCONSISTENT,
        );
    }
}

#[test]
fn show_and_separate_verify_mixed_proof_joint_stance_consistency() {
    let dir = temp_dir("show-sep-mixed-joint");
    let ledger = dir.join("ledger.db");
    let d = dispatch().with_store_path(&ledger);

    // 1. Real positive multi-cell and partial-budget joint stance answers pass offline
    //    frob-cert audit, mission.show, mission.separate, mission.refute, and replay
    //    without false rejections, with exact partitions and certificate sets:
    //    - NS-13: [1/6, 3/14) excluded + [3/14, 3/10] included (3 certs, boundary 3/14)
    //    - Dual-cut 4-cell: [1/20, 3/40) excluded + [3/40, 1/10] included +
    //      (1/10, 3/20] excluded + (3/20, 1/4] excluded (5 certs, boundary 3/40)
    //    - Partial-budget NS-13 (budget_steps=10): [1/6, 3/14) excluded +
    //      [3/14, 3/10] undecided (1 cert, boundary 3/14, boundary_included null)
    let (ns13_mission, ns13_env) = new_and_synth(
        &d,
        &dir,
        "mixed-ns13",
        "stance",
        &["half_width=1/6..3/10"],
        "mixed-ns13",
    );
    let (dual_mission, dual_env) = new_and_synth(
        &d,
        &dir,
        "mixed-dual-cut",
        "stance",
        &[
            "half_length=1/3",
            "half_width=1/20..1/4",
            "weight=400",
            "capacity=250,50,250,50",
            "floor=0",
            "px=-10..10",
            "py=20..30",
        ],
        "mixed-dual-cut",
    );
    let (part_mission, part_env) = new_and_synth_with_budget(
        &d,
        &dir,
        "mixed-partial",
        "stance",
        &["half_width=1/6..3/10"],
        "mixed-partial",
        Some(10),
    );

    struct MixedPositiveCase<'a> {
        tag: &'a str,
        mission: &'a Path,
        env: &'a Tree,
        budget: Option<i64>,
        budget_exhausted: bool,
        included: &'a [&'a str],
        excluded: &'a [&'a str],
        undecided: &'a [&'a str],
        exact_boundary_m: Option<&'a str>,
        boundary_included: Tree,
        cert_kinds: &'a [&'a str],
    }

    fn cell_brackets(cells: &[Tree]) -> Vec<&str> {
        cells
            .iter()
            .map(|c| {
                c.get("interval")
                    .and_then(|iv| iv.get("bracket"))
                    .and_then(Tree::as_str)
                    .unwrap()
            })
            .collect()
    }

    for case in [
        MixedPositiveCase {
            tag: "mixed-ns13",
            mission: &ns13_mission,
            env: &ns13_env,
            budget: None,
            budget_exhausted: false,
            included: &["[3/14, 3/10]"],
            excluded: &["[1/6, 3/14)"],
            undecided: &[],
            exact_boundary_m: Some("3/14"),
            boundary_included: Tree::Bool(true),
            cert_kinds: &["lp-primal", "lp-primal", "lp-farkas"],
        },
        MixedPositiveCase {
            tag: "mixed-dual-cut",
            mission: &dual_mission,
            env: &dual_env,
            budget: None,
            budget_exhausted: false,
            included: &["[3/40, 1/10]"],
            excluded: &["[1/20, 3/40)", "(1/10, 3/20]", "(3/20, 1/4]"],
            undecided: &[],
            exact_boundary_m: Some("3/40"),
            boundary_included: Tree::Bool(true),
            cert_kinds: &[
                "lp-primal",
                "lp-primal",
                "lp-farkas",
                "lp-farkas",
                "lp-farkas",
            ],
        },
        MixedPositiveCase {
            tag: "mixed-partial",
            mission: &part_mission,
            env: &part_env,
            budget: Some(10),
            budget_exhausted: true,
            included: &[],
            excluded: &["[1/6, 3/14)"],
            undecided: &["[3/14, 3/10]"],
            exact_boundary_m: Some("3/14"),
            boundary_included: Tree::Null,
            cert_kinds: &["lp-farkas"],
        },
    ] {
        let tag = case.tag;
        let res = case.env.get("result").unwrap();
        let included = res.get("included").unwrap().as_array().unwrap();
        let excluded = res.get("excluded").unwrap().as_array().unwrap();
        let undecided = res.get("undecided").unwrap().as_array().unwrap();
        let certs = res.get("certificates").unwrap().as_array().unwrap();

        assert_eq!(cell_brackets(included).as_slice(), case.included, "{tag}");
        assert_eq!(cell_brackets(excluded).as_slice(), case.excluded, "{tag}");
        assert_eq!(cell_brackets(undecided).as_slice(), case.undecided, "{tag}");
        assert_eq!(
            res.get("exact_boundary_m").and_then(Tree::as_str),
            case.exact_boundary_m,
            "{tag}"
        );
        assert_eq!(
            res.get("boundary_included"),
            Some(&case.boundary_included),
            "{tag}"
        );
        assert_eq!(
            res.get("budget_exhausted"),
            Some(&Tree::Bool(case.budget_exhausted)),
            "{tag}"
        );

        let mut expected_cids: Vec<&str> = Vec::new();
        for cell in included {
            let cids = cell.get("certificate_ids").unwrap().as_array().unwrap();
            assert_eq!(cids.len(), 2, "{tag} non-point included cell cert count");
            expected_cids.extend(cids.iter().map(|id| id.as_str().unwrap()));
        }
        for cell in excluded {
            expected_cids.push(cell.get("certificate_id").unwrap().as_str().unwrap());
        }
        assert_eq!(certs.len(), case.cert_kinds.len(), "{tag}");
        let actual_cids: Vec<&str> = certs
            .iter()
            .map(|c| c.get("cell_id").unwrap().as_str().unwrap())
            .collect();
        assert_eq!(actual_cids, expected_cids, "{tag}");
        for (cert, &expected_kind) in certs.iter().zip(case.cert_kinds) {
            assert_eq!(
                cert.get("kind").and_then(Tree::as_str),
                Some(expected_kind),
                "{tag}"
            );
            let expected_claim = if expected_kind == "lp-primal" {
                "family-inclusion"
            } else {
                "family-exclusion"
            };
            assert_eq!(
                cert.get("claim_kind").and_then(Tree::as_str),
                Some(expected_claim),
                "{tag}"
            );
            assert_eq!(
                cert.get("verdict").and_then(Tree::as_str),
                Some("accept"),
                "{tag}"
            );
            assert_eq!(
                cert.get("claim_class").and_then(Tree::as_str),
                Some("Certified"),
                "{tag}"
            );
        }

        let verified = verify_all_certificates(case.env);
        let verified_kinds: Vec<&str> = verified.iter().map(|(k, _, _)| k.as_str()).collect();
        assert_eq!(verified_kinds.as_slice(), case.cert_kinds, "{tag}");
        let unique_paths: std::collections::BTreeSet<(&Path, &Path)> = verified
            .iter()
            .map(|(_, bp, qp)| (bp.as_path(), qp.as_path()))
            .collect();
        assert_eq!(unique_paths.len(), case.cert_kinds.len(), "{tag}");

        let store = dir.join(format!("store-{tag}"));
        let ans = res.get("answer_path").unwrap().as_str().unwrap();

        let show = call(&d, "mission.show", obj([("answer", s(ans))]), None);
        assert_eq!(
            show.get("ok"),
            Some(&Tree::Bool(true)),
            "{tag} show: {show:?}"
        );
        assert_eq!(
            show.get("evidence")
                .and_then(|e| e.get("class"))
                .and_then(Tree::as_str),
            Some("Estimated"),
            "{tag} show class"
        );
        let show_res = show.get("result").unwrap();
        assert!(show_res.get("authorization").is_none(), "{tag} show auth");
        for field in [
            "included",
            "excluded",
            "undecided",
            "certificates",
            "all_certificates_verified",
            "exact_boundary_m",
            "boundary_included",
            "budget_exhausted",
            "quantifiers",
            "quantifier_echo",
        ] {
            assert_eq!(
                canonical_json(show_res.get(field).unwrap()),
                canonical_json(res.get(field).unwrap()),
                "{tag} show field {field}"
            );
        }

        let sep = call(&d, "mission.separate", obj([("answer", s(ans))]), None);
        assert_eq!(
            sep.get("ok"),
            Some(&Tree::Bool(true)),
            "{tag} separate: {sep:?}"
        );
        assert_eq!(
            sep.get("evidence")
                .and_then(|e| e.get("class"))
                .and_then(Tree::as_str),
            Some("Estimated"),
            "{tag} separate class"
        );
        let sep_res = sep.get("result").unwrap();
        for field in ["exact_boundary_m", "quantifiers", "quantifier_echo"] {
            assert_eq!(
                sep_res.get(field),
                res.get(field),
                "{tag} separate field {field}"
            );
        }
        let sep_cells = sep_res.get("separable_cells").unwrap().as_array().unwrap();
        assert_eq!(sep_cells.len(), included.len(), "{tag} separable_cells len");
        for (sc, inc) in sep_cells.iter().zip(included) {
            assert_eq!(sc.get("id"), inc.get("id"), "{tag} separable id");
            assert_eq!(
                canonical_json(sc.get("interval").unwrap()),
                canonical_json(inc.get("interval").unwrap()),
                "{tag} separable interval"
            );
            assert_eq!(
                sc.get("observed_before_decision"),
                Some(&str_arr(&["P_x", "P_y"])),
                "{tag} separable observed"
            );
            assert_eq!(
                sc.get("witness_half_width_m"),
                inc.get("witness_half_width_m"),
                "{tag} separable witness"
            );
        }
        let blk_cells = sep_res.get("blocked_cells").unwrap().as_array().unwrap();
        assert_eq!(blk_cells.len(), excluded.len(), "{tag} blocked_cells len");
        for (bc, exc) in blk_cells.iter().zip(excluded) {
            for field in [
                "id",
                "interval",
                "failing_load_corner",
                "multipliers",
                "gap",
                "explanation",
            ] {
                assert_eq!(
                    canonical_json(bc.get(field).unwrap()),
                    canonical_json(exc.get(field).unwrap()),
                    "{tag} blocked field {field}"
                );
            }
        }

        let refute = call(&d, "mission.refute", obj([("answer", s(ans))]), None);
        assert_eq!(
            refute.get("ok"),
            Some(&Tree::Bool(true)),
            "{tag} refute: {refute:?}"
        );
        assert_eq!(
            refute
                .get("evidence")
                .and_then(|e| e.get("class"))
                .and_then(Tree::as_str),
            Some("Estimated"),
            "{tag} refute class"
        );
        let ref_res = refute.get("result").unwrap();
        assert_eq!(
            ref_res.get("has_refutations"),
            Some(&Tree::Bool(true)),
            "{tag} has_refutations"
        );
        assert_eq!(
            ref_res.get("excluded_count").and_then(Tree::as_int53),
            Some(i64::try_from(excluded.len()).unwrap()),
            "{tag} excluded_count"
        );
        for field in ["exact_boundary_m", "quantifiers", "quantifier_echo"] {
            assert_eq!(
                ref_res.get(field),
                res.get(field),
                "{tag} refute field {field}"
            );
        }
        let refutations = ref_res.get("refutations").unwrap().as_array().unwrap();
        assert_eq!(refutations.len(), excluded.len(), "{tag} refutations len");
        for (refut, exc) in refutations.iter().zip(excluded) {
            assert_eq!(
                canonical_json(refut.get("cell").unwrap()),
                canonical_json(exc),
                "{tag} refutation cell"
            );
            let exc_cid = exc.get("certificate_id").unwrap().as_str().unwrap();
            let expected_cert = certs
                .iter()
                .find(|c| c.get("cell_id").and_then(Tree::as_str) == Some(exc_cid))
                .unwrap();
            assert_eq!(
                canonical_json(refut.get("certificate").unwrap()),
                canonical_json(expected_cert),
                "{tag} refutation certificate"
            );
        }

        assert!(
            res.get("steps_used")
                .and_then(Tree::as_int53)
                .is_some_and(|n| n > 0),
            "{tag} steps_used"
        );
        let (files, before) = backdate_store(&store, ans);
        #[cfg(feature = "meter")]
        let admitted = ledger_state(&ledger);
        let replayed = call(
            &d,
            "mission.synthesize",
            synth_args_with_budget(case.mission, &store, case.budget),
            Some(tag),
        );
        assert_replay(case.env, &replayed, "Certified");
        assert_eq!(
            read_store_snapshot(&files),
            before,
            "{tag} rewrote stored evidence on replay"
        );
        #[cfg(feature = "meter")]
        assert_eq!(ledger_state(&ledger), admitted);
        assert_eq!(
            verify_all_certificates(&replayed),
            verified,
            "{tag} replay certs"
        );
    }

    // Check the exact dual-cut included witness and three lo-sorted excluded cells
    // (lower narrow-width cut + two upper-width cuts on distinct load corners).
    struct ExpectedDualExc<'a> {
        id: &'a str,
        bracket: &'a str,
        corner: [&'a str; 2],
        v_bracket: &'a str,
        multipliers: [&'a str; 3],
        gap_lo: &'a str,
        gap_hi: &'a str,
        cert_id: &'a str,
    }
    let dual_res = dual_env.get("result").unwrap();
    let dual_inc = dual_res.get("included").unwrap().as_array().unwrap();
    assert_eq!(
        dual_inc[0].get("id").and_then(Tree::as_str),
        Some("stance-included-4")
    );
    assert_eq!(
        dual_inc[0]
            .get("witness_half_width_m")
            .and_then(Tree::as_str),
        Some("3/40")
    );
    assert_eq!(
        dual_inc[0]
            .get("witness_center_shift_x_m")
            .and_then(Tree::as_str),
        Some("0")
    );
    assert_eq!(
        dual_inc[0].get("certificate_ids"),
        Some(&str_arr(&[
            "stance-included-4-lp-primal-lo",
            "stance-included-4-lp-primal-hi",
        ]))
    );
    let dual_exc = dual_res.get("excluded").unwrap().as_array().unwrap();
    for (cell, exp) in dual_exc.iter().zip([
        ExpectedDualExc {
            id: "stance-excluded-1",
            bracket: "[1/20, 3/40)",
            corner: ["10", "30"],
            v_bracket: "(40/3, 20]",
            multipliers: ["-1/2", "0", "1/2"],
            gap_lo: "0",
            gap_hi: "100",
            cert_id: "stance-excluded-1-lp-farkas-affine",
        },
        ExpectedDualExc {
            id: "stance-excluded-3",
            bracket: "(1/10, 3/20]",
            corner: ["10", "20"],
            v_bracket: "[20/3, 10)",
            multipliers: ["1/2", "0", "-1/2"],
            gap_lo: "100/3",
            gap_hi: "0",
            cert_id: "stance-excluded-3-lp-farkas-affine",
        },
        ExpectedDualExc {
            id: "stance-excluded-2",
            bracket: "(3/20, 1/4]",
            corner: ["10", "30"],
            v_bracket: "[4, 20/3)",
            multipliers: ["1/2", "0", "-1/2"],
            gap_lo: "40",
            gap_hi: "0",
            cert_id: "stance-excluded-2-lp-farkas-affine",
        },
    ]) {
        assert_eq!(cell.get("id").and_then(Tree::as_str), Some(exp.id));
        assert_eq!(
            cell.get("interval")
                .and_then(|iv| iv.get("bracket"))
                .and_then(Tree::as_str),
            Some(exp.bracket)
        );
        assert_eq!(cell.get("failing_load_corner"), Some(&str_arr(&exp.corner)));
        assert_eq!(
            cell.get("v_interval")
                .and_then(|iv| iv.get("bracket"))
                .and_then(Tree::as_str),
            Some(exp.v_bracket)
        );
        assert_eq!(cell.get("multipliers"), Some(&str_arr(&exp.multipliers)));
        let gap = cell.get("gap").unwrap();
        assert_eq!(
            gap.get("at_lower_v").and_then(Tree::as_str),
            Some(exp.gap_lo)
        );
        assert_eq!(
            gap.get("at_upper_v").and_then(Tree::as_str),
            Some(exp.gap_hi)
        );
        assert_eq!(
            cell.get("certificate_id").and_then(Tree::as_str),
            Some(exp.cert_id)
        );
    }

    // 2. Resealed NS-13 mixed-proof tampers must be rejected by both mission.show and
    //    mission.separate with FROB-REF-802.
    let ns13_store = dir.join("store-mixed-ns13");
    let ns13_res = ns13_env.get("result").unwrap();
    let ns13_path = ns13_res.get("answer_path").unwrap().as_str().unwrap();
    let ns13_orig = fs::read_to_string(ns13_path).unwrap();
    let ns13_saved = Tree::parse(ns13_orig.as_bytes()).unwrap();
    let exc_cell = &ns13_res.get("excluded").unwrap().as_array().unwrap()[0];
    let inc_cell = &ns13_res.get("included").unwrap().as_array().unwrap()[0];
    let certs = ns13_res.get("certificates").unwrap().as_array().unwrap();
    assert_eq!(certs.len(), 3);

    // 2a. Foreign P_x on excluded cell (same P_y, multipliers, and gap).
    let foreign_px = replace_once(
        &ns13_orig,
        exc_cell,
        &set_field(exc_cell, "failing_load_corner", str_arr(&["999", "30"])),
    );
    // 2b. Foreign (P_x, P_y) with equal affine slope y2 * P_y = 15 and identical gap {0, 20}.
    let foreign_slope_eq = replace_once(
        &ns13_orig,
        exc_cell,
        &set_field(
            &set_field(exc_cell, "failing_load_corner", str_arr(&["100", "15"])),
            "multipliers",
            str_arr(&["0", "1/2", "1"]),
        ),
    );
    // 2c. Detached certificate records: nulls, mismatched cell_id, tampered lp-primal-hi
    //     recomputed load corner, and tampered lp-farkas recomputed gap.
    let null_certs = canonical_json(&set_field(
        &ns13_saved,
        "certificates",
        Tree::Arr(vec![Tree::Null, Tree::Null, Tree::Null]),
    ));
    let mut wrong_cid_certs = certs.to_vec();
    wrong_cid_certs[2] = set_field(&wrong_cid_certs[2], "cell_id", s("forged-cell-lp-farkas"));
    let bad_cert_id = canonical_json(&set_field(
        &ns13_saved,
        "certificates",
        Tree::Arr(wrong_cid_certs),
    ));
    let mut bad_hi_certs = certs.to_vec();
    let hi_recomp = certs[1].get("recomputed").unwrap();
    let mut hi_verts = hi_recomp
        .get("vertices")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    hi_verts[0] = set_field(&hi_verts[0], "first_moment_x_newton_meter", s("999"));
    bad_hi_certs[1] = set_field(
        &certs[1],
        "recomputed",
        set_field(hi_recomp, "vertices", Tree::Arr(hi_verts)),
    );
    let bad_hi_recomputed = canonical_json(&set_field(
        &ns13_saved,
        "certificates",
        Tree::Arr(bad_hi_certs),
    ));
    let mut bad_fk_certs = certs.to_vec();
    let fk_recomp = certs[2].get("recomputed").unwrap();
    let mut fk_ends = fk_recomp
        .get("endpoints")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    fk_ends[1] = set_field(&fk_ends[1], "gap", s("99"));
    bad_fk_certs[2] = set_field(
        &certs[2],
        "recomputed",
        set_field(fk_recomp, "endpoints", Tree::Arr(fk_ends)),
    );
    let bad_fk_recomputed = canonical_json(&set_field(
        &ns13_saved,
        "certificates",
        Tree::Arr(bad_fk_certs),
    ));

    // 2d. Multi-included cross-mission splice: keep a valid contiguous closed partition
    //     [1/6, 3/14) + [3/14, 1/4) + [1/4, 3/10] and valid matching certificates, but
    //     splice included[1] from a different load box px=-50..50.
    let (_, donor_inc_env) = new_and_synth(
        &d,
        &dir,
        "donor-joint-px50",
        "stance",
        &["half_width=1/4..3/10", "px=-50..50"],
        "donor-joint-px50",
    );
    let donor_res = donor_inc_env.get("result").unwrap();
    let donor_inc = &donor_res.get("included").unwrap().as_array().unwrap()[0];
    let donor_certs = donor_res.get("certificates").unwrap().as_array().unwrap();
    assert_eq!(donor_certs.len(), 2);
    let inc0_trimmed = set_field(
        inc_cell,
        "interval",
        obj([
            ("bracket", s("[3/14, 1/4)")),
            ("lo", s("3/14")),
            ("hi", s("1/4")),
            ("lo_closed", Tree::Bool(true)),
            ("hi_closed", Tree::Bool(false)),
        ]),
    );
    let inc1_spliced = set_field(
        &set_field(donor_inc, "id", s("stance-included-spliced")),
        "certificate_ids",
        str_arr(&[
            "stance-included-spliced-lp-primal-lo",
            "stance-included-spliced-lp-primal-hi",
        ]),
    );
    let spliced_cert_lo = set_field(
        &donor_certs[0],
        "cell_id",
        s("stance-included-spliced-lp-primal-lo"),
    );
    let spliced_cert_hi = set_field(
        &donor_certs[1],
        "cell_id",
        s("stance-included-spliced-lp-primal-hi"),
    );
    let multi_inc_splice = canonical_json(&set_field(
        &set_field(
            &ns13_saved,
            "included",
            Tree::Arr(vec![inc0_trimmed, inc1_spliced]),
        ),
        "certificates",
        Tree::Arr(vec![
            certs[0].clone(),
            certs[1].clone(),
            spliced_cert_lo,
            spliced_cert_hi,
            certs[2].clone(),
        ]),
    ));

    // 2e. Open-open zero-separation affine exclusion: contiguous closed partition
    //     [1/10, 1/6] (undecided) + (1/6, 3/14) (excluded, gap 0 at both open ends,
    //     multipliers [1,0,0]) + [3/14, 3/10] (included), matching recomputed endpoints.
    let zero_sep_exc = set_field(
        &set_field(
            &set_field(
                &set_field(
                    exc_cell,
                    "interval",
                    obj([
                        ("bracket", s("(1/6, 3/14)")),
                        ("lo", s("1/6")),
                        ("hi", s("3/14")),
                        ("lo_closed", Tree::Bool(false)),
                        ("hi_closed", Tree::Bool(false)),
                    ]),
                ),
                "v_interval",
                obj([
                    ("bracket", s("(14/3, 6)")),
                    ("lo", s("14/3")),
                    ("hi", s("6")),
                    ("lo_closed", Tree::Bool(false)),
                    ("hi_closed", Tree::Bool(false)),
                ]),
            ),
            "multipliers",
            str_arr(&["1", "0", "0"]),
        ),
        "gap",
        obj([("at_lower_v", s("0")), ("at_upper_v", s("0"))]),
    );
    let zero_sep_fk_recomp = set_field(
        certs[2].get("recomputed").unwrap(),
        "endpoints",
        Tree::Arr(vec![
            obj([
                ("parameter", s("14/3")),
                ("y_tw", s("400")),
                ("gap", s("0")),
                ("closed", Tree::Bool(false)),
            ]),
            obj([
                ("parameter", s("6")),
                ("y_tw", s("400")),
                ("gap", s("0")),
                ("closed", Tree::Bool(false)),
            ]),
        ]),
    );
    let zero_sep_cert = set_field(&certs[2], "recomputed", zero_sep_fk_recomp);
    let left_und = obj([
        ("id", s("stance-undecided-pad")),
        ("parameter", s("half_width_m")),
        (
            "interval",
            obj([
                ("bracket", s("[1/10, 1/6]")),
                ("lo", s("1/10")),
                ("hi", s("1/6")),
                ("lo_closed", Tree::Bool(true)),
                ("hi_closed", Tree::Bool(true)),
            ]),
        ),
        (
            "reason",
            s("step budget exhausted during exact rational LP simplex"),
        ),
    ]);
    let zero_sep_open_open = canonical_json(&set_field(
        &set_field(
            &set_field(
                &set_field(&ns13_saved, "excluded", Tree::Arr(vec![zero_sep_exc])),
                "undecided",
                Tree::Arr(vec![left_und]),
            ),
            "budget_exhausted",
            Tree::Bool(true),
        ),
        "certificates",
        Tree::Arr(vec![certs[0].clone(), certs[1].clone(), zero_sep_cert]),
    ));

    // 2f. Boundary / partition tamper and unknown keys on stance cell & recomputed vertex.
    let bad_boundary = canonical_json(&set_field(&ns13_saved, "exact_boundary_m", s("1/4")));
    let extra_inc_key = replace_once(
        &ns13_orig,
        inc_cell,
        &insert_field(inc_cell, "extra", s("1")),
    );
    let mut extra_vert_certs = certs.to_vec();
    let mut extra_hi_verts = certs[1]
        .get("recomputed")
        .unwrap()
        .get("vertices")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    extra_hi_verts[0] = insert_field(&extra_hi_verts[0], "extra", s("1"));
    extra_vert_certs[1] = set_field(
        &certs[1],
        "recomputed",
        set_field(
            certs[1].get("recomputed").unwrap(),
            "vertices",
            Tree::Arr(extra_hi_verts),
        ),
    );
    let extra_recomp_vert_key = canonical_json(&set_field(
        &ns13_saved,
        "certificates",
        Tree::Arr(extra_vert_certs),
    ));

    for bad in [
        foreign_px,
        foreign_slope_eq,
        null_certs,
        bad_cert_id,
        bad_hi_recomputed,
        bad_fk_recomputed,
        multi_inc_splice,
        zero_sep_open_open,
        bad_boundary,
    ] {
        assert_show_and_separate_refuse(
            &d,
            &ns13_store,
            ns13_path,
            &bad,
            "FROB-REF-802",
            READER_INCONSISTENT,
        );
    }

    // 2g. Resealed unknown keys on stance cell & recomputed vertex, plus impossible
    //     joint-stance budget / step / stop-reason states: spec-independent contradictions
    //     must refuse across show, separate, refute, and replay; an exact fake budget-0 stop
    //     on an unlimited-budget mission remains indistinguishable from honest-joint-b0 to
    //     spec-free readers but MUST refuse exact replay with FROB-REF-819.
    let ns13_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&ns13_mission, &ns13_store),
            Some("mixed-ns13"),
        )
    };
    for (bad, expected_replay) in [
        (
            extra_inc_key,
            "audited proof does not cover the recorded mission cell",
        ),
        (
            extra_recomp_vert_key,
            "recorded certificate differs from audited bytes",
        ),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &ns13_store,
            ns13_path,
            &bad,
            ("FROB-REF-802", READER_INCONSISTENT),
            ns13_retry,
            ("FROB-REF-819", expected_replay),
        );
    }
    let make_joint_undecided =
        |base: &Tree, iv: Tree, reason: &str, steps: i64, exhausted: bool| -> String {
            let und = obj([
                ("id", s("stance-undecided-1")),
                ("parameter", s("half_width_m")),
                ("interval", iv),
                ("reason", s(reason)),
            ]);
            let doc = set_field(base, "included", Tree::Arr(vec![]));
            let doc = set_field(&doc, "excluded", Tree::Arr(vec![]));
            let doc = set_field(&doc, "undecided", Tree::Arr(vec![und]));
            let doc = set_field(&doc, "certificates", Tree::Arr(vec![]));
            let doc = set_field(&doc, "all_certificates_verified", Tree::Bool(false));
            let doc = set_field(&doc, "exact_boundary_m", Tree::Null);
            let doc = set_field(&doc, "boundary_included", Tree::Null);
            let doc = set_field(&doc, "budget_exhausted", Tree::Bool(exhausted));
            canonical_json(&set_field(&doc, "steps_used", Tree::Num(steps.to_string())))
        };
    let ns13_full_iv = obj([
        ("bracket", s("[1/6, 3/10]")),
        ("lo", s("1/6")),
        ("hi", s("3/10")),
        ("lo_closed", Tree::Bool(true)),
        ("hi_closed", Tree::Bool(true)),
    ]);
    let ns13_budget_reason = "step budget exhausted during exact rational LP simplex";
    for bad in [
        canonical_json(&set_field(
            &ns13_saved,
            "steps_used",
            Tree::Num("0".to_owned()),
        )),
        canonical_json(&set_field(
            &ns13_saved,
            "budget_exhausted",
            Tree::Bool(true),
        )),
        make_joint_undecided(
            &ns13_saved,
            ns13_full_iv.clone(),
            ns13_budget_reason,
            0,
            false,
        ),
        make_joint_undecided(
            &ns13_saved,
            ns13_full_iv.clone(),
            "arbitrary stop reason",
            0,
            true,
        ),
        make_joint_undecided(
            &ns13_saved,
            ns13_full_iv.clone(),
            "exact rational LP simplex iteration limit reached",
            511,
            true,
        ),
        make_joint_undecided(
            &ns13_saved,
            ns13_full_iv.clone(),
            "parametric region limit reached",
            64,
            true,
        ),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &ns13_store,
            ns13_path,
            &bad,
            ("FROB-REF-802", READER_INCONSISTENT),
            ns13_retry,
            ("FROB-REF-819", PER_LOAD_INCONSISTENT),
        );
    }
    let ns13_fake_budget_zero =
        make_joint_undecided(&ns13_saved, ns13_full_iv, ns13_budget_reason, 0, true);
    assert_inconsistent_answer(
        &ns13_store,
        ns13_path,
        &ns13_fake_budget_zero,
        ns13_retry,
        PER_LOAD_INCONSISTENT,
    );
    for verb in ["mission.show", "mission.separate", "mission.refute"] {
        let resp = call(&d, verb, obj([("answer", s(ns13_path))]), None);
        assert_eq!(
            resp.get("ok"),
            Some(&Tree::Bool(true)),
            "spec-free {verb} must accept budget-0-shaped document without original request: {resp:?}"
        );
    }

    // 2h. Partial-budget NS-13 (budget_steps=10): resealed steps_used=0 fails both reader
    //     (< min_steps) and replay; steps_used=9 or 11 fails replay against budget_steps=10.
    let part_store = dir.join("store-mixed-partial");
    let part_res = part_env.get("result").unwrap();
    let part_path = part_res.get("answer_path").unwrap().as_str().unwrap();
    let part_saved = Tree::parse(fs::read(part_path).unwrap().as_slice()).unwrap();
    let part_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args_with_budget(&part_mission, &part_store, Some(10)),
            Some("mixed-partial"),
        )
    };
    let part_zero_steps = canonical_json(&set_field(
        &part_saved,
        "steps_used",
        Tree::Num("0".to_owned()),
    ));
    assert_show_separate_and_replay_refuse(
        &d,
        &part_store,
        part_path,
        &part_zero_steps,
        ("FROB-REF-802", READER_INCONSISTENT),
        part_retry,
        ("FROB-REF-819", PER_LOAD_INCONSISTENT),
    );
    for bad_steps in ["9", "11"] {
        let edited = canonical_json(&set_field(
            &part_saved,
            "steps_used",
            Tree::Num(bad_steps.to_owned()),
        ));
        assert_inconsistent_answer(
            &part_store,
            part_path,
            &edited,
            part_retry,
            PER_LOAD_INCONSISTENT,
        );
    }

    // 3. Resealed mixed-dual-cut tampers (foreign corner on middle excluded cell, tampered
    //    Farkas recomputed gap, dropping the middle excluded cell + its certificate to forge
    //    a 2-excluded partition, and advertising the upper cut 1/10 as exact_boundary_m) must
    //    refuse across show, separate, and replay without mutating stored files.
    let dual_store = dir.join("store-mixed-dual-cut");
    let dual_path = dual_res.get("answer_path").unwrap().as_str().unwrap();
    let dual_orig = fs::read_to_string(dual_path).unwrap();
    let dual_saved = Tree::parse(dual_orig.as_bytes()).unwrap();
    let dual_certs = dual_res.get("certificates").unwrap().as_array().unwrap();
    assert_eq!(dual_certs.len(), 5);

    let dual_foreign_corner = replace_once(
        &dual_orig,
        &dual_exc[1],
        &set_field(&dual_exc[1], "failing_load_corner", str_arr(&["999", "20"])),
    );
    let mut dual_bad_fk_certs = dual_certs.to_vec();
    let dual_fk_recomp = dual_certs[3].get("recomputed").unwrap();
    let mut dual_fk_ends = dual_fk_recomp
        .get("endpoints")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    dual_fk_ends[0] = set_field(&dual_fk_ends[0], "gap", s("99"));
    dual_bad_fk_certs[3] = set_field(
        &dual_certs[3],
        "recomputed",
        set_field(dual_fk_recomp, "endpoints", Tree::Arr(dual_fk_ends)),
    );
    let dual_bad_fk = canonical_json(&set_field(
        &dual_saved,
        "certificates",
        Tree::Arr(dual_bad_fk_certs),
    ));
    let dual_missing_mid = canonical_json(&set_field(
        &set_field(
            &dual_saved,
            "excluded",
            Tree::Arr(vec![dual_exc[0].clone(), dual_exc[2].clone()]),
        ),
        "certificates",
        Tree::Arr(vec![
            dual_certs[0].clone(),
            dual_certs[1].clone(),
            dual_certs[2].clone(),
            dual_certs[4].clone(),
        ]),
    ));
    let dual_bad_boundary = canonical_json(&set_field(&dual_saved, "exact_boundary_m", s("1/10")));

    let dual_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&dual_mission, &dual_store),
            Some("mixed-dual-cut"),
        )
    };
    for (bad, replay_observed) in [
        (
            dual_foreign_corner,
            "audited proof does not cover the recorded mission cell",
        ),
        (
            dual_bad_fk,
            "recorded certificate differs from audited bytes",
        ),
        (dual_missing_mid, PER_LOAD_INCONSISTENT),
        (dual_bad_boundary, PER_LOAD_INCONSISTENT),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &dual_store,
            dual_path,
            &bad,
            ("FROB-REF-802", READER_INCONSISTENT),
            dual_retry,
            ("FROB-REF-819", replay_observed),
        );
    }
    let dual_fake_budget_zero = make_joint_undecided(
        &dual_saved,
        obj([
            ("bracket", s("[1/20, 1/4]")),
            ("lo", s("1/20")),
            ("hi", s("1/4")),
            ("lo_closed", Tree::Bool(true)),
            ("hi_closed", Tree::Bool(true)),
        ]),
        ns13_budget_reason,
        0,
        true,
    );
    assert_inconsistent_answer(
        &dual_store,
        dual_path,
        &dual_fake_budget_zero,
        dual_retry,
        PER_LOAD_INCONSISTENT,
    );

    // Restoring the genuine 4-cell / 5-certificate dual-cut answer reseals cleanly and
    // passes show, separate, refute, and certified replay again, while modified requests
    // under the same idempotency key refuse with FROB-REF-803 without touching stored
    // evidence or charging the meter.
    rewrite_answer_and_receipt(&dual_store, dual_path, &dual_orig);
    let restored_show = call(&d, "mission.show", obj([("answer", s(dual_path))]), None);
    assert_eq!(
        restored_show.get("ok"),
        Some(&Tree::Bool(true)),
        "restored dual-cut mission.show: {restored_show:?}"
    );
    let restored_show_res = restored_show.get("result").unwrap();
    assert_eq!(
        restored_show_res
            .get("included")
            .and_then(Tree::as_array)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        restored_show_res
            .get("excluded")
            .and_then(Tree::as_array)
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        restored_show_res
            .get("certificates")
            .and_then(Tree::as_array)
            .unwrap()
            .len(),
        5
    );
    let restored_sep = call(
        &d,
        "mission.separate",
        obj([("answer", s(dual_path))]),
        None,
    );
    assert_eq!(
        restored_sep.get("ok"),
        Some(&Tree::Bool(true)),
        "restored dual-cut mission.separate: {restored_sep:?}"
    );
    let restored_sep_res = restored_sep.get("result").unwrap();
    assert_eq!(
        restored_sep_res
            .get("separable_cells")
            .and_then(Tree::as_array)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        restored_sep_res
            .get("blocked_cells")
            .and_then(Tree::as_array)
            .unwrap()
            .len(),
        3
    );
    let restored_ref = call(&d, "mission.refute", obj([("answer", s(dual_path))]), None);
    assert_eq!(
        restored_ref.get("ok"),
        Some(&Tree::Bool(true)),
        "restored dual-cut mission.refute: {restored_ref:?}"
    );
    let restored_ref_res = restored_ref.get("result").unwrap();
    assert_eq!(
        restored_ref_res.get("has_refutations"),
        Some(&Tree::Bool(true))
    );
    assert_eq!(
        restored_ref_res
            .get("excluded_count")
            .and_then(Tree::as_int53),
        Some(3)
    );

    let (restored_files, restored_before) = backdate_store(&dual_store, dual_path);
    #[cfg(feature = "meter")]
    let restored_admitted = ledger_state(&ledger);
    let restored_replay = dual_retry();
    assert_replay(&dual_env, &restored_replay, "Certified");
    assert_eq!(verify_all_certificates(&restored_replay).len(), 5);
    assert_eq!(
        read_store_snapshot(&restored_files),
        restored_before,
        "restored mixed-dual-cut replay rewrote stored evidence"
    );
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), restored_admitted);

    for (label, conflict_args) in [
        (
            "budget-0",
            synth_args_with_budget(&dual_mission, &dual_store, Some(0)),
        ),
        ("other-mission", synth_args(&ns13_mission, &dual_store)),
    ] {
        let conflict = call(
            &d,
            "mission.synthesize",
            conflict_args,
            Some("mixed-dual-cut"),
        );
        assert_mission_refusal(&conflict, "FROB-REF-803");
        let refusal = conflict.get("refusal").unwrap();
        assert_eq!(
            refusal.get("pointer").and_then(Tree::as_str),
            Some("/idempotency_key"),
            "mixed-dual-cut {label} conflict pointer"
        );
        assert_ne!(
            refusal.get("observed").and_then(Tree::as_str),
            refusal.get("required").and_then(Tree::as_str),
            "mixed-dual-cut {label} conflict digests must differ"
        );
    }
    assert_eq!(
        read_store_snapshot(&restored_files),
        restored_before,
        "mixed-dual-cut FROB-REF-803 conflict mutated stored evidence"
    );
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), restored_admitted);

    let after_conflict = dual_retry();
    assert_replay(&dual_env, &after_conflict, "Certified");
    assert_eq!(read_store_snapshot(&restored_files), restored_before);
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), restored_admitted);
}

#[test]
fn replay_rejects_erased_docking_error_bounds_even_with_a_matching_receipt() {
    let d = dispatch();
    let dir = temp_dir("docking-lower-bounds");
    for (tag, sets, expected) in [
        ("late", &["packet_arrival=3"][..], "1/3"),
        ("close", &["gains=1,33/32,2", "reading_error=1/64"], "1/65"),
    ] {
        let (mission, first) = new_and_synth(&d, &dir, tag, "docking", sets, tag);
        let store = dir.join(format!("store-{tag}"));
        let retry = || {
            call(
                &d,
                "mission.synthesize",
                synth_args(&mission, &store),
                Some(tag),
            )
        };
        assert_replay(&first, &retry(), "Certified");
        let result = first.get("result").unwrap();
        let path = result.get("answer_path").unwrap().as_str().unwrap();
        let original = fs::read_to_string(path).unwrap();
        let key = "worst_case_position_error_lb_m";
        let cells = result.get("excluded").unwrap().as_array().unwrap();
        assert_eq!(cells.len(), 1);
        assert_eq!(
            cells[0].get("refutation").unwrap().get(key),
            Some(&s(expected))
        );
        let field = format!(r#""{key}":"{expected}""#);
        assert_eq!(original.matches(&field).count(), 1);
        let edited = original.replacen(&field, &format!(r#""{key}":"0""#), 1);
        assert_inconsistent_answer(
            &store,
            path,
            &edited,
            retry,
            "audited proof does not cover the recorded mission cell",
        );
        let certs = verify_all_certificates(&first);
        assert_eq!(certs.len(), 1);
        assert_eq!(certs[0].0, "alias-pair");
    }
}

#[test]
fn docking_separate_scopes_representative_bounds_across_ranges_and_points() {
    struct CellCtx<'a> {
        parameter: &'a str,
        bracket: &'a str,
        hi_closed: Option<bool>,
        rep_u: &'a str,
        rep_eps: &'a str,
        arrival: &'a str,
        gains: &'a [&'a str],
        status: &'a str,
        rep_scope: &'a str,
    }
    struct SepExpect<'a> {
        ctx: CellCtx<'a>,
        probe: Option<&'a str>,
        threshold: Option<&'a str>,
        margin: Option<&'a str>,
        uniform_margin: Option<&'a str>,
        uniform_probes: Option<&'a [&'a str]>,
        null_policy: bool,
        trajectories_len: Option<usize>,
    }
    struct BlkExpect<'a> {
        ctx: CellCtx<'a>,
        bound_scope: &'a str,
        reason: Option<&'a str>,
        alias_pair: &'a [&'a str],
        lb_m: &'a str,
        cell_lb_m: Option<&'a str>,
        explanation_parts: &'a [&'a str],
    }
    struct DockCase<'a> {
        tag: &'a str,
        sets: &'a [&'a str],
        sep: Option<SepExpect<'a>>,
        blk: Option<BlkExpect<'a>>,
    }

    fn assert_ctx(cell: &Tree, exp: &CellCtx<'_>, tag: &str) {
        assert_eq!(cell.get("parameter"), Some(&s(exp.parameter)), "{tag}");
        let iv = cell.get("interval").unwrap();
        assert_eq!(iv.get("bracket"), Some(&s(exp.bracket)), "{tag}");
        if let Some(hi_closed) = exp.hi_closed {
            assert_eq!(iv.get("hi_closed"), Some(&Tree::Bool(hi_closed)), "{tag}");
        }
        assert_eq!(cell.get("representative_u"), Some(&s(exp.rep_u)), "{tag}");
        assert_eq!(
            cell.get("representative_eps"),
            Some(&s(exp.rep_eps)),
            "{tag}"
        );
        assert_eq!(
            cell.get("packet_arrival_time"),
            Some(&s(exp.arrival)),
            "{tag}"
        );
        assert_eq!(cell.get("gains"), Some(&str_arr(exp.gains)), "{tag}");
        assert_eq!(cell.get("status"), Some(&s(exp.status)), "{tag}");
        assert_eq!(
            cell.get("representative_scope"),
            Some(&s(exp.rep_scope)),
            "{tag}"
        );
    }

    let d = dispatch();
    let dir = temp_dir("docking-separate-scope");
    let sep_schema = envelope_schema(lookup("mission.separate").expect("mission.separate"))
        .expect("mission.separate output schema");
    let ref_schema = envelope_schema(lookup("mission.refute").expect("mission.refute"))
        .expect("mission.refute output schema");

    let cases = [
        // 1. Joint open-upper command_bound exclusion [1/2, 2/3) (rep U=7/12, LB=1/8)
        //    plus closed command_bound inclusion [2/3, 3/4] (rep U=2/3).
        DockCase {
            tag: "u-open-upper",
            sets: &["gains=3/4,1", "command_bound=1/2..3/4", "reading_error=0"],
            sep: Some(SepExpect {
                ctx: CellCtx {
                    parameter: "command_bound",
                    bracket: "[2/3, 3/4]",
                    hi_closed: None,
                    rep_u: "2/3",
                    rep_eps: "0",
                    arrival: "1",
                    gains: &["3/4", "1"],
                    status: "included",
                    rep_scope: "representative-point-only",
                },
                probe: Some("2/3"),
                threshold: Some("7/12"),
                margin: Some("1/6"),
                uniform_margin: Some("1/6"),
                uniform_probes: Some(&["[2/3, 2/3]"]),
                null_policy: false,
                trajectories_len: None,
            }),
            blk: Some(BlkExpect {
                ctx: CellCtx {
                    parameter: "command_bound",
                    bracket: "[1/2, 2/3)",
                    hi_closed: Some(false),
                    rep_u: "7/12",
                    rep_eps: "0",
                    arrival: "1",
                    gains: &["3/4", "1"],
                    status: "excluded",
                    rep_scope: "representative-point-only",
                },
                bound_scope: "selected-point-pair-rest-terminal-infimum",
                reason: Some("empty-probe-intersection"),
                alias_pair: &["3/4", "1"],
                lb_m: "1/8",
                cell_lb_m: Some("0"),
                explanation_parts: &["U=7/12", "representative point only"],
            }),
        },
        // 2. Joint open-upper reading_error inclusion [0, 5/16) (rep eps=5/32)
        //    plus closed reading_error exclusion [5/16, 1/2] (rep eps=5/16, LB=0).
        DockCase {
            tag: "eps-range",
            sets: &["gains=1,2", "command_bound=3/4", "reading_error=0..1/2"],
            sep: Some(SepExpect {
                ctx: CellCtx {
                    parameter: "reading_error",
                    bracket: "[0, 5/16)",
                    hi_closed: Some(false),
                    rep_u: "3/4",
                    rep_eps: "5/32",
                    arrival: "1",
                    gains: &["1", "2"],
                    status: "included",
                    rep_scope: "representative-point-only",
                },
                probe: Some("5/8"),
                threshold: Some("15/16"),
                margin: Some("5/16"),
                uniform_margin: Some("0"),
                uniform_probes: Some(&["[5/8, 5/8]"]),
                null_policy: false,
                trajectories_len: None,
            }),
            blk: Some(BlkExpect {
                ctx: CellCtx {
                    parameter: "reading_error",
                    bracket: "[5/16, 1/2]",
                    hi_closed: None,
                    rep_u: "3/4",
                    rep_eps: "5/16",
                    arrival: "1",
                    gains: &["1", "2"],
                    status: "excluded",
                    rep_scope: "representative-point-only",
                },
                bound_scope: "selected-point-pair-rest-terminal-infimum",
                reason: Some("observation-overlap"),
                alias_pair: &["1", "2"],
                lb_m: "0",
                cell_lb_m: Some("0"),
                explanation_parts: &["representative point only"],
            }),
        },
        // 3. Closed command_bound threshold [1/2, 7/10] (rep U=7/10, LB=0)
        //    plus split closed inclusion [17/20, 1] (rep U=17/20).
        DockCase {
            tag: "u-closed-sep",
            sets: &["gains=1,2", "command_bound=1/2..1", "reading_error=3/10"],
            sep: Some(SepExpect {
                ctx: CellCtx {
                    parameter: "command_bound",
                    bracket: "[17/20, 1]",
                    hi_closed: None,
                    rep_u: "17/20",
                    rep_eps: "3/10",
                    arrival: "1",
                    gains: &["1", "2"],
                    status: "included",
                    rep_scope: "representative-point-only",
                },
                probe: Some("27/40"),
                threshold: Some("81/80"),
                margin: Some("3/40"),
                uniform_margin: Some("3/40"),
                uniform_probes: Some(&["(3/5, 27/40]"]),
                null_policy: false,
                trajectories_len: None,
            }),
            blk: Some(BlkExpect {
                ctx: CellCtx {
                    parameter: "command_bound",
                    bracket: "[1/2, 7/10]",
                    hi_closed: None,
                    rep_u: "7/10",
                    rep_eps: "3/10",
                    arrival: "1",
                    gains: &["1", "2"],
                    status: "excluded",
                    rep_scope: "representative-point-only",
                },
                bound_scope: "selected-point-pair-rest-terminal-infimum",
                reason: None,
                alias_pair: &["1", "2"],
                lb_m: "0",
                cell_lb_m: Some("0"),
                explanation_parts: &["representative point only"],
            }),
        },
        // 4. Point separable cell (KA-023).
        DockCase {
            tag: "ka023-point",
            sets: &["gains=1,2", "command_bound=3/4", "reading_error=0"],
            sep: Some(SepExpect {
                ctx: CellCtx {
                    parameter: "reading_error",
                    bracket: "[0, 0]",
                    hi_closed: None,
                    rep_u: "3/4",
                    rep_eps: "0",
                    arrival: "1",
                    gains: &["1", "2"],
                    status: "included",
                    rep_scope: "point",
                },
                probe: Some("1/4"),
                threshold: Some("3/8"),
                margin: Some("1/4"),
                uniform_margin: None,
                uniform_probes: None,
                null_policy: false,
                trajectories_len: None,
            }),
            blk: None,
        },
        // 5. 3-gain point blocked cell (KA-026): preserves full gains distinct from alias_pair.
        DockCase {
            tag: "ka026-3gain",
            sets: &["gains=1,33/32,2", "command_bound=3/4", "reading_error=1/64"],
            sep: None,
            blk: Some(BlkExpect {
                ctx: CellCtx {
                    parameter: "reading_error",
                    bracket: "[1/64, 1/64]",
                    hi_closed: None,
                    rep_u: "3/4",
                    rep_eps: "1/64",
                    arrival: "1",
                    gains: &["1", "33/32", "2"],
                    status: "excluded",
                    rep_scope: "point",
                },
                bound_scope: "selected-point-pair-rest-terminal-infimum",
                reason: None,
                alias_pair: &["1", "33/32"],
                lb_m: "1/65",
                cell_lb_m: None,
                explanation_parts: &[],
            }),
        },
        // 6. Reversed excluded point: single failing world 3/4 out of {3/4, 2}.
        DockCase {
            tag: "rev-point-exc",
            sets: &[
                "gains=3/4,2",
                "command_bound=1/2",
                "quantifiers=forall-worlds-exists-policy",
            ],
            sep: None,
            blk: Some(BlkExpect {
                ctx: CellCtx {
                    parameter: "reading_error",
                    bracket: "[0, 0]",
                    hi_closed: None,
                    rep_u: "1/2",
                    rep_eps: "0",
                    arrival: "1",
                    gains: &["3/4", "2"],
                    status: "excluded",
                    rep_scope: "point",
                },
                bound_scope: "selected-point-single-world-rest-terminal",
                reason: None,
                alias_pair: &["3/4", "3/4"],
                lb_m: "1/4",
                cell_lb_m: None,
                explanation_parts: &[],
            }),
        },
        // 7. Late packet (arrival=3), joint KA-025 blocked.
        DockCase {
            tag: "joint-ka025",
            sets: &["gains=1,2", "packet_arrival=3"],
            sep: None,
            blk: Some(BlkExpect {
                ctx: CellCtx {
                    parameter: "reading_error",
                    bracket: "[0, 0]",
                    hi_closed: None,
                    rep_u: "3/4",
                    rep_eps: "0",
                    arrival: "3",
                    gains: &["1", "2"],
                    status: "excluded",
                    rep_scope: "point",
                },
                bound_scope: "selected-point-pair-rest-terminal-infimum",
                reason: Some("late-packet"),
                alias_pair: &["1", "2"],
                lb_m: "1/3",
                cell_lb_m: None,
                explanation_parts: &[],
            }),
        },
        // 8. Late packet (arrival=3), reversed KA-098 included-per-world.
        DockCase {
            tag: "rev-ka098",
            sets: &[
                "gains=1,2",
                "packet_arrival=3",
                "quantifiers=forall-worlds-exists-policy",
            ],
            sep: Some(SepExpect {
                ctx: CellCtx {
                    parameter: "reading_error",
                    bracket: "[0, 0]",
                    hi_closed: None,
                    rep_u: "3/4",
                    rep_eps: "0",
                    arrival: "3",
                    gains: &["1", "2"],
                    status: "included-per-world",
                    rep_scope: "point",
                },
                probe: None,
                threshold: None,
                margin: None,
                uniform_margin: None,
                uniform_probes: None,
                null_policy: true,
                trajectories_len: Some(2),
            }),
            blk: None,
        },
        // 9. Reversed command_bound range [1/2, 3/4]: excluded [1/2, 2/3) at U=7/12
        //    (single-world LB 1/8) plus included-per-world [2/3, 3/4] at U=2/3.
        DockCase {
            tag: "rev-u-range",
            sets: &[
                "gains=3/4,2",
                "command_bound=1/2..3/4",
                "quantifiers=forall-worlds-exists-policy",
            ],
            sep: Some(SepExpect {
                ctx: CellCtx {
                    parameter: "command_bound",
                    bracket: "[2/3, 3/4]",
                    hi_closed: None,
                    rep_u: "2/3",
                    rep_eps: "0",
                    arrival: "1",
                    gains: &["3/4", "2"],
                    status: "included-per-world",
                    rep_scope: "representative-point-only",
                },
                probe: None,
                threshold: None,
                margin: None,
                uniform_margin: None,
                uniform_probes: None,
                null_policy: true,
                trajectories_len: Some(2),
            }),
            blk: Some(BlkExpect {
                ctx: CellCtx {
                    parameter: "command_bound",
                    bracket: "[1/2, 2/3)",
                    hi_closed: Some(false),
                    rep_u: "7/12",
                    rep_eps: "0",
                    arrival: "1",
                    gains: &["3/4", "2"],
                    status: "excluded",
                    rep_scope: "representative-point-only",
                },
                bound_scope: "selected-point-single-world-rest-terminal",
                reason: None,
                alias_pair: &["3/4", "3/4"],
                lb_m: "1/8",
                cell_lb_m: None,
                explanation_parts: &["U=7/12", "representative point only"],
            }),
        },
    ];

    for case in &cases {
        let (_, synth) = new_and_synth(&d, &dir, case.tag, "docking", case.sets, case.tag);
        assert_eq!(
            synth.get("ok"),
            Some(&Tree::Bool(true)),
            "mission.synthesize failed for {}: {synth:?}",
            case.tag
        );
        let ans = synth
            .get("result")
            .and_then(|r| r.get("answer_path"))
            .and_then(Tree::as_str)
            .unwrap();

        let ref_env = call(&d, "mission.refute", obj([("answer", s(ans))]), None);
        assert_eq!(
            ref_env.get("ok"),
            Some(&Tree::Bool(true)),
            "mission.refute failed for {}: {ref_env:?}",
            case.tag
        );
        assert_eq!(
            ref_env
                .get("evidence")
                .and_then(|e| e.get("class"))
                .and_then(Tree::as_str),
            Some("Estimated"),
            "{} mission.refute class",
            case.tag
        );
        ref_schema
            .validate(&ref_env)
            .expect("mission.refute envelope must conform to frob.mission.refute.out/1");
        let ref_res = ref_env.get("result").unwrap();
        assert_eq!(
            ref_res.get("has_refutations"),
            Some(&Tree::Bool(case.blk.is_some())),
            "{} has_refutations",
            case.tag
        );
        assert_eq!(
            ref_res.get("excluded_count").and_then(Tree::as_int53),
            Some(i64::from(case.blk.is_some())),
            "{} excluded_count",
            case.tag
        );

        let sep_env = call(&d, "mission.separate", obj([("answer", s(ans))]), None);
        assert_eq!(
            sep_env.get("ok"),
            Some(&Tree::Bool(true)),
            "mission.separate failed for {}: {sep_env:?}",
            case.tag
        );
        assert_eq!(
            sep_env
                .get("evidence")
                .and_then(|e| e.get("class"))
                .and_then(Tree::as_str),
            Some("Estimated"),
            "{} mission.separate class",
            case.tag
        );
        sep_schema
            .validate(&sep_env)
            .expect("mission.separate envelope must conform to frob.mission.separate.out/1");

        let res = sep_env.get("result").unwrap();
        let sep_cells = res.get("separable_cells").and_then(Tree::as_array).unwrap();
        let blk_cells = res.get("blocked_cells").and_then(Tree::as_array).unwrap();
        assert_eq!(
            sep_cells.len(),
            usize::from(case.sep.is_some()),
            "{} separable_cells len",
            case.tag
        );
        assert_eq!(
            blk_cells.len(),
            usize::from(case.blk.is_some()),
            "{} blocked_cells len",
            case.tag
        );

        if let Some(exp) = &case.sep {
            let cell = &sep_cells[0];
            assert_ctx(cell, &exp.ctx, case.tag);
            if exp.null_policy {
                for field in ["probe", "threshold", "separation_margin"] {
                    assert_eq!(cell.get(field), Some(&Tree::Null), "{} {field}", case.tag);
                }
            }
            for (field, val) in [
                ("probe", exp.probe),
                ("threshold", exp.threshold),
                ("separation_margin", exp.margin),
            ] {
                if let Some(expected) = val {
                    assert_eq!(cell.get(field), Some(&s(expected)), "{} {field}", case.tag);
                }
            }
            match exp.uniform_margin {
                Some(expected) => assert_eq!(
                    cell.get("uniform_separation_margin_inf"),
                    Some(&s(expected)),
                    "{} uniform_separation_margin_inf",
                    case.tag
                ),
                None => assert!(
                    cell.get("uniform_separation_margin_inf").is_none(),
                    "{} point/per-world cell must omit uniform_separation_margin_inf",
                    case.tag
                ),
            }
            match exp.uniform_probes {
                Some(brackets) => {
                    let got: Vec<&str> = cell
                        .get("uniform_winning_probe_intervals")
                        .and_then(Tree::as_array)
                        .expect("uniform_winning_probe_intervals")
                        .iter()
                        .map(|iv| iv.get("bracket").unwrap().as_str().unwrap())
                        .collect();
                    assert_eq!(
                        got, brackets,
                        "{} uniform_winning_probe_intervals",
                        case.tag
                    );
                }
                None => assert!(
                    cell.get("uniform_winning_probe_intervals").is_none(),
                    "{} point/per-world cell must omit uniform_winning_probe_intervals",
                    case.tag
                ),
            }
            if let Some(n) = exp.trajectories_len {
                assert_eq!(
                    cell.get("trajectories")
                        .and_then(Tree::as_array)
                        .unwrap()
                        .len(),
                    n,
                    "{} trajectories len",
                    case.tag
                );
            }
        }

        if let Some(exp) = &case.blk {
            let cell = &blk_cells[0];
            assert_ctx(cell, &exp.ctx, case.tag);
            assert_eq!(
                cell.get("bound_scope"),
                Some(&s(exp.bound_scope)),
                "{} bound_scope",
                case.tag
            );
            if let Some(reason) = exp.reason {
                assert_eq!(cell.get("reason"), Some(&s(reason)), "{} reason", case.tag);
            }
            assert_eq!(
                cell.get("alias_pair"),
                Some(&str_arr(exp.alias_pair)),
                "{} alias_pair",
                case.tag
            );
            assert_eq!(
                cell.get("worst_case_position_error_lb_m"),
                Some(&s(exp.lb_m)),
                "{} worst_case_position_error_lb_m",
                case.tag
            );
            match exp.cell_lb_m {
                Some(expected) => assert_eq!(
                    cell.get("cell_worst_case_position_error_lb_m"),
                    Some(&s(expected)),
                    "{} cell_worst_case_position_error_lb_m",
                    case.tag
                ),
                None => assert!(
                    cell.get("cell_worst_case_position_error_lb_m").is_none(),
                    "{} point/per-world cell must omit cell_worst_case_position_error_lb_m",
                    case.tag
                ),
            }
            if !exp.explanation_parts.is_empty() {
                let explanation = cell.get("explanation").and_then(Tree::as_str).unwrap();
                for part in exp.explanation_parts {
                    assert!(
                        explanation.contains(part),
                        "{} explanation missing `{part}`: {explanation}",
                        case.tag
                    );
                }
            }
        }
    }
}

fn assert_per_world_docking_quantifiers(body: &Tree) {
    assert_eq!(
        body.get("quantifiers").and_then(Tree::as_str),
        Some("forall-worlds-exists-policy")
    );
    assert!(
        body.get("quantifier_echo")
            .and_then(Tree::as_str)
            .is_some_and(|echo| echo.starts_with("REVERSED quantifiers (per-world policy):")),
        "missing reversed docking quantifier_echo in {body:?}"
    );
}

fn interval_obj(bracket: &str, lo: &str, hi: &str, lo_closed: bool, hi_closed: bool) -> Tree {
    obj([
        ("bracket", s(bracket)),
        ("lo", s(lo)),
        ("hi", s(hi)),
        ("lo_closed", Tree::Bool(lo_closed)),
        ("hi_closed", Tree::Bool(hi_closed)),
    ])
}

fn set_refut_field(cell: &Tree, field: &str, value: Tree) -> Tree {
    set_field(
        cell,
        "refutation",
        set_field(cell.get("refutation").unwrap(), field, value),
    )
}

#[allow(clippy::too_many_arguments)]
fn assert_per_world_docking_case(
    d: &InProcess,
    dir: &Path,
    ledger: &Path,
    tag: &str,
    mission: &Path,
    first: &Tree,
    budget: Option<i64>,
    counts: (usize, usize, usize),
    steps: i64,
    exhausted: bool,
) {
    #[cfg(not(feature = "meter"))]
    let _ = ledger;
    let res = first.get("result").unwrap();
    assert_per_world_docking_quantifiers(res);
    assert_eq!(res.get("exact_boundary_m"), Some(&Tree::Null), "{tag}");
    assert_eq!(res.get("boundary_included"), Some(&Tree::Null), "{tag}");
    assert_eq!(
        res.get("budget_exhausted"),
        Some(&Tree::Bool(exhausted)),
        "{tag}"
    );
    assert_eq!(
        res.get("all_certificates_verified"),
        Some(&Tree::Bool(false)),
        "{tag}"
    );
    assert!(
        res.get("certificates")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty(),
        "{tag}"
    );
    assert_eq!(
        res.get("included").unwrap().as_array().unwrap().len(),
        counts.0,
        "{tag}"
    );
    assert_eq!(
        res.get("excluded").unwrap().as_array().unwrap().len(),
        counts.1,
        "{tag}"
    );
    assert_eq!(
        res.get("undecided").unwrap().as_array().unwrap().len(),
        counts.2,
        "{tag}"
    );
    assert_eq!(
        res.get("steps_used").and_then(Tree::as_int53),
        Some(steps),
        "{tag}"
    );

    let ans = res.get("answer_path").unwrap().as_str().unwrap();
    for verb in ["mission.show", "mission.separate", "mission.refute"] {
        let resp = call(d, verb, obj([("answer", s(ans))]), None);
        assert_eq!(
            resp.get("ok"),
            Some(&Tree::Bool(true)),
            "{tag} {verb}: {resp:?}"
        );
        assert_eq!(
            resp.get("evidence")
                .and_then(|e| e.get("class"))
                .and_then(Tree::as_str),
            Some("Estimated"),
            "{tag} {verb} class"
        );
        assert_per_world_docking_quantifiers(resp.get("result").unwrap());
    }

    let store = dir.join(format!("store-{tag}"));
    let (files, before) = backdate_store(&store, ans);
    #[cfg(feature = "meter")]
    let admitted = ledger_state(ledger);
    let replayed = call(
        d,
        "mission.synthesize",
        synth_args_with_budget(mission, &store, budget),
        Some(tag),
    );
    assert_replay(first, &replayed, "Estimated");
    assert_per_world_docking_quantifiers(replayed.get("result").unwrap());
    assert_eq!(
        read_store_snapshot(&files),
        before,
        "{tag} replay wrote files"
    );
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(ledger), admitted);
}

#[test]
fn replay_and_readers_verify_per_world_docking_points_range_and_ka098() {
    let dir = temp_dir("replay-per-world-dock");
    let ledger = dir.join("ledger.db");
    let d = dispatch().with_store_path(&ledger);

    // 1. Genuine per-world docking positives: both sides of U*=2/3 for {3/4, 2}
    //    (below U=1/2, at threshold U=2/3, above U=3/4, range 1/2..3/4 with
    //    packet_arrival=2 per #57569), KA-098 late packet (arrival=3), and
    //    reading_error range 0..1/4.
    let rev = "quantifiers=forall-worlds-exists-policy";
    let (below_m, below_e) = new_and_synth(
        &d,
        &dir,
        "pw-dock-below",
        "docking",
        &["gains=3/4,2", "command_bound=1/2", rev],
        "pw-dock-below",
    );
    let (thresh_m, thresh_e) = new_and_synth(
        &d,
        &dir,
        "pw-dock-thresh",
        "docking",
        &["gains=3/4,2", "command_bound=2/3", rev],
        "pw-dock-thresh",
    );
    let (above_m, above_e) = new_and_synth(
        &d,
        &dir,
        "pw-dock-above",
        "docking",
        &["gains=3/4,2", "command_bound=3/4", rev],
        "pw-dock-above",
    );
    let (range_m, range_e) = new_and_synth(
        &d,
        &dir,
        "pw-dock-range",
        "docking",
        &[
            "gains=3/4,2",
            "command_bound=1/2..3/4",
            "reading_error=0",
            "packet_arrival=2",
            rev,
        ],
        "pw-dock-range",
    );
    let (ka098_m, ka098_e) = new_and_synth(
        &d,
        &dir,
        "pw-dock-ka098",
        "docking",
        &["gains=1,2", "command_bound=3/4", "packet_arrival=3", rev],
        "pw-dock-ka098",
    );
    let (eps_m, eps_e) = new_and_synth(
        &d,
        &dir,
        "pw-dock-eps",
        "docking",
        &[
            "gains=3/4,2",
            "command_bound=3/4",
            "reading_error=0..1/4",
            rev,
        ],
        "pw-dock-eps",
    );

    for (tag, mission, first, counts, steps) in [
        ("pw-dock-below", &below_m, &below_e, (0, 1, 0), 2),
        ("pw-dock-thresh", &thresh_m, &thresh_e, (1, 0, 0), 2),
        ("pw-dock-above", &above_m, &above_e, (1, 0, 0), 2),
        ("pw-dock-range", &range_m, &range_e, (1, 1, 0), 4),
        ("pw-dock-ka098", &ka098_m, &ka098_e, (1, 0, 0), 2),
        ("pw-dock-eps", &eps_m, &eps_e, (1, 0, 0), 2),
    ] {
        assert_per_world_docking_case(
            &d, &dir, &ledger, tag, mission, first, None, counts, steps, false,
        );
    }

    // 2. Resealed tampers on excluded point (U=1/2, lb=1/4 -> 1/0, wrong gain_a/b,
    //    swapped verdict, mutated support, dropped all cells, fake cert, wrong steps, auth).
    let below_store = dir.join("store-pw-dock-below");
    let below_res = below_e.get("result").unwrap();
    let below_path = below_res.get("answer_path").unwrap().as_str().unwrap();
    let below_orig = fs::read_to_string(below_path).unwrap();
    let below_saved = Tree::parse(below_orig.as_bytes()).unwrap();
    let below_exc = &below_res.get("excluded").unwrap().as_array().unwrap()[0];
    let below_refut = below_exc.get("refutation").unwrap();
    assert_eq!(
        below_refut.get("worst_case_position_error_lb_m"),
        Some(&s("1/4"))
    );
    let above_trajs = above_e
        .get("result")
        .unwrap()
        .get("included")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .get("per_world_trajectories")
        .unwrap();
    let below_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&below_m, &below_store),
            Some("pw-dock-below"),
        )
    };
    let swapped_to_inc = set_field(
        &set_field(&below_saved, "excluded", Tree::Arr(vec![])),
        "included",
        Tree::Arr(vec![obj([
            ("id", s("dock-0")),
            ("parameter", s("reading_error")),
            ("interval", below_exc.get("interval").unwrap().clone()),
            ("representative_u", s("1/2")),
            ("representative_eps", s("0")),
            ("packet_arrival_time", s("1")),
            ("gains", str_arr(&["3/4", "2"])),
            ("certificate_id", Tree::Null),
            ("status", s("included-per-world")),
            ("per_world_trajectories", above_trajs.clone()),
        ])]),
    );
    #[cfg(feature = "meter")]
    let below_admitted = ledger_state(&ledger);
    for bad in [
        replace_once(
            &below_orig,
            below_exc,
            &set_refut_field(below_exc, "worst_case_position_error_lb_m", s("1")),
        ),
        replace_once(
            &below_orig,
            below_exc,
            &set_refut_field(below_exc, "worst_case_position_error_lb_m", s("0")),
        ),
        replace_once(
            &below_orig,
            below_exc,
            &set_field(
                below_exc,
                "refutation",
                set_field(&set_field(below_refut, "gain_a", s("2")), "gain_b", s("2")),
            ),
        ),
        replace_once(
            &below_orig,
            below_exc,
            &set_field(below_exc, "gains", str_arr(&["1", "2"])),
        ),
        canonical_json(&swapped_to_inc),
        canonical_json(&set_field(&below_saved, "excluded", Tree::Arr(vec![]))),
        canonical_json(&set_field(
            &below_saved,
            "all_certificates_verified",
            Tree::Bool(true),
        )),
        replace_once(
            &below_orig,
            below_exc,
            &set_field(below_exc, "certificate_id", s("dock-0-alias-pair")),
        ),
        canonical_json(&set_field(
            &below_saved,
            "steps_used",
            Tree::Num("1".to_owned()),
        )),
        canonical_json(&set_field(
            &below_saved,
            "steps_used",
            Tree::Num("3".to_owned()),
        )),
        replace_once(
            &below_orig,
            below_exc,
            &set_field(
                below_exc,
                "refutation",
                insert_field(below_refut, "extra", s("1")),
            ),
        ),
        canonical_json(&insert_field(
            &below_saved,
            "evidence",
            obj([("class", s("Certified"))]),
        )),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &below_store,
            below_path,
            &bad,
            ("FROB-REF-802", READER_INCONSISTENT),
            below_retry,
            ("FROB-REF-819", PER_LOAD_INCONSISTENT),
        );
    }
    let below_auth = canonical_json(&set_field(
        &below_saved,
        "authorization",
        set_field(
            below_saved.get("authorization").unwrap(),
            "execution_authorized",
            Tree::Bool(true),
        ),
    ));
    assert_show_separate_and_replay_refuse(
        &d,
        &below_store,
        below_path,
        &below_auth,
        ("FROB-REF-816", "true:execution_authorized"),
        below_retry,
        ("FROB-REF-816", "true:execution_authorized"),
    );
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), below_admitted);

    rewrite_answer_and_receipt(&below_store, below_path, &below_orig);
    let (below_files, below_before) = backdate_store(&below_store, below_path);
    assert_replay(&below_e, &below_retry(), "Estimated");
    assert_eq!(read_store_snapshot(&below_files), below_before);
    assert_mission_refusal(
        &call(
            &d,
            "mission.synthesize",
            synth_args(&above_m, &below_store),
            Some("pw-dock-below"),
        ),
        "FROB-REF-803",
    );
    assert_eq!(read_store_snapshot(&below_files), below_before);
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), below_admitted);
    let fresh_below = call(
        &d,
        "mission.synthesize",
        synth_args(&below_m, &dir.join("store-pw-dock-below-fresh")),
        Some("pw-dock-below-fresh"),
    );
    assert_eq!(fresh_below.get("ok"), Some(&Tree::Bool(true)));
    assert_eq!(
        fresh_below
            .get("result")
            .unwrap()
            .get("replayed_idempotent"),
        Some(&Tree::Bool(false))
    );

    // 3. Resealed tampers on command_bound range 1/2..3/4 (#57569):
    //    lb 1/8->1/4 and 1/8->1, forged rep_u 7/12->1/2 with lb=1/4, stripped midpoint scope,
    //    mutated endpoints, swapped cells, mutated packet/gains, dropped cells, wrong steps.
    let range_store = dir.join("store-pw-dock-range");
    let range_res = range_e.get("result").unwrap();
    let range_path = range_res.get("answer_path").unwrap().as_str().unwrap();
    let range_orig = fs::read_to_string(range_path).unwrap();
    let range_saved = Tree::parse(range_orig.as_bytes()).unwrap();
    let range_exc = &range_res.get("excluded").unwrap().as_array().unwrap()[0];
    let range_inc = &range_res.get("included").unwrap().as_array().unwrap()[0];
    assert_eq!(range_exc.get("representative_u"), Some(&s("7/12")));
    assert_eq!(
        range_exc
            .get("refutation")
            .unwrap()
            .get("worst_case_position_error_lb_m"),
        Some(&s("1/8"))
    );
    let range_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&range_m, &range_store),
            Some("pw-dock-range"),
        )
    };
    for bad in [
        replace_once(
            &range_orig,
            range_exc,
            &set_refut_field(range_exc, "worst_case_position_error_lb_m", s("1/4")),
        ),
        replace_once(
            &range_orig,
            range_exc,
            &set_refut_field(range_exc, "worst_case_position_error_lb_m", s("1")),
        ),
        replace_once(
            &range_orig,
            range_exc,
            &set_refut_field(
                &set_field(range_exc, "representative_u", s("1/2")),
                "worst_case_position_error_lb_m",
                s("1/4"),
            ),
        ),
        replace_once(
            &range_orig,
            range_exc,
            &set_refut_field(
                range_exc,
                "explanation",
                s("uniform bound across [1/2, 2/3): rest-terminal error at least 1/8 m"),
            ),
        ),
        canonical_json(&set_field(
            &set_field(
                &range_saved,
                "excluded",
                Tree::Arr(vec![set_field(
                    range_exc,
                    "interval",
                    interval_obj("[1/2, 2/3]", "1/2", "2/3", true, true),
                )]),
            ),
            "included",
            Tree::Arr(vec![set_field(
                range_inc,
                "interval",
                interval_obj("(2/3, 3/4]", "2/3", "3/4", false, true),
            )]),
        )),
        canonical_json(&set_field(
            &set_field(
                &set_field(&range_saved, "excluded", Tree::Arr(vec![])),
                "included",
                Tree::Arr(vec![set_field(
                    range_inc,
                    "interval",
                    interval_obj("[1/2, 3/4]", "1/2", "3/4", true, true),
                )]),
            ),
            "steps_used",
            Tree::Num("2".to_owned()),
        )),
        canonical_json(&set_field(
            &set_field(&range_saved, "excluded", Tree::Arr(vec![range_inc.clone()])),
            "included",
            Tree::Arr(vec![range_exc.clone()]),
        )),
        replace_once(
            &range_orig,
            range_exc,
            &set_field(range_exc, "packet_arrival_time", s("1")),
        ),
        canonical_json(&set_field(
            &set_field(
                &range_saved,
                "excluded",
                Tree::Arr(vec![set_field(range_exc, "packet_arrival_time", s("1"))]),
            ),
            "included",
            Tree::Arr(vec![set_field(range_inc, "packet_arrival_time", s("1"))]),
        )),
        replace_once(
            &range_orig,
            range_exc,
            &set_field(range_exc, "gains", str_arr(&["1", "2"])),
        ),
        canonical_json(&set_field(
            &set_field(&range_saved, "excluded", Tree::Arr(vec![])),
            "included",
            Tree::Arr(vec![]),
        )),
        canonical_json(&set_field(
            &range_saved,
            "steps_used",
            Tree::Num("2".to_owned()),
        )),
        replace_once(
            &range_orig,
            range_exc,
            &insert_field(range_exc, "extra", s("1")),
        ),
        canonical_json(&set_field(
            &set_field(
                &range_saved,
                "excluded",
                Tree::Arr(vec![insert_field(range_exc, "extra", s("1"))]),
            ),
            "included",
            Tree::Arr(vec![insert_field(range_inc, "extra", s("1"))]),
        )),
        replace_once(
            &range_orig,
            range_exc,
            &set_field(
                range_exc,
                "interval",
                insert_field(range_exc.get("interval").unwrap(), "extra", s("1")),
            ),
        ),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &range_store,
            range_path,
            &bad,
            ("FROB-REF-802", READER_INCONSISTENT),
            range_retry,
            ("FROB-REF-819", PER_LOAD_INCONSISTENT),
        );
    }
    // Identical extra (duplicate) JSON key refuses FROB-REF-802 at JSON admission
    // across all three readers and replay without modifying files.
    let range_dup_key = range_orig.replacen(
        r#""worst_case_position_error_lb_m":"1/8""#,
        r#""worst_case_position_error_lb_m":"1/8","worst_case_position_error_lb_m":"1/8""#,
        1,
    );
    assert_ne!(range_dup_key, range_orig);
    assert_show_separate_and_replay_refuse(
        &d,
        &range_store,
        range_path,
        &range_dup_key,
        ("FROB-REF-802", range_path),
        range_retry,
        ("FROB-REF-802", range_path),
    );
    // Dropping excluded[0] leaves a spec-valid [2/3, 3/4] answer (readers accept without
    // original .fmission), while replay binds to command_bound=1/2..3/4 and refuses FROB-REF-819.
    let dropped_exc_only = canonical_json(&set_field(
        &set_field(&range_saved, "excluded", Tree::Arr(vec![])),
        "steps_used",
        Tree::Num("2".to_owned()),
    ));
    assert_inconsistent_answer(
        &range_store,
        range_path,
        &dropped_exc_only,
        range_retry,
        PER_LOAD_INCONSISTENT,
    );
    for verb in ["mission.show", "mission.separate", "mission.refute"] {
        let resp = call(&d, verb, obj([("answer", s(range_path))]), None);
        assert_eq!(resp.get("ok"), Some(&Tree::Bool(true)), "{verb}: {resp:?}");
    }
    rewrite_answer_and_receipt(&range_store, range_path, &range_orig);
    assert_replay(&range_e, &range_retry(), "Estimated");

    // 4. Resealed tampers on KA-098 late packet (arrival=3, gains=1,2, U=3/4):
    //    over-authority [1,-1,0] hitting (1, 0), broken dynamics, terminal pos/vel,
    //    reading_interval, coverage drop, duplicate/spliced witness, policy impersonation,
    //    mutated packet_arrival_time, mutated gains, and empty cells.
    let ka_store = dir.join("store-pw-dock-ka098");
    let ka_res = ka098_e.get("result").unwrap();
    let ka_path = ka_res.get("answer_path").unwrap().as_str().unwrap();
    let ka_orig = fs::read_to_string(ka_path).unwrap();
    let ka_saved = Tree::parse(ka_orig.as_bytes()).unwrap();
    let ka_inc = &ka_res.get("included").unwrap().as_array().unwrap()[0];
    let ka_trajs_tree = ka_inc.get("per_world_trajectories").unwrap();
    let ka_trajs = ka_trajs_tree.as_array().unwrap();
    let donor_g34 = &above_trajs.as_array().unwrap()[0];
    let ka_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&ka098_m, &ka_store),
            Some("pw-dock-ka098"),
        )
    };
    let with_traj0 = |t0: Tree| {
        replace_once(
            &ka_orig,
            ka_trajs_tree,
            &Tree::Arr(vec![t0, ka_trajs[1].clone()]),
        )
    };
    let policy_impersonation = obj([
        ("id", s("dock-0")),
        ("parameter", s("reading_error")),
        ("interval", ka_inc.get("interval").unwrap().clone()),
        ("representative_u", s("3/4")),
        ("representative_eps", s("0")),
        ("packet_arrival_time", s("3")),
        ("gains", str_arr(&["1", "2"])),
        ("certificate_id", Tree::Null),
        ("status", s("included")),
        ("policy", obj([("probe", s("1/4"))])),
    ]);
    for bad in [
        with_traj0(set_field(
            &set_field(&ka_trajs[0], "commands", str_arr(&["1", "-1", "0"])),
            "reading_interval",
            str_arr(&["1", "1"]),
        )),
        with_traj0(set_field(
            &ka_trajs[0],
            "commands",
            str_arr(&["1/4", "1/4", "-3/4"]),
        )),
        with_traj0(set_field(&ka_trajs[0], "terminal_position", s("0"))),
        with_traj0(set_field(&ka_trajs[0], "terminal_velocity", s("1"))),
        with_traj0(set_field(
            &ka_trajs[0],
            "reading_interval",
            str_arr(&["0", "1/4"]),
        )),
        replace_once(
            &ka_orig,
            ka_trajs_tree,
            &Tree::Arr(vec![ka_trajs[0].clone()]),
        ),
        replace_once(
            &ka_orig,
            ka_trajs_tree,
            &Tree::Arr(vec![ka_trajs[0].clone(), ka_trajs[0].clone()]),
        ),
        with_traj0(donor_g34.clone()),
        with_traj0(set_field(donor_g34, "gain", s("1"))),
        with_traj0(insert_field(&ka_trajs[0], "extra", s("1"))),
        replace_once(&ka_orig, ka_inc, &policy_impersonation),
        replace_once(
            &ka_orig,
            ka_inc,
            &set_field(ka_inc, "packet_arrival_time", s("1")),
        ),
        replace_once(
            &ka_orig,
            ka_inc,
            &set_field(ka_inc, "gains", str_arr(&["1", "3"])),
        ),
        canonical_json(&set_field(&ka_saved, "included", Tree::Arr(vec![]))),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &ka_store,
            ka_path,
            &bad,
            ("FROB-REF-802", READER_INCONSISTENT),
            ka_retry,
            ("FROB-REF-819", PER_LOAD_INCONSISTENT),
        );
    }
    rewrite_answer_and_receipt(&ka_store, ka_path, &ka_orig);
    assert_replay(&ka098_e, &ka_retry(), "Estimated");

    // 5. reading_error range 0..1/4: tampered representative_eps or shrunk interval.
    let eps_store = dir.join("store-pw-dock-eps");
    let eps_res = eps_e.get("result").unwrap();
    let eps_path = eps_res.get("answer_path").unwrap().as_str().unwrap();
    let eps_orig = fs::read_to_string(eps_path).unwrap();
    let eps_inc = &eps_res.get("included").unwrap().as_array().unwrap()[0];
    let eps_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&eps_m, &eps_store),
            Some("pw-dock-eps"),
        )
    };
    for bad in [
        replace_once(
            &eps_orig,
            eps_inc,
            &set_field(eps_inc, "representative_eps", s("0")),
        ),
        replace_once(
            &eps_orig,
            eps_inc,
            &set_field(
                eps_inc,
                "interval",
                interval_obj("[0, 1/8]", "0", "1/8", true, true),
            ),
        ),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &eps_store,
            eps_path,
            &bad,
            ("FROB-REF-802", READER_INCONSISTENT),
            eps_retry,
            ("FROB-REF-819", PER_LOAD_INCONSISTENT),
        );
    }
    rewrite_answer_and_receipt(&eps_store, eps_path, &eps_orig);
    assert_replay(&eps_e, &eps_retry(), "Estimated");
}

#[test]
fn replay_and_readers_verify_per_world_docking_zero_and_partial_budget() {
    let dir = temp_dir("replay-per-world-dock-budget");
    let ledger = dir.join("ledger.db");
    let d = dispatch().with_store_path(&ledger);

    let range_sets = [
        "gains=3/4,2",
        "command_bound=1/2..3/4",
        "reading_error=0",
        "quantifiers=forall-worlds-exists-policy",
    ];
    let (m_b0, e_b0) = new_and_synth_with_budget(
        &d,
        &dir,
        "dock-b0",
        "docking",
        &range_sets,
        "dock-b0",
        Some(0),
    );
    let (m_b1, e_b1) = new_and_synth_with_budget(
        &d,
        &dir,
        "dock-b1",
        "docking",
        &range_sets,
        "dock-b1",
        Some(1),
    );
    let (m_b2, e_b2) = new_and_synth_with_budget(
        &d,
        &dir,
        "dock-b2",
        "docking",
        &range_sets,
        "dock-b2",
        Some(2),
    );
    let (m_b3, e_b3) = new_and_synth_with_budget(
        &d,
        &dir,
        "dock-b3",
        "docking",
        &range_sets,
        "dock-b3",
        Some(3),
    );
    let (m_b4, e_b4) = new_and_synth_with_budget(
        &d,
        &dir,
        "dock-b4",
        "docking",
        &range_sets,
        "dock-b4",
        Some(4),
    );
    let (m_unlim, e_unlim) =
        new_and_synth(&d, &dir, "dock-unlim", "docking", &range_sets, "dock-unlim");
    let (m_ka0, e_ka0) = new_and_synth_with_budget(
        &d,
        &dir,
        "dock-ka-b0",
        "docking",
        &[
            "gains=1,2",
            "command_bound=3/4",
            "packet_arrival=3",
            "quantifiers=forall-worlds-exists-policy",
        ],
        "dock-ka-b0",
        Some(0),
    );

    for (tag, mission, env, budget, counts, steps, exhausted) in [
        ("dock-b0", &m_b0, &e_b0, Some(0), (0, 0, 2), 0, true),
        ("dock-b1", &m_b1, &e_b1, Some(1), (0, 0, 2), 1, true),
        ("dock-b2", &m_b2, &e_b2, Some(2), (0, 1, 1), 2, true),
        ("dock-b3", &m_b3, &e_b3, Some(3), (0, 1, 1), 3, true),
        ("dock-b4", &m_b4, &e_b4, Some(4), (1, 1, 0), 4, false),
        ("dock-unlim", &m_unlim, &e_unlim, None, (1, 1, 0), 4, false),
        ("dock-ka-b0", &m_ka0, &e_ka0, Some(0), (0, 0, 1), 0, true),
    ] {
        assert_per_world_docking_case(
            &d, &dir, &ledger, tag, mission, env, budget, counts, steps, exhausted,
        );
    }

    // Partial-budget tampers on budget=2 (excluded [1/2, 2/3) + undecided [2/3, 3/4]):
    // forbid undecided-then-decided, impossible steps, wrong reason, budget_exhausted=false,
    // and forged error bound; steps_used=3 is reader-valid for budget=3 but refused on replay.
    let b2_store = dir.join("store-dock-b2");
    let b2_res = e_b2.get("result").unwrap();
    let b2_path = b2_res.get("answer_path").unwrap().as_str().unwrap();
    let b2_orig = fs::read_to_string(b2_path).unwrap();
    let b2_saved = Tree::parse(b2_orig.as_bytes()).unwrap();
    let b2_exc = &b2_res.get("excluded").unwrap().as_array().unwrap()[0];
    let b2_und = &b2_res.get("undecided").unwrap().as_array().unwrap()[0];
    let b0_unds = e_b0
        .get("result")
        .unwrap()
        .get("undecided")
        .unwrap()
        .as_array()
        .unwrap();
    let b4_inc = e_b4
        .get("result")
        .unwrap()
        .get("included")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .clone();
    let b2_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args_with_budget(&m_b2, &b2_store, Some(2)),
            Some("dock-b2"),
        )
    };
    for bad in [
        canonical_json(&set_field(
            &set_field(
                &set_field(&b2_saved, "excluded", Tree::Arr(vec![])),
                "undecided",
                Tree::Arr(vec![b0_unds[0].clone()]),
            ),
            "included",
            Tree::Arr(vec![b4_inc]),
        )),
        canonical_json(&set_field(
            &b2_saved,
            "steps_used",
            Tree::Num("1".to_owned()),
        )),
        canonical_json(&set_field(
            &b2_saved,
            "steps_used",
            Tree::Num("4".to_owned()),
        )),
        canonical_json(&set_field(&b2_saved, "budget_exhausted", Tree::Bool(false))),
        replace_once(
            &b2_orig,
            b2_und,
            &set_field(b2_und, "reason", s("arbitrary stop reason")),
        ),
        replace_once(
            &b2_orig,
            b2_exc,
            &set_refut_field(b2_exc, "worst_case_position_error_lb_m", s("1")),
        ),
        replace_once(&b2_orig, b2_und, &insert_field(b2_und, "extra", s("1"))),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &b2_store,
            b2_path,
            &bad,
            ("FROB-REF-802", READER_INCONSISTENT),
            b2_retry,
            ("FROB-REF-819", PER_LOAD_INCONSISTENT),
        );
    }
    let b2_steps_3 = canonical_json(&set_field(
        &b2_saved,
        "steps_used",
        Tree::Num("3".to_owned()),
    ));
    assert_inconsistent_answer(
        &b2_store,
        b2_path,
        &b2_steps_3,
        b2_retry,
        PER_LOAD_INCONSISTENT,
    );
    for verb in ["mission.show", "mission.separate", "mission.refute"] {
        let resp = call(&d, verb, obj([("answer", s(b2_path))]), None);
        assert_eq!(resp.get("ok"), Some(&Tree::Bool(true)), "{verb}: {resp:?}");
    }
    rewrite_answer_and_receipt(&b2_store, b2_path, &b2_orig);
    assert_replay(&e_b2, &b2_retry(), "Estimated");

    // Zero-budget tampers on budget=0: reversed order, collapsed cell, impossible steps=2.
    let b0_store = dir.join("store-dock-b0");
    let b0_path = e_b0
        .get("result")
        .unwrap()
        .get("answer_path")
        .unwrap()
        .as_str()
        .unwrap();
    let b0_orig = fs::read_to_string(b0_path).unwrap();
    let b0_saved = Tree::parse(b0_orig.as_bytes()).unwrap();
    let b0_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args_with_budget(&m_b0, &b0_store, Some(0)),
            Some("dock-b0"),
        )
    };
    for bad in [
        canonical_json(&set_field(
            &b0_saved,
            "undecided",
            Tree::Arr(vec![b0_unds[1].clone(), b0_unds[0].clone()]),
        )),
        canonical_json(&set_field(
            &b0_saved,
            "undecided",
            Tree::Arr(vec![set_field(
                &b0_unds[0],
                "interval",
                interval_obj("[1/2, 3/4]", "1/2", "3/4", true, true),
            )]),
        )),
        canonical_json(&set_field(
            &b0_saved,
            "steps_used",
            Tree::Num("2".to_owned()),
        )),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &b0_store,
            b0_path,
            &bad,
            ("FROB-REF-802", READER_INCONSISTENT),
            b0_retry,
            ("FROB-REF-819", PER_LOAD_INCONSISTENT),
        );
    }
    rewrite_answer_and_receipt(&b0_store, b0_path, &b0_orig);
    assert_replay(&e_b0, &b0_retry(), "Estimated");

    // Fake budget=0 answer spliced onto unlimited-budget mission: spec-free readers accept
    // genuine budget-0 shape, while replay MUST refuse FROB-REF-819.
    let unlim_store = dir.join("store-dock-unlim");
    let unlim_path = e_unlim
        .get("result")
        .unwrap()
        .get("answer_path")
        .unwrap()
        .as_str()
        .unwrap();
    let unlim_orig = fs::read_to_string(unlim_path).unwrap();
    let unlim_saved = Tree::parse(unlim_orig.as_bytes()).unwrap();
    let unlim_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&m_unlim, &unlim_store),
            Some("dock-unlim"),
        )
    };
    let mut fake_b0 = b0_saved;
    for field in ["answer_id", "answer_path", "mission_digest"] {
        fake_b0 = set_field(&fake_b0, field, unlim_saved.get(field).unwrap().clone());
    }
    assert_inconsistent_answer(
        &unlim_store,
        unlim_path,
        &canonical_json(&fake_b0),
        unlim_retry,
        PER_LOAD_INCONSISTENT,
    );
    for verb in ["mission.show", "mission.separate", "mission.refute"] {
        let resp = call(&d, verb, obj([("answer", s(unlim_path))]), None);
        assert_eq!(resp.get("ok"), Some(&Tree::Bool(true)), "{verb}: {resp:?}");
    }
    rewrite_answer_and_receipt(&unlim_store, unlim_path, &unlim_orig);
    assert_replay(&e_unlim, &unlim_retry(), "Estimated");
    assert_mission_refusal(
        &call(
            &d,
            "mission.synthesize",
            synth_args_with_budget(&m_unlim, &unlim_store, Some(0)),
            Some("dock-unlim"),
        ),
        "FROB-REF-803",
    );
}

fn splice_cert_record(target: &Tree, donor: &Tree) -> Tree {
    let mut changed = target.clone();
    for key in ["bundle_digest", "query_digest", "merkle_root", "recomputed"] {
        changed = set_field(&changed, key, donor.get(key).unwrap().clone());
    }
    changed
}

struct CertSplice<'a> {
    store: &'a Path,
    answer_path: &'a str,
    original_answer: &'a str,
    target_cert: &'a Tree,
    donor_bundle: &'a [u8],
    donor_query: &'a [u8],
    donor_record: &'a Tree,
}

fn assert_spliced_cert_refused(
    d: &InProcess,
    splice: &CertSplice<'_>,
    edited_answer: &str,
    retry: impl Fn() -> Tree,
) {
    let bp = PathBuf::from(
        splice
            .target_cert
            .get("bundle_path")
            .unwrap()
            .as_str()
            .unwrap(),
    );
    let qp = PathBuf::from(
        splice
            .target_cert
            .get("query_path")
            .unwrap()
            .as_str()
            .unwrap(),
    );
    let orig_b = fs::read(&bp).unwrap();
    let orig_q = fs::read(&qp).unwrap();
    let rep = audit_bytes_with_query(
        splice.donor_bundle,
        Some(splice.donor_query),
        COMPILED_LIMITS,
        false,
    );
    assert!(
        rep.verdict.is_accept(),
        "donor proof must independently audit as Certified: {:?}",
        rep.verdict
    );
    fs::write(&bp, splice.donor_bundle).unwrap();
    fs::write(&qp, splice.donor_query).unwrap();
    let edited = replace_once(edited_answer, splice.target_cert, splice.donor_record);
    assert_show_separate_and_replay_refuse(
        d,
        splice.store,
        splice.answer_path,
        &edited,
        ("FROB-REF-802", READER_INCONSISTENT),
        &retry,
        (
            "FROB-REF-819",
            "audited proof does not cover the recorded mission cell",
        ),
    );
    fs::write(&bp, &orig_b).unwrap();
    fs::write(&qp, &orig_q).unwrap();
    rewrite_answer_and_receipt(splice.store, splice.answer_path, splice.original_answer);
}

#[test]
fn joint_docking_full_cell_intervals_reject_midpoint_extrapolation_and_preserve_points() {
    let dir = temp_dir("joint-dock-open-cell");
    let ledger = dir.join("ledger.db");
    let d = dispatch().with_store_path(&ledger);

    // 1. {3/4, 1}, eps=0, U=[1/2, 3/4]: open-upper excluded [1/2, 2/3) has rep U=7/12 LB=1/8
    //    vs exact cell infimum 0; closed included [2/3, 3/4] has uniform margin 1/6.
    let (u34_m, u34_e) = new_and_synth(
        &d,
        &dir,
        "u34-range",
        "docking",
        &["gains=3/4,1", "command_bound=1/2..3/4", "reading_error=0"],
        "u34-range",
    );
    let u34_certs = verify_all_certificates(&u34_e);
    assert_eq!(u34_certs.len(), 2);
    let u34_res = u34_e.get("result").unwrap();
    let u34_store = dir.join("store-u34-range");
    let u34_path = u34_res.get("answer_path").unwrap().as_str().unwrap();
    let u34_orig = fs::read_to_string(u34_path).unwrap();
    let u34_exc = &u34_res.get("excluded").unwrap().as_array().unwrap()[0];
    let u34_refut = u34_exc.get("refutation").unwrap();
    assert_eq!(
        u34_refut.get("worst_case_position_error_lb_m"),
        Some(&s("1/8"))
    );
    assert_eq!(
        u34_refut.get("cell_worst_case_position_error_lb_m"),
        Some(&s("0"))
    );
    let u34_cert_arr = u34_res.get("certificates").unwrap().as_array().unwrap();
    let u34_exc_cert = u34_cert_arr
        .iter()
        .find(|c| c.get("kind") == Some(&s("alias-pair")))
        .unwrap();
    let u34_exc_rec = u34_exc_cert.get("recomputed").unwrap();
    assert_eq!(
        u34_exc_rec.get("domain_parameter"),
        Some(&s("command_bound"))
    );
    assert_eq!(u34_exc_rec.get("domain_lo"), Some(&s("1/2")));
    assert_eq!(u34_exc_rec.get("domain_hi"), Some(&s("2/3")));
    assert_eq!(
        u34_exc_rec.get("domain_closed"),
        Some(&Tree::Arr(vec![Tree::Bool(true), Tree::Bool(false)]))
    );
    assert_eq!(
        u34_exc_rec.get("cell_worst_case_position_error_lb"),
        Some(&s("0"))
    );
    let u34_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&u34_m, &u34_store),
            Some("u34-range"),
        )
    };
    assert_replay(&u34_e, &u34_retry(), "Certified");
    for verb in ["mission.show", "mission.separate", "mission.refute"] {
        let ok = call(&d, verb, obj([("answer", s(u34_path))]), None);
        assert_eq!(ok.get("ok"), Some(&Tree::Bool(true)), "u34 {verb}: {ok:?}");
    }

    // Substitute a genuine Fixed [0,0] midpoint-only alias-pair certificate at U=7/12 onto
    // [1/2, 2/3): must refuse across show/separate/refute and replay even with resealed receipt!
    let (_, u712_pt_e) = new_and_synth(
        &d,
        &dir,
        "u712-pt",
        "docking",
        &["gains=3/4,1", "command_bound=7/12", "reading_error=0"],
        "u712-pt",
    );
    let u712_certs = verify_all_certificates(&u712_pt_e);
    let u712_rec = &u712_pt_e
        .get("result")
        .unwrap()
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()[0];
    assert!(
        u712_rec
            .get("recomputed")
            .unwrap()
            .get("domain_parameter")
            .is_none()
    );
    assert!(
        u712_pt_e
            .get("result")
            .unwrap()
            .get("excluded")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .get("refutation")
            .unwrap()
            .get("cell_worst_case_position_error_lb_m")
            .is_none()
    );
    let u712_spliced = splice_cert_record(u34_exc_cert, u712_rec);
    let u712_bundle = fs::read(&u712_certs[0].1).unwrap();
    let u712_query = fs::read(&u712_certs[0].2).unwrap();
    #[cfg(feature = "meter")]
    let u34_admitted = ledger_state(&ledger);
    assert_spliced_cert_refused(
        &d,
        &CertSplice {
            store: &u34_store,
            answer_path: u34_path,
            original_answer: &u34_orig,
            target_cert: u34_exc_cert,
            donor_bundle: &u712_bundle,
            donor_query: &u712_query,
            donor_record: &u712_spliced,
        },
        &u34_orig,
        u34_retry,
    );

    // Promote midpoint LB 1/8 to cell_worst_case_position_error_lb_m, close [1/2, 2/3),
    // or inject an unknown key into recomputed.error_vertices[0] -> refuse everywhere.
    let u34_inc_cert = u34_cert_arr
        .iter()
        .find(|c| c.get("kind") == Some(&s("finite-game")))
        .unwrap();
    let u34_inc_rec = u34_inc_cert.get("recomputed").unwrap();
    let mut u34_bad_verts = u34_inc_rec
        .get("error_vertices")
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    u34_bad_verts[0] = insert_field(&u34_bad_verts[0], "extra", s("1"));
    let u34_extra_vert_key = replace_once(
        &u34_orig,
        u34_inc_cert,
        &set_field(
            u34_inc_cert,
            "recomputed",
            set_field(u34_inc_rec, "error_vertices", Tree::Arr(u34_bad_verts)),
        ),
    );
    for (edited, expected_replay) in [
        (
            replace_once(
                &u34_orig,
                u34_exc,
                &set_field(
                    u34_exc,
                    "refutation",
                    set_field(u34_refut, "cell_worst_case_position_error_lb_m", s("1/8")),
                ),
            ),
            "audited proof does not cover the recorded mission cell",
        ),
        (
            replace_once(
                &u34_orig,
                u34_exc_cert,
                &set_field(
                    u34_exc_cert,
                    "recomputed",
                    set_field(
                        u34_exc_rec,
                        "domain_closed",
                        Tree::Arr(vec![Tree::Bool(true), Tree::Bool(true)]),
                    ),
                ),
            ),
            "recorded certificate differs from audited bytes",
        ),
        (
            u34_extra_vert_key,
            "recorded certificate differs from audited bytes",
        ),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &u34_store,
            u34_path,
            &edited,
            ("FROB-REF-802", READER_INCONSISTENT),
            u34_retry,
            ("FROB-REF-819", expected_replay),
        );
    }
    // Unknown request parameter and conflicting key must refuse before meter admission.
    assert_mission_refusal(
        &call(
            &d,
            "mission.synthesize",
            insert_field(&synth_args(&u34_m, &u34_store), "extra_arg", s("1")),
            Some("u34-unknown-arg"),
        ),
        "FROB-REF-802",
    );
    rewrite_answer_and_receipt(&u34_store, u34_path, &u34_orig);
    assert_mission_refusal(
        &call(
            &d,
            "mission.synthesize",
            synth_args_with_budget(&u34_m, &u34_store, Some(0)),
            Some("u34-range"),
        ),
        "FROB-REF-803",
    );
    assert_replay(&u34_e, &u34_retry(), "Certified");
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), u34_admitted);

    // 2. {1, 2}, eps=3/10, U=[1/2, 1]: closed [1/2, 7/10] excluded, (7/10, 17/20) undecided,
    //    closed [17/20, 1] included; splicing genuine U=3/5 alias bundles (Fixed or [1/2, 3/5])
    //    onto [1/2, 7/10] must refuse across readers and replay!
    let (u310_m, u310_e) = new_and_synth(
        &d,
        &dir,
        "u310-range",
        "docking",
        &["gains=1,2", "command_bound=1/2..1", "reading_error=3/10"],
        "u310-range",
    );
    verify_all_certificates(&u310_e);
    let u310_res = u310_e.get("result").unwrap();
    let u310_store = dir.join("store-u310-range");
    let u310_path = u310_res.get("answer_path").unwrap().as_str().unwrap();
    let u310_orig = fs::read_to_string(u310_path).unwrap();
    let u310_exc_cert = u310_res
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c.get("kind") == Some(&s("alias-pair")))
        .unwrap();
    let u310_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&u310_m, &u310_store),
            Some("u310-range"),
        )
    };
    assert_replay(&u310_e, &u310_retry(), "Certified");

    // Also build a contiguous open-upper excluded [1/2, 7/10) + [7/10, 17/20) undecided
    // variant to verify splicing a genuine U=3/5 bundle onto an open interval refuses too.
    let u310_exc_cell = &u310_res.get("excluded").unwrap().as_array().unwrap()[0];
    let u310_und_cell = &u310_res.get("undecided").unwrap().as_array().unwrap()[0];
    let u310_open_exc = set_field(
        &set_field(
            u310_exc_cell,
            "interval",
            obj([
                ("bracket", s("[1/2, 7/10)")),
                ("lo", s("1/2")),
                ("hi", s("7/10")),
                ("lo_closed", Tree::Bool(true)),
                ("hi_closed", Tree::Bool(false)),
            ]),
        ),
        "representative_u",
        s("3/5"),
    );
    let u310_closed_und = set_field(
        u310_und_cell,
        "interval",
        obj([
            ("bracket", s("[7/10, 17/20)")),
            ("lo", s("7/10")),
            ("hi", s("17/20")),
            ("lo_closed", Tree::Bool(true)),
            ("hi_closed", Tree::Bool(false)),
        ]),
    );
    let u310_open_base = replace_once(
        &replace_once(&u310_orig, u310_exc_cell, &u310_open_exc),
        u310_und_cell,
        &u310_closed_und,
    );

    for (donor_tag, donor_sets) in [
        (
            "u35-fixed",
            &["gains=1,2", "command_bound=3/5", "reading_error=3/10"][..],
        ),
        (
            "u35-interval",
            &["gains=1,2", "command_bound=1/2..3/5", "reading_error=3/10"],
        ),
    ] {
        let (_, donor_e) = new_and_synth(&d, &dir, donor_tag, "docking", donor_sets, donor_tag);
        let donor_certs = verify_all_certificates(&donor_e);
        let donor_rec = &donor_e
            .get("result")
            .unwrap()
            .get("certificates")
            .unwrap()
            .as_array()
            .unwrap()[0];
        let spliced = splice_cert_record(u310_exc_cert, donor_rec);
        let donor_b = fs::read(&donor_certs[0].1).unwrap();
        let donor_q = fs::read(&donor_certs[0].2).unwrap();
        let splice = CertSplice {
            store: &u310_store,
            answer_path: u310_path,
            original_answer: &u310_orig,
            target_cert: u310_exc_cert,
            donor_bundle: &donor_b,
            donor_query: &donor_q,
            donor_record: &spliced,
        };
        #[cfg(feature = "meter")]
        let u310_admitted = ledger_state(&ledger);
        assert_spliced_cert_refused(&d, &splice, &u310_orig, u310_retry);
        assert_spliced_cert_refused(&d, &splice, &u310_open_base, u310_retry);
        #[cfg(feature = "meter")]
        assert_eq!(ledger_state(&ledger), u310_admitted);
    }
    // Unknown key or mutated gains on undecided dock-u-open-boundary must refuse on readers
    // AND replay without charging the meter.
    #[cfg(feature = "meter")]
    let u310_und_admitted = ledger_state(&ledger);
    for edited in [
        replace_once(
            &u310_orig,
            u310_und_cell,
            &insert_field(u310_und_cell, "extra", s("1")),
        ),
        replace_once(
            &u310_orig,
            u310_und_cell,
            &set_field(u310_und_cell, "gains", str_arr(&["1", "3"])),
        ),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &u310_store,
            u310_path,
            &edited,
            ("FROB-REF-802", READER_INCONSISTENT),
            u310_retry,
            ("FROB-REF-819", PER_LOAD_INCONSISTENT),
        );
    }
    rewrite_answer_and_receipt(&u310_store, u310_path, &u310_orig);
    assert_replay(&u310_e, &u310_retry(), "Certified");
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), u310_und_admitted);

    // 3. {1, 2}, U=3/4, eps=[0, 1/2]: open-upper [0, 5/16) separates midpoint winning probes
    //    (5/16, 5/8] & margin 5/16 from uniform winning set [5/8, 5/8] & margin infimum 0.
    let (eps_m, eps_e) = new_and_synth(
        &d,
        &dir,
        "eps-open-range",
        "docking",
        &["gains=1,2", "command_bound=3/4", "reading_error=0..1/2"],
        "eps-open-range",
    );
    verify_all_certificates(&eps_e);
    let eps_res = eps_e.get("result").unwrap();
    let eps_store = dir.join("store-eps-open-range");
    let eps_path = eps_res.get("answer_path").unwrap().as_str().unwrap();
    let eps_orig = fs::read_to_string(eps_path).unwrap();
    let eps_inc = &eps_res.get("included").unwrap().as_array().unwrap()[0];
    let eps_pol = eps_inc.get("policy").unwrap();
    assert_eq!(eps_pol.get("probe"), Some(&s("5/8")));
    assert_eq!(eps_pol.get("separation_margin"), Some(&s("5/16")));
    assert_eq!(eps_pol.get("uniform_separation_margin_inf"), Some(&s("0")));
    assert_eq!(
        eps_pol
            .get("winning_probe_intervals")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .get("bracket"),
        Some(&s("(5/16, 5/8]"))
    );
    assert_eq!(
        eps_pol
            .get("uniform_winning_probe_intervals")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .get("bracket"),
        Some(&s("[5/8, 5/8]"))
    );
    let eps_inc_cert = eps_res
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c.get("kind") == Some(&s("finite-game")))
        .unwrap();
    let eps_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&eps_m, &eps_store),
            Some("eps-open-range"),
        )
    };
    assert_replay(&eps_e, &eps_retry(), "Certified");

    // 3a. Splice a genuine Fixed [0,0] midpoint cert (eps=5/32, probe=5/8) onto [0, 5/16).
    let (_, mid_532_e) = new_and_synth(
        &d,
        &dir,
        "eps-532-pt",
        "docking",
        &["gains=1,2", "command_bound=3/4", "reading_error=5/32"],
        "eps-532-pt",
    );
    let mid_532_certs = verify_all_certificates(&mid_532_e);
    let mid_532_rec = &mid_532_e
        .get("result")
        .unwrap()
        .get("certificates")
        .unwrap()
        .as_array()
        .unwrap()[0];
    let mid_532_spliced = splice_cert_record(eps_inc_cert, mid_532_rec);
    let mid_532_bundle = fs::read(&mid_532_certs[0].1).unwrap();
    let mid_532_query = fs::read(&mid_532_certs[0].2).unwrap();
    #[cfg(feature = "meter")]
    let eps_admitted = ledger_state(&ledger);
    assert_spliced_cert_refused(
        &d,
        &CertSplice {
            store: &eps_store,
            answer_path: eps_path,
            original_answer: &eps_orig,
            target_cert: eps_inc_cert,
            donor_bundle: &mid_532_bundle,
            donor_query: &mid_532_query,
            donor_record: &mid_532_spliced,
        },
        &eps_orig,
        eps_retry,
    );

    // 3b. Splice a genuine Fixed [0,0] midpoint-only probe=1/2 bundle at eps=5/32 onto [0, 5/16).
    let mid_half_written = write_docking_bundle(&DockingBundleInput {
        context: DockingContext {
            model: "docking:three-tick-rail-1d".into(),
            class: EvidenceClass::Certified,
        },
        game: DockingGame {
            gains: vec![Ratio::one(), Ratio::from_int(2)],
            command_bound: Ratio::new(3, 4).unwrap(),
            reading_error: Ratio::new(5, 32).unwrap(),
            packet_arrival_time: Ratio::one(),
        },
        policy: ThresholdPolicy {
            probe: Ratio::new(1, 2).unwrap(),
            threshold: Ratio::new(3, 4).unwrap(),
            without_packet: [Ratio::zero(), Ratio::zero()],
            reading_le: [Ratio::zero(), Ratio::new(-1, 2).unwrap()],
            reading_gt: [Ratio::new(-1, 2).unwrap(), Ratio::zero()],
        },
    })
    .unwrap();
    let mid_half_rep = audit_bytes_with_query(
        &mid_half_written.bundle_bytes,
        Some(&mid_half_written.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    assert!(mid_half_rep.verdict.is_accept());
    let mid_half_recomputed = Tree::parse(
        frob_cert::json::serialize_canonical(mid_half_rep.recomputed_values.as_ref().unwrap())
            .as_bytes(),
    )
    .unwrap();
    let mid_half_cert = set_field(
        &set_field(
            &set_field(
                &set_field(
                    eps_inc_cert,
                    "bundle_digest",
                    s(&mid_half_written.bundle_digest.to_hex()),
                ),
                "query_digest",
                s(&mid_half_written.query_digest.to_hex()),
            ),
            "merkle_root",
            s(&mid_half_written.merkle_root.to_hex()),
        ),
        "recomputed",
        mid_half_recomputed,
    );
    assert_spliced_cert_refused(
        &d,
        &CertSplice {
            store: &eps_store,
            answer_path: eps_path,
            original_answer: &eps_orig,
            target_cert: eps_inc_cert,
            donor_bundle: &mid_half_written.bundle_bytes,
            donor_query: &mid_half_written.query_bytes,
            donor_record: &mid_half_cert,
        },
        &eps_orig,
        eps_retry,
    );

    // 3c. Forge uniform_separation_margin_inf (0 -> 5/16), uniform_winning_probe_intervals
    //     ([5/8, 5/8] -> (5/16, 5/8]), or an unknown policy key -> refuse without meter charge.
    for edited in [
        replace_once(
            &eps_orig,
            eps_inc,
            &set_field(
                eps_inc,
                "policy",
                set_field(eps_pol, "uniform_separation_margin_inf", s("5/16")),
            ),
        ),
        replace_once(
            &eps_orig,
            eps_inc,
            &set_field(
                eps_inc,
                "policy",
                set_field(
                    eps_pol,
                    "uniform_winning_probe_intervals",
                    eps_pol.get("winning_probe_intervals").unwrap().clone(),
                ),
            ),
        ),
        replace_once(
            &eps_orig,
            eps_inc,
            &set_field(eps_inc, "policy", insert_field(eps_pol, "extra", s("1"))),
        ),
    ] {
        assert_show_separate_and_replay_refuse(
            &d,
            &eps_store,
            eps_path,
            &edited,
            ("FROB-REF-802", READER_INCONSISTENT),
            eps_retry,
            (
                "FROB-REF-819",
                "audited proof does not cover the recorded mission cell",
            ),
        );
    }
    rewrite_answer_and_receipt(&eps_store, eps_path, &eps_orig);
    assert_replay(&eps_e, &eps_retry(), "Certified");
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), eps_admitted);

    // 4. Genuine point mission preservation: {1, 2}, U=3/4, eps=1/4 keeps Fixed [0,0] schema
    //    (omitting domain_* and uniform_*), excludes probe=1/2, and refuses forged probe=1/2
    //    across all readers and replay.
    let (pt14_m, pt14_e) = new_and_synth(
        &d,
        &dir,
        "eps-1-4-pt",
        "docking",
        &["gains=1,2", "command_bound=3/4", "reading_error=1/4"],
        "eps-1-4-pt",
    );
    verify_all_certificates(&pt14_e);
    let pt14_res = pt14_e.get("result").unwrap();
    let pt14_store = dir.join("store-eps-1-4-pt");
    let pt14_path = pt14_res.get("answer_path").unwrap().as_str().unwrap();
    let pt14_orig = fs::read_to_string(pt14_path).unwrap();
    let pt14_inc = &pt14_res.get("included").unwrap().as_array().unwrap()[0];
    let pt14_pol = pt14_inc.get("policy").unwrap();
    assert_eq!(pt14_pol.get("probe"), Some(&s("5/8")));
    assert_eq!(pt14_pol.as_object().unwrap().len(), 9);
    assert!(pt14_pol.get("uniform_separation_margin_inf").is_none());
    assert!(pt14_pol.get("uniform_winning_probe_intervals").is_none());
    let pt14_cert_rec = pt14_res.get("certificates").unwrap().as_array().unwrap()[0]
        .get("recomputed")
        .unwrap();
    assert_eq!(pt14_cert_rec.as_object().unwrap().len(), 3);
    assert!(pt14_cert_rec.get("domain_parameter").is_none());
    let pt14_retry = || {
        call(
            &d,
            "mission.synthesize",
            synth_args(&pt14_m, &pt14_store),
            Some("eps-1-4-pt"),
        )
    };
    let (pt14_files, pt14_before) = backdate_store(&pt14_store, pt14_path);
    #[cfg(feature = "meter")]
    let pt14_admitted = ledger_state(&ledger);
    assert_replay(&pt14_e, &pt14_retry(), "Certified");
    assert_eq!(read_store_snapshot(&pt14_files), pt14_before);
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), pt14_admitted);

    let forged_14_probes = replace_once(
        &pt14_orig,
        pt14_pol.get("winning_probe_intervals").unwrap(),
        &Tree::Arr(vec![obj([
            ("bracket", s("[1/2, 5/8]")),
            ("lo", s("1/2")),
            ("hi", s("5/8")),
            ("lo_closed", Tree::Bool(true)),
            ("hi_closed", Tree::Bool(true)),
        ])]),
    );
    assert_show_separate_and_replay_refuse(
        &d,
        &pt14_store,
        pt14_path,
        &forged_14_probes,
        ("FROB-REF-802", READER_INCONSISTENT),
        pt14_retry,
        (
            "FROB-REF-819",
            "audited proof does not cover the recorded mission cell",
        ),
    );
    rewrite_answer_and_receipt(&pt14_store, pt14_path, &pt14_orig);
    assert_replay(&pt14_e, &pt14_retry(), "Certified");
    #[cfg(feature = "meter")]
    assert_eq!(ledger_state(&ledger), pt14_admitted);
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
    // Exact docking is excluded at the strict threshold even though the
    // infimum rest-terminal position error for approximate policies is zero.
    assert_eq!(exc99.len(), 1);
    assert_eq!(
        exc99[0]
            .get("refutation")
            .and_then(|x| x.get("worst_case_position_error_lb_m"))
            .and_then(Tree::as_str),
        Some("0")
    );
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
