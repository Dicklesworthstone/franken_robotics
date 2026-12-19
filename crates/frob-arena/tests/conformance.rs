#![forbid(unsafe_code)]

//! Conformance suite for `frob-arena` and the Arena boundary (`N24a-01`, §24.1, §24.2,
//! ADR-ARENA-01..10, CX-363, L-1, L-5, L-6, L-7).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use frob_arena::ARENA_DECISION_IDS;
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn repo_root() -> PathBuf {
    crate_dir()
        .parent()
        .and_then(Path::parent)
        .expect("crates/frob-arena sits two levels below repo root")
        .to_path_buf()
}

fn parse_frob_layer_rank(manifest: &str) -> (u32, u32) {
    let mut in_meta = false;
    let mut layer = None;
    let mut rank = None;
    for raw_line in manifest.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') {
            in_meta = line == "[package.metadata.frob]";
            continue;
        }
        if !in_meta {
            continue;
        }
        if let Some(val) = line.strip_prefix("layer =") {
            layer = val.trim().parse::<u32>().ok();
        } else if let Some(val) = line.strip_prefix("rank =") {
            rank = val.trim().parse::<u32>().ok();
        }
    }
    (
        layer.expect("layer metadata present"),
        rank.expect("rank metadata present"),
    )
}

#[test]
fn layer_metadata_is_four() {
    let root = repo_root();
    let spec_manifest =
        fs::read_to_string(root.join("crates/frob-spec/Cargo.toml")).expect("read frob-spec");
    let arena_manifest =
        fs::read_to_string(root.join("crates/frob-arena/Cargo.toml")).expect("read frob-arena");

    let (spec_layer, spec_rank) = parse_frob_layer_rank(&spec_manifest);
    let (arena_layer, arena_rank) = parse_frob_layer_rank(&arena_manifest);

    assert_eq!(spec_layer, 4, "frob-spec must be layer 4");
    assert_eq!(arena_layer, 4, "frob-arena must be layer 4");
    assert_eq!(spec_rank, 1, "frob-spec must be rank 1");
    assert_eq!(arena_rank, 6, "frob-arena must be rank 6");
    assert!(
        spec_rank < arena_rank,
        "rank(frob-spec)={spec_rank} must be strictly less than rank(frob-arena)={arena_rank}"
    );

    // L-5: frob-arena must carry zero serde / serde_json dependency.
    for dep in ["serde", "serde_json", "frob-opt", "frob-nemesis"] {
        assert!(
            !arena_manifest.contains(dep),
            "frob-arena/Cargo.toml must not depend on `{dep}`"
        );
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn find_frob_opt_refs(src: &str) -> Vec<usize> {
    src.lines()
        .enumerate()
        .filter_map(|(idx, line)| {
            if line.contains("frob_opt::") {
                Some(idx + 1)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn arena_never_names_opt() {
    let mut files = Vec::new();
    collect_rs_files(&crate_dir().join("src"), &mut files);
    assert!(!files.is_empty(), "frob-arena/src must contain Rust files");

    for file in &files {
        let content = fs::read_to_string(file).expect("read arena src");
        let hits = find_frob_opt_refs(&content);
        assert!(
            hits.is_empty(),
            "CX-363 violated: `{}` references `frob_opt::` on lines {hits:?}",
            file.display()
        );
    }

    // Negative control: planted `frob_opt::` reference is caught.
    let planted = "use frob_opt::Compare;\n";
    assert_eq!(find_frob_opt_refs(planted), vec![1]);
}

const REQUIRED_SECTIONS: [&str; 10] = [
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
];

fn check_contract_sections(md: &str) -> Result<(), String> {
    let h2: Vec<&str> = md
        .lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(str::trim)
        .collect();
    if h2 != REQUIRED_SECTIONS {
        return Err(format!(
            "CONTRACT.md sections mismatch: got {h2:?}, expected {REQUIRED_SECTIONS:?}"
        ));
    }
    Ok(())
}

#[test]
fn contract_sections_complete() {
    let root = repo_root();
    for rel in [
        "crates/frob-spec/CONTRACT.md",
        "crates/frob-arena/CONTRACT.md",
    ] {
        let md = fs::read_to_string(root.join(rel)).expect("read CONTRACT.md");
        check_contract_sections(&md).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert!(
            md.contains("FACT")
                && md.contains("DESIGN")
                && md.contains("TARGET")
                && md.contains("HYPOTHESIS")
        );
    }

    // Negative control: removing one heading (`## Known gaps`) fails the check.
    let arena_md =
        fs::read_to_string(crate_dir().join("CONTRACT.md")).expect("read arena CONTRACT.md");
    let truncated = arena_md
        .split("## Known gaps")
        .next()
        .expect("split at ## Known gaps");
    assert!(
        check_contract_sections(truncated).is_err(),
        "9-section CONTRACT.md negative control must fail"
    );
}

fn is_valid_enforcer_id(id: &str) -> bool {
    if let Some(rest) = id.strip_prefix("FROB-REF-") {
        return (3..=4).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_digit());
    }
    if let Some(rest) = id.strip_prefix("KA-") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }
    if let Some(rest) = id.strip_prefix("INV-") {
        return is_upper_kebab_token(rest);
    }
    if let Some(rest) = id.strip_prefix("GATE-") {
        return is_upper_kebab_token(rest);
    }
    // Named Rust test identifier (e.g. `verdict_module_has_no_reward_type`).
    !id.is_empty()
        && id.contains('_')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_upper_kebab_token(s: &str) -> bool {
    !s.is_empty()
        && s.contains('-')
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}

fn extract_enforced_by_ids(adr_md: &str) -> Result<Vec<String>, String> {
    let mut ids = Vec::new();
    let mut found_field = false;
    for raw in adr_md.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("- **Enforced-by:**") {
            found_field = true;
            for part in rest.split(',') {
                let token = part.trim().trim_matches('`').trim();
                if !token.is_empty() {
                    ids.push(token.to_owned());
                }
            }
        }
    }
    if !found_field || ids.is_empty() {
        return Err("missing `- **Enforced-by:**` header with at least one identifier".to_owned());
    }
    Ok(ids)
}

fn load_registry_ids(path: &Path, key: &str) -> BTreeSet<String> {
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeSet::new();
    };
    let prefix = format!("{key} = \"");
    text.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            let rest = trimmed.strip_prefix(&prefix)?;
            let end = rest.find('"')?;
            Some(rest[..end].to_owned())
        })
        .collect()
}

fn validate_adr_enforcers(
    adr_id: &str,
    adr_md: &str,
    known_gates: &BTreeSet<String>,
    known_refusals: &BTreeSet<String>,
    known_kas: &BTreeSet<String>,
) -> Result<Vec<String>, String> {
    for heading in [
        "## Decision",
        "## Reason",
        "## Alternative excluded",
        "## Enforced by",
    ] {
        if !adr_md.contains(heading) {
            return Err(format!("{adr_id}: missing `{heading}` section"));
        }
    }
    let ids = extract_enforced_by_ids(adr_md)?;
    for id in &ids {
        if !is_valid_enforcer_id(id) {
            return Err(format!("{adr_id}: malformed enforcer identifier `{id}`"));
        }
        // Cross-check populated registries: gates.toml is fully seeded; refusals/KAs are
        // checked whenever their Arena family (`FROB-REF-52x/53x/55x/84x`, `KA-594/615`) is populated.
        if id.starts_with("GATE-") && !known_gates.is_empty() && !known_gates.contains(id) {
            return Err(format!(
                "{adr_id}: gate `{id}` not found in registries/gates.toml"
            ));
        }
        if id.starts_with("FROB-REF-") {
            let arena_family_seeded = known_refusals
                .iter()
                .any(|c| c.starts_with("FROB-REF-52") || c.starts_with("FROB-REF-53"));
            if arena_family_seeded && !known_refusals.contains(id) {
                return Err(format!(
                    "{adr_id}: refusal `{id}` not found in populated registries/refusals.toml"
                ));
            }
        }
        if id.starts_with("KA-") {
            let arena_ka_seeded = known_kas.iter().any(|k| k == "KA-594" || k == "KA-615");
            if arena_ka_seeded && !known_kas.contains(id) {
                return Err(format!(
                    "{adr_id}: known answer `{id}` not found in populated registries/known_answers.toml"
                ));
            }
        }
    }
    Ok(ids)
}

#[test]
fn adr_enforcers_resolve() {
    let root = repo_root();
    let known_gates = load_registry_ids(&root.join("registries/gates.toml"), "id");
    let known_refusals = load_registry_ids(&root.join("registries/refusals.toml"), "code");
    let known_kas = load_registry_ids(&root.join("registries/known_answers.toml"), "id");

    assert_eq!(ARENA_DECISION_IDS.len(), 10);
    assert!(
        known_gates.contains("GATE-QUAL-01") && known_gates.contains("GATE-ARENA-07"),
        "registries/gates.toml must contain GATE-QUAL-01 and GATE-ARENA-07"
    );

    let mut total_enforcers = 0usize;
    for adr_id in ARENA_DECISION_IDS {
        let path = root.join("docs/adr").join(format!("{adr_id}.md"));
        let md = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("missing ADR file {}: {e}", path.display()));
        let ids = validate_adr_enforcers(adr_id, &md, &known_gates, &known_refusals, &known_kas)
            .unwrap_or_else(|e| panic!("{e}"));
        total_enforcers += ids.len();
    }
    assert!(
        total_enforcers >= 15,
        "expected >= 15 total enforcers across ADR-ARENA-01..10, got {total_enforcers}"
    );

    // Negative control 1: misspelt enforcer syntax (`GTE-QUAL-01`).
    let bad_syntax = "\
# ADR-ARENA-SYNTH
- **Enforced-by:** `GTE-QUAL-01`
## Decision
x
## Reason
y
## Alternative excluded
z
## Enforced by
- `GTE-QUAL-01`
";
    assert!(
        validate_adr_enforcers(
            "ADR-ARENA-SYNTH",
            bad_syntax,
            &known_gates,
            &known_refusals,
            &known_kas
        )
        .is_err(),
        "misspelt enforcer identifier `GTE-QUAL-01` must fail"
    );

    // Negative control 2: syntactically valid but nonexistent gate in registries/gates.toml.
    let bad_gate = "\
# ADR-ARENA-SYNTH
- **Enforced-by:** `GATE-ARENA-999`
## Decision
x
## Reason
y
## Alternative excluded
z
## Enforced by
- `GATE-ARENA-999`
";
    assert!(
        validate_adr_enforcers(
            "ADR-ARENA-SYNTH",
            bad_gate,
            &known_gates,
            &known_refusals,
            &known_kas
        )
        .is_err(),
        "nonexistent gate `GATE-ARENA-999` must fail against registries/gates.toml"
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
fn task_metrics_skip_nonfinite_times_and_reject_nan_quantile() {
    use frob_arena::metrics::{EpisodeOutcome, empirical_quantile, summarize_task_metrics};
    use frob_spec::VerdictKind;

    let eps = [
        EpisodeOutcome {
            verdict: VerdictKind::Pass,
            margin: Some(0.4),
            time_to_verdict_s: f64::NAN,
            censored: false,
        },
        EpisodeOutcome {
            verdict: VerdictKind::Pass,
            margin: Some(0.2),
            time_to_verdict_s: 3.0,
            censored: false,
        },
        EpisodeOutcome {
            verdict: VerdictKind::Fail,
            margin: Some(-0.1),
            time_to_verdict_s: 5.0,
            censored: false,
        },
    ];
    let summary = summarize_task_metrics(&eps);
    assert_eq!(summary.total_episodes, 3);
    // NaN time must not become a fake 0.0 s episode skewing p50 downward
    assert_eq!(summary.p50_time_s, 3.0);
    assert_eq!(summary.p95_time_s, 5.0);
    assert!(empirical_quantile(&[1.0, 2.0, 3.0], f64::NAN).is_nan());
    assert!(empirical_quantile(&[1.0, 2.0, 3.0], f64::INFINITY).is_nan());
}
