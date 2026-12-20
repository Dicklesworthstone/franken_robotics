#![deny(unsafe_code)]

//! Ground known-answer registry unit tests (`N30-KA`, Appendix M.29, §30.2–§30.24;
//! `KA-721..=KA-736` + late block `KA-944..=KA-945`).
//!
//! Operates strictly on real workspace registries, derivation files, `planning/fable/beads/INDEX.tsv`,
//! and isolated scratch copies (zero mocks, zero `unsafe`, D0 deterministic, never mutates tracked
//! files, never deletes files).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, RegistryKind, validate_ledger, validate_provisional_tags,
};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, join_tree, seed_tree,
};
use frob_conformance::gates_v0::GATES_PATH;
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, load_and_validate, load_derivation_file,
};
use frob_conformance::pilots::PILOTS_PATH;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, Controls, KnownAnswers, RELATIONS_PATH, Tolerance,
};

const BEAD_INDEX_PATH: &str = "planning/fable/beads/INDEX.tsv";

/// Expected plan-time Ground KA rows: `(id, section, owner_gate, due)`.
const PLAN_GROUND_SPEC: [(&str, &str, &str, &str); 16] = [
    ("KA-721", "§30.7, §30.21", "GATE-GROUND-02", "M5"),
    ("KA-722", "§30.8, §30.21", "GATE-GROUND-03", "M5"),
    ("KA-723", "§30.8, §30.21", "GATE-GROUND-03", "M5"),
    ("KA-724", "§30.9, §30.21", "GATE-GROUND-04", "M5"),
    ("KA-725", "§30.7, §30.21", "GATE-GROUND-02", "M5"),
    ("KA-726", "§30.11, §30.21", "GATE-GROUND-04", "M5"),
    ("KA-727", "§30.9, §30.21", "GATE-GROUND-04", "M5"),
    ("KA-728", "§30.12, §30.21", "GATE-GROUND-06", "M5"),
    ("KA-729", "§30.12, §30.21", "GATE-GROUND-06", "M5"),
    ("KA-730", "§30.13, §30.21", "GATE-GROUND-07", "M5"),
    ("KA-731", "§30.13, §30.21", "GATE-GROUND-07", "M5"),
    ("KA-732", "§30.11, §30.21", "GATE-GROUND-05", "M5"),
    ("KA-733", "§30.14, §30.21", "GATE-GROUND-08", "M5"),
    ("KA-734", "§30.11, §30.21", "GATE-GROUND-05", "M5"),
    ("KA-735", "§30.2", "GATE-GROUND-01", "M1"),
    ("KA-736", "§30.12", "GATE-GROUND-06", "M5"),
];

const LATE_GROUND_SLUGS: [&str; 2] = ["ground-alias9", "ground-scope-changes"];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    for var in ["FROB_N30_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n30-ka")
        .join(format!("{tag}-{}-{seq}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn stage_registry_tree(src: &Path, dst: &Path) {
    for rel in [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        "registries/risks.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        RELATIONS_PATH,
        PILOTS_PATH,
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        "crates/frob-conformance/registry/coverage_plan_time.toml",
        "crates/frob-conformance/registry/control_history.ndjson",
        "crates/frob-conformance/registry/control_reviews.toml",
    ] {
        let s = src.join(rel);
        if s.is_file() {
            let d = dst.join(rel);
            if let Some(p) = d.parent() {
                fs::create_dir_all(p).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy registry file");
        }
    }
    // Copy docs/derivations so scratch tests can mutate/omit derivation files without touching live docs.
    let src_deriv = src.join("docs/derivations");
    let dst_deriv = dst.join("docs/derivations");
    if src_deriv.is_dir() {
        fs::create_dir_all(&dst_deriv).expect("mkdir derivations");
        for entry in fs::read_dir(&src_deriv).expect("read derivations") {
            let p = entry.expect("entry").path();
            if p.is_file() {
                fs::copy(&p, dst_deriv.join(p.file_name().expect("filename"))).expect("copy deriv");
            }
        }
    }
    #[cfg(unix)]
    for dir_rel in ["receipts", "fixtures", "planning"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
}

fn late_ground_ids(root: &Path) -> Vec<String> {
    let ledger = AllocationLedger::load(root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N30-KA")
        .expect("N30-KA block in allocations.toml");
    let first = blk.first.expect("N30-KA first issued");
    let last = blk.last.expect("N30-KA last issued");
    assert_eq!(blk.count, 2);
    assert_eq!(last - first + 1, 2);
    (first..=last).map(|n| format!("KA-{n:03}")).collect()
}

fn load_bead_keys(root: &Path) -> BTreeSet<String> {
    let raw = fs::read_to_string(root.join(BEAD_INDEX_PATH)).expect("read INDEX.tsv");
    let mut keys = BTreeSet::new();
    for (idx, line) in raw.lines().enumerate() {
        if idx == 0 || line.trim().is_empty() {
            continue;
        }
        if let Some(key) = line.split('\t').next() {
            keys.insert(key.trim().to_owned());
        }
    }
    keys
}

/// Exact Beta(a, b) CDF at `x` for positive integers `a, b` via log-space binomial tail
/// `I_x(a, b) = sum_{j=a}^{n} C(n, j) x^j (1 - x)^(n - j)` where `n = a + b - 1`.
fn beta_cdf_int(a: usize, b: usize, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let n = a + b - 1;
    let mut log_fact = vec![0.0_f64; n + 1];
    for k in 1..=n {
        log_fact[k] = log_fact[k - 1] + (k as f64).ln();
    }
    let ln_x = x.ln();
    let ln_1mx = (1.0 - x).ln();
    let mut sum = 0.0_f64;
    for j in a..=n {
        let log_term = log_fact[n] - log_fact[j] - log_fact[n - j]
            + (j as f64) * ln_x
            + ((n - j) as f64) * ln_1mx;
        sum += log_term.exp();
    }
    sum
}

fn beta_quantile_int(a: usize, b: usize, prob: f64) -> f64 {
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if beta_cdf_int(a, b, mid) < prob {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn check_ground_completeness(
    root: &Path,
    ka: &KnownAnswers,
    ground_ids: &[String],
    bead_keys: &BTreeSet<String>,
    current_milestone: u32,
    bound_rows: &BTreeSet<String>,
) -> Result<usize, String> {
    let mut unbound_not_due = 0usize;
    for id in ground_ids {
        let row = ka
            .get(id)
            .ok_or_else(|| format!("missing Ground row `{id}`"))?;
        let parsed = load_derivation_file(root, &row.derivation)
            .map_err(|e| format!("derivation `{}` for `{id}`: {e}", row.derivation))?
            .ok_or_else(|| format!("missing derivation file `{}` for `{id}`", row.derivation))?;
        let entry = parsed
            .front_matter
            .row_entries
            .iter()
            .find(|e| e.id == *id)
            .ok_or_else(|| format!("derivation `{}` missing [[row]] id `{id}`", row.derivation))?;
        if entry.tests.is_empty() {
            return Err(format!("`{id}` derivation has empty `tests` list"));
        }
        if let Some(ref carrier) = entry.carrier {
            for tok in carrier.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if !bead_keys.contains(tok) {
                    return Err(format!("`{id}` names unknown bead key `{tok}` in carrier"));
                }
            }
        }
        if let Some(ref pend) = entry.pending
            && !bead_keys.contains(pend.trim())
        {
            return Err(format!("`{id}` names unknown pending bead `{pend}`"));
        }
        let due_m: u32 = row
            .due
            .strip_prefix('M')
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("`{id}` invalid due milestone `{}`", row.due))?;
        if !bound_rows.contains(id) {
            if due_m <= current_milestone {
                return Err(format!(
                    "`{id}` is due at {} (<= M{current_milestone}) but unbound",
                    row.due
                ));
            }
            unbound_not_due += 1;
        }
    }
    Ok(unbound_not_due)
}

#[test]
fn ground_ka_rows_are_sixteen() {
    let root = workspace_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) = load_and_validate(&root, &opts).expect("load_and_validate live KA registry");

    let mut seen = BTreeSet::new();
    for (id, exp_section, exp_owner, exp_due) in PLAN_GROUND_SPEC {
        assert!(seen.insert(id), "duplicate id {id}");
        let row = ka.get(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(row.section, exp_section, "{id}: section mismatch");
        assert_eq!(row.owner, exp_owner, "{id}: owner mismatch");
        assert_eq!(row.due, exp_due, "{id}: due mismatch");
        assert_ne!(
            row.tolerance,
            Tolerance::ToSet,
            "{id}: tolerance must not be to-set"
        );
        assert!(
            !row.control.text.trim().is_empty(),
            "{id}: missing control text"
        );
    }
    assert_eq!(seen.len(), 16);

    // Late rows KA-944 (ground-alias9) and KA-945 (ground-scope-changes, Round-4 Note #1).
    let late = late_ground_ids(&root);
    assert_eq!(late.len(), 2);
    for (id, slug) in late.iter().zip(LATE_GROUND_SLUGS) {
        let row = ka.get(id).unwrap_or_else(|| panic!("missing late {id}"));
        assert_eq!(row.slug, slug, "{id}: slug mismatch");
        assert_ne!(row.tolerance, Tolerance::ToSet, "{id}: tolerance to-set");
    }

    // KA-735 has derivation, exact tolerance, stated control, and DESIGN label; on the live
    // unseeded tree (N38b-28) it carries only ObligationControl until seed_tree populates control.nc
    // (where ground_ka_negative_controls_seeded asserts it becomes strictly Eligible).
    let ka735 = ka.get("KA-735").expect("KA-735 row");
    let elig735 = report
        .rows
        .iter()
        .find(|r| r.id == "KA-735")
        .expect("KA-735 eligibility entry");
    assert!(
        !elig735.has_state(&Eligibility::ObligationDerivation)
            && !elig735.has_state(&Eligibility::ObligationTolerance)
            && !elig735.has_state(&Eligibility::ObligationRerun)
            && !elig735.is_unreconciled(),
        "KA-735 unexpected non-control obligation (states={:?})",
        elig735.states
    );
    let expected_735 = if ka735.control.nc.is_empty() {
        Eligibility::ObligationControl
    } else {
        Eligibility::Eligible
    };
    assert_eq!(elig735.eligibility, expected_735);
}

#[test]
fn ground_ka_registry_complete() {
    let root = workspace_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let bead_keys = load_bead_keys(&root);
    let mut ground_ids: Vec<String> = PLAN_GROUND_SPEC.iter().map(|r| r.0.to_owned()).collect();
    ground_ids.extend(late_ground_ids(&root));

    let bound_m1 = BTreeSet::from(["KA-735".to_owned()]);
    let not_yet_bound =
        check_ground_completeness(&root, &ka, &ground_ids, &bead_keys, 1, &bound_m1)
            .expect("live Ground completeness check at M1");
    assert_eq!(
        not_yet_bound, 17,
        "17 M5 Ground rows are not yet bound at M1 while KA-735 is bound"
    );

    // Planted scratch control 1: deleted derivation file fails completeness check.
    let tmp_del = scratch_dir("del-deriv");
    stage_registry_tree(&root, &tmp_del);
    let ka735 = ka.get("KA-735").expect("KA-735");
    // Overwrite derivation path on scratch KA-735 to a missing path (avoids deleting files, Rule 6).
    let ka_path = tmp_del.join(KNOWN_ANSWERS_PATH);
    let raw = fs::read_to_string(&ka_path).expect("read scratch known_answers.toml");
    let edited = raw.replacen(
        &format!("derivation = \"{}\"", ka735.derivation),
        "derivation = \"docs/derivations/ground-missing-planted.md\"",
        1,
    );
    fs::write(&ka_path, edited).expect("write missing-derivation scratch");
    let (ka_del, _) = KnownAnswers::load(&tmp_del).expect("load missing-deriv scratch");
    let err_del =
        check_ground_completeness(&tmp_del, &ka_del, &ground_ids, &bead_keys, 1, &bound_m1)
            .expect_err("missing derivation file must fail");
    assert!(err_del.contains("KA-735") || err_del.contains("missing"));

    // Planted scratch control 2: misspelt bead key in derivation front matter fails.
    let tmp_bead = scratch_dir("bad-bead");
    stage_registry_tree(&root, &tmp_bead);
    let dpath = tmp_bead.join(&ka735.derivation);
    let dtxt = fs::read_to_string(&dpath).expect("read KA-735 derivation");
    fs::write(&dpath, dtxt.replace("BD-139", "BD-99999")).expect("write bad-bead derivation");
    let err_bead = check_ground_completeness(&tmp_bead, &ka, &ground_ids, &bead_keys, 1, &bound_m1)
        .expect_err("misspelt bead key must fail");
    assert!(err_bead.contains("BD-99999"));

    // Planted scratch control 3: row due M1 (KA-735) unbound fails.
    let empty_bound = BTreeSet::new();
    let err_unbound =
        check_ground_completeness(&root, &ka, &ground_ids, &bead_keys, 1, &empty_bound)
            .expect_err("due-M1 unbound KA-735 must fail");
    assert!(err_unbound.contains("KA-735") && err_unbound.contains("unbound"));
}

#[test]
fn ground_ka_no_chapter_file() {
    let root = workspace_root();
    assert!(
        !root
            .join("crates/frob-conformance/registry/known_answers/ground.toml")
            .exists(),
        "no second chapter file registry/known_answers/ground.toml may exist"
    );

    // Scratch copy with a second file under registry/known_answers/ground.toml fails `ka-second-file`.
    let tmp = scratch_dir("second-file");
    stage_registry_tree(&root, &tmp);
    let bad_file = tmp.join("crates/frob-conformance/registry/known_answers/ground.toml");
    fs::create_dir_all(bad_file.parent().expect("parent")).expect("mkdir known_answers");
    fs::write(&bad_file, "schema = \"frob.gauntlet.known-answers/1\"\n")
        .expect("write second file");
    let err = load_and_validate(&tmp, &ValidationOptions::for_root(&tmp))
        .expect_err("second chapter file must fail validation");
    assert!(
        err.to_string().contains("ka-second-file"),
        "expected ka-second-file, got: {err}"
    );

    // Unknown keys `pending` and `test` on a `[[ka]]` record are rejected by KnownAnswers::parse_str.
    for forbidden_key in ["pending = \"N30a-14\"", "test = \"ground_test\""] {
        let bad_toml = format!(
            "schema = \"frob.gauntlet.known-answers/1\"\n\n\
            [[ka]]\n\
            id = \"KA-721\"\n\
            section = \"§30.7\"\n\
            owner = \"GATE-GROUND-02\"\n\
            fixture = \"ground-clock-recovery\"\n\
            same_as = \"\"\n\
            case = \"clock\"\n\
            truth = {{ kind = \"text\", value = \"ok\" }}\n\
            tolerance = {{ kind = \"exact\" }}\n\
            tier = \"G1\"\n\
            sites = [\"host\"]\n\
            control = {{ text = \"ctrl\", nc = [] }}\n\
            derivation = \"docs/derivations/ground-clock-recovery.md\"\n\
            label = \"DESIGN\"\n\
            due = \"M5\"\n\
            printed = \"\"\n\
            slug = \"\"\n\
            {forbidden_key}\n"
        );
        let err = KnownAnswers::parse_str(&bad_toml, KNOWN_ANSWERS_PATH)
            .expect_err("unknown KA key must be rejected");
        assert!(
            err.to_string().contains("unknown"),
            "expected unknown key error for `{forbidden_key}`, got: {err}"
        );
    }
}

#[test]
fn ground_ka_late_row_by_tag_or_block() {
    let root = workspace_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    validate_ledger(&ledger, ALLOCATIONS_PATH).expect("allocations.toml valid");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N30-KA")
        .expect("N30-KA block");
    assert_eq!(blk.count, 2);
    assert!(blk.tags.iter().any(|t| t == "ground-alias9"));
    assert!(blk.tags.iter().any(|t| t == "ground-scope-changes"));

    validate_provisional_tags(&root, &ledger, "M1", &[])
        .unwrap_or_else(|e| panic!("live provisional tag check failed: {e:?}"));

    // Scratch copy at M5 with provisional tag `ground-alias9` left in a test file fails.
    let tmp = scratch_dir("provisional-tag-m5");
    stage_registry_tree(&root, &tmp);
    let fake_test = tmp.join("crates/frob-conformance/tests/planted_ground_alias.rs");
    fs::create_dir_all(fake_test.parent().expect("tests parent")).expect("mkdir tests");
    fs::write(
        &fake_test,
        "#[test]\nfn test_ground_alias9() { let _ = \"ground-alias9\"; }\n",
    )
    .expect("write planted tag test");
    let res = validate_provisional_tags(&tmp, &ledger, "M5", &[]);
    assert!(
        res.is_err(),
        "provisional tag `ground-alias9` in test file at M5 must fail provisional-tag-past-due"
    );
}

#[test]
fn ground_ka_negative_controls_seeded() {
    let root = workspace_root();
    let tmp = scratch_dir("seed-ground-ka");
    stage_registry_tree(&root, &tmp);

    let pass1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    let bytes1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 1");
    let pass2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    let bytes2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls 2");
    assert!(pass2.is_noop(), "second seed_tree pass must be a no-op");
    assert_eq!(bytes1, bytes2);
    assert_eq!(pass1.controls.len(), pass2.controls.len());

    let (ka, _) = KnownAnswers::load(&tmp).expect("load seeded known_answers.toml");
    let (controls, _) = Controls::load(&tmp).expect("load seeded controls.toml");
    let ctrl_by_id: BTreeMap<&str, _> = controls.all().iter().map(|c| (c.id.as_str(), c)).collect();

    for (id, _, _, _) in PLAN_GROUND_SPEC {
        let row = ka.get(id).expect("Ground KA row");
        assert!(
            !row.control.nc.is_empty(),
            "{id}: expected at least one seeded NC id"
        );
        for nc in &row.control.nc {
            assert!(
                ctrl_by_id.contains_key(nc.as_str()),
                "{id}: dangling NC `{nc}`"
            );
        }
        if matches!(id, "KA-729" | "KA-734") {
            let c = ctrl_by_id
                .get(row.control.nc[0].as_str())
                .expect("KA-729/734 control");
            assert_eq!(
                c.kind,
                ControlKind::Mutation,
                "{id} DESIGN control must seed as mutation"
            );
        }
    }

    // Late row KA-944 (ground-alias9) reuses CX-556's control (`N30b-29:cx-556`) AND allocates
    // one new control for `N30b-29:ground-alias9-speed-only`, with no duplicate prior-split record.
    let late = late_ground_ids(&tmp);
    let alias9 = ka.get(&late[0]).expect("KA-944 ground-alias9");
    assert_eq!(
        alias9.control.nc.len(),
        2,
        "KA-944 must link CX-556's control + 1 new speed-only control, got {:?}",
        alias9.control.nc
    );
    let cx556_ctrls: Vec<_> = controls
        .all()
        .iter()
        .filter(|c| c.seed == "CX-556")
        .collect();
    assert_eq!(cx556_ctrls.len(), 1, "CX-556 must have exactly 1 control");
    assert!(
        alias9.control.nc.contains(&cx556_ctrls[0].id),
        "KA-944 must reuse CX-556 control `{}` without allocating a duplicate",
        cx556_ctrls[0].id
    );
    let prior_split_count = controls
        .all()
        .iter()
        .filter(|c| {
            c.feature.as_deref() == Some("cx-556")
                || c.target.contains("alias-9 fit")
                || c.target.contains("N30b-29:cx-556")
        })
        .count();
    assert_eq!(
        prior_split_count, 1,
        "no second record of the prior-split fit may be allocated"
    );
    assert_eq!(
        pass1.seed_map.get("CX-556", "N30b-29:cx-556"),
        Some(cx556_ctrls[0].id.as_str()),
        "CX-556 seed_map must point to prior-split control"
    );
    assert_eq!(
        pass1.seed_map.get(&late[0], "N30b-29:cx-556"),
        Some(cx556_ctrls[0].id.as_str()),
        "KA-944 seed_map must reuse the exact same CX-556 prior-split control"
    );

    let mut seeded_opts = ValidationOptions::for_root(&tmp);
    seeded_opts.check_second_files = false;
    let (_, seeded_rep) =
        load_and_validate(&tmp, &seeded_opts).expect("validate seeded known_answers");
    let seeded_735 = seeded_rep
        .rows
        .iter()
        .find(|r| r.id == "KA-735")
        .expect("seeded KA-735 eligibility");
    assert_eq!(
        seeded_735.eligibility,
        Eligibility::Eligible,
        "KA-735 must be strictly Eligible after seeding (states={:?})",
        seeded_735.states
    );

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join findings: {:?}", join.findings);
}

#[test]
fn ground_ka_arithmetic() {
    // KA-728: Beta(19, 2) mean 19/21, std sqrt(38/(441*22)), P(C < 0.80) = 0.8^19 * 4.8.
    let mean_19_21 = 19.0_f64 / 21.0;
    let std_19_2 = (38.0_f64 / (441.0 * 22.0)).sqrt();
    let p_lt_80 = 0.8_f64.powi(19) * 4.8;
    assert!(((mean_19_21 * 1000.0).round() / 1000.0 - 0.905).abs() < 1e-12);
    assert!(((std_19_2 * 10_000.0).round() / 10_000.0 - 0.0626).abs() < 1e-12);
    assert!((p_lt_80 - 0.0692).abs() < 1e-4);
    assert!((beta_cdf_int(19, 2, 0.80) - p_lt_80).abs() < 1e-12);

    // KA-731: miss-monitor arithmetic & controls.
    let ratio = 0.5_f64 / 0.22;
    let cover = (1.0 - 0.5_f64) / (1.0 - 0.22);
    assert!(((ratio.powi(4) * 100.0).round() / 100.0 - 26.68).abs() < 1e-12);
    assert!(((ratio.powi(3) * 100.0).round() / 100.0 - 11.74).abs() < 1e-12);
    assert!(((cover * 1000.0).round() / 1000.0 - 0.641).abs() < 1e-12);
    assert_eq!(5_u64.pow(2), 25);
    assert!(((ratio.recip().powi(4) * 1000.0).round() / 1000.0 - 0.037).abs() < 1e-3);
    assert!(((ratio.recip().powi(3) * 1000.0).round() / 1000.0 - 0.085).abs() < 1e-3);

    // KA-732: reachability 1 - 0.05^(1/n).
    let ub = |n: f64| 1.0 - 0.05_f64.powf(1.0 / n);
    assert!(((ub(20.0) * 10_000.0).round() / 10_000.0 - 0.1391).abs() < 1e-12);
    assert!(((ub(59.0) * 10_000.0).round() / 10_000.0 - 0.0495).abs() < 1e-12);
    assert!(((ub(58.0) * 10_000.0).round() / 10_000.0 - 0.0503).abs() < 1e-12);
    assert!(ub(58.0) > 0.05 && ub(59.0) < 0.05);

    // KA-721, KA-723, KA-736.
    let sigma_s = std::f64::consts::SQRT_2 * 50.0e-6 / 10.0;
    assert!(((sigma_s * 1.0e8).round() / 100.0 - 7.07).abs() < 1e-12);
    let drawbar_1a = 0.2_f64 / 0.06;
    assert!(((drawbar_1a * 1000.0).round() / 1000.0 - 3.333).abs() < 1e-12);
    #[expect(
        clippy::unnecessary_min_or_max,
        reason = "pins the printed arithmetic min(10, 4) = 4 and min(10, 8) = 8"
    )]
    let printed_mins = (10_u64.min(4), 10_u64.min(8));
    assert_eq!(printed_mins, (4, 8));
    assert!((36.0_f64 / 40.0 - 0.9).abs() < 1e-12);
}

#[test]
fn ground_ka_supporting_values() {
    // Clock drift and event-offset bias.
    assert!((100.0e-6_f64 * 8.0 - 8.0e-4).abs() < 1e-15);
    assert!((4.212_f64 - 4.180 - 0.032).abs() < 1e-12);

    // Conformal minimum counts n >= (1 - alpha)/alpha and n = 20 max level 20/21.
    assert_eq!(((1.0 - 0.10_f64) / 0.10).round() as u64, 9);
    assert_eq!(((1.0 - 0.05_f64) / 0.05).round() as u64, 19);
    assert_eq!(((1.0 - 0.01_f64) / 0.01).round() as u64, 99);
    assert!(((20.0_f64 / 21.0 * 1000.0).round() / 1000.0 - 0.952).abs() < 1e-12);

    // Beta(181, 20) mean 0.9005, std 0.0211, CDF(0.80) ~ 4.5e-5 < 0.001.
    let mean_181 = 181.0_f64 / 201.0;
    let std_181 = (181.0_f64 * 20.0 / (201.0 * 201.0 * 202.0)).sqrt();
    let cdf_80 = beta_cdf_int(181, 20, 0.80);
    assert!(((mean_181 * 10_000.0).round() / 10_000.0 - 0.9005).abs() < 1e-12);
    assert!(((std_181 * 10_000.0).round() / 10_000.0 - 0.0211).abs() < 1e-12);
    assert!(cdf_80 < 0.001 && (cdf_80 - 4.5e-5).abs() < 1.0e-5);

    // Rank-monitor slack 1/sqrt(n).
    assert!((((1.0 / 20.0_f64.sqrt()) * 1000.0).round() / 1000.0 - 0.224).abs() < 1e-12);
    assert!((((1.0 / 200.0_f64.sqrt()) * 1000.0).round() / 1000.0 - 0.071).abs() < 1e-12);

    // 95th percentiles of Beta(2, 19) = 0.216 and Beta(20, 181) = 0.136.
    let q_2_19 = beta_quantile_int(2, 19, 0.95);
    let q_20_181 = beta_quantile_int(20, 181, 0.95);
    assert!(((q_2_19 * 1000.0).round() / 1000.0 - 0.216).abs() < 1e-12);
    assert!(((q_20_181 * 1000.0).round() / 1000.0 - 0.136).abs() < 1e-12);

    // Interval score S = (u - l) + (2/alpha)*(l - y)_+ + (2/alpha)*(y - u)_+ at [4.05, 4.42], alpha = 0.10.
    let iscore = |l: f64, u: f64, y: f64, alpha: f64| -> f64 {
        (u - l) + (2.0 / alpha) * (l - y).max(0.0) + (2.0 / alpha) * (y - u).max(0.0)
    };
    assert!((iscore(4.05, 4.42, 4.20, 0.10) - 0.37).abs() < 1e-12);
    assert!((iscore(4.05, 4.42, 4.50, 0.10) - 1.97).abs() < 1e-12);

    // Paired simulation ceiling 1/(1-0.20) = 1.25 to 1/(1-0.25) = 1.333.
    assert!((1.0 / (1.0 - 0.20_f64) - 1.25).abs() < 1e-12);
    assert!(((1.0 / (1.0 - 0.25_f64) * 1000.0).round() / 1000.0 - 1.333).abs() < 1e-12);

    // Late row KA-944 (ground-alias9): v*delta + b at +2, -2, +1 m/s.
    let shift_a = |v: f64| v * 0.020; // delta = 20 ms, b = 0
    let shift_b = |_v: f64| 0.040; // delta = 0, b = 40 mm
    assert!((shift_a(2.0) - shift_b(2.0)).abs() < 1e-15);
    assert!((shift_a(2.0) - 0.04).abs() < 1e-15);
    assert!(((shift_b(-2.0) - shift_a(-2.0)) - 0.08).abs() < 1e-15);
    assert!(((shift_b(1.0) - shift_a(1.0)) - 0.02).abs() < 1e-15);
}
