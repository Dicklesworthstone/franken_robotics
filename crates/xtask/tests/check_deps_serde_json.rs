//! Integration tests for `N33c-38` (`GATE-WS-06`, §33.17):
//! single `serde_json` version per binary on the real repository tree, and the two
//! suite plants (`ftx-drape` behind an off-by-default optional feature and a dummy
//! crate pinning `serde_json = "=1.0.151"` on a boundary crate) run on scratch copies
//! of the real tree through real `cargo metadata` and `xtask::check_deps`.
//!
//! Adds no rule to `check-deps` and no key to `franken-stack.lock`: every failure is
//! caught by `N34-04`'s guard (`json.exact-pin-conflict`, `json.direct-outside-boundary`,
//! etc.) and `N33c-09`'s never-dependency rule (`suite.forbidden-package`).
//!
//! Scratch copies live under `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-AzureCarp/` and are
//! never deleted (AGENTS.md Rule 6). No sibling repository is ever modified.
#![deny(unsafe_code)]

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::check_deps::{
    RULE_JSON_DIRECT_OUTSIDE_BOUNDARY, RULE_JSON_EXACT_PIN_CONFLICT, RULE_SUITE_FORBIDDEN_PACKAGE,
    check_deps,
};
use xtask::metadata::{WorkspaceRoot, load_resolved_metadata, normalize_rel_path};
use xtask::report::FactValue;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/xtask sits two levels below repo root")
        .to_path_buf()
}

fn make_scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = base
        .join("frob-AzureCarp")
        .join(format!("n33c-38-{label}-{ts}-{pid}-{n}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write file");
}

fn json_library_fact(facts: &BTreeMap<String, FactValue>) -> &BTreeMap<String, FactValue> {
    let Some(FactValue::Object(jl)) = facts.get("json_library") else {
        panic!("missing `json_library` object in check_deps facts: {facts:?}");
    };
    jl
}

fn fact_binaries(jl: &BTreeMap<String, FactValue>) -> Vec<&BTreeMap<String, FactValue>> {
    let Some(FactValue::Array(arr)) = jl.get("binaries") else {
        panic!("missing `json_library.binaries` array: {jl:?}");
    };
    arr.iter()
        .map(|v| match v {
            FactValue::Object(obj) => obj,
            other => panic!("expected binary object, got {other:?}"),
        })
        .collect()
}

fn fact_str<'a>(obj: &'a BTreeMap<String, FactValue>, key: &str) -> &'a str {
    match obj.get(key) {
        Some(FactValue::Str(s)) => s.as_str(),
        other => panic!("expected string at `{key}`, got {other:?}"),
    }
}

fn fact_int(obj: &BTreeMap<String, FactValue>, key: &str) -> i64 {
    match obj.get(key) {
        Some(FactValue::Int(n)) => *n,
        other => panic!("expected int at `{key}`, got {other:?}"),
    }
}

/// Rewrite relative sibling path dependencies (`../../../<sib>/...`) in a copied crate
/// manifest so a scratch copy of the real repository resolves against the real sibling
/// repositories without modifying either the real repository or any sibling.
fn rewrite_sibling_paths_in_manifest(manifest_text: &str, siblings_root: &Path) -> String {
    let sib_prefix = normalize_rel_path(siblings_root);
    let mut out = String::with_capacity(manifest_text.len() + 256);
    for line in manifest_text.lines() {
        let rewritten = if line.contains("\"../../../") {
            line.replace("\"../../../", &format!("\"{sib_prefix}/"))
        } else {
            line.to_owned()
        };
        out.push_str(&rewritten);
        out.push('\n');
    }
    out
}

/// Copy a real crate's manifest, contract metadata, and Cargo target entry stubs into
/// `dst_crate_dir` so real `cargo metadata --offline` resolves the exact real workspace graph
/// without copying `target/` or `.git/`.
fn copy_real_crate_for_metadata(src_crate: &Path, dst_crate: &Path, siblings_root: &Path) {
    fs::create_dir_all(dst_crate).expect("create dst crate dir");

    let src_manifest = fs::read_to_string(src_crate.join("Cargo.toml"))
        .unwrap_or_else(|e| panic!("read {}: {e}", src_crate.join("Cargo.toml").display()));
    let rewritten = rewrite_sibling_paths_in_manifest(&src_manifest, siblings_root);
    write_file(&dst_crate.join("Cargo.toml"), &rewritten);

    for meta_file in ["contract.toml", "CONTRACT.md", "rust-toolchain.toml"] {
        let p = src_crate.join(meta_file);
        if p.is_file() {
            fs::copy(&p, dst_crate.join(meta_file)).expect("copy crate metadata");
        }
    }

    // Preserve declared target entry paths (`src/lib.rs`, `src/main.rs`, `src/bin/*.rs`,
    // `examples/*.rs`, `tests/*.rs`, `benches/*.rs`, `build.rs`) as lightweight files so
    // `cargo metadata` validates every target path without needing full source copies.
    if src_crate.join("build.rs").is_file() {
        write_file(&dst_crate.join("build.rs"), "fn main() {}\n");
    }
    if src_crate.join("src/lib.rs").is_file() {
        write_file(&dst_crate.join("src/lib.rs"), "#![forbid(unsafe_code)]\n");
    }
    if src_crate.join("src/main.rs").is_file() {
        write_file(
            &dst_crate.join("src/main.rs"),
            "#![forbid(unsafe_code)]\nfn main() {}\n",
        );
    }
    for sub in ["src/bin", "examples", "tests", "benches"] {
        let sdir = src_crate.join(sub);
        if !sdir.is_dir() {
            continue;
        }
        let ddir = dst_crate.join(sub);
        fs::create_dir_all(&ddir).expect("create target subdir");
        for entry in fs::read_dir(&sdir).expect("read target subdir") {
            let entry = entry.expect("dir entry");
            let p = entry.path();
            if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("rs") {
                write_file(&ddir.join(entry.file_name()), "fn main() {}\n");
            }
        }
    }
}

/// Build an isolated scratch copy of the real repository workspace suitable for real
/// `cargo metadata --offline` and `xtask::check_deps` plant tests.
fn copy_real_repo_to_scratch(label: &str) -> (PathBuf, PathBuf) {
    let real_root = repo_root();
    let siblings_root = real_root
        .parent()
        .expect("repo sits under projects dir")
        .canonicalize()
        .expect("canonicalize siblings root");
    let base = make_scratch_dir(label);
    let scratch_repo = base.join("repo");
    fs::create_dir_all(&scratch_repo).expect("create scratch repo");

    let root_manifest =
        fs::read_to_string(real_root.join("Cargo.toml")).expect("read root Cargo.toml");
    let sib_prefix = normalize_rel_path(&siblings_root);
    let rewritten_root = root_manifest.replace("\"../", &format!("\"{sib_prefix}/"));
    write_file(&scratch_repo.join("Cargo.toml"), &rewritten_root);

    for top in [
        "Cargo.lock",
        "franken-stack.lock",
        "rust-toolchain.toml",
        "LICENSE",
    ] {
        let src = real_root.join(top);
        if src.is_file() {
            fs::copy(&src, scratch_repo.join(top)).expect("copy top-level file");
        }
    }
    let src_sibs = real_root.join("registries/siblings.toml");
    if src_sibs.is_file() {
        fs::create_dir_all(scratch_repo.join("registries")).expect("create registries dir");
        fs::copy(&src_sibs, scratch_repo.join("registries/siblings.toml"))
            .expect("copy siblings.toml");
    }

    for entry in fs::read_dir(real_root.join("crates")).expect("read crates/") {
        let entry = entry.expect("crate entry");
        let src_crate = entry.path();
        if src_crate.is_dir() && src_crate.join("Cargo.toml").is_file() {
            copy_real_crate_for_metadata(
                &src_crate,
                &scratch_repo.join("crates").join(entry.file_name()),
                &siblings_root,
            );
        }
    }
    // An excluded out-of-core package that a workspace crate names as a path dependency
    // (frob-conformance -> tools/pilots/docking_exact) must exist for `cargo metadata`.
    let docking_exact = "tools/pilots/docking_exact";
    copy_real_crate_for_metadata(
        &real_root.join(docking_exact),
        &scratch_repo.join(docking_exact),
        &siblings_root,
    );
    // The root manifest names `surface/frob-mcp` as a workspace member outside `crates/*`
    // (BD-023); without it `cargo metadata` refuses the whole scratch workspace.
    let frob_mcp = "surface/frob-mcp";
    copy_real_crate_for_metadata(
        &real_root.join(frob_mcp),
        &scratch_repo.join(frob_mcp),
        &siblings_root,
    );

    (base, scratch_repo)
}

#[test]
fn one_version_per_binary_clean_tree() {
    let root = repo_root();
    let roots = [WorkspaceRoot::core(&root)];
    let out = check_deps(&root, &roots).expect("clean-tree check_deps");

    assert!(
        out.findings.is_empty(),
        "real repository must pass check-deps cleanly (including json.* and json.direct-outside-boundary), got {:?}",
        out.findings
    );
    assert!(
        !out.findings
            .iter()
            .any(|f| f.rule == RULE_JSON_DIRECT_OUTSIDE_BOUNDARY),
        "json.direct-outside-boundary must be empty on the clean tree"
    );

    let jl = json_library_fact(&out.facts);
    assert_eq!(jl.get("configured"), Some(&FactValue::Bool(true)));
    assert_eq!(jl.get("package"), Some(&FactValue::str("serde_json")));
    assert_eq!(jl.get("expected_version"), Some(&FactValue::str("1.0.154")));

    let binaries = fact_binaries(jl);
    let mut names: Vec<&str> = binaries.iter().map(|b| fact_str(b, "binary")).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "frob",
            "frob-e2e",
            "frob-fsim-worker",
            "frob-golden",
            "frob-launch",
            "frob-mcp",
            "frob-surface-diff",
            "frob-tenfold",
            "frob-tenfold-score",
            "frob-verify",
            "pilot-coupling-budget",
            "xtask",
        ],
        "expected one report entry per core workspace binary, got {binaries:?}"
    );
    for b in &binaries {
        let name = fact_str(b, "binary");
        let count = fact_int(b, "count");
        let all_count = fact_int(b, "all_features_count");
        let version = fact_str(b, "version");
        assert!(
            count <= 1 && all_count <= 1,
            "binary `{name}` resolved more than one serde_json version: count={count} all_features_count={all_count}"
        );
        if count == 1 {
            assert_eq!(
                version, "1.0.154",
                "binary `{name}` serde_json version must match stack lock 1.0.154"
            );
        }
    }

    let Some(FactValue::Array(lines)) = jl.get("report_lines") else {
        panic!("missing report_lines: {jl:?}");
    };
    assert_eq!(lines.len(), binaries.len(), "one report line per binary");

    // Verify Cargo.lock resolves serde_json 1.0.154 (the known answer at starting state).
    let lock_text = fs::read_to_string(root.join("Cargo.lock")).expect("read Cargo.lock");
    assert!(
        lock_text.contains("name = \"serde_json\"\nversion = \"1.0.154\""),
        "Cargo.lock must resolve serde_json 1.0.154"
    );
}

#[test]
fn second_exact_pin_fails_with_both_requirements() {
    let (base, scratch_repo) = copy_real_repo_to_scratch("second-exact-pin");

    // Plant a dummy crate pinning `serde_json = "=1.0.151"` beside the scratch repo.
    let dummy_dir = base.join("dummy-old-json");
    write_file(
        &dummy_dir.join("Cargo.toml"),
        "[package]\n\
         name = \"dummy-old-json\"\n\
         version = \"0.1.0\"\n\
         edition = \"2021\"\n\n\
         [dependencies]\n\
         serde_json = \"=1.0.151\"\n",
    );
    write_file(&dummy_dir.join("src/lib.rs"), "// synthetic dummy crate\n");

    // Add both the boundary crate's `=1.0.154` pin and the planted dummy crate (`=1.0.151`)
    // to boundary crate `crates/frob-verbs` (listed in `[json_library].allowed_in`).
    let verbs_manifest = scratch_repo.join("crates/frob-verbs/Cargo.toml");
    let verbs_toml = fs::read_to_string(&verbs_manifest).expect("read frob-verbs/Cargo.toml");
    let dummy_path = normalize_rel_path(&dummy_dir);
    let patched_verbs = verbs_toml.replacen(
        "[dependencies]\n",
        &format!(
            "[dependencies]\n\
             # N33c-38 second exact-pin plant on boundary crate\n\
             serde_json = \"=1.0.154\"\n\
             dummy-old-json = {{ path = \"{dummy_path}\" }}\n"
        ),
        1,
    );
    assert_ne!(
        verbs_toml, patched_verbs,
        "frob-verbs manifest must be patched under [dependencies]"
    );
    write_file(&verbs_manifest, &patched_verbs);

    // Must return a structured finding (`json.exact-pin-conflict`), never a bare resolver crash.
    let roots = [WorkspaceRoot::core(&scratch_repo)];
    let out = check_deps(&scratch_repo, &roots)
        .expect("check_deps must surface json.exact-pin-conflict cleanly, not crash");

    let conflict = out
        .findings
        .iter()
        .find(|f| f.rule == RULE_JSON_EXACT_PIN_CONFLICT)
        .unwrap_or_else(|| {
            panic!(
                "expected `{RULE_JSON_EXACT_PIN_CONFLICT}` on boundary crate with `=1.0.151` + `=1.0.154`, got {:?}",
                out.findings
            )
        });
    assert!(
        conflict.message.contains("serde_json")
            && conflict.message.contains("=1.0.151")
            && conflict.message.contains("=1.0.154"),
        "finding must name serde_json and both exact requirements: {}",
        conflict.message
    );
    assert!(
        conflict.message.contains("dummy-old-json") && conflict.message.contains("frob-verbs"),
        "finding must name both packages stating the conflicting requirements: {}",
        conflict.message
    );
}

#[test]
fn ftx_drape_plant_fails_behind_optional_feature() {
    let (base, scratch_repo) = copy_real_repo_to_scratch("ftx-drape-optional");

    // Use the real sibling `../franken_textiles/crates/ftx-drape` when present on this host;
    // on remote workers where `franken_textiles` is not part of the default sync closure,
    // stage a faithful offline mirror of its exact `=1.0.151` pin under `<scratch>/franken_textiles/`.
    let real_ftx = repo_root().join("../franken_textiles/crates/ftx-drape");
    let ftx_drape_dir = if real_ftx.join("Cargo.toml").is_file() {
        real_ftx
            .canonicalize()
            .expect("canonicalize real ftx-drape")
    } else {
        let mirror_root = base.join("franken_textiles");
        write_file(
            &mirror_root.join("Cargo.toml"),
            "[workspace]\n\
             resolver = \"3\"\n\
             members = [\"crates/ftx-drape\"]\n\n\
             [workspace.dependencies]\n\
             serde_json = { version = \"=1.0.151\", default-features = false, features = [\"std\", \"float_roundtrip\"] }\n",
        );
        let mirror_drape = mirror_root.join("crates/ftx-drape");
        write_file(
            &mirror_drape.join("Cargo.toml"),
            "[package]\n\
             name = \"ftx-drape\"\n\
             version = \"0.1.0\"\n\
             edition = \"2024\"\n\n\
             [dependencies]\n\
             serde_json = \"=1.0.151\"\n",
        );
        write_file(
            &mirror_drape.join("src/lib.rs"),
            "// offline mirror of ftx-drape exact pin\n",
        );
        mirror_drape
    };

    // Confirm baseline default-features metadata resolves cleanly before planting.
    let ws = WorkspaceRoot::core(&scratch_repo);
    if let Err(err) = load_resolved_metadata(&scratch_repo, &ws) {
        panic!("baseline scratch copy of real workspace must resolve cleanly: {err}");
    }

    // Plant `ftx-drape` on core crate `crates/frob-fsim` behind an off-by-default optional
    // feature `cloth-oracle`, and pin `serde_json = "=1.0.154"` on boundary crate `frob-verbs`
    // (mirroring the suite's 1.0.154 graph).
    let fsim_manifest = scratch_repo.join("crates/frob-fsim/Cargo.toml");
    let fsim_toml = fs::read_to_string(&fsim_manifest).expect("read frob-fsim/Cargo.toml");
    let ftx_path = normalize_rel_path(&ftx_drape_dir);
    let patched_fsim = fsim_toml
        .replacen(
            "[dependencies]\n",
            &format!("[dependencies]\nftx-drape = {{ path = \"{ftx_path}\", optional = true }}\n"),
            1,
        )
        .replacen(
            "[features]\n",
            "[features]\ncloth-oracle = [\"dep:ftx-drape\"]\n",
            1,
        );
    assert_ne!(
        fsim_toml, patched_fsim,
        "frob-fsim manifest must be patched"
    );
    write_file(&fsim_manifest, &patched_fsim);

    let verbs_manifest = scratch_repo.join("crates/frob-verbs/Cargo.toml");
    let verbs_toml = fs::read_to_string(&verbs_manifest).expect("read frob-verbs/Cargo.toml");
    let patched_verbs = verbs_toml.replacen(
        "[dependencies]\n",
        "[dependencies]\nserde_json = \"=1.0.154\"\n",
        1,
    );
    assert_ne!(
        verbs_toml, patched_verbs,
        "frob-verbs manifest must be patched under [dependencies]"
    );
    write_file(&verbs_manifest, &patched_verbs);

    // `check_deps` resolves with all optional features enabled and must fail cleanly with
    // either `json.exact-pin-conflict` or `suite.forbidden-package` (never a bare crash).
    let roots = [WorkspaceRoot::core(&scratch_repo)];
    let out = check_deps(&scratch_repo, &roots)
        .expect("check_deps must catch optional ftx-drape plant cleanly, not crash");
    assert!(
        !out.findings.is_empty(),
        "planting ftx-drape behind off-by-default cloth-oracle feature must fail check-deps"
    );
    let caught = out.findings.iter().any(|f| {
        f.rule == RULE_JSON_EXACT_PIN_CONFLICT
            || (f.rule == RULE_SUITE_FORBIDDEN_PACKAGE
                && (f.message.contains("ftx-drape") || f.message.contains("franken_textiles")))
    });
    assert!(
        caught,
        "expected `{RULE_JSON_EXACT_PIN_CONFLICT}` or `{RULE_SUITE_FORBIDDEN_PACKAGE}` for ftx-drape plant, got {:?}",
        out.findings
    );
}

#[test]
fn auditor_has_no_serde_json() {
    let root = repo_root();
    let roots = [WorkspaceRoot::core(&root)];
    let out = check_deps(&root, &roots).expect("clean-tree check_deps");

    assert!(
        out.findings.is_empty(),
        "clean tree must have zero check-deps findings, got {:?}",
        out.findings
    );

    let jl = json_library_fact(&out.facts);
    let binaries = fact_binaries(jl);
    let verify = binaries
        .iter()
        .find(|b| fact_str(b, "binary") == "frob-verify")
        .expect("frob-verify must appear in json_library.binaries");

    assert_eq!(fact_str(verify, "package"), "frob-cert");
    assert_eq!(
        fact_int(verify, "count"),
        0,
        "frob-verify must link zero serde_json under default features"
    );
    assert_eq!(
        fact_int(verify, "all_features_count"),
        0,
        "frob-verify must link zero serde_json under all-features"
    );
    assert_eq!(fact_str(verify, "version"), "none");
    let Some(FactValue::Array(feats)) = verify.get("features") else {
        panic!("missing features array on frob-verify: {verify:?}");
    };
    assert!(
        feats.is_empty(),
        "frob-verify must enable zero serde_json features, got {feats:?}"
    );
}
