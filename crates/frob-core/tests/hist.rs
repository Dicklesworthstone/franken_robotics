#![deny(unsafe_code)]

//! Public-API integration tests, compile-fail enforcement (`no_scalar_quantile`), and schema
//! contract checks for `frob_core::hist` (`N35-21`, `KA-800`).

use std::cmp::Reverse;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use frob_core::hist::{
    HIST14_SCHEMA, Hist14, QuantileShape, bin14, bin14_bounds, int_bin, int_bin_bounds,
    validate_quantile_interval_json,
};
use frob_core::json::{Limits, admit};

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

fn collect_frob_core_candidates(dep_dirs: &[PathBuf]) -> Vec<PathBuf> {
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
fn no_scalar_quantile() {
    let exe = env::current_exe().expect("current_exe");
    let exe_dir = exe.parent().expect("exe parent dir");
    let (profile_dir, dep_dirs) = collect_artifact_dep_dirs(exe_dir);
    let candidates = collect_frob_core_candidates(&dep_dirs);

    let scratch_base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let out_dir = scratch_base.join(format!("frob_hist_cf_{}", std::process::id()));
    fs::create_dir_all(&out_dir).expect("mkdir cf temp");

    // Positive control: explicit interval bounds MUST compile cleanly with these rustc flags.
    let pos_src = out_dir.join("positive_quantile_bounds.rs");
    fs::write(
        &pos_src,
        "use frob_core::hist::Hist14;\n\
         fn main() {\n\
             let mut h = Hist14::new();\n\
             h.add(3.0_f32);\n\
             let q = h.quantile(1, 2).unwrap();\n\
             let (_lo, _hi): (f32, f32) = (q.lower(), q.upper());\n\
         }\n",
    )
    .expect("write positive control");

    let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let mut matched_lib: Option<PathBuf> = None;
    let mut probe_diags = Vec::new();
    for (idx, candidate) in candidates.iter().enumerate() {
        let mut cmd = Command::new(&rustc);
        cmd.current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
            .arg(format!("--extern=frob_core={}", candidate.display()));
        for d in &dep_dirs {
            cmd.arg(format!("-Ldependency={}", d.display()));
        }
        let pos = cmd
            .arg("-o")
            .arg(out_dir.join(format!("positive_{idx}.rmeta")))
            .arg(&pos_src)
            .output()
            .expect("run rustc on positive control");
        if pos.status.success() {
            matched_lib = Some(candidate.clone());
            break;
        }
        probe_diags.push(format!(
            "{} (exit {:?}): {}",
            candidate.display(),
            pos.status.code(),
            String::from_utf8_lossy(&pos.stderr).trim()
        ));
    }
    let frob_core_lib = matched_lib.unwrap_or_else(|| {
        panic!(
            "must find compiled libfrob_core-*.rmeta/.rlib under {} (exe={}; rustc={rustc}; dep_dirs={}; candidates={}; tried={probe_diags:?})",
            profile_dir.display(),
            exe.display(),
            dep_dirs.len(),
            candidates.len()
        )
    });

    let cf_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/compile_fail_hist");
    for (file, expected_code) in [
        ("no_scalar_quantile.rs", "E0308"),
        ("no_scalar_quantile_method.rs", "E0599"),
    ] {
        let src = cf_dir.join(file);
        let mut cmd = Command::new(&rustc);
        cmd.current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
            .arg(format!("--extern=frob_core={}", frob_core_lib.display()));
        for d in &dep_dirs {
            cmd.arg(format!("-Ldependency={}", d.display()));
        }
        let out = cmd
            .arg("-o")
            .arg(out_dir.join(format!("{file}.rmeta")))
            .arg(&src)
            .output()
            .expect("run rustc on compile-fail fixture");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "compile-fail fixture `{file}` unexpectedly compiled!"
        );
        assert!(
            stderr.contains(expected_code),
            "compile-fail fixture `{file}` failed without {expected_code}:\n{stderr}"
        );
    }
}

#[test]
fn hist_schema_files_define_quantile_interval() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let hist_schema_bytes =
        fs::read(root.join("schemas/frob.hist14.1.json")).expect("read schemas/frob.hist14.1.json");
    let hist_doc = admit(&hist_schema_bytes, &Limits::default()).expect("admit frob.hist14.1.json");
    assert_eq!(
        hist_doc.value().get("$id").and_then(|v| v.as_str()),
        Some(HIST14_SCHEMA)
    );
    let hist_qi = hist_doc
        .value()
        .get("$defs")
        .and_then(|d| d.get("QuantileInterval"))
        .expect("frob.hist14.1.json must define $defs.QuantileInterval");
    assert_eq!(
        hist_qi
            .get("oneOf")
            .and_then(|v| v.as_array())
            .map(<[_]>::len),
        Some(2),
        "QuantileInterval must admit exactly two object shapes"
    );

    let env_schema_bytes = fs::read(root.join("crates/frob-verbs/schemas/frob.envelope.1.json"))
        .expect("read frob.envelope.1.json");
    let env_doc = admit(&env_schema_bytes, &Limits::default()).expect("admit frob.envelope.1.json");
    let env_qi = env_doc
        .value()
        .get("$defs")
        .and_then(|d| d.get("QuantileInterval"))
        .expect("frob.envelope.1.json must define $defs.QuantileInterval");
    assert_eq!(
        env_qi
            .get("oneOf")
            .and_then(|v| v.as_array())
            .map(<[_]>::len),
        Some(2),
        "envelope QuantileInterval must admit exactly two object shapes"
    );
}

#[test]
fn telemetry_compactor_order_dependence_vs_hist14() {
    // Telemetry chapter's smallest order-dependence case (N35-21 §Known answers):
    // A capacity-2 compactor keeping the lower of each sorted pair maps [1,2,3] -> {1(w=2), 3(w=1)}
    // (median 1) and [3,2,1] -> {2(w=2), 1(w=1)} (median 2), while integer bins give {1:1, 2:1, 3:1}.
    fn compactor_cap2(seq: &[u64]) -> (Vec<(u64, u64)>, u64) {
        let mut buf: Vec<u64> = Vec::new();
        let mut compacted: Vec<(u64, u64)> = Vec::new();
        for &x in seq {
            buf.push(x);
            if buf.len() == 2 {
                buf.sort_unstable();
                compacted.push((buf[0], 2));
                buf.clear();
            }
        }
        for x in buf {
            compacted.push((x, 1));
        }
        compacted.sort_unstable_by_key(|&(v, _)| v);
        // Weighted median (rank 2 of 3).
        let mut acc = 0u64;
        let mut median = 0u64;
        for &(v, w) in &compacted {
            acc += w;
            if acc >= 2 {
                median = v;
                break;
            }
        }
        (compacted, median)
    }

    let (c_asc, med_asc) = compactor_cap2(&[1, 2, 3]);
    let (c_desc, med_desc) = compactor_cap2(&[3, 2, 1]);
    assert_eq!(c_asc, vec![(1, 2), (3, 1)]);
    assert_eq!(med_asc, 1);
    assert_eq!(c_desc, vec![(1, 1), (2, 2)]);
    assert_eq!(med_desc, 2);
    assert_ne!(med_asc, med_desc);

    let mut h_asc = Hist14::new();
    for x in [1.0_f32, 2.0, 3.0] {
        h_asc.add(x);
    }
    let mut h_desc = Hist14::new();
    for x in [3.0_f32, 2.0, 1.0] {
        h_desc.add(x);
    }
    assert_eq!(h_asc, h_desc);
    assert_eq!(h_asc.bin_count(bin14(1.0)), 1);
    assert_eq!(h_asc.bin_count(bin14(2.0)), 1);
    assert_eq!(h_asc.bin_count(bin14(3.0)), 1);
    let q = h_asc.quantile(1, 2).expect("median of {1,2,3}");
    assert_eq!(q.bounds(), bin14_bounds(bin14(2.0)).expect("bin 2.0"));

    // Integer bins for {1, 2, 3} are exact 1, 2, 3 with count 1 each.
    assert_eq!((int_bin(1, 5), int_bin(2, 5), int_bin(3, 5)), (1, 2, 3));
    assert_eq!(int_bin_bounds(2, 5), (2, 2));

    let q_bytes = q.to_canonical_bytes().expect("canonical q");
    assert_eq!(
        validate_quantile_interval_json(q_bytes.as_bytes()),
        Ok(QuantileShape::Hist14)
    );
}
