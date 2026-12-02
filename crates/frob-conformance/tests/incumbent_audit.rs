#![deny(unsafe_code)]

//! Unit and conformance tests for the incumbent capability register and prior-art list
//! (`N00-13`, §1 preamble, §1.1, §1.4, `GATE-TENFOLD-01`).
//!
//! Covers all eight named tests of the `N00-13` test plan plus every known-answer arithmetic pin
//! and negative control:
//! - `twenty_one_rows`
//! - `sources_resolve`
//! - `figure_by_eye_has_uncertainty`
//! - `mixed_batch_ratio_is_0_86`
//! - `codesign_saving_67_4_percent_is_3_07x`
//! - `contradicted_row_lists_bound_identifiers`
//! - `status_needs_m0_record`
//! - `prior_art_topic_presented_as_new_is_flagged`
//!
//! Honors `FROB_INCUMBENT_AUDIT_ROOT` (and optional `FROB_INCUMBENT_EXTRA_FIGURE_CITATION`)
//! so `scripts/e2e/incumbent_audit.sh` can exercise planted negative controls on scratch trees.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use frob_conformance::incumbent_audit::{
    self, AuditErrorCode, AuditStatus, HowRead, INCUMBENT_AUDIT_REL, INCUMBENT_AUDIT_SCHEMA,
    IncumbentAudit, PriorArtId, REQUIRED_BINDS, prior_art,
};
use frob_core::registry::sources;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn audit_root() -> PathBuf {
    std::env::var_os("FROB_INCUMBENT_AUDIT_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(repo_root)
}

fn load_live_audit() -> IncumbentAudit {
    let path = audit_root().join(INCUMBENT_AUDIT_REL);
    incumbent_audit::load(&path).expect("incumbent_audit.toml must load cleanly")
}

#[test]
fn twenty_one_rows() {
    let audit = load_live_audit();
    assert_eq!(audit.schema, INCUMBENT_AUDIT_SCHEMA);
    assert_eq!(
        audit.capabilities.len(),
        21,
        "incumbent_audit.toml must hold exactly 21 capability rows"
    );

    let expected_ids: Vec<String> = (1..=21).map(|i| format!("IA-{i:02}")).collect();
    let actual_ids: Vec<String> = audit.capabilities.iter().map(|c| c.id.clone()).collect();
    assert_eq!(actual_ids, expected_ids);

    let mut all_binds: BTreeSet<&str> = BTreeSet::new();
    for cap in &audit.capabilities {
        assert_eq!(
            cap.status,
            AuditStatus::Documented,
            "{} must read status = documented when N00-13 closes",
            cap.id
        );
        assert!(
            cap.m0_record.is_empty(),
            "{} must have empty m0_record while status = documented",
            cap.id
        );
        assert!(!cap.binds.is_empty(), "{} must name what it binds", cap.id);
        for b in &cap.binds {
            all_binds.insert(b.as_str());
        }
    }

    for &req in REQUIRED_BINDS {
        assert!(
            all_binds.contains(req),
            "required bound identifier `{req}` must appear in at least one row's `binds`"
        );
    }

    let counts = audit.status_counts();
    assert_eq!(counts.documented, 21);
    assert_eq!(counts.reproduced_at_m0, 0);
    assert_eq!(counts.contradicted_at_m0, 0);
    assert_eq!(counts.not_executable, 0);
    assert_eq!(counts.total(), 21);

    assert!(
        audit.prior_art.len() >= 12,
        "prior_art list must record all topics already solved elsewhere"
    );

    // Consistency check on representative cited figures + optional E2E planted figure citation.
    let mut citations: Vec<(&str, &str)> = vec![
        ("GATE-TENFOLD-01", "FIG-IA01-QUAD-1GPU-410S"),
        ("GATE-TENFOLD-01", "FIG-IA02-G1-FLAT-2_55M"),
        ("N11", "FIG-IA04-MIXED-86K"),
        ("N11", "FIG-IA04-MIXED-RATIO-0_86"),
        ("GOAL-40", "FIG-IA19-SHARE-3_07X"),
        ("GOAL-40", "FIG-IA20-CANDIDATE-30GPUMIN"),
    ];
    let extra_env = std::env::var("FROB_INCUMBENT_EXTRA_FIGURE_CITATION").ok();
    if let Some(ref extra_fig) = extra_env
        && !extra_fig.trim().is_empty()
    {
        citations.push(("E2E-PLANTED-CITATION", extra_fig.trim()));
    }
    let findings = audit.check_figure_citations(&citations);
    assert!(
        findings.is_empty(),
        "all cited figures must resolve uniquely in incumbent_audit.toml, got: {findings:?}"
    );
}

#[test]
fn sources_resolve() {
    let audit = load_live_audit();
    let sources_path = audit_root().join("registries/sources.toml");
    let source_reg =
        sources::load(&sources_path).expect("registries/sources.toml must load cleanly");

    audit
        .verify_sources(&source_reg)
        .expect("every source key in incumbent_audit.toml must resolve in registries/sources.toml");

    // Verify round-4 slice S-32 note: NAB-13 sources cited by IA rows all resolve live.
    for key in [
        "SRC-PUB-062", // Rudin et al.
        "SRC-PUB-069", // arXiv 2510.25850
        "SRC-PUB-092", // arXiv 2505.21665
        "SRC-PUB-093", // arXiv 2606.07424
        "SRC-PUB-129", // arXiv 2603.13616
        "SRC-PUB-130", // arXiv 2503.10966
        "SRC-PUB-166", // RoboBenchMart
        "SRC-PUB-167", // MarketGen
    ] {
        assert!(
            source_reg.get(key).is_some(),
            "NAB-13 source `{key}` cited by N00-13 must resolve in registries/sources.toml"
        );
    }
}

#[test]
fn figure_by_eye_has_uncertainty() {
    let audit = load_live_audit();

    let mut by_eye_count = 0usize;
    for cap in &audit.capabilities {
        for fig in &cap.figures {
            if fig.how_read == HowRead::FigureByEye {
                by_eye_count += 1;
                assert!(
                    !fig.uncertainty.trim().is_empty(),
                    "{} figure `{}` read figure-by-eye must carry stated uncertainty",
                    cap.id,
                    fig.id
                );
            }
        }
    }
    assert!(
        by_eye_count >= 1,
        "IA-01 must contain figure-by-eye measurements with stated uncertainty"
    );

    let (cap_410, fig_410) = audit
        .resolve_figure("FIG-IA01-QUAD-1GPU-410S")
        .expect("410 s training-speed figure must exist");
    assert_eq!(cap_410.id, "IA-01");
    assert_eq!(fig_410.value, "410");
    assert_eq!(fig_410.unit, "s");
    assert_eq!(fig_410.how_read, HowRead::FigureByEye);
    assert_eq!(fig_410.uncertainty, "± 20 s");

    // Negative control: a figure-by-eye entry without stated uncertainty must fail to load.
    let bad = r#"schema = "frob.incumbent-audit/1"

[[incumbent_capability]]
id = "IA-01"
capability = "Training speed"
documented = "About 410 s on one RTX 4090"
sources = ["SRC-PUB-016"]
versions = ["MuJoCo Playground"]
how_read = "figure-by-eye"
consequence = "Parity requirement"
binds = ["GATE-TENFOLD-01"]
status = "documented"
m0_record = ""
figures = [
  { id = "FIG-BAD-NO-UNC", name = "Quadruped training", value = "410", unit = "s", hardware = "1x RTX 4090", source = "SRC-PUB-016", how_read = "figure-by-eye", uncertainty = "" }
]
"#;
    let err = incumbent_audit::parse_str(bad, "bad_by_eye.toml")
        .expect_err("figure-by-eye with empty uncertainty must fail to load");
    assert_eq!(err.code, AuditErrorCode::FigureByEyeMissingUncertainty);
}

#[test]
fn mixed_batch_ratio_is_0_86() {
    let audit = load_live_audit();
    let ia04 = audit
        .get("IA-04")
        .expect("IA-04 Different robots in one batch");
    assert_eq!(ia04.capability, "Different robots in one batch");
    assert!(ia04.binds.iter().any(|b| b == "N11"));

    let (cap_rate, fig_rate) = audit
        .resolve_figure("FIG-IA04-MIXED-86K")
        .expect("86 k samples/s figure");
    assert_eq!(cap_rate.id, "IA-04");
    assert_eq!(fig_rate.value, "86000");
    assert_eq!(fig_rate.unit, "samples/s");

    let (cap_ratio, fig_ratio) = audit
        .resolve_figure("FIG-IA04-MIXED-RATIO-0_86")
        .expect("0.86 harmonic-mean ratio figure");
    assert_eq!(cap_ratio.id, "IA-04");
    assert_eq!(fig_ratio.value, "0.86");
    let ratio: f64 = fig_ratio.value.parse().expect("0.86 parses as f64");
    assert!((ratio - 0.86).abs() < 1e-12);
    assert!(
        ia04.documented.contains("86 k samples/s")
            && ia04
                .documented
                .contains("0.86 of the harmonic mean of its homogeneous rates")
    );
}

#[test]
fn codesign_saving_67_4_percent_is_3_07x() {
    let audit = load_live_audit();
    let ia19 = audit.get("IA-19").expect("IA-19 Population co-design");
    assert_eq!(ia19.capability, "Population co-design");
    assert!(ia19.documented.contains("67.4%"));
    assert!(ia19.documented.contains("about 3.1×"));

    let (_, fig_pct) = audit
        .resolve_figure("FIG-IA19-SHARE-67_4PCT")
        .expect("67.4% wall-clock saving");
    let (_, fig_ratio) = audit
        .resolve_figure("FIG-IA19-SHARE-3_07X")
        .expect("3.07x derived speedup");
    assert_eq!(fig_pct.value, "67.4");
    assert_eq!(fig_ratio.value, "3.07");
    assert_eq!(fig_ratio.how_read, HowRead::Derived);

    // Arithmetic pin 1: 1 / (1 - 0.674) = 3.06748... -> 3.07 (printed "about 3.1×").
    let saving_pct: f64 = fig_pct.value.parse().expect("67.4 parses");
    let speedup = 1.0 / (1.0 - saving_pct / 100.0);
    assert!((speedup - 3.067_484_662_576_687).abs() < 1e-12);
    assert_eq!(format!("{speedup:.2}"), fig_ratio.value);
    assert_eq!(format!("{speedup:.1}"), "3.1");

    // Arithmetic pin 2 (IA-20): 16 candidates per round at 1 h on 8 GPUs = 30 GPU-minutes/candidate.
    let (_, fig_gpu_min) = audit
        .resolve_figure("FIG-IA20-CANDIDATE-30GPUMIN")
        .expect("30 GPU-minutes per candidate figure");
    let gpu_minutes_per_candidate: u32 = 8 * 60 / 16;
    assert_eq!(gpu_minutes_per_candidate, 30);
    assert_eq!(fig_gpu_min.value, gpu_minutes_per_candidate.to_string());
    assert_eq!(fig_gpu_min.how_read, HowRead::Derived);
}

#[test]
fn contradicted_row_lists_bound_identifiers() {
    let fixture = r#"schema = "frob.incumbent-audit/1"

[[incumbent_capability]]
id = "IA-04"
capability = "Different robots in one batch"
documented = "Mixed batch at 86 k samples/s, 0.86 of harmonic mean"
sources = ["SRC-PUB-026"]
versions = ["arXiv 2603.16536v1"]
how_read = "raw-text"
consequence = "Only two measured numbers can differentiate (N11)"
binds = ["N11", "BET-18", "GATE-TENFOLD-01"]
status = "contradicted-at-M0"
m0_record = "ledger:m0-reaudit-ia04-2026-12-05"

[[incumbent_capability]]
id = "IA-15"
capability = "Apple GPU"
documented = "Genesis 1.4.7 lowers kernels to Metal."
sources = ["SRC-PUB-037"]
versions = ["Genesis 1.4.7"]
how_read = "raw-text"
consequence = "The Metal tier is a number, not a first (BET-09, N10)"
binds = ["BET-09", "N10", "GATE-TENFOLD-01"]
status = "reproduced-at-M0"
m0_record = "ledger:m0-reaudit-ia15-2026-12-05"
"#;
    let parsed = incumbent_audit::parse_str(fixture, "contradicted.toml")
        .expect("contradicted and reproduced rows with m0_record must load");
    let targets = parsed.review_targets_for_contradicted();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].0, "IA-04");
    assert_eq!(
        targets[0].1,
        &[
            "N11".to_owned(),
            "BET-18".to_owned(),
            "GATE-TENFOLD-01".to_owned()
        ]
    );
    let counts = parsed.status_counts();
    assert_eq!(counts.contradicted_at_m0, 1);
    assert_eq!(counts.reproduced_at_m0, 1);
}

#[test]
fn status_needs_m0_record() {
    let base = r#"schema = "frob.incumbent-audit/1"

[[incumbent_capability]]
id = "IA-02"
capability = "Physics throughput"
documented = "2.55 M world-steps/s on RTX 6000 Ada"
sources = ["SRC-PUB-015"]
versions = ["MuJoCo Warp 4.0.1"]
how_read = "raw-text"
consequence = "Throughput targets are ratios measured on trj"
binds = ["GATE-TENFOLD-01"]
status = "STATUS_PLACEHOLDER"
m0_record = "RECORD_PLACEHOLDER"
not_executable_reason = "REASON_PLACEHOLDER"
"#;

    // 1. reproduced-at-M0 with no m0_record -> must fail.
    let repro_missing = base
        .replace("STATUS_PLACEHOLDER", "reproduced-at-M0")
        .replace("RECORD_PLACEHOLDER", "")
        .replace("REASON_PLACEHOLDER", "");
    let err1 = incumbent_audit::parse_str(&repro_missing, "repro_no_rec.toml")
        .expect_err("reproduced-at-M0 without m0_record must fail to load");
    assert_eq!(err1.code, AuditErrorCode::StatusMissingM0Record);

    // 2. contradicted-at-M0 with no m0_record -> must fail.
    let contra_missing = base
        .replace("STATUS_PLACEHOLDER", "contradicted-at-M0")
        .replace("RECORD_PLACEHOLDER", "")
        .replace("REASON_PLACEHOLDER", "");
    let err2 = incumbent_audit::parse_str(&contra_missing, "contra_no_rec.toml")
        .expect_err("contradicted-at-M0 without m0_record must fail to load");
    assert_eq!(err2.code, AuditErrorCode::StatusMissingM0Record);

    // 3. not-executable with no m0_record -> must fail.
    let notexec_no_rec = base
        .replace("STATUS_PLACEHOLDER", "not-executable")
        .replace("RECORD_PLACEHOLDER", "")
        .replace("REASON_PLACEHOLDER", "RTX 5090 absent on trj");
    let err3 = incumbent_audit::parse_str(&notexec_no_rec, "notexec_no_rec.toml")
        .expect_err("not-executable without m0_record must fail");
    assert_eq!(err3.code, AuditErrorCode::StatusMissingM0Record);

    // 4. not-executable with m0_record but no reason -> must fail.
    let notexec_no_reason = base
        .replace("STATUS_PLACEHOLDER", "not-executable")
        .replace("RECORD_PLACEHOLDER", "ledger:m0-ia02")
        .replace("REASON_PLACEHOLDER", "");
    let err4 = incumbent_audit::parse_str(&notexec_no_reason, "notexec_no_reason.toml")
        .expect_err("not-executable without reason must fail");
    assert_eq!(err4.code, AuditErrorCode::NotExecutableMissingReason);

    // 5. not-executable with both m0_record and reason -> succeeds.
    let notexec_ok = base
        .replace("STATUS_PLACEHOLDER", "not-executable")
        .replace("RECORD_PLACEHOLDER", "ledger:m0-ia02")
        .replace(
            "REASON_PLACEHOLDER",
            "RTX 5090 absent on trj; re-measured on RTX 4090",
        );
    let parsed_ok = incumbent_audit::parse_str(&notexec_ok, "notexec_ok.toml")
        .expect("not-executable with m0_record and reason loads cleanly");
    assert_eq!(
        parsed_ok.get("IA-02").expect("IA-02").status,
        AuditStatus::NotExecutable
    );

    // 6. documented with unexpected m0_record -> must fail.
    let doc_with_rec = base
        .replace("STATUS_PLACEHOLDER", "documented")
        .replace("RECORD_PLACEHOLDER", "ledger:premature")
        .replace("REASON_PLACEHOLDER", "");
    let err5 = incumbent_audit::parse_str(&doc_with_rec, "doc_with_rec.toml")
        .expect_err("documented row with non-empty m0_record must fail");
    assert_eq!(err5.code, AuditErrorCode::StatusUnexpectedM0Record);

    // 7. Negative control: parity threshold / differentiator wording citing an unregistered figure fails consistency check.
    let live = load_live_audit();
    let bad_citations = live.check_figure_citations(&[
        ("N11", "FIG-IA04-MIXED-86K"),
        ("PARITY-GATE-X", "FIG-UNREGISTERED-999"),
    ]);
    assert_eq!(bad_citations.len(), 1);
    assert_eq!(bad_citations[0].caller, "PARITY-GATE-X");
    assert_eq!(bad_citations[0].figure_id, "FIG-UNREGISTERED-999");
}

#[test]
fn prior_art_topic_presented_as_new_is_flagged() {
    // Exact fixture from N00-13 test plan:
    let hit = prior_art::presented_as_new("the first invariant filter for legged state estimation");
    assert_eq!(
        hit,
        Some(PriorArtId("PA-04".to_owned())),
        "presenting invariant filtering as first must flag PA-04"
    );

    // Same topic stated neutrally without any novelty word must return None.
    let neutral =
        prior_art::presented_as_new("an invariant filter for legged state estimation is consumed");
    assert_eq!(
        neutral, None,
        "neutral statement of prior art without novelty words must not be flagged"
    );

    // Additional coverage across novelty words ("new", "novel", "only", "unlike") and other topics.
    assert_eq!(
        prior_art::presented_as_new("a novel convex compliant contact formulation on GPU"),
        Some(PriorArtId("PA-02".to_owned()))
    );
    assert_eq!(
        prior_art::presented_as_new(
            "the only anytime-valid sequential comparison of robot policies"
        ),
        Some(PriorArtId("PA-08".to_owned()))
    );
    assert_eq!(
        prior_art::presented_as_new(
            "unlike earlier tools, we introduce conformal prediction bands"
        ),
        Some(PriorArtId("PA-16".to_owned()))
    );
    assert_eq!(
        prior_art::presented_as_new("conformal prediction is consumed from prior literature"),
        None
    );
}
