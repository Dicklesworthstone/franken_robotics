#![deny(unsafe_code)]

//! Exact thesis ceiling calculators test suite (`N00-17`, `KA-001`, `KA-009`..`KA-016`,
//! `CX-001`, `CX-004`..`CX-008`, `GATE-TENFOLD-09`).
//!
//! Covers every named test of the `N00-17` test plan, the `std` + `frob_cert` source
//! boundary check, bare `rustc --edition 2021` standalone compilation parity, single-
//! implementation workspace source scan, report/ledger verification, and all seven
//! thesis negative controls. Never deletes scratch directories (`AGENTS.md` Rule 6).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::thesis::calc::{
    CODE_CLAIM_EXCEEDS_CEILING, CODE_COMPOSE_REMOVED_WORK, CODE_DISQUALIFIED, CODE_DOMAIN, Lever,
    MissionTime, RmtOutcome, Speedup, check_speed_claim, completion_cap, compose,
    compute_per_decision, cycle_ratio, format_decimal_rounded, format_percent_rounded,
    general_bound, max_trained_fraction, max_trained_fraction_note, paired_gain, pruning_cap,
    q_int, q_ratio, referee_coverage, residual_ceiling, restricted_mean, restricted_mean_ratio,
    step_share_ceiling, turn_cap, world_state_share,
};
use frob_conformance::thesis::report::{
    CODE_PHASE_SUM_MISMATCH, LedgerLabel, PhaseLedger, ReportError, ceilings, ceilings_from_path,
    ceilings_side_by_side,
};

#[path = "support/ka_part0_8_controls.rs"]
mod ka_part0_8_controls;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

#[test]
fn ceiling_filter_selects_all_seven_calculators_with_their_controls() {
    use frob_conformance::tiers::{Milestone, RunOptions, builtins, select_entries};

    let table = builtins::g1_table()
        .and_then(ka_part0_8_controls::extend)
        .expect("G1 ceiling table");
    let opts = RunOptions {
        filter: Some("GATE-TENFOLD-09".to_owned()),
        milestone: Milestone::M1,
        ..RunOptions::from_env()
    };
    let selected = select_entries(&table, &opts).expect("ceiling gate filter");
    let rows: Vec<_> = selected
        .entries
        .iter()
        .map(|entry| (entry.id, entry.controls))
        .collect();
    assert_eq!(
        rows,
        [
            ("ka:KA-009@host", &["NC-0665"][..]),
            ("ka:KA-010@host", &["NC-0666"][..]),
            ("ka:KA-011@host", &["NC-0667"][..]),
            ("ka:KA-012@host", &["NC-0668"][..]),
            ("ka:KA-013@host", &["NC-0669"][..]),
            ("ka:KA-015@host", &["NC-0670"][..]),
            ("ka:KA-016@host", &["NC-0671"][..]),
        ]
    );
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/frob-conformance sits two levels below workspace root")
        .to_path_buf()
}

fn fresh_scratch(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("CARGO_TARGET_TMPDIR"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n00-17")
        .join(format!("{label}-{}-{ts}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn r(num: i64, den: i64) -> frob_conformance::thesis::Q {
    q_ratio(num, den).expect("valid test rational")
}

// ---------------------------------------------------------------------------
// 1. Named unit tests from N00-17 test plan
// ---------------------------------------------------------------------------

#[test]
fn ka_009_completion() {
    let cap_12pct = completion_cap(&r(3, 25)).expect("q = 3/25");
    assert_eq!(cap_12pct, r(25, 3));
    assert_eq!(format_decimal_rounded(&cap_12pct, 2), "8.33");

    let cap_eighth = completion_cap(&r(1, 8)).expect("q = 1/8");
    assert_eq!(cap_eighth, q_int(8));
}

#[test]
fn ka_009_restricted_mean() {
    let h = q_int(8);

    // Candidate: 88 resolved at 1/2 h, 12 unresolved.
    let mut cand_records = Vec::with_capacity(100);
    for _ in 0..88 {
        cand_records.push(MissionTime {
            resolved: true,
            time: r(1, 2),
            false_certificate: false,
        });
    }
    for _ in 0..12 {
        cand_records.push(MissionTime {
            resolved: false,
            time: h.clone(),
            false_certificate: false,
        });
    }
    let cand_out = restricted_mean(&cand_records, &h).expect("candidate RMT");
    let RmtOutcome::Valid(ref cand) = cand_out else {
        panic!("expected valid candidate RMT, got {cand_out:?}");
    };
    assert_eq!(cand.rmt, r(7, 5));
    assert_eq!(cand.q, r(3, 25));
    assert_eq!(cand.n, 100);
    assert_eq!(cand.unresolved, 12);

    // Rival: 50 resolved at 5 h, 50 unresolved.
    let mut rival_records = Vec::with_capacity(100);
    for _ in 0..50 {
        rival_records.push(MissionTime {
            resolved: true,
            time: q_int(5),
            false_certificate: false,
        });
    }
    for _ in 0..50 {
        rival_records.push(MissionTime {
            resolved: false,
            time: h.clone(),
            false_certificate: false,
        });
    }
    let rival_out = restricted_mean(&rival_records, &h).expect("rival RMT");
    let RmtOutcome::Valid(ref rival) = rival_out else {
        panic!("expected valid rival RMT, got {rival_out:?}");
    };
    assert_eq!(rival.rmt, r(13, 2));

    // Ratio: 65/14 <= 25/3 = completion_cap(3/25).
    let ratio = restricted_mean_ratio(&rival_out, &cand_out).expect("ratio");
    assert_eq!(ratio, r(65, 14));
    let cap = completion_cap(&cand.q).expect("completion cap");
    assert!(ratio <= cap, "ratio {ratio} must not exceed cap {cap}");

    // A resolved record at 9 h (> H = 8 h) counts 8 h and as unresolved in q.
    let over_deadline = vec![
        MissionTime {
            resolved: true,
            time: q_int(9),
            false_certificate: false,
        },
        MissionTime {
            resolved: true,
            time: q_int(2),
            false_certificate: false,
        },
    ];
    let over_out = restricted_mean(&over_deadline, &h).expect("over-deadline RMT");
    let RmtOutcome::Valid(over_rmt) = over_out else {
        panic!("expected valid over-deadline RMT");
    };
    assert_eq!(over_rmt.rmt, q_int(5)); // (8 + 2) / 2 = 5, not (9 + 2) / 2
    assert_eq!(over_rmt.q, r(1, 2));
    assert_eq!(over_rmt.unresolved, 1);

    // One record with a false certificate disqualifies the arm and makes any ratio undefined.
    let mut bad_records = cand_records;
    bad_records[0].false_certificate = true;
    let bad_out = restricted_mean(&bad_records, &h).expect("disqualified outcome");
    assert_eq!(
        bad_out,
        RmtOutcome::Disqualified {
            false_certificates: 1,
            n: 100
        }
    );
    let ratio_err =
        restricted_mean_ratio(&rival_out, &bad_out).expect_err("disqualified ratio must refuse");
    assert_eq!(ratio_err.code, CODE_DISQUALIFIED);
}

#[test]
fn ka_010_step_share() {
    let c87 = step_share_ceiling(&r(87, 100)).expect("s=0.87");
    assert_eq!(c87, r(100, 13));
    assert_eq!(format_decimal_rounded(&c87, 2), "7.69");
    assert_ne!(
        format_decimal_rounded(&c87, 1),
        "7.8",
        "withdrawn 7.8 value must never be reproduced"
    );
    assert_eq!(format_decimal_rounded(&c87, 1), "7.7");

    let c85 = step_share_ceiling(&r(85, 100)).expect("s=0.85");
    assert_eq!(c85, r(20, 3));
    assert_eq!(format_decimal_rounded(&c85, 1), "6.7");

    let c46 = step_share_ceiling(&r(46, 100)).expect("s=0.46");
    assert_eq!(c46, r(50, 27));
    assert_eq!(format_decimal_rounded(&c46, 2), "1.85");
    assert_eq!(format_decimal_rounded(&c46, 1), "1.9");

    let c29 = step_share_ceiling(&r(29, 100)).expect("s=0.29");
    assert_eq!(c29, r(100, 71));
    assert_eq!(format_decimal_rounded(&c29, 2), "1.41");
    assert_eq!(format_decimal_rounded(&c29, 1), "1.4");
}

#[test]
fn ka_011_cycle() {
    assert_eq!(
        cycle_ratio(&q_int(360), &q_int(120)).expect("360/120"),
        q_int(3)
    );
    assert_eq!(
        cycle_ratio(&q_int(420), &q_int(120)).expect("420/120"),
        r(7, 2)
    );
    assert_eq!(
        cycle_ratio(&q_int(1800), &q_int(120)).expect("1800/120"),
        q_int(15)
    );
}

#[test]
fn ka_012_turn_cap() {
    assert_eq!(turn_cap(&q_int(300), &q_int(60)).expect("300,60"), q_int(6));
    assert_eq!(
        turn_cap(&q_int(300), &q_int(120)).expect("300,120"),
        r(7, 2)
    );

    let c410_60 = turn_cap(&q_int(410), &q_int(60)).expect("410,60");
    assert_eq!(c410_60, r(47, 6));
    assert_eq!(format_decimal_rounded(&c410_60, 2), "7.83");

    let c410_120 = turn_cap(&q_int(410), &q_int(120)).expect("410,120");
    assert_eq!(c410_120, r(53, 12));
    assert_eq!(format_decimal_rounded(&c410_120, 2), "4.42");
}

#[test]
fn ka_013_compute() {
    let c_inc = q_int(410);
    let c_train = q_int(410);
    let goal = q_int(10);

    let at_zero = compute_per_decision(&c_inc, &q_int(38), &c_train, &q_int(0)).expect("f=0");
    assert_eq!(at_zero, r(205, 19));
    assert_eq!(format_decimal_rounded(&at_zero, 2), "10.79");

    let max_f_38 = max_trained_fraction(&c_inc, &q_int(38), &c_train, &goal).expect("c=38");
    assert_eq!(max_f_38, Some(r(3, 410)));
    assert_eq!(
        format_percent_rounded(max_f_38.as_ref().expect("some"), 2),
        "0.73%"
    );

    let max_f_10 = max_trained_fraction(&c_inc, &q_int(10), &c_train, &goal).expect("c=10");
    assert_eq!(max_f_10, Some(r(31, 410)));
    assert_eq!(
        format_percent_rounded(max_f_10.as_ref().expect("some"), 2),
        "7.56%"
    );

    let max_f_41 = max_trained_fraction(&c_inc, &q_int(41), &c_train, &goal).expect("c=41");
    assert_eq!(max_f_41, Some(q_int(0)));
    assert_eq!(
        max_trained_fraction_note(&max_f_41),
        "only with no design trained"
    );
    assert_eq!(
        compute_per_decision(&c_inc, &q_int(41), &c_train, &q_int(0)).expect("c=41,f=0"),
        q_int(10)
    );

    let max_f_42 = max_trained_fraction(&c_inc, &q_int(42), &c_train, &goal).expect("c=42");
    assert_eq!(max_f_42, None);
}

#[test]
fn ka_014_general() {
    let res1 = general_bound(&r(97, 100), &Speedup::Finite(q_int(40)), &r(1, 50))
        .expect("f=0.97, r=40, h=0.02");
    assert_eq!(res1.ceiling, r(4000, 297));
    assert_eq!(format_decimal_rounded(&res1.ceiling, 2), "13.47");
    assert_eq!(res1.unremovable, r(1, 20));
    assert!(!res1.tenfold_unreachable_in_this_stage);

    let res2 =
        general_bound(&r(85, 100), &Speedup::Infinite, &q_int(0)).expect("f=0.85, r=inf, h=0");
    assert_eq!(res2.ceiling, r(20, 3));
    assert_eq!(res2.unremovable, r(3, 20));
    assert!(res2.tenfold_unreachable_in_this_stage);
}

#[test]
fn ka_014_boundary() {
    let res =
        general_bound(&r(23, 25), &Speedup::Infinite, &r(1, 50)).expect("f=23/25, r=inf, h=1/50");
    assert_eq!(res.ceiling, q_int(10));
    assert_eq!(res.unremovable, r(1, 10));
    assert!(
        !res.tenfold_unreachable_in_this_stage,
        "exact boundary u = 1/10 reaches 10 exactly"
    );
}

#[test]
fn ka_015_pruning() {
    let cap = pruning_cap(&r(4, 25)).expect("p = 4/25");
    assert_eq!(cap, r(25, 21));
    assert_eq!(format_decimal_rounded(&cap, 2), "1.19");
}

#[test]
fn ka_016_paired() {
    let g70 = paired_gain(&r(7, 10)).expect("rho=0.7");
    assert_eq!(g70, r(100, 51));
    assert_eq!(format_decimal_rounded(&g70, 2), "1.96");

    let g82 = paired_gain(&r(41, 50)).expect("rho=0.82");
    assert_eq!(g82, r(2500, 819));
    assert_eq!(format_decimal_rounded(&g82, 2), "3.05");

    let g95 = paired_gain(&r(19, 20)).expect("rho=0.95");
    assert_eq!(g95, r(400, 39));
    assert_eq!(format_decimal_rounded(&g95, 2), "10.26");
}

#[test]
fn ka_001_residual() {
    let ceil = residual_ceiling(&q_int(8428), &q_int(5757)).expect("8428/5757");
    assert_eq!(ceil, r(8428, 5757));
    assert_eq!(format_decimal_rounded(&ceil, 4), "1.4640");
    assert_eq!(format_decimal_rounded(&ceil, 2), "1.46");
    assert_ne!(
        format_decimal_rounded(&ceil, 2),
        "1.43",
        "reconciliation pin: 1.46, not 1.43"
    );

    // KA-001 control: a claimed ratio above the computed ceiling is refused before locking.
    let err = check_speed_claim(&q_int(10), &ceil).expect_err("10x claim must be refused");
    assert_eq!(err.code, CODE_CLAIM_EXCEEDS_CEILING);
    assert!(check_speed_claim(&r(1345, 1000), &ceil).is_ok());
}

#[test]
fn order_rule() {
    // Smallest case: 100 candidates of 10 s (1,000 s total); pruning removes 90 (10x);
    // the 10 survivors accelerate by 2x -> 1,000 / 50 = 20.
    let valid_levers = vec![
        Lever {
            name: "prune-90pct".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(10)),
            removes_work: true,
            measured_on_removed_work: false,
        },
        Lever {
            name: "survivor-speedup-2x".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(2)),
            removes_work: false,
            measured_on_removed_work: false,
        },
    ];
    let composed = compose(&valid_levers).expect("valid ordered composition");
    assert_eq!(composed, q_int(20));

    // Invalid composition: multiplying 10x pruning by 5x speedup measured on the full unpruned set.
    let invalid_levers = vec![
        Lever {
            name: "prune-90pct".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(10)),
            removes_work: true,
            measured_on_removed_work: false,
        },
        Lever {
            name: "full-set-gpu-5x".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(5)),
            removes_work: false,
            measured_on_removed_work: true,
        },
    ];
    let err = compose(&invalid_levers).expect_err("10x * 5x on removed work must be refused");
    assert_eq!(err.code, CODE_COMPOSE_REMOVED_WORK);
    assert_eq!(err.calculator, "compose");
}

#[test]
fn scale_share() {
    let device_24gb: u64 = 24_000_000_000;
    let (q_lo, q_hi) = world_state_share(8_192, (20_000, 53_000), device_24gb).expect("quadruped");
    assert_eq!(q_lo, r(64, 9_375));
    assert_eq!(q_hi, r(848, 46_875));
    assert_eq!(format_percent_rounded(&q_lo, 2), "0.68%");
    assert_eq!(format_percent_rounded(&q_hi, 2), "1.81%");
    assert_eq!(format_percent_rounded(&q_lo, 1), "0.7%");

    let (h_lo, h_hi) = world_state_share(4_096, (56_000, 180_000), device_24gb).expect("humanoid");
    assert_eq!(h_lo, r(448, 46_875));
    assert_eq!(h_hi, r(96, 3_125));
    assert_eq!(format_percent_rounded(&h_lo, 2), "0.96%");
    assert_eq!(format_percent_rounded(&h_hi, 2), "3.07%");
    assert_eq!(format_percent_rounded(&h_hi, 1), "3.1%");
    // Reconciliation pin: 0.7-3.1%, not 1-1.5%.
    assert_ne!(format_percent_rounded(&h_hi, 1), "1.5%");
}

#[test]
fn scale_referee() {
    let rt = (r(1, 5), q_int(1));

    let (hum_lo, hum_hi) = referee_coverage(24, (&rt.0, &rt.1), &q_int(3_400)).expect("3400");
    assert_eq!(hum_lo, r(3, 2_125));
    assert_eq!(hum_hi, r(3, 425));
    assert_eq!(format_percent_rounded(&hum_lo, 2), "0.14%");
    assert_eq!(format_percent_rounded(&hum_hi, 2), "0.71%");

    let (quad_lo, quad_hi) = referee_coverage(24, (&rt.0, &rt.1), &q_int(4_000)).expect("4000");
    assert_eq!(quad_lo, r(3, 2_500));
    assert_eq!(quad_hi, r(3, 500));
    assert_eq!(format_percent_rounded(&quad_lo, 2), "0.12%");
    assert_eq!(format_percent_rounded(&quad_hi, 1), "0.6%");

    let (low_lo, low_hi) = referee_coverage(24, (&rt.0, &rt.1), &q_int(1_000)).expect("1000");
    assert_eq!(low_lo, r(3, 625));
    assert_eq!(low_hi, r(3, 125));
    assert_eq!(format_percent_rounded(&low_lo, 2), "0.48%");
    assert_eq!(format_percent_rounded(&low_hi, 1), "2.4%");
}

#[test]
fn domain() {
    let err_s = step_share_ceiling(&q_int(1)).expect_err("s = 1 refused");
    assert_eq!(err_s.code, CODE_DOMAIN);
    assert_eq!(err_s.calculator, "step_share_ceiling");

    let err_q = completion_cap(&q_int(0)).expect_err("q = 0 refused");
    assert_eq!(err_q.code, CODE_DOMAIN);
    assert_eq!(err_q.calculator, "completion_cap");

    let err_rho = paired_gain(&q_int(1)).expect_err("rho = 1 refused");
    assert_eq!(err_rho.code, CODE_DOMAIN);
    assert_eq!(err_rho.calculator, "paired_gain");

    let err_rho_neg = paired_gain(&q_int(-1)).expect_err("rho = -1 refused");
    assert_eq!(err_rho_neg.calculator, "paired_gain");

    let err_p = pruning_cap(&q_int(1)).expect_err("p = 1 refused");
    assert_eq!(err_p.calculator, "pruning_cap");

    let err_turn = turn_cap(&q_int(300), &q_int(0)).expect_err("t = 0 refused");
    assert_eq!(err_turn.calculator, "turn_cap");

    let err_res = residual_ceiling(&q_int(100), &q_int(101)).expect_err("untouched > total");
    assert_eq!(err_res.calculator, "residual_ceiling");

    let err_gb = general_bound(&q_int(1), &Speedup::Infinite, &q_int(0))
        .expect_err("f=1, r=inf, h=0 refused");
    assert_eq!(err_gb.calculator, "general_bound");

    let err_rmt = restricted_mean(&[], &q_int(8)).expect_err("empty records refused");
    assert_eq!(err_rmt.calculator, "restricted_mean");
}

// ---------------------------------------------------------------------------
// 2. Source boundary and bare-rustc tests (N00-17 AC7)
// ---------------------------------------------------------------------------

fn strip_comments_preserving_lines(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut in_str = false;
    let mut block_depth = 0usize;
    while i < bytes.len() {
        if block_depth > 0 {
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                block_depth += 1;
                i += 2;
            } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
            } else {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        if in_str {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                in_str = false;
            } else if bytes[i] == b'\n' {
                out.push('\n');
            }
            i += 1;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            block_depth = 1;
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            in_str = true;
            out.push(' ');
            i += 1;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn audit_calc_imports(source: &str) -> Vec<String> {
    let allowed = ["std", "core", "crate", "super", "self", "frob_cert"];
    let stripped = strip_comments_preserving_lines(source);
    let mut std_submods: Vec<String> = Vec::new();
    let mut findings = Vec::new();
    for (idx, line) in stripped.lines().enumerate() {
        let ln = idx + 1;
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("extern crate ") {
            let root = rest
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if !allowed.contains(&root) {
                findings.push(format!("line {ln}: forbidden extern crate `{root}`"));
            }
        }
        if let Some(rest) = trimmed.strip_prefix("use ") {
            let clean = rest.trim_start_matches("::");
            let root = clean
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if !root.is_empty() && !allowed.contains(&root) {
                findings.push(format!("line {ln}: forbidden use root `{root}`"));
            } else if matches!(root, "std" | "core" | "frob_cert") {
                // Record leaf module imported from std/core/frob_cert (e.g. `use std::fmt;`).
                let path_no_semi = clean.trim_end_matches(';').trim();
                if let Some(leaf) = path_no_semi.rsplit("::").next() {
                    let ident = leaf
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .next()
                        .unwrap_or("");
                    if !ident.is_empty()
                        && ident.as_bytes()[0].is_ascii_lowercase()
                        && !std_submods.iter().any(|s| s == ident)
                    {
                        std_submods.push(ident.to_owned());
                    }
                }
            }
        }
        // Check explicit path roots `foo::bar` where `foo` is lowercase crate root.
        let bytes = trimmed.as_bytes();
        let mut i = 0usize;
        while i + 2 < bytes.len() {
            if bytes[i] == b':' && bytes[i + 1] == b':' {
                let mut start = i;
                while start > 0
                    && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
                {
                    start -= 1;
                }
                let before_ident = start == 0
                    || !(bytes[start - 1] == b':'
                        || bytes[start - 1] == b'.'
                        || bytes[start - 1].is_ascii_alphanumeric()
                        || bytes[start - 1] == b'_');
                if before_ident && start < i {
                    let root = &trimmed[start..i];
                    let first = root.as_bytes()[0];
                    if first.is_ascii_lowercase()
                        && !allowed.contains(&root)
                        && !std_submods.iter().any(|s| s == root)
                    {
                        findings.push(format!("line {ln}: forbidden path root `{root}::`"));
                    }
                }
                i += 2;
                continue;
            }
            i += 1;
        }
        // Also forbid floating-point primitives inside calc.rs.
        for tok in trimmed.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
            if matches!(tok, "f32" | "f64") {
                findings.push(format!("line {ln}: forbidden float type `{tok}`"));
            }
        }
    }
    findings
}

#[test]
fn calc_imports_std_and_frob_cert_only() {
    let calc_path = repo_root().join("crates/frob-conformance/src/thesis/calc.rs");
    let src = fs::read_to_string(&calc_path).expect("read src/thesis/calc.rs");
    let clean = audit_calc_imports(&src);
    assert!(
        clean.is_empty(),
        "src/thesis/calc.rs violated std/frob_cert-only boundary:\n{}",
        clean.join("\n")
    );

    // Planted negative control: adding `use num_rational::Ratio;` must fail naming the line.
    let planted = format!("{src}\nuse num_rational::Ratio;\n");
    let planted_line = planted.lines().count();
    let caught = audit_calc_imports(&planted);
    assert!(
        caught
            .iter()
            .any(|f| f.contains(&format!("line {planted_line}")) && f.contains("num_rational")),
        "planted `use num_rational::Ratio;` must be caught naming line {planted_line}, got {caught:?}"
    );
}

#[test]
fn calc_builds_with_bare_rustc() {
    let root = repo_root();
    let scratch = fresh_scratch("bare-rustc");
    let cert_src = root.join("crates/frob-cert/src");
    let calc_src = root.join("crates/frob-conformance/src/thesis/calc.rs");

    // Step 1: compile minimal frob_cert rlib from the auditor's three arithmetic files only.
    let cert_root_rs = scratch.join("frob_cert_root.rs");
    let cert_root_code = format!(
        "#![forbid(unsafe_code)]\n\
         #[path = {:?}]\npub mod limits;\n\
         #[path = {:?}]\npub mod bigint;\n\
         #[path = {:?}]\npub mod rational;\n",
        cert_src.join("limits.rs"),
        cert_src.join("bigint.rs"),
        cert_src.join("rational.rs"),
    );
    fs::write(&cert_root_rs, cert_root_code).expect("write frob_cert_root.rs");
    let cert_rlib = scratch.join("libfrob_cert.rlib");
    let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let cert_out = Command::new(&rustc)
        .args([
            "--edition",
            "2021",
            "--crate-type",
            "lib",
            "--crate-name",
            "frob_cert",
        ])
        .arg(&cert_root_rs)
        .arg("-o")
        .arg(&cert_rlib)
        .output()
        .expect("invoke bare rustc for frob_cert");
    assert!(
        cert_out.status.success(),
        "bare rustc failed on frob_cert arithmetic files:\n{}",
        String::from_utf8_lossy(&cert_out.stderr)
    );

    // Step 2: compile scratch library root including src/thesis/calc.rs by #[path].
    let calc_lib_rs = scratch.join("thesis_calc_lib.rs");
    let calc_lib_code = format!("#[path = {:?}]\npub mod calc;\n", calc_src,);
    fs::write(&calc_lib_rs, calc_lib_code).expect("write thesis_calc_lib.rs");
    let calc_rlib = scratch.join("libthesis_calc.rlib");
    let lib_out = Command::new(&rustc)
        .args([
            "--edition",
            "2021",
            "--crate-type",
            "lib",
            "--crate-name",
            "thesis_calc",
        ])
        .arg("--extern")
        .arg(format!("frob_cert={}", cert_rlib.display()))
        .arg(&calc_lib_rs)
        .arg("-o")
        .arg(&calc_rlib)
        .output()
        .expect("invoke bare rustc for thesis_calc lib");
    assert!(
        lib_out.status.success(),
        "bare rustc --edition 2021 failed on src/thesis/calc.rs:\n{}",
        String::from_utf8_lossy(&lib_out.stderr)
    );

    // Step 3: build and run a tiny driver comparing ka013_compute and ka014_general outputs
    // against the workspace crate build's exact outputs.
    let driver_rs = scratch.join("driver.rs");
    fs::write(
        &driver_rs,
        r#"
use thesis_calc::calc::{
    Speedup, compute_per_decision, general_bound, max_trained_fraction, q_int, q_ratio,
};

fn main() {
    let c_inc = q_int(410);
    let c_train = q_int(410);
    let goal = q_int(10);
    let k13 = compute_per_decision(&c_inc, &q_int(38), &c_train, &q_int(0)).unwrap();
    let k13_f = max_trained_fraction(&c_inc, &q_int(38), &c_train, &goal)
        .unwrap()
        .unwrap();
    let k14 = general_bound(
        &q_ratio(97, 100).unwrap(),
        &Speedup::Finite(q_int(40)),
        &q_ratio(1, 50).unwrap(),
    )
    .unwrap();
    let k14_inf = general_bound(
        &q_ratio(85, 100).unwrap(),
        &Speedup::Infinite,
        &q_int(0),
    )
    .unwrap();
    println!(
        "{}|{}|{}|{}|{}|{}",
        k13.to_slash_string(),
        k13_f.to_slash_string(),
        k14.ceiling.to_slash_string(),
        k14.tenfold_unreachable_in_this_stage,
        k14_inf.ceiling.to_slash_string(),
        k14_inf.tenfold_unreachable_in_this_stage,
    );
}
"#,
    )
    .expect("write bare rustc driver");
    let driver_bin = scratch.join("driver_bin");
    let drv_build = Command::new(&rustc)
        .args(["--edition", "2021", "--crate-type", "bin"])
        .arg("-L")
        .arg(format!("dependency={}", scratch.display()))
        .arg("--extern")
        .arg(format!("frob_cert={}", cert_rlib.display()))
        .arg("--extern")
        .arg(format!("thesis_calc={}", calc_rlib.display()))
        .arg(&driver_rs)
        .arg("-o")
        .arg(&driver_bin)
        .output()
        .expect("compile bare rustc driver");
    assert!(
        drv_build.status.success(),
        "bare rustc driver failed:\n{}",
        String::from_utf8_lossy(&drv_build.stderr)
    );

    let run = Command::new(&driver_bin)
        .output()
        .expect("run bare rustc driver");
    assert!(run.status.success(), "bare driver exited non-zero");
    let bare_stdout = String::from_utf8_lossy(&run.stdout).trim().to_owned();

    // Compute identical values via the workspace crate build.
    let ws_k13 = compute_per_decision(&q_int(410), &q_int(38), &q_int(410), &q_int(0)).unwrap();
    let ws_k13_f = max_trained_fraction(&q_int(410), &q_int(38), &q_int(410), &q_int(10))
        .unwrap()
        .unwrap();
    let ws_k14 = general_bound(&r(97, 100), &Speedup::Finite(q_int(40)), &r(1, 50)).unwrap();
    let ws_k14_inf = general_bound(&r(85, 100), &Speedup::Infinite, &q_int(0)).unwrap();
    let ws_stdout = format!(
        "{}|{}|{}|{}|{}|{}",
        ws_k13.to_slash_string(),
        ws_k13_f.to_slash_string(),
        ws_k14.ceiling.to_slash_string(),
        ws_k14.tenfold_unreachable_in_this_stage,
        ws_k14_inf.ceiling.to_slash_string(),
        ws_k14_inf.tenfold_unreachable_in_this_stage,
    );

    assert_eq!(bare_stdout, ws_stdout);
    assert_eq!(bare_stdout, "205/19|3/410|4000/297|false|20/3|true");
}

// ---------------------------------------------------------------------------
// 3. Single-implementation workspace source scan (N00-17 AC5)
// ---------------------------------------------------------------------------

fn walk_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            if p.file_name().and_then(|s| s.to_str()) == Some("target") {
                continue;
            }
            walk_rs_files(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

fn scan_duplicate_general_bound(root: &Path, files: &[PathBuf]) -> Vec<String> {
    let mut hits = Vec::new();
    for p in files {
        let rel = p
            .strip_prefix(root)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/");
        if rel == "crates/frob-conformance/src/thesis/calc.rs"
            || rel == "crates/frob-conformance/tests/thesis_arithmetic.rs"
        {
            continue;
        }
        let Ok(src) = fs::read_to_string(p) else {
            continue;
        };
        let stripped = strip_comments_preserving_lines(&src);
        for (idx, line) in stripped.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.contains("fn general_bound(")
                || trimmed.replace(' ', "").contains("1.0/(1.0-f+f/r+h)")
                || trimmed.replace(' ', "").contains("1/(1-f+f/r+h)")
            {
                hits.push(format!(
                    "{rel}:{}: duplicate general_bound formula",
                    idx + 1
                ));
            }
        }
    }
    hits
}

#[test]
fn single_implementation_source_scan() {
    let root = repo_root();
    let mut files = Vec::new();
    walk_rs_files(&root.join("crates"), &mut files);
    let hits = scan_duplicate_general_bound(&root, &files);
    assert!(
        hits.is_empty(),
        "found duplicate general_bound implementation outside src/thesis/calc.rs:\n{}",
        hits.join("\n")
    );

    // Planted negative control: a copy of `fn general_bound` in a scratch file must be caught.
    let scratch = fresh_scratch("dup-scan");
    let bad_file = scratch.join("dup_ceiling.rs");
    fs::write(
        &bad_file,
        "pub fn general_bound(f: f64, r: f64, h: f64) -> f64 { 1.0 / (1.0 - f + f / r + h) }\n",
    )
    .expect("write planted duplicate");
    let planted_hits = scan_duplicate_general_bound(&scratch, &[bad_file]);
    assert!(
        !planted_hits.is_empty(),
        "planted duplicate general_bound must be detected"
    );
}

// ---------------------------------------------------------------------------
// 4. Phase ledger report, side-by-side comparison, and phase-sum refusal (AC3, AC6)
// ---------------------------------------------------------------------------

#[test]
fn report_published_measured_and_phase_sum_refusal() {
    let root = repo_root();
    let pub_path = root.join("crates/frob-conformance/fixtures/thesis/published_ledger.json");
    let meas_path =
        root.join("crates/frob-conformance/fixtures/thesis/synthetic_measured_ledger.json");

    let pub_rep = ceilings_from_path(&pub_path).expect("published ledger report");
    assert_eq!(pub_rep.label, LedgerLabel::Published);
    assert_eq!(pub_rep.ceilings.len(), 9);
    assert_eq!(pub_rep.phase_sum_us, 1_000_000);
    assert_eq!(pub_rep.wall_clock_us, 1_000_000);
    assert!(
        pub_rep
            .denominator_notice
            .contains("may not be cited as a denominator once a measured ledger exists")
    );
    assert!(
        pub_rep
            .ceilings
            .iter()
            .all(|c| !c.binding_quantity.is_empty())
    );

    // Verify published fixture matches exact known answers.
    fn find<'a>(
        rep: &'a frob_conformance::thesis::ThesisCeilingsReport,
        name: &str,
    ) -> &'a frob_conformance::thesis::CeilingEntry {
        rep.ceilings
            .iter()
            .find(|c| c.calculator == name)
            .expect("ceiling present")
    }
    assert_eq!(find(&pub_rep, "completion_cap").rational, r(25, 3));
    assert_eq!(find(&pub_rep, "step_share_ceiling").rational, r(100, 13));
    assert_eq!(find(&pub_rep, "cycle_ratio").rational, q_int(3));
    assert_eq!(find(&pub_rep, "turn_cap").rational, q_int(6));
    assert_eq!(find(&pub_rep, "compute_per_decision").rational, r(205, 19));
    assert_eq!(find(&pub_rep, "general_bound").rational, r(4000, 297));
    assert_eq!(find(&pub_rep, "pruning_cap").rational, r(25, 21));
    assert_eq!(find(&pub_rep, "paired_gain").rational, r(100, 51));

    let meas_rep = ceilings_from_path(&meas_path).expect("synthetic measured ledger report");
    assert_eq!(meas_rep.label, LedgerLabel::Measured);
    assert_eq!(meas_rep.fixture_kind, "synthetic");
    assert_eq!(find(&meas_rep, "residual_ceiling").rational, r(8428, 5757));
    assert_eq!(find(&meas_rep, "general_bound").rational, r(20, 3));
    assert_eq!(
        find(&meas_rep, "general_bound").tenfold_unreachable_in_this_stage,
        Some(true)
    );
    assert_eq!(meas_rep.binding_ceiling, "pruning_cap");
    assert_eq!(meas_rep.binding_quantity, "trivial-failure share");

    // Side-by-side comparison prints both labels and emits deterministic canonical JSON.
    let cmp = ceilings_side_by_side(&pub_path, &meas_path).expect("side-by-side report");
    let human = cmp.to_human_table();
    assert!(human.contains("published") && human.contains("measured"));
    let json1 = cmp.to_canonical_json().expect("canon json 1");
    let json2 = cmp.to_canonical_json().expect("canon json 2");
    assert_eq!(json1.as_bytes(), json2.as_bytes(), "D0 byte-identical JSON");

    // Planted bad ledger: phases do not sum to wall_clock_us -> refused.
    let raw = fs::read_to_string(&meas_path).expect("read measured fixture");
    let bad = raw.replace("\"wall_clock_us\": 842800", "\"wall_clock_us\": 900000");
    let err = PhaseLedger::parse_bytes(bad.as_bytes())
        .and_then(|l| ceilings(&l))
        .expect_err("mismatched phase sum must be refused");
    assert_eq!(err.code(), CODE_PHASE_SUM_MISMATCH);
    assert!(matches!(
        err,
        ReportError::PhaseSumMismatch {
            wall_clock_us: 900_000,
            phase_sum_us: 842_800
        }
    ));
}

// ---------------------------------------------------------------------------
// 5. All seven thesis negative controls (N00-17 Known answers & negative controls)
// ---------------------------------------------------------------------------

#[test]
fn negative_controls_all_seven_defects_caught() {
    // 1. Dropping censored missions produces a ratio above 1/q (caught by RMT + completion_cap).
    let h = q_int(8);
    let mut cand = Vec::new();
    for _ in 0..88 {
        cand.push(MissionTime {
            resolved: true,
            time: r(1, 2),
            false_certificate: false,
        });
    }
    for _ in 0..12 {
        cand.push(MissionTime {
            resolved: false,
            time: h.clone(),
            false_certificate: false,
        });
    }
    let mut rival = Vec::new();
    for _ in 0..100 {
        rival.push(MissionTime {
            resolved: false,
            time: h.clone(),
            false_certificate: false,
        });
    }
    let cand_rmt = restricted_mean(&cand, &h).unwrap();
    let rival_rmt = restricted_mean(&rival, &h).unwrap();
    let true_ratio = restricted_mean_ratio(&rival_rmt, &cand_rmt).unwrap();
    let cap = completion_cap(&r(3, 25)).unwrap();
    let dropped_censored_ratio = q_int(8).div(&r(1, 2)).unwrap(); // 16 > 25/3
    assert!(true_ratio <= cap);
    assert!(dropped_censored_ratio > cap);

    // 2. Ignoring overhead h in 1/(1 - f) overstates general_bound.
    let with_h = general_bound(&r(97, 100), &Speedup::Infinite, &r(1, 50)).unwrap();
    let without_h = general_bound(&r(97, 100), &Speedup::Infinite, &q_int(0)).unwrap();
    assert_eq!(with_h.ceiling, q_int(20));
    assert_eq!(without_h.ceiling, r(100, 3));
    assert_ne!(with_h.ceiling, without_h.ceiling);

    // 3. Multiplying composed factors on removed work is refused by compose().
    let bad_compose = compose(&[
        Lever {
            name: "prune".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(10)),
            removes_work: true,
            measured_on_removed_work: false,
        },
        Lever {
            name: "removed-gpu".to_owned(),
            fraction_of_remaining: q_int(1),
            speedup: Speedup::Finite(q_int(5)),
            removes_work: false,
            measured_on_removed_work: true,
        },
    ]);
    assert!(bad_compose.is_err());

    // 4. Rounding 100/13 to 7.8 (withdrawn value) is caught.
    let s87 = step_share_ceiling(&r(87, 100)).unwrap();
    assert_ne!(format_decimal_rounded(&s87, 1), "7.8");

    // 5. Omitting agent latency in turn_cap numerator gives T_tr/t = 5 instead of (T_tr + t)/t = 6.
    assert_eq!(turn_cap(&q_int(300), &q_int(60)).unwrap(), q_int(6));
    assert_ne!(turn_cap(&q_int(300), &q_int(60)).unwrap(), q_int(5));

    // 6. Ignoring cheap rung c in compute_per_decision claims unbounded gain at f = 0,
    //    whereas exact calculator returns 205/19 and refuses c = 0, f = 0.
    assert_eq!(
        compute_per_decision(&q_int(410), &q_int(38), &q_int(410), &q_int(0)).unwrap(),
        r(205, 19)
    );
    assert!(compute_per_decision(&q_int(410), &q_int(0), &q_int(410), &q_int(0)).is_err());

    // 7. Using 1/(1 - rho) instead of 1/(1 - rho^2) gives 10/3 != 100/51 at rho = 7/10.
    assert_eq!(paired_gain(&r(7, 10)).unwrap(), r(100, 51));
    assert_ne!(paired_gain(&r(7, 10)).unwrap(), r(10, 3));
}
