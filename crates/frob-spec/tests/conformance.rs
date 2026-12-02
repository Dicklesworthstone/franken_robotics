#![forbid(unsafe_code)]

//! Conformance suite for `frob-spec` (`N24a-01`, §24.1, §24.2, ADR-ARENA-01..06,
//! INV-ARENA-01, INV-ARENA-02, L-1, L-6, L-7).

use std::cmp::Reverse;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::id::hash_blob;
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_spec::verdict::{TaskId, Verdict, VerdictInput, VerdictKind};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn make_scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-AzureCarp")
        .join(format!("spec-cf-{label}-{ts}-{}-{n}", std::process::id()));
    fs::create_dir_all(&dir).expect("create compile-fail scratch dir");
    dir
}

fn collect_artifact_dep_dirs(exe_dir: &Path) -> (PathBuf, Vec<PathBuf>) {
    let mut profile_dir = exe_dir.to_path_buf();
    for anc in exe_dir.ancestors() {
        let name = anc.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name == "deps" || name == "build" {
            if let Some(parent) = anc.parent() {
                profile_dir = parent.to_path_buf();
            }
            break;
        }
    }

    let mut dep_dirs: Vec<PathBuf> = Vec::new();
    let mut push_if_has_artifacts = |dir: PathBuf| {
        if let Ok(rd) = fs::read_dir(&dir) {
            let has_lib = rd.flatten().any(|e| {
                let p = e.path();
                matches!(
                    p.extension().and_then(|s| s.to_str()),
                    Some("rlib" | "rmeta" | "so" | "dylib")
                )
            });
            if has_lib {
                dep_dirs.push(dir);
            }
        }
    };

    push_if_has_artifacts(exe_dir.to_path_buf());
    push_if_has_artifacts(profile_dir.clone());
    push_if_has_artifacts(profile_dir.join("deps"));

    let build_root = profile_dir.join("build");
    if build_root.is_dir()
        && let Ok(entries) = fs::read_dir(&build_root)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let direct_out = path.join("out");
            if direct_out.is_dir() {
                push_if_has_artifacts(direct_out);
            }
            if let Ok(units) = fs::read_dir(&path) {
                for unit in units.flatten() {
                    let unit_path = unit.path();
                    if !unit_path.is_dir() {
                        continue;
                    }
                    let out_dir = unit_path.join("out");
                    if out_dir.is_dir() {
                        push_if_has_artifacts(out_dir);
                    }
                    push_if_has_artifacts(unit_path);
                }
            }
        }
    }

    dep_dirs.sort();
    dep_dirs.dedup();
    (profile_dir, dep_dirs)
}

fn collect_crate_candidates(dep_dirs: &[PathBuf], crate_ident: &str) -> Vec<PathBuf> {
    let prefix = format!("lib{crate_ident}-");
    let exact_rmeta = format!("lib{crate_ident}.rmeta");
    let exact_rlib = format!("lib{crate_ident}.rlib");
    let mut rmeta: Vec<PathBuf> = Vec::new();
    let mut rlib: Vec<PathBuf> = Vec::new();

    for dir in dep_dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if (fname.starts_with(&prefix) || fname == exact_rmeta) && fname.ends_with(".rmeta")
                {
                    rmeta.push(p);
                } else if (fname.starts_with(&prefix) || fname == exact_rlib)
                    && fname.ends_with(".rlib")
                {
                    rlib.push(p);
                }
            }
        }
    }

    let sort_newest = |list: &mut Vec<PathBuf>| {
        list.sort_by(|a, b| {
            let ma = fs::metadata(a).and_then(|m| m.modified()).ok();
            let mb = fs::metadata(b).and_then(|m| m.modified()).ok();
            Reverse(ma.unwrap_or(SystemTime::UNIX_EPOCH))
                .cmp(&Reverse(mb.unwrap_or(SystemTime::UNIX_EPOCH)))
                .then_with(|| a.cmp(b))
        });
        list.dedup();
    };
    sort_newest(&mut rmeta);
    sort_newest(&mut rlib);
    rmeta.extend(rlib);
    rmeta
}

#[test]
fn verdict_pure_function_of_task_and_trace() {
    let task = TaskId::from_digest(hash_blob(b"synthetic-task-v1"));
    let parsed = TaskId::parse(&task.to_string()).expect("parse canonical TaskId");
    assert_eq!(parsed, task);
    assert!(TaskId::parse("m:0000").is_err());

    let trace = hash_blob(b"synthetic-trace-v1");
    let input = VerdictInput::new(task, trace);

    let pass = Verdict::from_trace(VerdictKind::Pass, input);
    assert_eq!(pass.kind(), VerdictKind::Pass);
    assert!(pass.kind().is_pass());
    assert_eq!(pass.kind().as_str(), "pass");
    assert_eq!(pass.task(), task);
    assert_eq!(pass.trace_digest(), trace);

    let fail = Verdict::from_trace(VerdictKind::Fail, input);
    assert!(!fail.kind().is_pass());
    assert_eq!(fail.kind().as_str(), "fail");

    let infeas = Verdict::from_trace(VerdictKind::Infeasible, input);
    assert!(!infeas.kind().is_pass());
    assert_eq!(infeas.kind().as_str(), "infeasible");
}

#[test]
fn verdict_module_has_no_reward_type() {
    // 1. Source check: verdict.rs exports no Reward struct/enum/type/trait.
    let verdict_src =
        fs::read_to_string(crate_dir().join("src/verdict.rs")).expect("read src/verdict.rs");
    for forbidden in [
        "pub struct Reward",
        "pub enum Reward",
        "pub type Reward",
        "pub trait Reward",
    ] {
        assert!(
            !verdict_src.contains(forbidden),
            "frob_spec::verdict must never define or export `{forbidden}` (INV-ARENA-01)"
        );
    }

    // 2. Real-rustc compile-fail check (with positive control).
    let exe = env::current_exe().expect("current_exe");
    let exe_dir = exe.parent().expect("exe parent");
    let (profile_dir, dep_dirs) = collect_artifact_dep_dirs(exe_dir);
    let spec_cands = collect_crate_candidates(&dep_dirs, "frob_spec");
    let core_cands = collect_crate_candidates(&dep_dirs, "frob_core");
    let out_dir = make_scratch_dir("verdict-no-reward");
    let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());

    let pos_src = out_dir.join("positive_verdict.rs");
    fs::write(
        &pos_src,
        "\
use frob_core::id::hash_blob;
use frob_spec::verdict::{TaskId, Verdict, VerdictInput, VerdictKind};

fn main() {
    let input = VerdictInput::new(TaskId::from_digest(hash_blob(b\"t\")), hash_blob(b\"tr\"));
    let _v = Verdict::from_trace(VerdictKind::Pass, input);
}
",
    )
    .expect("write positive verdict control");

    let mut matched: Option<(PathBuf, PathBuf)> = None;
    let mut diags = Vec::new();
    'probe: for (si, spec_lib) in spec_cands.iter().enumerate() {
        for (ci, core_lib) in core_cands.iter().enumerate() {
            let mut cmd = Command::new(&rustc);
            cmd.current_dir(crate_dir())
                .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
                .arg(format!("--extern=frob_spec={}", spec_lib.display()))
                .arg(format!("--extern=frob_core={}", core_lib.display()));
            for d in &dep_dirs {
                cmd.arg(format!("-Ldependency={}", d.display()));
            }
            let out = cmd
                .arg("-o")
                .arg(out_dir.join(format!("pos_{si}_{ci}.rmeta")))
                .arg(&pos_src)
                .output()
                .expect("run rustc positive control");
            if out.status.success() {
                matched = Some((spec_lib.clone(), core_lib.clone()));
                break 'probe;
            }
            diags.push(String::from_utf8_lossy(&out.stderr).into_owned());
        }
    }

    let (spec_lib, core_lib) = matched.unwrap_or_else(|| {
        panic!(
            "failed to locate ABI-compatible libfrob_spec + libfrob_core under {}: {diags:?}",
            profile_dir.display()
        )
    });

    let cf_src = crate_dir().join("tests/compile_fail/verdict_rejects_reward.rs");
    let mut cmd = Command::new(&rustc);
    cmd.current_dir(crate_dir())
        .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
        .arg(format!("--extern=frob_spec={}", spec_lib.display()))
        .arg(format!("--extern=frob_core={}", core_lib.display()));
    for d in &dep_dirs {
        cmd.arg(format!("-Ldependency={}", d.display()));
    }
    let out = cmd
        .arg("-o")
        .arg(out_dir.join("verdict_rejects_reward.rmeta"))
        .arg(&cf_src)
        .output()
        .expect("run rustc on verdict_rejects_reward.rs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "verdict_rejects_reward.rs unexpectedly compiled!"
    );
    assert!(
        stderr.contains("E0308"),
        "verdict_rejects_reward.rs failed without E0308:\n{stderr}"
    );
}

#[test]
fn no_bare_f64_in_public_api() {
    let dir = crate_dir();
    let sigs = public_signatures(&dir);
    assert!(!sigs.is_empty());
    let contract_toml = fs::read_to_string(dir.join("contract.toml")).expect("read contract.toml");
    assert_no_bare_float(&sigs, &contract_toml);
}

#[test]
fn contract_sections_complete() {
    let md = fs::read_to_string(crate_dir().join("CONTRACT.md")).expect("read CONTRACT.md");
    let h2: Vec<&str> = md
        .lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(str::trim)
        .collect();
    assert_eq!(
        h2,
        vec![
            "Purpose",
            "Inputs",
            "Outputs",
            "Invariants",
            "Refusals",
            "Determinism class",
            "Evidence class of outputs",
            "Validity domain",
            "Oracles",
            "Known gaps",
        ]
    );
    assert!(md.contains("INV-ARENA-01"));
    assert!(md.contains("INV-ARENA-02"));
    assert!(md.contains("FACT"));
    assert!(md.contains("DESIGN"));
    assert!(md.contains("TARGET"));
    assert!(md.contains("HYPOTHESIS"));
}
