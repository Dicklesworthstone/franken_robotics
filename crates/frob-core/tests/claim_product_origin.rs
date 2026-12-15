#![deny(unsafe_code)]

//! Unit, property, compile-fail, and refusal-registry tests for origin labels
//! (`origin-synthetic` and `origin-development-oracle`) carried through
//! [`frob_core::evidence::ClaimProduct`] (`N38b-07`, `INV-GAUNT-04`, `FROB-REF-814`, `FROB-REF-819`).

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use frob_core::evidence::{
    ClaimKind, ClaimProduct, ConditionFlag, DetClass, EvidenceClass, FastTier, FlagSet, InputRef,
    QuantifierBinder, QuantifierPrefix, RealityScope, Scope, ScopeDomain, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::json::{self, Limits};
use frob_core::refusal::RefusalCode;
use frob_core::registry::refusal_allocations::{
    AllocationLedger, EMBEDDED_REFUSAL_ALLOCATIONS_TOML, render_refusals_markdown,
};
use frob_core::registry::refusals::{RefusalRegistry, render_refusal_code_enum};
use frob_core::testkit::prop::{self, Gen};

const ALL_FLAGS: [ConditionFlag; 5] = [
    ConditionFlag::TierSensitive,
    ConditionFlag::ControllerSensitive,
    ConditionFlag::ModelConditional,
    ConditionFlag::OriginSynthetic,
    ConditionFlag::OriginDevelopmentOracle,
];

fn plain_leaf(tag: &str, kind: ClaimKind, reality: RealityScope) -> ClaimProduct {
    ClaimProduct::estimated(
        kind,
        InputRef::new(hash_blob(tag.as_bytes()), format!("/plain/{tag}")),
        Scope::default(),
        TierMeet::Referee,
        DetClass::D0Exact,
        reality,
        FlagSet::new(),
    )
}

fn synthetic_leaf(tag: &str, kind: ClaimKind) -> ClaimProduct {
    ClaimProduct::synthetic_leaf(
        kind,
        InputRef::new(hash_blob(tag.as_bytes()), format!("/synthetic/{tag}")),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    )
}

fn dev_oracle_leaf(tag: &str, kind: ClaimKind) -> ClaimProduct {
    ClaimProduct::development_oracle_leaf(
        kind,
        InputRef::new(hash_blob(tag.as_bytes()), format!("/dev-oracle/{tag}")),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    )
}

#[test]
fn flag_union_under_combine() {
    // {synthetic, plain, plain} -> synthetic; calibrated reality scope collapses to NoClaim.
    let syn = synthetic_leaf("ka-fixture", ClaimKind::KnownAnswer);
    let plain_a = plain_leaf(
        "real-a",
        ClaimKind::Fidelity,
        RealityScope::CalibratedFamily("bench-1".into()),
    );
    let plain_b = plain_leaf(
        "real-b",
        ClaimKind::Fidelity,
        RealityScope::CalibratedFamily("bench-1".into()),
    );
    let combined = ClaimProduct::combine(
        ClaimKind::Fidelity,
        &[syn.clone(), plain_a.clone(), plain_b.clone()],
    )
    .expect("combine synthetic + plain + plain");
    assert!(combined.is_synthetic());
    assert!(!combined.is_development_oracle());
    assert_eq!(combined.origin_labels(), vec!["synthetic"]);
    assert_eq!(combined.reality(), &RealityScope::NoClaim);

    // {development-oracle, synthetic} -> both origin flags in canonical order.
    let dev = dev_oracle_leaf("pilot-oracle", ClaimKind::DesignComparison);
    let both_ab = ClaimProduct::combine(ClaimKind::DesignComparison, &[dev.clone(), syn.clone()])
        .expect("combine dev-oracle + synthetic");
    let both_ba = ClaimProduct::combine(ClaimKind::DesignComparison, &[syn, dev])
        .expect("combine synthetic + dev-oracle");
    assert_eq!(both_ab, both_ba);
    assert!(both_ab.is_synthetic());
    assert!(both_ab.is_development_oracle());
    assert_eq!(
        both_ab.origin_labels(),
        vec!["development-oracle", "synthetic"]
    );
    assert_eq!(both_ab.reality(), &RealityScope::NoClaim);

    // Stand-in devices and realities also set OriginSynthetic.
    let stand_in = ClaimProduct::stand_in_leaf(
        ClaimKind::KnownAnswer,
        InputRef::new(hash_blob(b"sim-daemon"), "/stand-in/daemon"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    );
    assert!(stand_in.is_synthetic());
    assert_eq!(stand_in.origin_labels(), vec!["synthetic"]);
    assert_eq!(stand_in.reality(), &RealityScope::NoClaim);

    // Combining stand-in with plain preserves OriginSynthetic.
    let stand_in_combined =
        ClaimProduct::combine(ClaimKind::Fidelity, &[plain_a, stand_in]).expect("combine stand-in");
    assert!(stand_in_combined.is_synthetic());
    assert_eq!(stand_in_combined.origin_labels(), vec!["synthetic"]);
}

fn rand_origin_part(draws: &Gen, part: u64, quantifiers: &QuantifierPrefix) -> ClaimProduct {
    let draw = |stream| draws.draw_at(stream, part);
    let bits = draw(1);
    let conditions = FlagSet::from_flags(
        ALL_FLAGS
            .into_iter()
            .enumerate()
            .filter_map(|(bit, flag)| (bits & (1u64 << bit) != 0).then_some(flag)),
    );
    let tier = match draw(2) % 5 {
        0 => TierMeet::Static,
        1 => TierMeet::Referee,
        2 => TierMeet::fast(FastTier::BatchCpu),
        3 => TierMeet::fast(FastTier::GpuCuda),
        _ => TierMeet::fast(FastTier::GpuMetal),
    };
    let det = match draw(3) % 5 {
        0 => DetClass::D4Unspecified,
        1 => DetClass::D3Tolerance,
        2 => DetClass::D2PerBackend,
        3 => DetClass::D1CrossBackend,
        _ => DetClass::D0Exact,
    };
    let reality = match draw(4) % 2 {
        0 => RealityScope::NoClaim,
        _ => RealityScope::CalibratedFamily("fam-a".into()),
    };
    let input = InputRef::new(
        hash_blob(&draw(5).to_le_bytes()),
        format!("/in/{}", draw(6) % 16),
    );
    let scope = Scope {
        design_family: ScopeDomain::Unrestricted,
        world_family: ScopeDomain::Named("flat".into()),
        quantifiers: quantifiers.clone(),
        horizon_steps: Some(draw(7) % 100 + 1),
        validity_region: ScopeDomain::Unrestricted,
    };
    ClaimProduct::estimated(
        ClaimKind::Fidelity,
        input,
        scope,
        tier,
        det,
        reality,
        conditions,
    )
}

fn check_flag_union_invariant(
    parts: &[ClaimProduct],
    combined: &ClaimProduct,
) -> Result<(), String> {
    let expected: BTreeSet<ConditionFlag> = parts
        .iter()
        .flat_map(|p| p.conditions().iter().copied())
        .collect();
    let observed: BTreeSet<ConditionFlag> = combined.conditions().iter().copied().collect();
    if expected != observed {
        return Err(format!(
            "flag union mismatch: expected {expected:?}, got {observed:?}"
        ));
    }
    if expected.iter().any(|f| f.is_origin()) && combined.reality() != &RealityScope::NoClaim {
        return Err(format!(
            "non-real origin leaked calibrated reality scope: {:?}",
            combined.reality()
        ));
    }
    Ok(())
}

#[test]
fn combine_order_independent_for_flags() {
    let quantifiers = QuantifierPrefix(vec![QuantifierBinder::for_all("world")]);
    prop::check("combine_order_independent_for_flags", 2_000, |draws| {
        let count = draws.u64_range(0, 1, 6);
        let mut parts: Vec<_> = (0..count)
            .map(|idx| rand_origin_part(draws, idx, &quantifiers))
            .collect();
        let product =
            ClaimProduct::combine(ClaimKind::Fidelity, &parts).map_err(|e| e.to_string())?;
        check_flag_union_invariant(&parts, &product)?;

        // Permute input order and confirm bit-identical product and origin labels.
        for i in (1..parts.len()).rev() {
            let j = draws.u64_range(8, 0, i as u64) as usize;
            parts.swap(i, j);
        }
        let permuted =
            ClaimProduct::combine(ClaimKind::Fidelity, &parts).map_err(|e| e.to_string())?;
        if product != permuted {
            return Err("ClaimProduct::combine changed after permuting inputs".into());
        }
        if product.origin_labels() != permuted.origin_labels() {
            return Err("origin_labels changed after permuting inputs".into());
        }
        Ok(())
    });

    // Negative control (N38b-07): a hand-written broken combine that drops origin flags MUST
    // fail the property predicate `check_flag_union_invariant`.
    let broken_combine_drop_origin = |parts: &[ClaimProduct]| -> ClaimProduct {
        let non_origin: Vec<ConditionFlag> = parts
            .iter()
            .flat_map(|p| p.conditions().iter().copied())
            .filter(|f| !f.is_origin())
            .collect();
        ClaimProduct::estimated(
            ClaimKind::Fidelity,
            parts[0].weakest().clone(),
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::from_flags(non_origin),
        )
    };
    let sample = [
        synthetic_leaf("s", ClaimKind::KnownAnswer),
        plain_leaf("r", ClaimKind::Fidelity, RealityScope::NoClaim),
    ];
    let broken = broken_combine_drop_origin(&sample);
    assert!(
        check_flag_union_invariant(&sample, &broken).is_err(),
        "negative control: flag-dropping combine must fail the property predicate"
    );
}

fn collect_artifact_dep_dirs(exe_dir: &Path) -> (PathBuf, Vec<PathBuf>) {
    // Locate `<target>/<profile>` from either `.../deps/<exe>` (classic Cargo layout)
    // or `.../build/<crate>/<unit>/out/<exe>` (nightly Cargo build-dir layout).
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

fn collect_frob_core_candidates(dep_dirs: &[PathBuf]) -> Vec<PathBuf> {
    // Prefer `.rmeta` first (nightly Cargo pipelined builds emit full metadata in
    // `.rmeta` and only a metadata stub in `.rlib`), falling back to `.rlib`.
    let mut rmeta_candidates: Vec<PathBuf> = Vec::new();
    let mut rlib_candidates: Vec<PathBuf> = Vec::new();
    for dir in dep_dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if (fname.starts_with("libfrob_core-") || fname == "libfrob_core.rmeta")
                    && fname.ends_with(".rmeta")
                {
                    rmeta_candidates.push(p);
                } else if (fname.starts_with("libfrob_core-") || fname == "libfrob_core.rlib")
                    && fname.ends_with(".rlib")
                {
                    rlib_candidates.push(p);
                }
            }
        }
    }
    let sort_newest_first = |list: &mut Vec<PathBuf>| {
        list.sort_by(|a, b| {
            let ma = fs::metadata(a).and_then(|m| m.modified()).ok();
            let mb = fs::metadata(b).and_then(|m| m.modified()).ok();
            Reverse(ma.unwrap_or(SystemTime::UNIX_EPOCH))
                .cmp(&Reverse(mb.unwrap_or(SystemTime::UNIX_EPOCH)))
                .then_with(|| a.cmp(b))
        });
        list.dedup();
    };
    sort_newest_first(&mut rmeta_candidates);
    sort_newest_first(&mut rlib_candidates);
    let mut candidates = rmeta_candidates;
    candidates.extend(rlib_candidates);
    candidates
}

#[test]
fn no_flag_remover() {
    // Real-compiler compile-fail proof (`N38b-07`): positive control builds cleanly, while
    // every attempted public flag removal or private-field mutation fails compilation.
    let exe = env::current_exe().expect("current_exe");
    let exe_dir = exe.parent().expect("exe parent dir");
    let (profile_dir, dep_dirs) = collect_artifact_dep_dirs(exe_dir);
    let candidates = collect_frob_core_candidates(&dep_dirs);

    let scratch_base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let out_dir = scratch_base.join(format!("frob_origin_cf_{}", std::process::id()));
    fs::create_dir_all(&out_dir).expect("mkdir cf temp");

    let positive_src = out_dir.join("positive_origin_insert.rs");
    fs::write(
        &positive_src,
        r#"use frob_core::evidence::{ClaimKind, ClaimProduct, ConditionFlag, DetClass, FlagSet, InputRef, Scope, TierMeet};
use frob_core::id::hash_blob;
fn main() {
    let mut flags = FlagSet::new();
    flags.insert(ConditionFlag::OriginSynthetic);
    let a = ClaimProduct::synthetic_leaf(
        ClaimKind::KnownAnswer,
        InputRef::new(hash_blob(b"a"), "/a"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        flags,
    );
    let _ = ClaimProduct::combine(ClaimKind::KnownAnswer, &[a]).unwrap();
}
"#,
    )
    .expect("write positive control");

    let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let mut matched_lib: Option<PathBuf> = None;
    let mut diags = Vec::new();
    for (idx, candidate) in candidates.iter().enumerate() {
        let mut cmd = Command::new(&rustc);
        cmd.current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
            .arg(format!("--extern=frob_core={}", candidate.display()));
        for d in &dep_dirs {
            cmd.arg(format!("-Ldependency={}", d.display()));
        }
        let out = cmd
            .arg("-o")
            .arg(out_dir.join(format!("pos_{idx}.rmeta")))
            .arg(&positive_src)
            .output()
            .expect("invoke rustc positive control");
        if out.status.success() {
            matched_lib = Some(candidate.clone());
            break;
        }
        diags.push(format!(
            "{}: {}",
            candidate.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let frob_core_lib = matched_lib.unwrap_or_else(|| {
        panic!(
            "failed locating compiled libfrob_core under {} (candidates={}): {diags:?}",
            profile_dir.display(),
            candidates.len()
        )
    });

    let cases: &[(&str, &str, &str)] = &[
        (
            "flagset_remove",
            "E0599",
            r#"use frob_core::evidence::{ConditionFlag, FlagSet};
fn main() {
    let mut s = FlagSet::from_flags([ConditionFlag::OriginSynthetic]);
    s.remove(&ConditionFlag::OriginSynthetic);
}
"#,
        ),
        (
            "flagset_clear",
            "E0599",
            r#"use frob_core::evidence::{ConditionFlag, FlagSet};
fn main() {
    let mut s = FlagSet::from_flags([ConditionFlag::OriginDevelopmentOracle]);
    s.clear();
}
"#,
        ),
        (
            "flagset_private_field",
            "E0616",
            r#"use frob_core::evidence::{ConditionFlag, FlagSet};
fn main() {
    let mut s = FlagSet::from_flags([ConditionFlag::OriginSynthetic]);
    s.flags.clear();
}
"#,
        ),
        (
            "product_private_conditions",
            "E0616",
            r#"use frob_core::evidence::{ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, Scope, TierMeet};
use frob_core::id::hash_blob;
fn main() {
    let mut p = ClaimProduct::synthetic_leaf(
        ClaimKind::KnownAnswer,
        InputRef::new(hash_blob(b"a"), "/a"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    );
    p.conditions = FlagSet::new();
}
"#,
        ),
        (
            "product_remove_flag",
            "E0599",
            r#"use frob_core::evidence::{ClaimKind, ClaimProduct, ConditionFlag, DetClass, FlagSet, InputRef, Scope, TierMeet};
use frob_core::id::hash_blob;
fn main() {
    let mut p = ClaimProduct::synthetic_leaf(
        ClaimKind::KnownAnswer,
        InputRef::new(hash_blob(b"a"), "/a"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    );
    p.remove_flag(ConditionFlag::OriginSynthetic);
}
"#,
        ),
    ];

    for &(name, expected_err, code) in cases {
        let src = out_dir.join(format!("cf_{name}.rs"));
        fs::write(&src, code).expect("write compile-fail case");
        let mut cmd = Command::new(&rustc);
        cmd.current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
            .arg(format!("--extern=frob_core={}", frob_core_lib.display()));
        for d in &dep_dirs {
            cmd.arg(format!("-Ldependency={}", d.display()));
        }
        let out = cmd
            .arg("-o")
            .arg(out_dir.join(format!("cf_{name}.rmeta")))
            .arg(&src)
            .output()
            .expect("invoke rustc compile-fail case");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "compile-fail case `{name}` unexpectedly compiled!"
        );
        assert!(
            stderr.contains(expected_err),
            "compile-fail case `{name}` did not report `{expected_err}`:\n{stderr}"
        );
    }
}

#[test]
fn pooling_synthetic_with_real_refused() {
    let syn_a = synthetic_leaf("ds-syn-a", ClaimKind::Fidelity);
    let syn_b = synthetic_leaf("ds-syn-b", ClaimKind::Fidelity);
    let real_a = plain_leaf(
        "ds-real-a",
        ClaimKind::Fidelity,
        RealityScope::CalibratedFamily("bench-1".into()),
    );
    let real_b = plain_leaf(
        "ds-real-b",
        ClaimKind::Fidelity,
        RealityScope::CalibratedFamily("bench-1".into()),
    );

    // Pure synthetic pool succeeds and keeps OriginSynthetic.
    let syn_pool = ClaimProduct::combine_dataset(ClaimKind::Fidelity, &[syn_a.clone(), syn_b])
        .expect("pure synthetic dataset pool succeeds");
    assert!(syn_pool.is_synthetic());

    // Pure real pool succeeds and retains calibrated reality scope.
    let real_pool = ClaimProduct::combine_dataset(ClaimKind::Fidelity, &[real_a.clone(), real_b])
        .expect("pure real dataset pool succeeds");
    assert!(!real_pool.has_origin_label());
    assert_eq!(
        real_pool.reality(),
        &RealityScope::CalibratedFamily("bench-1".into())
    );

    // Mixed synthetic + real pool is refused in either order with FROB-REF-814.
    let err_sr =
        ClaimProduct::combine_dataset(ClaimKind::Fidelity, &[syn_a.clone(), real_a.clone()])
            .expect_err("synthetic + real pool must be refused");
    let err_rs = ClaimProduct::combine_dataset(ClaimKind::Fidelity, &[real_a, syn_a])
        .expect_err("real + synthetic pool must be refused");
    assert_eq!(err_sr.code, RefusalCode::FrobRef814);
    assert_eq!(err_rs.code, RefusalCode::FrobRef814);
    assert_eq!(err_sr, err_rs);
}

#[test]
fn presented_origin_omission_refused() {
    let syn = synthetic_leaf("ka-syn", ClaimKind::KnownAnswer);
    syn.verify_presented_origin(&["synthetic"])
        .expect("matching synthetic label accepted");
    let err = syn
        .verify_presented_origin(&[])
        .expect_err("stripped synthetic label must refuse with FROB-REF-819");
    assert_eq!(err.code, RefusalCode::FrobRef819);

    let dev = dev_oracle_leaf("pilot", ClaimKind::DesignComparison);
    let both = ClaimProduct::combine(ClaimKind::DesignComparison, &[syn, dev]).unwrap();
    both.verify_presented_origin(&["development-oracle", "synthetic"])
        .expect("both labels present accepted");
    let partial_err = both
        .verify_presented_origin(&["synthetic"])
        .expect_err("omitting development-oracle must refuse with FROB-REF-819");
    assert_eq!(partial_err.code, RefusalCode::FrobRef819);
}

#[test]
fn rerun_on_real_tier_drops_label() {
    let syn = synthetic_leaf("sim-fixture", ClaimKind::Fidelity);
    let plain = plain_leaf("referee-part", ClaimKind::Fidelity, RealityScope::NoClaim);
    let with_syn = ClaimProduct::combine(ClaimKind::Fidelity, &[syn, plain.clone()]).unwrap();
    assert!(with_syn.is_synthetic());
    assert_eq!(with_syn.origin_labels(), vec!["synthetic"]);

    // Re-running on the real tier creates a new product with new inputs; the label disappears
    // strictly because the labelled leaf is no longer among its inputs.
    let real_rerun = plain_leaf(
        "referee-rerun",
        ClaimKind::Fidelity,
        RealityScope::CalibratedFamily("bench-1".into()),
    );
    let rerun_product = ClaimProduct::combine(ClaimKind::Fidelity, &[real_rerun, plain]).unwrap();
    assert!(!rerun_product.has_origin_label());
    assert!(rerun_product.origin_labels().is_empty());
    assert_eq!(rerun_product.class(), EvidenceClass::Estimated);
}

#[test]
fn envelope_and_report_print_origin() {
    let syn = synthetic_leaf("ka-501", ClaimKind::KnownAnswer);
    let syn_json = syn.to_evidence_json().expect("canonical evidence json");
    let syn_doc = json::admit(syn_json.as_bytes(), &Limits::default()).expect("admit json");
    let syn_origins: Vec<&str> = syn_doc
        .value()
        .get("origin")
        .and_then(|v| v.as_array())
        .expect("origin array present")
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(syn_origins, vec!["synthetic"]);
    let syn_report = syn.format_report_summary("ka:KA-501@host pass");
    assert!(syn_report.contains("synthetic"), "report: {syn_report}");

    let dev = dev_oracle_leaf("incumbent-sim@v3.2.1", ClaimKind::DesignComparison);
    let dev_json = dev.to_evidence_json().expect("canonical dev-oracle json");
    let dev_doc = json::admit(dev_json.as_bytes(), &Limits::default()).expect("admit json");
    let dev_origins: Vec<&str> = dev_doc
        .value()
        .get("origin")
        .and_then(|v| v.as_array())
        .expect("origin array present")
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(dev_origins, vec!["development-oracle"]);
    let dev_report = dev.format_report_summary("pilot:P-01 pass");
    assert!(
        dev_report.contains("development-oracle"),
        "report: {dev_report}"
    );

    // No-authorization flags remain strictly false in serialized evidence JSON.
    let auth = syn_doc
        .value()
        .get("authorization")
        .expect("authorization block");
    assert_eq!(
        auth.get("execution_authorized").and_then(|v| v.as_bool()),
        Some(false)
    );
    assert_eq!(
        auth.get("hardware_safety_signoff")
            .and_then(|v| v.as_bool()),
        Some(false)
    );
    assert_eq!(
        auth.get("sim_to_real_certified").and_then(|v| v.as_bool()),
        Some(false)
    );
}

#[test]
fn refusal_registry_and_generated_files_sync() {
    let reg = RefusalRegistry::load().expect("embedded refusals.toml loads");
    assert_eq!(reg.exit_for(RefusalCode::FrobRef814).unwrap(), 3);
    assert_eq!(reg.exit_for(RefusalCode::FrobRef819).unwrap(), 3);

    let root = frob_core::testkit::registry::root().expect("workspace root");
    let code_gen_actual =
        fs::read_to_string(root.join("crates/frob-core/src/refusal/code_gen.rs")).unwrap();
    assert_eq!(
        code_gen_actual,
        render_refusal_code_enum(&reg),
        "code_gen.rs must match render_refusal_code_enum byte-for-byte"
    );

    let ledger = AllocationLedger::from_bytes(EMBEDDED_REFUSAL_ALLOCATIONS_TOML.as_bytes())
        .expect("embedded refusal_allocations.toml loads");
    let md_actual = fs::read_to_string(root.join("docs/generated/refusals.md")).unwrap();
    assert_eq!(
        md_actual,
        render_refusals_markdown(&reg, &ledger),
        "docs/generated/refusals.md must match render_refusals_markdown byte-for-byte"
    );
}
