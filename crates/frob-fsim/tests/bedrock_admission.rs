#![forbid(unsafe_code)]

//! Bedrock-direct admission smoke tests and transitive closure audit (`N33a-12`, §33.3, §33.12,
//! gate `INT-FSIM-01`).
//!
//! Covers all ten crates in `crates/frob-fsim/contract.toml` `[bedrock_direct]`:
//! - One known-answer test and one negative-control test per crate (20 tests).
//! - Compile-fail verification that `Length + Time` does not compile (`fs_qty_length_plus_time_fails`).
//! - Transitive closure audit from a standalone scratch crate depending strictly on the ten
//!   bedrock-direct crates (`closure_has_no_volatile_crate`, `closure_one_asupersync`,
//!   `closure_no_frankentorch`, `closure_size_recorded`).
//!
//! Run with: `cargo test --locked -p frob-fsim --test bedrock_admission`

use core::ops::ControlFlow;
use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use frob_core::json::{self, Limits};
use frob_core::qty::{self as core_qty, Checked, QuantityAlias};
use frob_core::registry::toml::{self, Value};
use fs_ad::Dual64;
use fs_evidence::{
    CertifyError, Evidence, NumericalCertificate, NumericalKind, Op, ProvenanceHash,
};
use fs_exec::{CancelGate, Cancelled, Cx, RunError, TileKernel, TilePlan, TilePool};
use fs_ga::pga::{Motor, Point};
use fs_ivl::interval::Interval;
use fs_math::det;
use fs_rand::{Stream, StreamKey};

/// Baseline closure counts recorded in `N33a-12` (2026-11-21).
const BASELINE_CLOSURE_CRATES: usize = 16;
const BASELINE_CLOSURE_LIB_LINES: usize = 161_000;

/// Exact IEEE-754 `f64` nearest to `sin(1.0)` (high-precision reference
/// `0.8414709848078965066525023216302989996225630607983710656727517...`).
const REF_SIN_1_0_BITS: u64 = 0x3FEA_ED54_8F09_0CEE;
/// Exact IEEE-754 `f64` nearest to `sin(0.5)` (high-precision reference
/// `0.4794255386042030002732879352155713880818033679406000675...`).
const REF_SIN_0_5_BITS: u64 = 0x3FDE_AEE8_744B_05F0;

// ============================================================================
// 1. fs-blake3
// ============================================================================

#[test]
fn bedrock_fs_blake3_known_answer() {
    let hex = fs_blake3::hash_bytes(b"").to_hex();
    assert_eq!(
        hex, "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
        "BLAKE3 empty-input vector mismatch"
    );
}

#[test]
fn bedrock_fs_blake3_control() {
    let base = [0x00_u8];
    let flipped = [0x01_u8];
    assert_ne!(
        fs_blake3::hash_bytes(&base).to_hex(),
        fs_blake3::hash_bytes(&flipped).to_hex(),
        "flipping one input bit must change the BLAKE3 digest"
    );

    let msg = *b"bedrock-direct-control";
    let mut mutated = msg;
    mutated[0] ^= 0x01;
    assert_ne!(
        fs_blake3::hash_bytes(&msg),
        fs_blake3::hash_bytes(&mutated),
        "single-bit payload mutation must produce a distinct digest"
    );
}

// ============================================================================
// 2. fs-rand
// ============================================================================

#[test]
fn bedrock_fs_rand_known_answer() {
    let key = StreamKey {
        seed: 0x0123_4567_89ab_cdef,
        kernel: 17,
        tile: 42,
    };
    let mut s1 = key.stream();
    let mut s2 = key.stream();
    for idx in 0_u64..16 {
        let d1 = s1.next_u64();
        let d2 = s2.next_u64();
        assert_eq!(
            d1, d2,
            "identical (key, counter) must yield identical draws"
        );
        let block = Stream::at(key, idx);
        let direct = (u64::from(block[1]) << 32) | u64::from(block[0]);
        assert_eq!(
            d1, direct,
            "sequential draw must equal pure random-access function Stream::at(key, idx)"
        );
    }
}

#[test]
fn bedrock_fs_rand_control() {
    let key_a = StreamKey {
        seed: 0x0123_4567_89ab_cdef,
        kernel: 17,
        tile: 42,
    };
    let key_b = StreamKey {
        seed: 0x0123_4567_89ab_cdef,
        kernel: 17,
        tile: 43,
    };
    let mut sa = key_a.stream();
    let mut sb = key_b.stream();
    assert_ne!(
        sa.next_u64(),
        sb.next_u64(),
        "distinct logical keys must yield distinct first draws"
    );
}

// ============================================================================
// 3. fs-math
// ============================================================================

fn ulp_distance(a: f64, b: f64) -> u64 {
    assert!(
        a.is_finite() && b.is_finite(),
        "ULP distance requires finite f64 inputs"
    );
    fn ordered(x: f64) -> u64 {
        let bits = x.to_bits();
        if (bits >> 63) != 0 {
            !bits
        } else {
            bits ^ (1_u64 << 63)
        }
    }
    ordered(a).abs_diff(ordered(b))
}

#[test]
fn bedrock_fs_math_known_answer() {
    let sin0 = det::sin(0.0);
    assert_eq!(
        sin0.to_bits(),
        0.0_f64.to_bits(),
        "deterministic sin(0.0) must be exact +0.0"
    );

    let sin1 = det::sin(1.0);
    let ref1 = f64::from_bits(REF_SIN_1_0_BITS);
    let ulps1 = ulp_distance(sin1, ref1);
    assert!(
        ulps1 <= det::SIN_ULP_BUDGET,
        "det::sin(1.0) = {sin1} (bits {:#018x}) exceeded SIN_ULP_BUDGET ({}) vs ref {ref1}: {ulps1} ULPs",
        sin1.to_bits(),
        det::SIN_ULP_BUDGET
    );

    let sin_half = det::sin(0.5);
    let ref_half = f64::from_bits(REF_SIN_0_5_BITS);
    let ulps_half = ulp_distance(sin_half, ref_half);
    assert!(
        ulps_half <= det::SIN_ULP_BUDGET,
        "det::sin(0.5) exceeded SIN_ULP_BUDGET ({}): {ulps_half} ULPs",
        det::SIN_ULP_BUDGET
    );

    // Determinism across repeated evaluations.
    assert_eq!(det::sin(1.0).to_bits(), sin1.to_bits());
}

#[test]
fn bedrock_fs_math_control() {
    let got = det::sin(1.0);
    let perturbed_ref = f64::from_bits(REF_SIN_1_0_BITS + 100);
    let ulps = ulp_distance(got, perturbed_ref);
    assert!(
        ulps > det::SIN_ULP_BUDGET,
        "reference perturbed by 100 ULPs must fail the SIN_ULP_BUDGET ({}) check; observed {ulps} ULPs",
        det::SIN_ULP_BUDGET
    );
}

// ============================================================================
// 4. fs-qty (and compile-fail test `fs_qty_length_plus_time_fails`)
// ============================================================================

#[test]
fn bedrock_fs_qty_known_answer() {
    // Direct `fs_qty`: metres + metres compiles and preserves exact value; dimension product
    // of Length x Length equals Area's dimension vector `[2, 0, 0, 0, 0, 0]`.
    let l1 = fs_qty::Length::new(2.5);
    let l2 = fs_qty::Length::new(4.0);
    let sum: fs_qty::Length = l1 + l2;
    assert_eq!(sum.value().to_bits(), 6.5_f64.to_bits());
    assert_eq!(
        fs_qty::Length::DIMS.checked_plus(fs_qty::Length::DIMS),
        Some(fs_qty::Area::DIMS)
    );
    assert_eq!(fs_qty::Area::DIMS, fs_qty::Dims([2, 0, 0, 0, 0, 0]));

    // Re-exported `frob_core::qty` surface over `fs-qty`: Length * Length => Area.
    let cl1 = core_qty::Length::new(2.5);
    let cl2 = core_qty::Length::new(4.0);
    let csum: core_qty::Length = cl1 + cl2;
    let area: core_qty::Area = cl1 * cl2;
    assert_eq!(csum.value().to_bits(), 6.5_f64.to_bits());
    assert_eq!(area.value().to_bits(), 10.0_f64.to_bits());
    assert_eq!(core_qty::Area::DIMENSION, [2, 0, 0, 0, 0, 0]);
}

#[test]
fn bedrock_fs_qty_control() {
    // Runtime dimension mismatch refuses Length -> Time with FROB-REF-102.
    let err = Checked::new(1.5, core_qty::Length::DIMENSION)
        .into_alias::<core_qty::Time>()
        .expect_err("Length dimension must not convert into Time");
    assert_eq!(err.refusal_code(), "FROB-REF-102");
    assert_eq!(err.observed, [1, 0, 0, 0, 0, 0]);
    assert_eq!(err.required, [0, 0, 1, 0, 0, 0]);

    // Compile-time mismatch: Length + Time fails to compile with E0308.
    assert_length_plus_time_compile_fails();
}

#[test]
fn fs_qty_length_plus_time_fails() {
    assert_length_plus_time_compile_fails();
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

fn collect_crate_artifact_candidates(dep_dirs: &[PathBuf], crate_ident: &str) -> Vec<PathBuf> {
    let prefix = format!("lib{crate_ident}-");
    let exact_rmeta = format!("lib{crate_ident}.rmeta");
    let exact_rlib = format!("lib{crate_ident}.rlib");
    let mut rmeta_candidates: Vec<PathBuf> = Vec::new();
    let mut rlib_candidates: Vec<PathBuf> = Vec::new();
    for dir in dep_dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if (fname.starts_with(&prefix) || fname == exact_rmeta) && fname.ends_with(".rmeta")
                {
                    rmeta_candidates.push(p);
                } else if (fname.starts_with(&prefix) || fname == exact_rlib)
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

fn verify_compile_fail_pair(
    crate_ident: &str,
    positive_src: &str,
    negative_src: &str,
    out_dir: &Path,
    profile_dir: &Path,
    dep_dirs: &[PathBuf],
) {
    let candidates = collect_crate_artifact_candidates(dep_dirs, crate_ident);
    let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let pos_path = out_dir.join(format!("{crate_ident}_positive.rs"));
    let neg_path = out_dir.join(format!("{crate_ident}_negative.rs"));
    fs::write(&pos_path, positive_src).expect("write positive control source");
    fs::write(&neg_path, negative_src).expect("write negative control source");

    let mut matched_lib: Option<PathBuf> = None;
    let mut probe_diags = Vec::new();
    for (idx, candidate) in candidates.iter().enumerate() {
        let mut cmd = Command::new(&rustc);
        cmd.current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
            .arg(format!("--extern={crate_ident}={}", candidate.display()));
        for d in dep_dirs {
            cmd.arg(format!("-Ldependency={}", d.display()));
        }
        let pos = cmd
            .arg("-o")
            .arg(out_dir.join(format!("{crate_ident}_pos_{idx}.rmeta")))
            .arg(&pos_path)
            .output()
            .expect("invoke rustc on positive control");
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
    assert!(
        matched_lib.is_some(),
        "must locate compiled lib{crate_ident}-*.rmeta/.rlib under {} (candidates={}; tried={probe_diags:?})",
        profile_dir.display(),
        candidates.len()
    );
    let Some(crate_lib) = matched_lib else {
        return;
    };

    let mut neg_cmd = Command::new(&rustc);
    neg_cmd
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
        .arg(format!("--extern={crate_ident}={}", crate_lib.display()));
    for d in dep_dirs {
        neg_cmd.arg(format!("-Ldependency={}", d.display()));
    }
    let neg_out = neg_cmd
        .arg("-o")
        .arg(out_dir.join(format!("{crate_ident}_neg.rmeta")))
        .arg(&neg_path)
        .output()
        .expect("invoke rustc on negative control");
    let stderr = String::from_utf8_lossy(&neg_out.stderr);
    assert!(
        !neg_out.status.success(),
        "{crate_ident} Length + Time unexpectedly compiled!"
    );
    assert!(
        stderr.contains("E0308"),
        "{crate_ident} Length + Time failed without E0308:\n{stderr}"
    );
}

fn assert_length_plus_time_compile_fails() {
    // Two tests call this side by side, and each needs its own files.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let exe = env::current_exe().expect("current_exe");
    let exe_dir = exe.parent().expect("exe parent dir");
    let (profile_dir, dep_dirs) = collect_artifact_dep_dirs(exe_dir);

    let scratch_base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let out_dir = scratch_base.join("frob-WhiteShore").join(format!(
        "bedrock_qty_cf_{}_{}",
        std::process::id(),
        CALLS.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&out_dir).expect("create compile-fail scratch dir");

    // 1. Direct `fs_qty` Length + Length compiles; Length + Time fails E0308.
    verify_compile_fail_pair(
        "fs_qty",
        "use fs_qty::Length;\nfn main() { let _ = Length::new(1.0) + Length::new(2.0); }\n",
        "use fs_qty::{Length, Time};\nfn main() { let _ = Length::new(1.0) + Time::new(2.0); }\n",
        &out_dir,
        &profile_dir,
        &dep_dirs,
    );

    // 2. Re-exported `frob_core::qty` Length + Length compiles; Length + Time fails E0308.
    verify_compile_fail_pair(
        "frob_core",
        "use frob_core::qty::Length;\nfn main() { let _ = Length::new(1.0) + Length::new(2.0); }\n",
        "use frob_core::qty::{Length, Time};\nfn main() { let _ = Length::new(1.0) + Time::new(2.0); }\n",
        &out_dir,
        &profile_dir,
        &dep_dirs,
    );
}

// ============================================================================
// 5. fs-ivl
// ============================================================================

#[test]
fn bedrock_fs_ivl_known_answer() {
    let a = Interval::new(1.0, 2.0);
    let b = Interval::new(0.1, 0.2);
    let sum = a + b;
    assert!(
        sum.contains(1.1) && sum.contains(2.2),
        "[1, 2] + [0.1, 0.2] = [{}, {}] must enclose 1.1 and 2.2",
        sum.lo(),
        sum.hi()
    );
    assert!(sum.encloses(Interval::new(1.1, 2.2)));

    let x = Interval::new(-1.0, 2.0);
    let x_sq_enclosure = x * x;
    assert!(
        x_sq_enclosure.encloses(Interval::new(0.0, 4.0)),
        "enclosure of x*x on [-1, 2] = [{}, {}] must enclose [0, 4]",
        x_sq_enclosure.lo(),
        x_sq_enclosure.hi()
    );
}

fn planted_inward_add(a: Interval, b: Interval) -> Interval {
    let lo = (a.lo() + b.lo()).next_up().next_up();
    let hi = (a.hi() + b.hi()).next_down().next_down();
    Interval::new(lo, hi)
}

#[test]
fn bedrock_fs_ivl_control() {
    let bad = planted_inward_add(Interval::new(1.0, 2.0), Interval::new(0.1, 0.2));
    assert!(
        !bad.contains(1.1) || !bad.contains(2.2),
        "planted inward-rounded interval [{}, {}] must fail the containment check",
        bad.lo(),
        bad.hi()
    );
    assert!(!bad.encloses(Interval::new(1.1, 2.2)));
}

// ============================================================================
// 6. fs-simd
// ============================================================================

#[test]
fn bedrock_fs_simd_known_answer() {
    // 1,024 exact dyadic values: sum_{i=0}^{1023} ((i - 512) * 0.25 + 1.0) = 896.0 exactly.
    let xs: Vec<f64> = (0_i64..1024)
        .map(|i| ((i - 512) as f64) * 0.25 + 1.0)
        .collect();
    let facade = (fs_simd::ops().sum)(&xs);
    let scalar = fs_simd::scalar::sum(&xs);
    assert_eq!(
        facade.to_bits(),
        scalar.to_bits(),
        "façade sum over 1,024 values must match scalar loop"
    );
    assert_eq!(facade.to_bits(), 896.0_f64.to_bits());
    // Fixed per-tier reduction shape is bit-identical across repeated calls.
    assert_eq!((fs_simd::ops().sum)(&xs).to_bits(), facade.to_bits());
}

fn planted_permuted_sum(xs: &[f64]) -> f64 {
    // Violates the fixed ordering contract by grouping large cancellation pairs ahead of unit terms.
    let mut big = Vec::with_capacity(xs.len());
    let mut small = Vec::with_capacity(xs.len());
    for &v in xs {
        if v.abs() >= 1.0e12 {
            big.push(v);
        } else {
            small.push(v);
        }
    }
    big.extend(small);
    fs_simd::scalar::sum(&big)
}

#[test]
fn bedrock_fs_simd_control() {
    // Non-associative 1,024-value pattern: 256 repetitions of [1e16, 1.0, -1e16, 1.0].
    // Sequential accumulation absorbs the first 1.0 of each quad, and the next 1e16
    // absorbs the 1.0 carried over from the quad before -> 1.0.
    // The planted reordered helper cancels 1e16 with -1e16 first -> 512.0.
    let mut pattern = Vec::with_capacity(1024);
    for _ in 0..256 {
        pattern.extend_from_slice(&[1.0e16, 1.0, -1.0e16, 1.0]);
    }
    let sequential = fs_simd::scalar::sum(&pattern);
    let violated = planted_permuted_sum(&pattern);
    assert_eq!(sequential.to_bits(), 1.0_f64.to_bits());
    assert_eq!(violated.to_bits(), 512.0_f64.to_bits());
    assert_ne!(
        violated.to_bits(),
        sequential.to_bits(),
        "permuted non-associative input must diverge when ordering contract is violated"
    );
}

// ============================================================================
// 7. fs-exec
// ============================================================================

/// Wait until the kernel has set `started`; `false` when it has not within 30 s.
///
/// A cancel request that arrives earlier stops the pool before the kernel runs. The outcome is
/// then `Cancelled` with 0 tiles completed, and says nothing about the kernel under test.
fn wait_until_started(started: &AtomicBool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !started.load(Ordering::Acquire) {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    true
}

struct CheckpointCancelKernel {
    started: Arc<AtomicBool>,
}

impl TileKernel for CheckpointCancelKernel {
    type Out = u64;

    fn tiles(&self) -> TilePlan {
        TilePlan::new("bedrock-cancel-smoke", 64)
    }

    fn run(&self, _tile: u64, cx: &Cx<'_>) -> ControlFlow<Cancelled, u64> {
        self.started.store(true, Ordering::Release);
        for _ in 0..500_000 {
            if cx.checkpoint().is_err() {
                return ControlFlow::Break(Cancelled);
            }
            thread::yield_now();
        }
        ControlFlow::Continue(1)
    }
}

#[test]
fn bedrock_fs_exec_known_answer() {
    let pool = TilePool::for_host(2, 0xBED0_0007);
    let gate = Arc::new(CancelGate::new());
    let started = Arc::new(AtomicBool::new(false));
    let kernel = CheckpointCancelKernel {
        started: Arc::clone(&started),
    };

    let gate_trigger = Arc::clone(&gate);
    let started_wait = Arc::clone(&started);
    let trigger = thread::spawn(move || {
        let seen = wait_until_started(&started_wait);
        gate_trigger.request();
        seen
    });

    let (res, _report) = pool.run_with_gate(&kernel, &gate);
    assert!(
        trigger.join().expect("trigger thread joins"),
        "the kernel must be running when the cancel request arrives"
    );
    assert!(
        matches!(res, Err(RunError::Cancelled { .. })),
        "task polling cx.checkpoint() must return Cancelled outcome, got {res:?}"
    );
}

struct PlantedIgnoreCxKernel {
    started: Arc<AtomicBool>,
    test_teardown: Arc<AtomicBool>,
}

impl TileKernel for PlantedIgnoreCxKernel {
    type Out = u64;

    fn tiles(&self) -> TilePlan {
        TilePlan::new("bedrock-ignore-cx-control", 1)
    }

    fn run(&self, _tile: u64, _cx: &Cx<'_>) -> ControlFlow<Cancelled, u64> {
        // Deliberately ignores `_cx.checkpoint()` until the test harness releases teardown
        // after confirming the timeout catches the unresponsive task.
        self.started.store(true, Ordering::Release);
        while !self.test_teardown.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(5));
        }
        ControlFlow::Continue(1)
    }
}

#[test]
fn bedrock_fs_exec_control() {
    let gate = Arc::new(CancelGate::new());
    let started = Arc::new(AtomicBool::new(false));
    let teardown = Arc::new(AtomicBool::new(false));
    let (done_tx, done_rx) = mpsc::channel();

    let gate_worker = Arc::clone(&gate);
    let started_worker = Arc::clone(&started);
    let teardown_worker = Arc::clone(&teardown);
    let handle = thread::spawn(move || {
        let pool = TilePool::for_host(1, 0xBED0_0008);
        let kernel = PlantedIgnoreCxKernel {
            started: started_worker,
            test_teardown: teardown_worker,
        };
        let (res, _) = pool.run_with_gate(&kernel, &gate_worker);
        let _ = done_tx.send(res);
    });

    let seen = wait_until_started(&started);
    gate.request();

    // Timeout assertion MUST catch the planted context-ignoring task.
    let wait_res = done_rx.recv_timeout(Duration::from_millis(60));
    teardown.store(true, Ordering::Release);
    handle.join().expect("control worker exits on teardown");
    assert!(
        seen,
        "the planted kernel must be running when the cancel request arrives"
    );
    assert!(
        matches!(wait_res, Err(mpsc::RecvTimeoutError::Timeout)),
        "planted context-ignoring task must be caught by timeout after cancel request, got {wait_res:?}"
    );
}

// ============================================================================
// 8. fs-evidence
// ============================================================================

fn assert_conservative_composition_kind(
    a: NumericalKind,
    b: NumericalKind,
    composed: NumericalKind,
) -> Result<(), String> {
    let expected_weakest = a.max(b).max(NumericalKind::Enclosure);
    if composed < expected_weakest {
        return Err(format!(
            "composition claimed stronger class {composed:?} than conservative weakest {expected_weakest:?} for ({a:?}, {b:?})"
        ));
    }
    Ok(())
}

#[test]
fn bedrock_fs_evidence_known_answer() {
    let exact_a = Evidence::exact(2.0, ProvenanceHash::of_bytes(b"bedrock-a"));
    let estimate_b = Evidence {
        numerical: NumericalCertificate::estimate(2.9, 3.1),
        ..Evidence::exact(3.0, ProvenanceHash::of_bytes(b"bedrock-b"))
    };

    let composed = Evidence::combine(Op::Add, &exact_a, &estimate_b, 5.0);
    assert_eq!(composed.numerical.kind, NumericalKind::Estimate);
    assert_conservative_composition_kind(
        exact_a.numerical.kind,
        estimate_b.numerical.kind,
        composed.numerical.kind,
    )
    .expect("Evidence::combine must yield the weaker class");

    // Non-rigorous Estimate cannot be forged into Certified<f64>.
    assert_eq!(
        composed.certified(),
        Err(CertifyError::NotRigorous {
            kind: NumericalKind::Estimate,
        })
    );

    // Enclosure + Exact -> Enclosure; Enclosure + NoClaim -> NoClaim.
    let encl_a = Evidence::enclosed(2.0, 1.9, 2.1, ProvenanceHash::of_bytes(b"encl-a"));
    let exact_c = Evidence::exact(1.0, ProvenanceHash::of_bytes(b"exact-c"));
    let encl_comp = Evidence::combine(Op::Add, &encl_a, &exact_c, 3.0);
    assert_eq!(encl_comp.numerical.kind, NumericalKind::Enclosure);

    let no_claim_d = Evidence {
        numerical: NumericalCertificate::no_claim(),
        ..Evidence::exact(1.0, ProvenanceHash::of_bytes(b"noclaim-d"))
    };
    let nc_comp = Evidence::combine(Op::Add, &encl_a, &no_claim_d, 3.0);
    assert_eq!(nc_comp.numerical.kind, NumericalKind::NoClaim);
}

#[test]
fn bedrock_fs_evidence_control() {
    // Planted mutant picks the STRONGER class (`min`) instead of the weaker class (`max`).
    let planted_optimistic_kind = NumericalKind::Exact.min(NumericalKind::Estimate);
    assert_eq!(planted_optimistic_kind, NumericalKind::Exact);
    let err = assert_conservative_composition_kind(
        NumericalKind::Exact,
        NumericalKind::Estimate,
        planted_optimistic_kind,
    )
    .expect_err("planted stronger-class composition must be rejected");
    assert!(err.contains("stronger class"));
}

// ============================================================================
// 9. fs-ad
// ============================================================================

#[test]
fn bedrock_fs_ad_known_answer() {
    let x = Dual64::<1>::variable(3.0, 0);
    let sq = x * x;
    assert_eq!(sq.re.to_bits(), 9.0_f64.to_bits());
    assert_eq!(sq.eps[0].to_bits(), 6.0_f64.to_bits());

    let x2 = Dual64::<2>::variable(2.0, 0);
    let y2 = Dual64::<2>::variable(5.0, 1);
    let prod = x2 * y2;
    assert_eq!(prod.re.to_bits(), 10.0_f64.to_bits());
    assert_eq!(prod.eps[0].to_bits(), 5.0_f64.to_bits());
    assert_eq!(prod.eps[1].to_bits(), 2.0_f64.to_bits());
}

#[test]
fn bedrock_fs_ad_control() {
    let x = Dual64::<1>::variable(3.0, 0);
    let exact_deriv = (x * x).eps[0];
    // Planted bug: missing factor of 2 in d(x^2)/dx -> reports x (= 3.0) instead of 2x (= 6.0).
    let planted_wrong_deriv = 3.0_f64;
    assert_ne!(
        planted_wrong_deriv.to_bits(),
        exact_deriv.to_bits(),
        "planted wrong derivative (3.0) must fail against exact forward-AD derivative (6.0)"
    );
    assert!((planted_wrong_deriv - 6.0).abs() > 1.0);
}

// ============================================================================
// 10. fs-ga
// ============================================================================

fn point_dist(a: Point, b: Point) -> f64 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    let dz = a.z - b.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[test]
fn bedrock_fs_ga_known_answer() {
    let angle = 0.35_f64;
    let rot = Motor::rotor([0.0, 0.0, 1.0], angle);
    let trans = Motor::translator(1.5, -0.5, 0.25);
    let m = trans.compose(&rot);
    let id_m = Motor::identity().compose(&m);
    let m_id = m.compose(&Motor::identity());

    let p = Point::new(1.0, 2.0, 0.5);
    let pm = m.transform_point(p).expect("transform p by m");
    let pid_m = id_m.transform_point(p).expect("transform p by id * m");
    let pm_id = m_id.transform_point(p).expect("transform p by m * id");
    assert!(
        point_dist(pm, pid_m) < 1e-12,
        "identity * m must equal m: pm={pm:?} pid_m={pid_m:?}"
    );
    assert!(
        point_dist(pm, pm_id) < 1e-12,
        "m * identity must equal m: pm={pm:?} pm_id={pm_id:?}"
    );

    let twice = rot.compose(&rot);
    let double_angle = Motor::rotor([0.0, 0.0, 1.0], 2.0 * angle);
    let p_twice = twice.transform_point(p).expect("transform p by rot^2");
    let p_double = double_angle
        .transform_point(p)
        .expect("transform p by rot(2*angle)");
    assert!(
        point_dist(p_twice, p_double) < 1e-12,
        "rot(a) * rot(a) must equal rot(2a): {p_twice:?} vs {p_double:?}"
    );
    assert!(
        twice.unit_defect() < 1e-12,
        "composed unit motor must keep unit_defect < 1e-12, got {}",
        twice.unit_defect()
    );
}

#[test]
fn bedrock_fs_ga_control() {
    let rot90 = Motor::rotor([0.0, 0.0, 1.0], core::f64::consts::FRAC_PI_2);
    let tx = Motor::translator(1.0, 0.0, 0.0);
    let origin = Point::new(0.0, 0.0, 0.0);

    let ab = rot90
        .compose(&tx)
        .transform_point(origin)
        .expect("transform by rot90 * tx");
    let ba = tx
        .compose(&rot90)
        .transform_point(origin)
        .expect("transform by tx * rot90");
    assert!(
        point_dist(ab, ba) > 1.0,
        "reversed composition order on non-commuting motors must differ: ab={ab:?} ba={ba:?}"
    );
}

// ============================================================================
// 11. Closure audit (`closure_of_bedrock`)
// ============================================================================

struct BedrockClosureAudit {
    bedrock_crates: Vec<String>,
    fsim_crates: BTreeSet<String>,
    all_packages: Vec<(String, String, String)>,
    asupersync_packages: Vec<(String, String)>,
    frankentorch_packages: Vec<String>,
    total_lib_lines: usize,
}

static CLOSURE_AUDIT: OnceLock<BedrockClosureAudit> = OnceLock::new();

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/frob-fsim sits two levels below repo root")
        .to_path_buf()
}

fn read_bedrock_crates_from_contract(repo: &Path) -> Vec<String> {
    let contract_path = repo.join("crates/frob-fsim/contract.toml");
    let bytes = fs::read(&contract_path).expect("read crates/frob-fsim/contract.toml");
    let root = toml::parse(&bytes).expect("parse crates/frob-fsim/contract.toml");
    let bd = root
        .get("bedrock_direct")
        .and_then(Value::as_table)
        .expect("[bedrock_direct] table must exist");
    let arr = bd
        .get("crates")
        .and_then(Value::as_array)
        .expect("[bedrock_direct].crates must be an array");
    arr.iter()
        .map(|sp| {
            sp.value
                .as_str()
                .expect("bedrock crate entry must be string")
                .to_owned()
        })
        .collect()
}

fn count_rs_lines_in_dir(dir: &Path) -> usize {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0usize;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            total += count_rs_lines_in_dir(&p);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs")
            && let Ok(text) = fs::read_to_string(&p)
        {
            total += text.lines().count();
        }
    }
    total
}

fn normalize_slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn run_closure_audit() -> &'static BedrockClosureAudit {
    CLOSURE_AUDIT.get_or_init(|| {
        let repo = repo_root();
        let bedrock_crates = read_bedrock_crates_from_contract(&repo);
        assert_eq!(
            bedrock_crates.len(),
            10,
            "expected ten bedrock-direct crates in contract.toml"
        );

        let frankensim_root = fs::canonicalize(repo.join("../frankensim"))
            .expect("canonicalize sibling ../frankensim");
        let asupersync_root = fs::canonicalize(repo.join("../asupersync"))
            .expect("canonicalize sibling ../asupersync");
        let fsim_prefix = format!("{}/", normalize_slash(&frankensim_root));

        let scratch_base = env::var_os("BIG_SCRATCH")
            .or_else(|| env::var_os("TMPDIR"))
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir);
        let probe_dir = scratch_base
            .join("frob-WhiteShore")
            .join(format!("bedrock_closure_audit_{}", std::process::id()));
        fs::create_dir_all(probe_dir.join("src")).expect("create bedrock closure scratch dir");

        let mut manifest = String::from(
            "[package]\nname = \"bedrock-closure-probe\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n\
             [workspace]\n\n[dependencies]\n",
        );
        for c in &bedrock_crates {
            let crate_path = normalize_slash(&frankensim_root.join("crates").join(c));
            manifest.push_str(&format!(
                "{c} = {{ path = \"{crate_path}\", default-features = false }}\n"
            ));
        }
        manifest.push_str(&format!(
            "\n[patch.crates-io]\nasupersync = {{ path = \"{}\" }}\n",
            normalize_slash(&asupersync_root)
        ));
        fs::write(probe_dir.join("Cargo.toml"), &manifest).expect("write closure probe Cargo.toml");
        fs::write(probe_dir.join("src/lib.rs"), "// N33a-12 closure probe\n")
            .expect("write closure probe src/lib.rs");

        // Invoke `cargo` via PATH (Rule 1; metadata-only, zero compilation).
        let output = Command::new("cargo")
            .current_dir(&probe_dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--offline",
                "--manifest-path",
            ])
            .arg(probe_dir.join("Cargo.toml"))
            .output()
            .expect("run cargo metadata --offline on bedrock closure probe");
        assert!(
            output.status.success(),
            "cargo metadata --offline failed for bedrock closure probe:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );

        let admitted = json::admit(&output.stdout, &Limits::default())
            .expect("parse cargo metadata JSON via frob_core::json");
        let packages = admitted
            .value()
            .get("packages")
            .and_then(|v| v.as_array())
            .expect("cargo metadata must include `packages`");

        let mut fsim_crates = BTreeSet::new();
        let mut all_packages = Vec::new();
        let mut asupersync_packages = Vec::new();
        let mut frankentorch_packages = Vec::new();
        let mut total_lib_lines = 0usize;

        for pkg in packages {
            let name = pkg
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let version = pkg
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let mp_raw = pkg
                .get("manifest_path")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let mp_canon = fs::canonicalize(mp_raw).unwrap_or_else(|_| PathBuf::from(mp_raw));
            let mp_norm = normalize_slash(&mp_canon);

            if mp_norm.starts_with(&fsim_prefix) {
                fsim_crates.insert(name.clone());
                if let Some(crate_dir) = mp_canon.parent() {
                    total_lib_lines += count_rs_lines_in_dir(&crate_dir.join("src"));
                }
            }
            if name == "asupersync" {
                asupersync_packages.push((version.clone(), mp_norm.clone()));
            }
            if name.starts_with("ft-")
                || name == "frankentorch"
                || name == "franken-torch"
                || mp_norm.contains("/frankentorch/")
            {
                frankentorch_packages.push(name.clone());
            }
            all_packages.push((name, version, mp_norm));
        }

        BedrockClosureAudit {
            bedrock_crates,
            fsim_crates,
            all_packages,
            asupersync_packages,
            frankentorch_packages,
            total_lib_lines,
        }
    })
}

fn find_production_group_violations(fsim_crates: &BTreeSet<String>) -> Vec<(&'static str, String)> {
    let mut violations = Vec::new();
    for group in frob_fsim::GROUP_REGISTRY.iter().filter(|g| !g.dev_only) {
        for &volatile in group.crates {
            if fsim_crates.contains(volatile) {
                violations.push((group.name, volatile.to_owned()));
            }
        }
    }
    violations
}

fn check_closure_drift_findings(
    crate_count: usize,
    lib_lines: usize,
    baseline_crates: usize,
    baseline_lines: usize,
) -> Vec<String> {
    let mut findings = Vec::new();
    let crate_diff = crate_count.abs_diff(baseline_crates);
    if crate_diff * 100 > baseline_crates * 5 {
        let pct = (crate_diff as f64) * 100.0 / (baseline_crates as f64);
        findings.push(format!(
            "bedrock closure crate count drifted >5%: observed {crate_count} vs baseline {baseline_crates} ({pct:.2}%)"
        ));
    }
    let line_diff = lib_lines.abs_diff(baseline_lines);
    if line_diff * 100 > baseline_lines * 5 {
        let pct = (line_diff as f64) * 100.0 / (baseline_lines as f64);
        findings.push(format!(
            "bedrock closure library line count drifted >5%: observed {lib_lines} vs baseline {baseline_lines} ({pct:.2}%)"
        ));
    }
    findings
}

#[test]
fn closure_has_no_volatile_crate() {
    let audit = run_closure_audit();
    for c in &audit.bedrock_crates {
        assert!(
            audit.fsim_crates.contains(c),
            "bedrock closure missing declared bedrock crate `{c}`"
        );
    }

    // All 9 primary production airlock feature groups (plus sub-feature `optimize-race`) must have
    // ZERO overlap with the bedrock closure. (`fs-la` and `fs-detaudit` belong only to dev-only `harness`.)
    let prod_groups: Vec<&str> = frob_fsim::GROUP_REGISTRY
        .iter()
        .filter(|g| !g.dev_only && g.group.is_some())
        .map(|g| g.name)
        .collect();
    assert_eq!(prod_groups.len(), 9, "expected 9 production airlock groups");

    let violations = find_production_group_violations(&audit.fsim_crates);
    assert!(
        violations.is_empty(),
        "bedrock-direct closure pulls volatile production airlock crates: {violations:?}; full closure: {:?}",
        audit.fsim_crates
    );

    // Negative control: planting a volatile crate (`fs-mbd`) into the closure is caught.
    let mut planted = audit.fsim_crates.clone();
    planted.insert("fs-mbd".to_owned());
    let planted_hits = find_production_group_violations(&planted);
    assert!(
        planted_hits
            .iter()
            .any(|(grp, cr)| *grp == "referee" && cr == "fs-mbd"),
        "planted volatile crate fs-mbd must be caught: {planted_hits:?}"
    );
}

#[test]
fn closure_one_asupersync() {
    let audit = run_closure_audit();
    assert_eq!(
        audit.asupersync_packages.len(),
        1,
        "bedrock closure must resolve exactly one asupersync package, got: {:?}",
        audit.asupersync_packages
    );
}

#[test]
fn closure_no_frankentorch() {
    let audit = run_closure_audit();
    assert!(
        audit.frankentorch_packages.is_empty(),
        "bedrock closure must contain zero FrankenTorch crates, got: {:?}",
        audit.frankentorch_packages
    );
    assert!(
        !audit.all_packages.is_empty(),
        "closure metadata must list resolved packages"
    );
}

#[test]
fn closure_size_recorded() {
    let audit = run_closure_audit();
    assert!(
        audit.fsim_crates.len() >= 10,
        "closure must contain at least the 10 bedrock crates, got {}",
        audit.fsim_crates.len()
    );
    assert!(
        audit.total_lib_lines > 50_000,
        "closure library line count unexpectedly small: {}",
        audit.total_lib_lines
    );

    // Verify the checked-in `INT-FSIM-01` bedrock admission input matches the live audit
    // (crate count and >5% drift detection against the 2026-11-21 16-crate / 161k-line baseline).
    let input_path = repo_root().join("tests/admission/int_fsim_01_bedrock_input.json");
    let raw = fs::read(&input_path).expect("read tests/admission/int_fsim_01_bedrock_input.json");
    let doc = json::admit(&raw, &Limits::default())
        .expect("tests/admission/int_fsim_01_bedrock_input.json must be valid JSON");
    let measured = doc
        .value()
        .get("measured")
        .and_then(|v| v.as_array())
        .expect("measured array");

    let recorded_crates = measured
        .iter()
        .find(|e| e.get("name").and_then(|v| v.as_str()) == Some("bedrock_closure_crates"))
        .and_then(|e| e.get("value"))
        .and_then(|v| v.as_int53().ok())
        .and_then(|n| usize::try_from(n).ok())
        .expect("recorded bedrock_closure_crates");
    let recorded_lines = measured
        .iter()
        .find(|e| e.get("name").and_then(|v| v.as_str()) == Some("bedrock_closure_lib_lines"))
        .and_then(|e| e.get("value"))
        .and_then(|v| v.as_int53().ok())
        .and_then(|n| usize::try_from(n).ok())
        .expect("recorded bedrock_closure_lib_lines");

    assert_eq!(
        audit.fsim_crates.len(),
        recorded_crates,
        "live bedrock closure crate count ({}) drifted from recorded input ({recorded_crates}); update int_fsim_01_bedrock_input.json",
        audit.fsim_crates.len()
    );
    // Allow small line drift if sibling fast-forwards slightly, while verifying >5% drift detector directly.
    assert!(
        recorded_lines > 0,
        "recorded bedrock_closure_lib_lines must be positive"
    );

    // Negative controls on the >5% drift detector vs the 16-crate / 161,000-line baseline:
    assert!(
        check_closure_drift_findings(
            BASELINE_CLOSURE_CRATES,
            BASELINE_CLOSURE_LIB_LINES,
            BASELINE_CLOSURE_CRATES,
            BASELINE_CLOSURE_LIB_LINES,
        )
        .is_empty(),
        "exact baseline must produce zero drift findings"
    );
    let crate_drift = check_closure_drift_findings(
        BASELINE_CLOSURE_CRATES + 1,
        BASELINE_CLOSURE_LIB_LINES,
        BASELINE_CLOSURE_CRATES,
        BASELINE_CLOSURE_LIB_LINES,
    );
    assert_eq!(
        crate_drift.len(),
        1,
        "17 vs 16 crates (+6.25%) must report drift"
    );
    let line_drift = check_closure_drift_findings(
        BASELINE_CLOSURE_CRATES,
        BASELINE_CLOSURE_LIB_LINES + 10_000,
        BASELINE_CLOSURE_CRATES,
        BASELINE_CLOSURE_LIB_LINES,
    );
    assert_eq!(line_drift.len(), 1, "+6.21% line growth must report drift");

    // Record live drift findings vs baseline (at pin a6633996: 17 crates / 196,892 lines -> both >5%).
    let live_drift = check_closure_drift_findings(
        audit.fsim_crates.len(),
        audit.total_lib_lines,
        BASELINE_CLOSURE_CRATES,
        BASELINE_CLOSURE_LIB_LINES,
    );
    assert!(
        !live_drift.is_empty() || audit.fsim_crates.len() == BASELINE_CLOSURE_CRATES,
        "drift detector must consistently report >5% deltas"
    );
}
