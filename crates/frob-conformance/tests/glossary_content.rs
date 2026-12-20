//! Glossary content verification tests (`NAB-03`..`NAB-07`, `registries/glossary.toml`).
//!
//! Each letter range owns a dedicated submodule (`g_to_m`, `d_to_f`, `n_to_r`, `s_to_z`,
//! `a_to_c`) that filters `registries/glossary.toml` by canonical sort key initial letter
//! so every range's assertions hold both standalone and once all 337 rows are populated.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use frob_conformance::hypotheses::{HypothesisRegister, VerdictState};
use frob_conformance::identifiers::SubsystemsRegistry;
use frob_core::registry::glossary::{self, Glossary, GlossaryErrorCode, Term, TermKind, sort_key};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-conformance sits two levels below repo root")
        .to_path_buf()
}

fn load_workspace_glossary() -> Glossary {
    glossary::load(&repo_root().join("registries/glossary.toml"))
        .expect("load registries/glossary.toml")
}

fn first_sort_letter(term: &Term) -> char {
    let (key, _) = sort_key(&term.term, &term.sense);
    key.chars()
        .next()
        .expect("non-empty normalized term")
        .to_ascii_uppercase()
}

fn range_terms(gloss: &Glossary, start: char, end: char) -> Vec<&Term> {
    gloss
        .iter()
        .filter(|t| {
            let ch = first_sort_letter(t);
            ch >= start && ch <= end
        })
        .collect()
}

fn is_number_word_or_numeral(sense: &str) -> bool {
    let s = sense.trim().to_ascii_lowercase();
    if s.is_empty() {
        return false;
    }
    if s.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    matches!(
        s.as_str(),
        "zero"
            | "one"
            | "two"
            | "three"
            | "four"
            | "five"
            | "six"
            | "seven"
            | "eight"
            | "nine"
            | "ten"
            | "eleven"
            | "twelve"
            | "thirteen"
            | "fourteen"
            | "fifteen"
            | "sixteen"
            | "seventeen"
            | "eighteen"
            | "nineteen"
            | "twenty"
    )
}

mod g_to_m {
    use super::*;

    const FROZEN_G_TO_M_IDS: [&str; 61] = [
        "gait-orbit",
        "gauge",
        "gauntlet",
        "generator",
        "ground",
        "growth-vector",
        "guarded-single-precision",
        "habitat",
        "hard-contact-law",
        "hard-world-set",
        "hardware-fingerprint",
        "hazard-list",
        "herve-class",
        "hypothesis-verdict",
        "idempotency-key",
        "identity",
        "impossibility-cut",
        "independently-accepted",
        "indistinguishability-witness",
        "inheritance",
        "inner-and-outer-complex",
        "inner-and-outer-design-sets",
        "inner-and-outer-enclosure",
        "instants",
        "intervention",
        "job-handle",
        "joint-level-rows",
        "kernel",
        "kernel-class",
        "kernel-ir",
        "kernel-reflection",
        "kill-gate",
        "kinesis",
        "known-answer",
        "label-count",
        "ladder",
        "layer-rule",
        "lease",
        "legality-set",
        "lemma",
        "lifecycle-compression",
        "lineage",
        "link-token",
        "living-world",
        "load-case",
        "lockstep",
        "marrow",
        "mass-support-bound",
        "mechanical-group",
        "memo-graph",
        "metamorphic-test",
        "minimal-counterexample-world",
        "mission-query",
        "mission-observable-projection",
        "mixed-topology-batch",
        "model-variant",
        "model-conditional",
        "model-form-rank-check",
        "module",
        "moonshot-cap",
        "morphology-class",
    ];

    const EXPECTED_SEVEN_INSTANTS: [&str; 7] = [
        "sample",
        "exposure",
        "timestamp",
        "arrival",
        "decision",
        "command",
        "actuation",
    ];

    fn check_hypothesis_verdict_meaning(meaning: &str) -> Result<(), String> {
        if !meaning.contains("ACTIVE, NARROWED, REFUTED or DEFERRED") {
            return Err("missing corrected four-state list".to_owned());
        }
        if !meaning.contains("H-29") {
            return Err("missing corrected H-29 upper bound".to_owned());
        }
        if meaning.contains("supported, narrowed or refuted") {
            return Err("plan-time three-state wording must not appear".to_owned());
        }
        Ok(())
    }

    fn check_seven_instants_order(meaning: &str) -> Result<(), String> {
        let lower = meaning.to_ascii_lowercase();
        let mut cursor = 0usize;
        for name in EXPECTED_SEVEN_INSTANTS {
            let Some(rel) = lower[cursor..].find(name) else {
                return Err(format!(
                    "instant `{name}` missing or out of order in `{meaning}`"
                ));
            };
            cursor += rel + name.len();
        }
        Ok(())
    }

    fn expected_hypothesis_ids_from_corrected_row() -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        for n in 1..=29 {
            if n == 22 {
                ids.insert("H-22a".to_owned());
                ids.insert("H-22b".to_owned());
            } else {
                ids.insert(format!("H-{n:02}"));
            }
        }
        ids.insert("H-04b".to_owned());
        ids.insert("H-12b".to_owned());
        ids
    }

    fn check_register_ids_match_glossary(reg_ids: &BTreeSet<String>) -> Result<(), String> {
        let expected = expected_hypothesis_ids_from_corrected_row();
        if reg_ids != &expected {
            return Err(format!(
                "hypothesis register id set ({} rows) differs from glossary row's 32 ids",
                reg_ids.len()
            ));
        }
        Ok(())
    }

    #[test]
    fn count_is_61() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'G', 'M');
        assert_eq!(rows.len(), 61, "expected 61 terms in G..M");

        let count_letter = |ch: char| rows.iter().filter(|t| first_sort_letter(t) == ch).count();
        assert_eq!(count_letter('G'), 7);
        assert_eq!(count_letter('H'), 7);
        assert_eq!(count_letter('I'), 11);
        assert_eq!(count_letter('J'), 2);
        assert_eq!(count_letter('K'), 7);
        assert_eq!(count_letter('L'), 12);
        assert_eq!(count_letter('M'), 15);
    }

    #[test]
    fn order_matches_frozen_list() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'G', 'M');
        let actual_ids: Vec<&str> = rows.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(actual_ids, FROZEN_G_TO_M_IDS);
    }

    #[test]
    fn hypothesis_verdict_is_corrected() {
        let gloss = load_workspace_glossary();
        let hv = gloss
            .get("hypothesis-verdict")
            .expect("hypothesis-verdict row present");
        check_hypothesis_verdict_meaning(&hv.meaning).expect("corrected wording passes");

        // Negative control: restoring the plan-time three-state wording must fail.
        let plan_time = "The recorded state of one of the planning hypotheses H-01 to H-24: supported, narrowed or refuted";
        assert!(
            check_hypothesis_verdict_meaning(plan_time).is_err(),
            "plan-time wording must fail hypothesis_verdict_is_corrected"
        );
    }

    #[test]
    fn hypothesis_states_equal_register_states() {
        let gloss = load_workspace_glossary();
        let hv = gloss
            .get("hypothesis-verdict")
            .expect("hypothesis-verdict row present");

        // All four schema states of frob.hypothesis/1 appear in the corrected glossary row.
        let schema_states = [
            VerdictState::Active.as_str(),
            VerdictState::Narrowed.as_str(),
            VerdictState::Refuted.as_str(),
            VerdictState::Deferred.as_str(),
        ];
        for state in schema_states {
            assert!(
                hv.meaning.contains(state),
                "hypothesis-verdict meaning must contain state `{state}`"
            );
        }

        // Load live hypotheses.toml and compare both its states and its exact 32 row IDs.
        let reg = HypothesisRegister::from_path(
            &repo_root().join("crates/frob-conformance/registry/hypotheses.toml"),
        )
        .expect("load hypotheses.toml");
        let reg_states: BTreeSet<&str> = reg.hypotheses.iter().map(|h| h.state.as_str()).collect();
        let expected_states: BTreeSet<&str> = schema_states.into_iter().collect();
        assert_eq!(reg_states, expected_states);

        let reg_ids: BTreeSet<String> = reg.hypotheses.iter().map(|h| h.id.clone()).collect();
        assert_eq!(reg_ids.len(), 32);
        check_register_ids_match_glossary(&reg_ids)
            .expect("32 register ids match corrected glossary description");

        // Negative control: a 33-row register keeping a bare H-22 beside H-22a/H-22b fails.
        let mut with_bare_h22 = reg_ids;
        with_bare_h22.insert("H-22".to_owned());
        assert_eq!(with_bare_h22.len(), 33);
        assert!(
            check_register_ids_match_glossary(&with_bare_h22).is_err(),
            "33-row register with bare H-22 must fail"
        );
    }

    #[test]
    fn seven_instants_in_order() {
        let gloss = load_workspace_glossary();
        let inst = gloss.get("instants").expect("instants row present");
        assert!(
            inst.sense.is_empty(),
            "Instants must have an empty sense (seven is a count, not a sense)"
        );
        check_seven_instants_order(&inst.meaning).expect("seven instants in exact boundary order");

        // Negative control: reordering two instants must fail.
        let reordered = "Sample, timestamp, exposure, arrival, decision, command, actuation, with a fixed boundary ordering";
        assert!(
            check_seven_instants_order(reordered).is_err(),
            "reordered instants must fail seven_instants_in_order"
        );
    }

    #[test]
    fn no_sense_is_a_number_word() {
        let gloss = load_workspace_glossary();
        for term in gloss.iter() {
            assert!(
                !is_number_word_or_numeral(&term.sense),
                "term `{}` has numeric sense `{}`",
                term.id,
                term.sense
            );
        }
        assert!(gloss.get("instants").expect("instants").sense.is_empty());

        // Negative control: planting `sense = "seven"` on Instants must be caught.
        let planted = "seven";
        assert!(
            is_number_word_or_numeral(planted),
            "planted sense `seven` must be caught as a number word"
        );
    }

    #[test]
    fn pinned_values() {
        let gloss = load_workspace_glossary();

        assert!(
            gloss
                .get("mass-support-bound")
                .expect("mass-support-bound")
                .meaning
                .contains("‖c − o‖² + tr(I_C)/(2m) ≤ ρ²")
        );
        assert!(
            gloss
                .get("moonshot-cap")
                .expect("moonshot-cap")
                .meaning
                .contains("four")
        );

        let ladder = &gloss.get("ladder").expect("ladder").meaning;
        assert!(ladder.contains("R0 static"));
        assert!(ladder.contains("R5 rare failure"));

        let gauntlet = &gloss.get("gauntlet").expect("gauntlet").meaning;
        assert!(gauntlet.contains("G0 laws"));
        assert!(gauntlet.contains("G5 determinism"));

        let kc = &gloss.get("kernel-class").expect("kernel-class").meaning;
        for name in ["float", "exact", "guarded", "stat"] {
            assert!(kc.contains(name), "kernel-class must name `{name}`");
        }

        assert!(
            gloss
                .get("layer-rule")
                .expect("layer-rule")
                .meaning
                .contains("L-1 to L-12")
        );

        // Round-4 note #1: Hervé class uses ASCII slug `herve-class`.
        let herve = gloss.get("herve-class").expect("herve-class ASCII slug");
        assert_eq!(herve.term, "Hervé class");
        assert!(herve.meaning.contains("twelve"));

        // AC4: paired-row and count aliases resolve cleanly.
        for (query, want_id) in [
            ("inner complex", "inner-and-outer-complex"),
            ("outer complex", "inner-and-outer-complex"),
            ("seven instants", "instants"),
            ("instant", "instants"),
            ("lockstep", "lockstep"),
            ("model-conditional", "model-conditional"),
        ] {
            let hits = gloss.lookup(query);
            assert_eq!(
                hits.len(),
                1,
                "lookup({query:?}) expected 1 hit, got {hits:?}"
            );
            assert_eq!(hits[0].id, want_id);
        }
    }

    #[test]
    fn meanings_match_frozen_table() {
        let root = repo_root();
        let gloss = load_workspace_glossary();
        let tsv = fs::read_to_string(
            root.join("crates/frob-conformance/tests/fixtures/glossary/g_to_m.tsv"),
        )
        .expect("read g_to_m.tsv");
        let doc = fs::read_to_string(root.join("docs/GLOSSARY.md")).expect("read docs/GLOSSARY.md");

        let mut checked = 0usize;
        for (idx, line) in tsv.lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(
                cols.len(),
                3,
                "g_to_m.tsv line {} must have 3 tab columns",
                idx + 1
            );
            let (id, want_term, want_meaning) = (cols[0], cols[1], cols[2]);
            let row = gloss
                .get(id)
                .unwrap_or_else(|| panic!("missing glossary id `{id}` from g_to_m.tsv"));
            assert_eq!(row.term, want_term, "{id} term mismatch");
            assert_eq!(row.meaning, want_meaning, "{id} meaning mismatch");
            assert!(
                doc.contains(&format!("| {} |", want_meaning.replace('|', "\\|"))),
                "docs/GLOSSARY.md must print `{id}` meaning verbatim"
            );
            checked += 1;
        }
        assert_eq!(
            checked, 60,
            "g_to_m.tsv must cover all 60 non-corrected rows"
        );

        let hv = gloss.get("hypothesis-verdict").expect("hypothesis-verdict");
        assert!(
            doc.contains(&format!("| {} |", hv.meaning)),
            "docs/GLOSSARY.md must print corrected Hypothesis verdict meaning"
        );
    }
}

mod d_to_f {
    use super::*;

    const FROZEN_D_TO_F_IDS: [&str; 59] = [
        "d0-to-d4",
        "decimation",
        "decision-core",
        "decision-level-equivalence",
        "defensive-mixture",
        "degraded",
        "dependency-firewall",
        "derivative-validity-label",
        "design",
        "design-corpus",
        "design-family",
        "design-family-bucket",
        "determinism-profile",
        "device-second",
        "differentiator",
        "disclosure-block",
        "discovery-lane",
        "divergence-ledger",
        "docking-boundary",
        "docking-fixture",
        "doctrine-rule",
        "doubly-robust-tier-correction",
        "dual-witness",
        "e-process",
        "edit",
        "edit-to-first-step-latency",
        "energy-budget",
        "energy-ledger",
        "energy-created",
        "env-step",
        "envelope-fidelity",
        "envelope-output",
        "established",
        "estimated",
        "evidence-class",
        "exact-integer-kernel-class",
        "exclusion",
        "explicit-reset",
        "exploitation-detector",
        "facility-co-design",
        "family-certificate",
        "family-lane",
        "family-policy",
        "feasibility-witness",
        "fidelity-ledger",
        "film-friction-law",
        "firmware-export",
        "first-divergence-search",
        "five-explicits",
        "fixed-n-exact-study",
        "fixture",
        "fleet",
        "flip-rate",
        "floquet-multiplier",
        "fork",
        "fork-classification",
        "foundation",
        "foundry",
        "frob",
    ];

    const EXPECTED_DERIVATIVE_LABELS: [&str; 9] = [
        "smooth",
        "saltation",
        "discrete-step",
        "fixed-mode",
        "one-sided",
        "generalized",
        "smoothed",
        "finite-difference",
        "refused",
    ];

    fn extract_code_spans(text: &str) -> Vec<&str> {
        let mut spans = Vec::new();
        let mut iter = text.split('`');
        let _ = iter.next();
        while let Some(span) = iter.next() {
            spans.push(span);
            let _ = iter.next();
        }
        spans
    }

    fn check_nine_derivative_labels(meaning: &str) -> Result<(), String> {
        let spans = extract_code_spans(meaning);
        if spans.len() != 9 {
            return Err(format!(
                "expected 9 derivative-validity code spans, got {}: {spans:?}",
                spans.len()
            ));
        }
        for want in EXPECTED_DERIVATIVE_LABELS {
            if !spans.contains(&want) {
                return Err(format!("missing derivative-validity label `{want}`"));
            }
        }
        Ok(())
    }

    fn check_strict_docking_boundary(meaning: &str) -> Result<(), String> {
        if !meaning.contains("ε < (U + ½)/4") {
            return Err(format!(
                "docking boundary must contain strict `<`: `{meaning}`"
            ));
        }
        if meaning.contains('≤') {
            return Err(format!(
                "docking boundary must exclude equality (`≤` forbidden): `{meaning}`"
            ));
        }
        Ok(())
    }

    #[test]
    fn count_is_59() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'D', 'F');
        assert_eq!(rows.len(), 59, "expected 59 terms in D..F");

        let count_letter = |ch: char| rows.iter().filter(|t| first_sort_letter(t) == ch).count();
        assert_eq!(count_letter('D'), 23);
        assert_eq!(count_letter('E'), 16);
        assert_eq!(count_letter('F'), 20);
    }

    #[test]
    fn order_matches_frozen_list() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'D', 'F');
        let actual_ids: Vec<&str> = rows.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(actual_ids, FROZEN_D_TO_F_IDS);
    }

    #[test]
    fn envelope_has_two_senses() {
        let gloss = load_workspace_glossary();
        let hits = gloss.lookup("Envelope");
        assert_eq!(hits.len(), 2, "Envelope must resolve to two sense records");
        let senses: Vec<&str> = hits.iter().map(|t| t.sense.as_str()).collect();
        assert_eq!(senses, vec!["fidelity", "output"]);

        // Negative control: giving both Envelope records sense `output` fails gloss.duplicate-term-sense.
        let dup_toml = r#"
schema = "frob.glossary/1"

[[term]]
id = "envelope-fidelity"
term = "Envelope"
sense = "output"
kind = "concept"
meaning = "Fidelity tolerance"
defined_in = ["§16.8"]

[[term]]
id = "envelope-output"
term = "Envelope"
sense = "output"
kind = "record"
meaning = "Output wrapper"
defined_in = ["§32.4"]
"#;
        let err = glossary::parse_str(dup_toml, "dup_envelope.toml")
            .expect_err("duplicate (Envelope, output) must fail");
        assert_eq!(err.code, GlossaryErrorCode::DuplicateTermSense);
    }

    #[test]
    fn binaries_row_has_four_aliases() {
        let gloss = load_workspace_glossary();
        let frob = gloss.get("frob").expect("frob binaries row");
        assert!(frob.code);
        assert_eq!(frob.kind, TermKind::Binary);
        assert_eq!(
            frob.aliases,
            vec!["frobd", "frob-mcp", "frob-verify", "frob-tui"]
        );

        // AC3: lookup("Faulted"), lookup("frobd"), lookup("frob-verify") each resolve to 1 record.
        for (query, want_id) in [
            ("Faulted", "degraded"),
            ("Degraded", "degraded"),
            ("frobd", "frob"),
            ("frob-mcp", "frob"),
            ("frob-verify", "frob"),
            ("frob-tui", "frob"),
        ] {
            let hits = gloss.lookup(query);
            assert_eq!(
                hits.len(),
                1,
                "lookup({query:?}) expected 1 hit, got {hits:?}"
            );
            assert_eq!(hits[0].id, want_id);
        }
    }

    #[test]
    fn pinned_values() {
        let gloss = load_workspace_glossary();

        let dock_b = &gloss
            .get("docking-boundary")
            .expect("docking-boundary")
            .meaning;
        check_strict_docking_boundary(dock_b).expect("strict docking boundary");
        // Negative control: writing the docking boundary with `≤` must fail.
        assert!(
            check_strict_docking_boundary(
                "The closed-form condition ε ≤ (U + ½)/4 of the docking fixture"
            )
            .is_err()
        );

        assert!(
            gloss
                .get("docking-fixture")
                .expect("docking-fixture")
                .meaning
                .contains("g ∈ {1, 2}")
        );
        assert!(
            gloss
                .get("doubly-robust-tier-correction")
                .expect("doubly-robust-tier-correction")
                .meaning
                .contains("Z = m + A·(Y − m)/p")
        );
        assert!(
            gloss
                .get("defensive-mixture")
                .expect("defensive-mixture")
                .meaning
                .contains("1/β")
        );

        let ec = gloss.get("energy-created").expect("energy-created");
        assert!(ec.code);
        assert_eq!(ec.defined_in, vec!["§29.9", "§16.10"]);
        assert!(ec.constructs.is_empty());
        assert!(ec.meaning.contains("1%"));
        assert!(ec.meaning.contains("0.5 s"));
        assert!(ec.meaning.contains("10⁻⁶"));

        assert!(
            gloss
                .get("decision-core")
                .expect("decision-core")
                .meaning
                .contains("DC-01 to DC-11")
        );
        assert!(
            gloss
                .get("differentiator")
                .expect("differentiator")
                .meaning
                .contains("N1 to N13")
        );
        assert!(
            gloss
                .get("doctrine-rule")
                .expect("doctrine-rule")
                .meaning
                .contains("D-1 to D-19")
        );

        // AC4: four determinism profiles present verbatim.
        let dp = &gloss
            .get("determinism-profile")
            .expect("determinism-profile")
            .meaning;
        for prof in [
            "`reference-replay`",
            "`device-replay`",
            "`cross-backend`",
            "`fast-training`",
        ] {
            assert!(dp.contains(prof), "determinism-profile must contain {prof}");
        }
    }

    #[test]
    fn derivative_validity_has_nine_labels() {
        let gloss = load_workspace_glossary();
        let dv = gloss
            .get("derivative-validity-label")
            .expect("derivative-validity-label");
        check_nine_derivative_labels(&dv.meaning).expect("nine derivative-validity labels");

        // Negative control: removing `refused` must fail the nine-label test.
        let dropped = dv.meaning.replace(", `refused`", "");
        assert!(
            check_nine_derivative_labels(&dropped).is_err(),
            "removing `refused` must fail derivative_validity_has_nine_labels"
        );
    }

    #[test]
    fn meanings_match_frozen_table() {
        let root = repo_root();
        let gloss = load_workspace_glossary();
        let tsv = fs::read_to_string(
            root.join("crates/frob-conformance/tests/fixtures/glossary/d_to_f.tsv"),
        )
        .expect("read d_to_f.tsv");
        let doc = fs::read_to_string(root.join("docs/GLOSSARY.md")).expect("read docs/GLOSSARY.md");

        let mut checked = 0usize;
        for (idx, line) in tsv.lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(
                cols.len(),
                3,
                "d_to_f.tsv line {} must have 3 tab columns",
                idx + 1
            );
            let (id, want_term, want_meaning) = (cols[0], cols[1], cols[2]);
            let row = gloss
                .get(id)
                .unwrap_or_else(|| panic!("missing glossary id `{id}` from d_to_f.tsv"));
            assert_eq!(row.term, want_term, "{id} term mismatch");
            assert_eq!(row.meaning, want_meaning, "{id} meaning mismatch");
            assert!(
                doc.contains(&format!("| {} |", want_meaning.replace('|', "\\|"))),
                "docs/GLOSSARY.md must print `{id}` meaning verbatim"
            );
            checked += 1;
        }
        assert_eq!(checked, 59, "d_to_f.tsv must cover all 59 rows");
    }
}

/// NAB-07: term records S to Z (Saltation matrix to Wreath product), 78 rows.
mod s_to_z {
    use super::*;

    const FROZEN_S_TO_Z_IDS: [&str; 78] = [
        "saltation-matrix",
        "sampling-controller",
        "scene-pack",
        "scene-split",
        "schedule-class",
        "scorecard",
        "screening",
        "sealed-suite",
        "segment-mode",
        "sensorium",
        "separating-world",
        "settled-pose-reset-cache",
        "shadow-recompute",
        "shape-class",
        "shared-dialect",
        "shield",
        "similarity-group",
        "sinew",
        "size-bucket",
        "skeleton",
        "skill",
        "skill-transport",
        "slot-level-dispatch",
        "snapshot",
        "solvability-witness",
        "spark",
        "specialist",
        "specialization-of-survivors",
        "splitting",
        "stack-lock",
        "stage-signature",
        "step-plan",
        "step-profile",
        "straight-line-program",
        "stratum",
        "strict",
        "strongest-composed-rival",
        "structural-proxy",
        "study",
        "survivor-set",
        "sync-wait-ms",
        "synthetic-rehearsal",
        "task",
        "telemetry-level",
        "teleport",
        "ten-fold-test",
        "tested",
        "tether",
        "theorem-card",
        "tie-rule",
        "tier-maturity",
        "tier-physics",
        "tier-correction-ledger",
        "tier-sensitive",
        "toolchain-t",
        "top-weighted-tau",
        "traction",
        "transactional-step",
        "transport",
        "transversality-number",
        "trust-ladder",
        "tube-table",
        "unknown",
        "unresolved-cell",
        "upstream-work-item",
        "value-of-information",
        "verb",
        "verdict",
        "witness",
        "witness-migration",
        "work-package",
        "world",
        "world-address",
        "world-bank",
        "world-set",
        "world-second",
        "world-step",
        "wreath-product",
    ];

    fn check_tier_two_senses(gloss: &Glossary) -> Result<(), String> {
        let hits = gloss.lookup("Tier");
        if hits.len() != 2 {
            return Err(format!(
                "Tier must have exactly 2 sense records, got {}",
                hits.len()
            ));
        }
        let senses: Vec<&str> = hits.iter().map(|t| t.sense.as_str()).collect();
        if senses != ["maturity", "physics"] {
            return Err(format!(
                "Tier senses must be [\"maturity\", \"physics\"], got {senses:?}"
            ));
        }
        Ok(())
    }

    fn check_survivor_set_band(meaning: &str) -> Result<(), String> {
        if !meaning.contains("2·q̂") {
            return Err(format!(
                "Survivor set meaning must contain `2·q̂`, got `{meaning}`"
            ));
        }
        Ok(())
    }

    fn is_valid_ascii_slug(id: &str) -> bool {
        !id.is_empty()
            && id.split('-').all(|seg| {
                !seg.is_empty()
                    && seg
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
    }

    #[test]
    fn count_is_78() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'S', 'Z');
        assert_eq!(rows.len(), 78, "expected 78 terms in S..Z");

        let count_letter = |ch: char| rows.iter().filter(|t| first_sort_letter(t) == ch).count();
        assert_eq!(count_letter('S'), 42);
        assert_eq!(count_letter('T'), 20);
        assert_eq!(count_letter('U'), 3);
        assert_eq!(count_letter('V'), 3);
        assert_eq!(count_letter('W'), 10);
        assert_eq!(count_letter('X'), 0);
        assert_eq!(count_letter('Y'), 0);
        assert_eq!(count_letter('Z'), 0);
    }

    #[test]
    fn order_matches_frozen_list() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'S', 'Z');
        let actual_ids: Vec<&str> = rows.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(actual_ids, FROZEN_S_TO_Z_IDS);
    }

    #[test]
    fn tier_has_two_senses() {
        let gloss = load_workspace_glossary();
        check_tier_two_senses(&gloss).expect("Tier must have maturity and physics senses");

        let mat = gloss.get("tier-maturity").expect("tier-maturity");
        assert_eq!(mat.sense, "maturity");
        assert_eq!(mat.kind, TermKind::Class);

        let phys = gloss.get("tier-physics").expect("tier-physics");
        assert_eq!(phys.sense, "physics");
        assert_eq!(phys.kind, TermKind::Class);

        // Negative control: merging the two Tier records into one unqualified record
        // makes lookup("Tier") return 1 (so unqualified "tier" would falsely pass lint)
        // and must fail `check_tier_two_senses`.
        let merged_toml = r#"
schema = "frob.glossary/1"

[[term]]
id = "tier"
term = "Tier"
kind = "class"
meaning = "Merged maturity and physics tier"
defined_in = ["§0.1", "§11.1", "§16.3"]
"#;
        let merged = glossary::parse_str(merged_toml, "merged_tier.toml")
            .expect("single merged Tier parses with one unambiguous lookup hit");
        assert_eq!(merged.lookup("Tier").len(), 1);
        assert!(
            check_tier_two_senses(&merged).is_err(),
            "merging the two Tier records must fail tier_has_two_senses"
        );
    }

    #[test]
    fn structural_rows_are_three() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'S', 'Z');
        let structural_ids: Vec<&str> = rows
            .iter()
            .filter(|t| t.structural)
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(
            structural_ids,
            vec!["stratum", "witness", "world"],
            "Stratum, Witness, and World must be the only structural rows in S..Z"
        );

        // Negative control: removing `structural = true` from World fails loader with gloss.no-definition.
        let unstructural_world = r#"
schema = "frob.glossary/1"

[[term]]
id = "world"
term = "World"
kind = "concept"
meaning = "One simulated instance of a scene variant, a robot and its random draws, named by a world address"
"#;
        let err = glossary::parse_str(unstructural_world, "world_no_structural.toml").expect_err(
            "World without structural=true and without defined_in/constructs must fail",
        );
        assert_eq!(err.code, GlossaryErrorCode::NoDefinition);
        assert_eq!(err.code.as_str(), "gloss.no-definition");
    }

    #[test]
    fn toolchain_train_is_an_alias() {
        let gloss = load_workspace_glossary();
        let tc = gloss.get("toolchain-t").expect("toolchain-t");
        assert_eq!(tc.printed_term, "Toolchain T; toolchain train");
        assert!(
            tc.aliases.iter().any(|a| a == "toolchain train"),
            "toolchain-t aliases must contain `toolchain train`"
        );
        let hits = gloss.lookup("toolchain train");
        assert_eq!(
            hits.len(),
            1,
            "lookup(\"toolchain train\") must resolve uniquely"
        );
        assert_eq!(hits[0].id, "toolchain-t");
    }

    #[test]
    fn pinned_values() {
        let gloss = load_workspace_glossary();

        let surv = &gloss.get("survivor-set").expect("survivor-set").meaning;
        check_survivor_set_band(surv).expect("Survivor set must contain 2·q̂");
        // Negative control: changing "2·q̂" to "q̂" must fail pinned_values.
        let mutated = surv.replace("2·q̂", "q̂");
        assert!(
            check_survivor_set_band(&mutated).is_err(),
            "replacing 2·q̂ with q̂ must fail Survivor set check"
        );

        assert!(
            gloss
                .get("similarity-group")
                .expect("similarity-group")
                .meaning
                .contains("(ℝ₊)³")
        );
        assert!(
            gloss
                .get("world-address")
                .expect("world-address")
                .meaning
                .contains("(run_seed, world, episode)")
        );
        assert!(
            gloss
                .get("world-second")
                .expect("world-second")
                .meaning
                .contains("1/h")
        );

        let tel = &gloss
            .get("telemetry-level")
            .expect("telemetry-level")
            .meaning;
        for level in ["T0", "T1", "T2", "T3"] {
            assert!(tel.contains(level), "telemetry-level must contain {level}");
        }

        assert!(
            gloss
                .get("theorem-card")
                .expect("theorem-card")
                .meaning
                .contains("T-01 to T-35")
        );

        let sp = &gloss.get("step-profile").expect("step-profile").meaning;
        for name in ["`lockstep`", "`strict`", "`referee`"] {
            assert!(sp.contains(name), "step-profile must contain {name}");
        }

        let tp = &gloss.get("tier-physics").expect("tier-physics").meaning;
        for name in ["`referee`", "`batch-cpu`", "`gpu-cuda`", "`gpu-metal`"] {
            assert!(tp.contains(name), "tier-physics must contain {name}");
        }

        assert!(
            gloss
                .get("transversality-number")
                .expect("transversality-number")
                .meaning
                .contains("D_t g + D_x g·f⁻")
        );

        // Additional verbatim checks named in NAB-07 special cases.
        let sw = &gloss
            .get("solvability-witness")
            .expect("solvability-witness")
            .meaning;
        assert!(sw.contains("`solvable-causal`") && sw.contains("`plant-feasible`"));

        let st = &gloss.get("study").expect("study").meaning;
        assert!(st.contains("anytime-valid") && st.contains("fixed-n"));

        assert!(
            gloss
                .get("wreath-product")
                .expect("wreath-product")
                .meaning
                .contains("K ≀ H")
        );
        assert!(
            gloss
                .get("verb")
                .expect("verb")
                .meaning
                .contains("`cluster.verb`")
        );
        assert!(gloss.get("unknown").expect("unknown").meaning.contains(
            "a solver failure, a timeout or an unenclosed branch never yields success or failure"
        ));

        // Code literals and subsystem rows.
        for (id, want_kind) in [
            ("screening", TermKind::Label),
            ("strict", TermKind::Label),
            ("sync-wait-ms", TermKind::Quantity),
            ("tier-sensitive", TermKind::Label),
            ("unknown", TermKind::Label),
        ] {
            let row = gloss.get(id).unwrap_or_else(|| panic!("missing {id}"));
            assert!(row.code, "{id} must have code = true");
            assert_eq!(row.kind, want_kind, "{id} kind mismatch");
        }

        for sub in [
            "sensorium",
            "sinew",
            "skeleton",
            "spark",
            "tether",
            "traction",
        ] {
            let row = gloss.get(sub).unwrap_or_else(|| panic!("missing {sub}"));
            assert_eq!(
                row.kind,
                TermKind::Subsystem,
                "{sub} must be kind = subsystem"
            );
        }
    }

    #[test]
    fn ids_are_slugs() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'S', 'Z');
        for row in &rows {
            assert!(
                is_valid_ascii_slug(&row.id),
                "id `{}` must match ^[a-z0-9]+(-[a-z0-9]+)*$",
                row.id
            );
        }

        let tau = gloss
            .get("top-weighted-tau")
            .expect("top-weighted-tau slug");
        assert_eq!(tau.term, "Top-weighted τ");

        let sw = gloss.get("sync-wait-ms").expect("sync-wait-ms slug");
        assert_eq!(sw.term, "sync_wait_ms");
        assert!(sw.code);

        let tc = gloss.get("toolchain-t").expect("toolchain-t slug");
        assert_eq!(tc.term, "Toolchain T");
    }

    #[test]
    fn meanings_match_frozen_table() {
        let root = repo_root();
        let gloss = load_workspace_glossary();
        let tsv = fs::read_to_string(
            root.join("crates/frob-conformance/tests/fixtures/glossary/s_to_z.tsv"),
        )
        .expect("read s_to_z.tsv");
        let doc = fs::read_to_string(root.join("docs/GLOSSARY.md")).expect("read docs/GLOSSARY.md");

        let mut checked = 0usize;
        for (idx, line) in tsv.lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(
                cols.len(),
                3,
                "s_to_z.tsv line {} must have 3 tab columns",
                idx + 1
            );
            let (id, want_term, want_meaning) = (cols[0], cols[1], cols[2]);
            let row = gloss
                .get(id)
                .unwrap_or_else(|| panic!("missing glossary id `{id}` from s_to_z.tsv"));
            assert_eq!(row.term, want_term, "{id} term mismatch");
            assert_eq!(row.meaning, want_meaning, "{id} meaning mismatch");
            assert!(
                doc.contains(&format!("| {} |", want_meaning.replace('|', "\\|"))),
                "docs/GLOSSARY.md must print `{id}` meaning verbatim"
            );
            checked += 1;
        }
        assert_eq!(checked, 78, "s_to_z.tsv must cover all 78 rows");
    }
}

/// NAB-03: term records A to C (Acceptance predicate to Crossover reuse count), 73 rows.
mod a_to_c {
    use super::*;

    const FROZEN_A_TO_C_IDS: [&str; 73] = [
        "acceptance-predicate",
        "adjoint",
        "admission-gate",
        "adr",
        "airlock",
        "alias-witness",
        "amdahl-ledger",
        "anchored-position",
        "annex",
        "answer",
        "anytime-valid-study",
        "archetype-design",
        "archetype-interior",
        "arena-device",
        "arena-subsystem",
        "artifact-graph",
        "artifact-guard",
        "assumption-lattice",
        "atelier",
        "audit-lane",
        "augur",
        "authority-model",
        "autopsy",
        "background-referee",
        "base-interval",
        "baseline-controller",
        "batch-composition-invariance",
        "battery-evaluation",
        "bead",
        "bet",
        "brick-pool",
        "brownout",
        "budget-stop",
        "build-packet",
        "campaign-design",
        "campaign-qualification",
        "campaign-quotienting",
        "canonical-form",
        "capability-scope",
        "capacity-bias",
        "card",
        "cascade",
        "causal-policy",
        "cayley-map",
        "ceiling",
        "cell-clearance",
        "cell-mission",
        "cell-reality",
        "certificate-bundle",
        "certified",
        "chronicle",
        "chunk",
        "claim",
        "claim-product",
        "clearance-complex",
        "clock-contract",
        "cohort",
        "cold-run",
        "commit-fence",
        "committed-frontier",
        "compute-envelope",
        "confirmation-world",
        "conformal-margin",
        "construction",
        "contact-capacity",
        "contact-law",
        "controller-arm",
        "convergence-gate",
        "cortex",
        "cosserat-rod",
        "counterexample",
        "coupled-island",
        "crossover-reuse-count",
    ];

    fn check_anchored_position(meaning: &str) -> Result<(), String> {
        if !meaning.contains("8 m") {
            return Err(format!(
                "Anchored position meaning must contain `8 m`, got `{meaning}`"
            ));
        }
        if !meaning.contains("[−4, 4) m") {
            return Err(format!(
                "Anchored position meaning must contain `[−4, 4) m`, got `{meaning}`"
            ));
        }
        Ok(())
    }

    #[test]
    fn count_is_73() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'A', 'C');
        assert_eq!(rows.len(), 73, "expected 73 terms in A..C");

        let count_letter = |ch: char| rows.iter().filter(|t| first_sort_letter(t) == ch).count();
        assert_eq!(count_letter('A'), 23);
        assert_eq!(count_letter('B'), 11);
        assert_eq!(count_letter('C'), 39);

        // Every record except ADR has non-empty defined_in or constructs; ADR is structural.
        for row in &rows {
            if row.id == "adr" {
                assert!(row.structural, "ADR must have structural = true");
                assert!(row.defined_in.is_empty());
                assert!(row.constructs.is_empty());
            } else {
                assert!(
                    !row.structural,
                    "{} must not be marked structural in A..C",
                    row.id
                );
                assert!(
                    !row.defined_in.is_empty() || !row.constructs.is_empty(),
                    "{} must have non-empty defined_in or constructs",
                    row.id
                );
            }
        }
        for constructs_only in ["cayley-map", "canonical-form", "ceiling"] {
            let row = gloss
                .get(constructs_only)
                .unwrap_or_else(|| panic!("missing {constructs_only}"));
            assert!(row.defined_in.is_empty());
            assert!(!row.constructs.is_empty());
        }
    }

    #[test]
    fn order_matches_frozen_list() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'A', 'C');
        let actual_ids: Vec<&str> = rows.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(actual_ids, FROZEN_A_TO_C_IDS);

        // Negative control: swapping Cascade and Causal policy must fail gloss.unsorted.
        let swapped = r#"
schema = "frob.glossary/1"

[[term]]
id = "causal-policy"
term = "Causal policy"
kind = "concept"
meaning = "A map from the history of arrived packets to commands; the policy class Π_Y of a mission query"
defined_in = ["§20.15"]
constructs = ["C-19"]

[[term]]
id = "cascade"
term = "Cascade"
kind = "concept"
meaning = "The six-stage co-design sequence: deduplicate and check, reuse and synthesize, screen, race, rank robustness, qualify"
defined_in = ["§28.11"]
"#;
        let err = glossary::parse_str(swapped, "swapped_cascade.toml")
            .expect_err("swapping Cascade and Causal policy must fail loader");
        assert_eq!(err.code, GlossaryErrorCode::Unsorted);
        assert_eq!(err.code.as_str(), "gloss.unsorted");

        // Negative control: table order (Arena subsystem before Arena device) fails gloss.unsorted.
        let unsorted_arena = r#"
schema = "frob.glossary/1"

[[term]]
id = "arena-subsystem"
term = "Arena"
sense = "subsystem"
kind = "subsystem"
meaning = "The subsystem that owns tasks, requirements, fixtures, metrics and the qualification lane"
defined_in = ["§24"]

[[term]]
id = "arena-device"
term = "Arena"
sense = "device"
kind = "concept"
meaning = "The preallocated structure-of-arrays slabs that hold every per-world quantity on a device; no allocation after environment creation"
defined_in = ["§21.10"]
"#;
        let err = glossary::parse_str(unsorted_arena, "unsorted_arena.toml")
            .expect_err("Arena subsystem before Arena device must fail gloss.unsorted");
        assert_eq!(err.code, GlossaryErrorCode::Unsorted);
    }

    #[test]
    fn senses() {
        let gloss = load_workspace_glossary();

        let senses_for = |name: &str| -> Vec<&str> {
            gloss
                .lookup(name)
                .into_iter()
                .map(|t| t.sense.as_str())
                .collect()
        };
        assert_eq!(senses_for("Archetype"), vec!["design", "interior"]);
        assert_eq!(senses_for("Arena"), vec!["device", "subsystem"]);
        assert_eq!(senses_for("Campaign"), vec!["design", "qualification"]);
        assert_eq!(senses_for("Cell"), vec!["clearance", "mission", "reality"]);
        assert_eq!(senses_for("Battery"), vec!["evaluation"]);

        // Multi-name alias resolution required by NAB-03 acceptance criteria.
        let coadj = gloss.lookup("coadjoint");
        assert_eq!(
            coadj.len(),
            1,
            "lookup(\"coadjoint\") must resolve uniquely"
        );
        assert_eq!(coadj[0].id, "adjoint");
        assert_eq!(coadj[0].printed_term, "Adjoint, coadjoint");

        let warm = gloss.lookup("warm campaign");
        assert_eq!(
            warm.len(),
            1,
            "lookup(\"warm campaign\") must resolve uniquely"
        );
        assert_eq!(warm[0].id, "cold-run");
        assert_eq!(warm[0].printed_term, "Cold run, warm campaign");

        // Negative control: deleting `sense` on one Cell record fails gloss.missing-sense.
        let missing_cell_sense = r#"
schema = "frob.glossary/1"

[[term]]
id = "cell-clearance"
term = "Cell"
kind = "concept"
meaning = "A cube of the (x, y, ψ) grid of a clearance complex, with two one-sided clearances"
defined_in = ["§19.11"]

[[term]]
id = "cell-mission"
term = "Cell"
sense = "mission"
kind = "concept"
meaning = "A box of a design family's parameter space that carries one verdict and one certificate"
defined_in = ["§25.3"]
"#;
        let err = glossary::parse_str(missing_cell_sense, "cell_missing_sense.toml")
            .expect_err("deleting sense on one Cell record must fail gloss.missing-sense");
        assert_eq!(err.code, GlossaryErrorCode::MissingSense);
        assert_eq!(err.code.as_str(), "gloss.missing-sense");
    }

    #[test]
    fn subsystem_rows() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'A', 'C');

        let actual: BTreeSet<&str> = rows
            .iter()
            .filter(|t| t.kind == TermKind::Subsystem)
            .map(|t| t.term.as_str())
            .collect();
        let expected: BTreeSet<&str> = [
            "Airlock",
            "Arena",
            "Atelier",
            "Augur",
            "Autopsy",
            "Chronicle",
            "Cortex",
        ]
        .into_iter()
        .collect();
        assert_eq!(
            actual, expected,
            "A..C subsystem records must match the 7 A..C subsystems exactly"
        );
        assert_ne!(
            gloss.get("arena-device").expect("arena-device").kind,
            TermKind::Subsystem,
            "Arena (device) must not have kind = subsystem"
        );
    }

    #[test]
    fn pinned_values() {
        let gloss = load_workspace_glossary();

        let ap = &gloss
            .get("anchored-position")
            .expect("anchored-position")
            .meaning;
        check_anchored_position(ap).expect("Anchored position pinned values");
        // Negative control: changing "8 m" to "4 m" must fail pinned_values.
        let mutated_ap = ap.replace("8 m", "4 m");
        assert!(
            check_anchored_position(&mutated_ap).is_err(),
            "changing 8 m to 4 m must fail anchored-position check"
        );

        assert!(
            gloss
                .get("brownout")
                .expect("brownout")
                .meaning
                .contains("E²/(4·R)")
        );
        let ce = &gloss
            .get("compute-envelope")
            .expect("compute-envelope")
            .meaning;
        assert!(ce.contains("16 GiB, 8 cores, one hour"));
        assert!(ce.contains("one device"));

        let cm = &gloss
            .get("conformal-margin")
            .expect("conformal-margin")
            .meaning;
        assert!(cm.contains("q̂"));
        assert!(cm.contains("⌈(n + 1)·(1 − α)⌉"));

        assert!(
            gloss
                .get("cayley-map")
                .expect("cayley-map")
                .meaning
                .contains("(I − x/2)⁻¹(I + x/2)")
        );
        assert!(
            gloss
                .get("construction")
                .expect("construction")
                .meaning
                .contains("C-01 to C-40")
        );

        // Additional verbatim formulas and enumerations named in NAB-03 special cases.
        assert!(
            gloss
                .get("adjoint")
                .expect("adjoint")
                .meaning
                .contains("ad*_ξ = ad_ξᵀ with no minus sign, so that μ̇ = ad*_ξ μ + w")
        );
        let cl = &gloss.get("contact-law").expect("contact-law").meaning;
        for code in ["CL-1", "CL-2", "CL-M", "CL-H"] {
            assert!(cl.contains(code), "Contact law must contain {code}");
        }
        let cascade = &gloss.get("cascade").expect("cascade").meaning;
        for stage in [
            "deduplicate and check",
            "reuse and synthesize",
            "screen",
            "race",
            "rank robustness",
            "qualify",
        ] {
            assert!(cascade.contains(stage), "Cascade must contain `{stage}`");
        }
        let claim = &gloss.get("claim").expect("claim").meaning;
        for kind in [
            "Proof",
            "Known answer",
            "Parity",
            "Fidelity",
            "Design comparison",
            "Reality",
            "Performance",
        ] {
            assert!(claim.contains(kind), "Claim must contain `{kind}`");
        }
        let card = &gloss.get("card").expect("card").meaning;
        for kind in [
            "actuator",
            "battery",
            "transmission",
            "interface",
            "material",
            "optical",
            "sensor",
            "payload",
        ] {
            assert!(
                card.contains(kind),
                "Card must contain `.fcard` kind `{kind}`"
            );
        }
        assert!(gloss.get("annex").expect("annex").meaning.contains(
            "`lean/`. `surface/frob-mcp` is a member of the core workspace, not an annex"
        ));
    }

    #[test]
    fn alias_witness_points_at_indistinguishability_witness() {
        let gloss = load_workspace_glossary();
        let aw = gloss.get("alias-witness").expect("alias-witness");
        assert_eq!(aw.see, "indistinguishability-witness");
        assert_eq!(aw.defined_in, vec!["§20.12"]);

        let target = gloss
            .get(&aw.see)
            .expect("alias-witness `see` target must exist in registry (NAB-05)");
        assert_eq!(target.id, "indistinguishability-witness");

        // Negative control: unresolved `see` fails loader with gloss.see-unresolved.
        let broken_see = r#"
schema = "frob.glossary/1"

[[term]]
id = "alias-witness"
term = "Alias witness"
kind = "record"
meaning = "See indistinguishability witness; the observation-alias form of §20.12 names two distant states that deliver the same readings"
defined_in = ["§20.12"]
see = "nonexistent-witness"
"#;
        let err = glossary::parse_str(broken_see, "broken_see.toml")
            .expect_err("unresolved `see` must fail loader");
        assert_eq!(err.code, GlossaryErrorCode::SeeUnresolved);
        assert_eq!(err.code.as_str(), "gloss.see-unresolved");
    }

    #[test]
    fn meanings_match_frozen_table() {
        let root = repo_root();
        let gloss = load_workspace_glossary();
        let tsv = fs::read_to_string(
            root.join("crates/frob-conformance/tests/fixtures/glossary/a_to_c.tsv"),
        )
        .expect("read a_to_c.tsv");
        let doc = fs::read_to_string(root.join("docs/GLOSSARY.md")).expect("read docs/GLOSSARY.md");

        let mut checked = 0usize;
        for (idx, line) in tsv.lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(
                cols.len(),
                3,
                "a_to_c.tsv line {} must have 3 tab columns",
                idx + 1
            );
            let (id, want_term, want_meaning) = (cols[0], cols[1], cols[2]);
            let row = gloss
                .get(id)
                .unwrap_or_else(|| panic!("missing glossary id `{id}` from a_to_c.tsv"));
            assert_eq!(row.term, want_term, "{id} term mismatch");
            assert_eq!(row.meaning, want_meaning, "{id} meaning mismatch");
            assert!(
                doc.contains(&format!("| {} |", want_meaning.replace('|', "\\|"))),
                "docs/GLOSSARY.md must print `{id}` meaning verbatim"
            );
            checked += 1;
        }
        assert_eq!(checked, 73, "a_to_c.tsv must cover all 73 rows");
    }
}

/// NAB-06: term records N to R (Negative control to Rung), 65 plan-time rows + added Reflex = 66 rows.
mod n_to_r {
    use super::*;

    const FROZEN_N_TO_R_IDS: [&str; 66] = [
        "negative-control",
        "nemesis",
        "neutral-adjudicator",
        "no-authorization-flags",
        "noninterference",
        "north-star-scenario",
        "null-fork",
        "observability-gramian",
        "observation-preserving-subgroup",
        "one-step-defect",
        "optical-volume",
        "packet-queue",
        "padding",
        "paired-lower-bound",
        "parameter-variant",
        "partial-ten-fold-gate",
        "patch-reduction",
        "per-world-mutable-state",
        "phase-accumulator",
        "phase-ledger",
        "phylum",
        "pilot",
        "placebo-fork",
        "placement-receipt",
        "planted-winner",
        "polarity",
        "port",
        "posture",
        "potency-control",
        "power-of-two-similarity-test",
        "pre-analysis",
        "precision-profile",
        "preflight",
        "probability-of-necessity",
        "probe",
        "promotion",
        "proof-kind",
        "proved",
        "provisional",
        "pseudo-inertia",
        "qualification-lane",
        "quality-diversity-archive",
        "rank-agreement",
        "rational-clock",
        "reality-band",
        "reality-status",
        "referee",
        "referee-coverage",
        "reflex",
        "refusal",
        "region-certificate",
        "registered-prediction",
        "replication-kit",
        "requirement",
        "rescue-rate",
        "restricted-mean-time",
        "retraction",
        "retrofit",
        "return-map",
        "reuse-grade",
        "revalidation",
        "rewrite-class",
        "rigid-proxy",
        "robustness",
        "rotor-port",
        "rung",
    ];

    const REALITY_STATUSES: [&str; 6] = [
        "no-claim",
        "synthetic",
        "published-anchor",
        "candidate",
        "calibrated",
        "retired",
    ];

    const NO_AUTH_FLAGS: [&str; 4] = [
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
        "fabrication_released",
    ];

    fn check_subsystems_in_range(
        rows: &[&Term],
        expected_from_table: &BTreeSet<String>,
    ) -> Result<(), String> {
        let actual: BTreeSet<String> = rows
            .iter()
            .filter(|t| t.kind == TermKind::Subsystem)
            .map(|t| t.term.clone())
            .collect();
        if &actual != expected_from_table {
            return Err(format!(
                "N..R subsystem terms {actual:?} do not match subsystems.toml N..R set {expected_from_table:?}"
            ));
        }
        Ok(())
    }

    fn check_reality_statuses(meaning: &str) -> Result<(), String> {
        for status in REALITY_STATUSES {
            let token = format!("`{status}`");
            if !meaning.contains(&token) {
                return Err(format!(
                    "Reality status meaning missing `{status}`: `{meaning}`"
                ));
            }
        }
        Ok(())
    }

    /// Parse and evaluate the qualification-lane error-budget rule from the glossary row's text.
    ///
    /// Supports the telescoping budget `α_i = α/[i·(i + 1)]` (whose series converges to `α`)
    /// and explicitly distinguishes a divergent harmonic rule `α_i = α/i` as a negative control.
    fn eval_qualification_budget_from_row(meaning: &str, alpha: f64) -> Result<[f64; 3], String> {
        let eval_term: fn(f64, usize) -> f64 = if meaning.contains("α_i = α/[i·(i + 1)]") {
            |a, i| a / (i as f64 * (i + 1) as f64)
        } else if meaning.contains("α_i = α/i") {
            |a, i| a / (i as f64)
        } else {
            return Err(format!(
                "Qualification lane meaning does not state a recognized α_i budget formula: `{meaning}`"
            ));
        };

        let first_three = [
            eval_term(alpha, 1),
            eval_term(alpha, 2),
            eval_term(alpha, 3),
        ];
        let partial_sum: f64 = (1..=10_000).map(|i| eval_term(alpha, i)).sum();
        if partial_sum > alpha + 1e-12 {
            return Err(format!(
                "error budget sum over i=1..=10000 ({partial_sum:.6}) exceeds total budget α={alpha}"
            ));
        }
        // Telescoping closed form Σ_{i=1}^N 1/[i·(i+1)] = 1 - 1/(N+1).
        let expected_partial = alpha * (1.0 - 1.0 / 10_001.0);
        if (partial_sum - expected_partial).abs() > 1e-12 {
            return Err(format!(
                "partial sum {partial_sum:.12} != expected telescoping sum {expected_partial:.12}"
            ));
        }
        Ok(first_three)
    }

    #[test]
    fn count_is_66() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'N', 'R');
        assert_eq!(rows.len(), 66, "expected 66 terms in N..R (65 + Reflex)");

        let count_letter = |ch: char| rows.iter().filter(|t| first_sort_letter(t) == ch).count();
        assert_eq!(count_letter('N'), 7);
        assert_eq!(count_letter('O'), 4);
        assert_eq!(count_letter('P'), 29);
        assert_eq!(count_letter('Q'), 2);
        assert_eq!(count_letter('R'), 24);
    }

    #[test]
    fn order_matches_frozen_list() {
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'N', 'R');
        let actual_ids: Vec<&str> = rows.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(actual_ids, FROZEN_N_TO_R_IDS);

        let reflex_idx = actual_ids
            .iter()
            .position(|&id| id == "reflex")
            .expect("Reflex must exist in N..R");
        assert_eq!(actual_ids[reflex_idx - 1], "referee-coverage");
        assert_eq!(actual_ids[reflex_idx + 1], "refusal");

        let reflex = gloss.get("reflex").expect("reflex record");
        assert_eq!(
            reflex.meaning,
            "The subsystem that owns state estimation, model-based control, gait orbits, skill artifacts and runtime shields; its crates are `frob-control`, `frob-gait` and `frob-shield`"
        );
        assert_eq!(reflex.defined_in, vec!["§22"]);
    }

    #[test]
    fn subsystems_in_range() {
        let root = repo_root();
        let gloss = load_workspace_glossary();
        let rows = range_terms(&gloss, 'N', 'R');

        let sub_reg = SubsystemsRegistry::load(&root).expect("load registries/subsystems.toml");
        assert_eq!(
            sub_reg.subsystems.len(),
            23,
            "plan-time subsystem table has 23 subsystems"
        );

        let expected_nr: BTreeSet<String> = sub_reg
            .subsystems
            .iter()
            .filter(|s| {
                let first = s
                    .name
                    .chars()
                    .next()
                    .expect("non-empty subsystem name")
                    .to_ascii_uppercase();
                ('N'..='R').contains(&first)
            })
            .map(|s| s.name.clone())
            .collect();
        let want_literal: BTreeSet<String> = ["Nemesis", "Phylum", "Reflex"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(expected_nr, want_literal);

        check_subsystems_in_range(&rows, &expected_nr)
            .expect("N..R subsystem rows must match registries/subsystems.toml");

        // Negative control: deleting the Reflex record must fail subsystems_in_range.
        let without_reflex: Vec<&Term> =
            rows.iter().copied().filter(|t| t.id != "reflex").collect();
        assert!(
            check_subsystems_in_range(&without_reflex, &expected_nr).is_err(),
            "deleting Reflex must fail subsystems_in_range"
        );
    }

    #[test]
    fn no_authorization_flags_are_four() {
        let gloss = load_workspace_glossary();
        let row = gloss
            .get("no-authorization-flags")
            .expect("no-authorization-flags");

        let backticked: Vec<&str> = row.meaning.split('`').skip(1).step_by(2).collect();
        assert_eq!(
            backticked,
            NO_AUTH_FLAGS.to_vec(),
            "no-authorization-flags must list the exact four flags verbatim"
        );
        assert!(row.meaning.contains("always false, with no setter"));

        for flag in NO_AUTH_FLAGS {
            let hits = gloss.lookup(flag);
            assert_eq!(
                hits.len(),
                1,
                "lookup(\"{flag}\") must resolve uniquely to no-authorization-flags"
            );
            assert_eq!(hits[0].id, "no-authorization-flags");
        }
    }

    #[test]
    fn pinned_values() {
        let root = repo_root();
        let gloss = load_workspace_glossary();

        // Qualification lane formula + known-answer evaluation + α/i negative control.
        let ql = &gloss
            .get("qualification-lane")
            .expect("qualification-lane")
            .meaning;
        assert!(ql.contains("α_i = α/[i·(i + 1)]"));
        let levels = eval_qualification_budget_from_row(ql, 0.05)
            .expect("α_i = α/[i·(i + 1)] converges to α");
        assert!((levels[0] - 0.025).abs() < 1e-12);
        assert!((levels[1] - (0.05 / 6.0)).abs() < 1e-12);
        assert!((levels[2] - (0.05 / 12.0)).abs() < 1e-12);

        let divergent_ql = ql.replace("α_i = α/[i·(i + 1)]", "α_i = α/i");
        assert!(
            eval_qualification_budget_from_row(&divergent_ql, 0.05).is_err(),
            "writing the qualification budget as α/i must fail the evaluation test"
        );

        assert!(
            gloss
                .get("restricted-mean-time")
                .expect("restricted-mean-time")
                .meaning
                .contains("E[min(T, H)]")
        );
        assert!(
            gloss
                .get("robustness")
                .expect("robustness")
                .meaning
                .contains("ρ = ψ/s")
        );
        let pi = &gloss.get("pseudo-inertia").expect("pseudo-inertia").meaning;
        assert!(pi.contains("[[Σ, h], [hᵀ, m]]"));
        assert!(pi.contains("4×4"));

        assert!(
            gloss
                .get("paired-lower-bound")
                .expect("paired-lower-bound")
                .meaning
                .contains("95%")
        );

        // Reality status + negative control dropping `retired`.
        let rs = &gloss.get("reality-status").expect("reality-status").meaning;
        check_reality_statuses(rs).expect("all six reality statuses present verbatim");
        let missing_retired = rs.replace(" or `retired`", "");
        assert!(
            check_reality_statuses(&missing_retired).is_err(),
            "dropping `retired` from reality statuses must fail pinned_values"
        );

        assert!(
            gloss
                .get("reuse-grade")
                .expect("reuse-grade")
                .meaning
                .contains("1 identity, 2 dependency, 3 implication, 4 none")
        );

        // Partial ten-fold gate carries GATE-TENFOLD-06 in constructs and GATE-TENFOLD-07 in meaning.
        let ptf = gloss
            .get("partial-ten-fold-gate")
            .expect("partial-ten-fold-gate");
        assert!(
            ptf.constructs.iter().any(|c| c == "GATE-TENFOLD-06"),
            "Partial ten-fold gate constructs must contain GATE-TENFOLD-06"
        );
        assert!(
            ptf.constructs.iter().any(|c| c == "BET-13"),
            "Partial ten-fold gate constructs must contain BET-13"
        );
        assert_eq!(ptf.defined_in, vec!["§39.12"]);
        assert!(
            ptf.meaning.contains("GATE-TENFOLD-07"),
            "Partial ten-fold gate meaning must contain GATE-TENFOLD-07"
        );
        let doc = fs::read_to_string(root.join("docs/GLOSSARY.md")).expect("read docs/GLOSSARY.md");
        let ptf_line = doc
            .lines()
            .find(|l| l.starts_with("| Partial ten-fold gate |"))
            .expect("Partial ten-fold gate row in docs/GLOSSARY.md");
        assert!(ptf_line.contains("GATE-TENFOLD-06") && ptf_line.contains("GATE-TENFOLD-07"));

        // Code literal `provisional` (kind label) + remaining NAB-06 verbatim enumerations & formulas.
        let prov = gloss.get("provisional").expect("provisional");
        assert!(prov.code);
        assert_eq!(prov.kind, TermKind::Label);

        let posture = &gloss.get("posture").expect("posture").meaning;
        for name in ["Consume", "Subprocess", "Lift", "Oracle", "Pattern"] {
            assert!(posture.contains(name), "Posture must contain `{name}`");
        }

        let pp = &gloss
            .get("precision-profile")
            .expect("precision-profile")
            .meaning;
        assert!(pp.contains("`default`") && pp.contains("`stiff`"));

        assert!(
            gloss
                .get("preflight")
                .expect("preflight")
                .meaning
                .contains("eight stages of `design check`")
        );

        let port = &gloss.get("port").expect("port").meaning;
        for kind in ["mechanical", "shaft", "electrical", "thermal", "signal"] {
            assert!(port.contains(kind), "Port must contain `{kind}`");
        }

        let rw = &gloss.get("rewrite-class").expect("rewrite-class").meaning;
        assert!(rw.contains("Class E") && rw.contains("class R"));
        assert!(rw.contains("round-to-nearest with contraction off"));

        assert!(
            gloss
                .get("observability-gramian")
                .expect("observability-gramian")
                .meaning
                .contains("W = Σ Φᵀ·Hᵀ·R⁻¹·H·Φ")
        );
        assert!(
            gloss
                .get("probability-of-necessity")
                .expect("probability-of-necessity")
                .meaning
                .contains("PN(c) = P(no failure under do(¬c) given failure)")
        );
        assert!(
            gloss
                .get("reality-band")
                .expect("reality-band")
                .meaning
                .contains("[ŷ − q̂, ŷ + q̂]")
        );
        assert!(
            gloss
                .get("north-star-scenario")
                .expect("north-star-scenario")
                .meaning
                .contains("NS-01 to NS-24")
        );
        assert!(
            gloss
                .get("region-certificate")
                .expect("region-certificate")
                .meaning
                .contains("at most about six design parameters")
        );
        let nonint = &gloss
            .get("noninterference")
            .expect("noninterference")
            .meaning;
        for phrase in [
            "presentation",
            "hidden truth",
            "unused sensors",
            "batch composition",
            "optics and contact cards",
        ] {
            assert!(
                nonint.contains(phrase),
                "Noninterference must contain `{phrase}`"
            );
        }
    }

    #[test]
    fn meanings_match_frozen_table() {
        let root = repo_root();
        let gloss = load_workspace_glossary();
        let tsv = fs::read_to_string(
            root.join("crates/frob-conformance/tests/fixtures/glossary/n_to_r.tsv"),
        )
        .expect("read n_to_r.tsv");
        let doc = fs::read_to_string(root.join("docs/GLOSSARY.md")).expect("read docs/GLOSSARY.md");

        let mut checked = 0usize;
        for (idx, line) in tsv.lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(
                cols.len(),
                3,
                "n_to_r.tsv line {} must have 3 tab columns",
                idx + 1
            );
            let (id, want_term, want_meaning) = (cols[0], cols[1], cols[2]);
            let row = gloss
                .get(id)
                .unwrap_or_else(|| panic!("missing glossary id `{id}` from n_to_r.tsv"));
            assert_eq!(row.term, want_term, "{id} term mismatch");
            assert_eq!(row.meaning, want_meaning, "{id} meaning mismatch");
            assert!(
                doc.contains(&format!("| {} |", want_meaning.replace('|', "\\|"))),
                "docs/GLOSSARY.md must print `{id}` meaning verbatim"
            );
            checked += 1;
        }
        assert_eq!(checked, 65, "n_to_r.tsv must cover all 65 plan-time rows");
    }
}
