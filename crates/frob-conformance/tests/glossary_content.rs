//! Glossary content verification tests (`NAB-03`..`NAB-07`, `registries/glossary.toml`).
//!
//! Each letter range owns a dedicated submodule (`g_to_m`, `d_to_f`, `n_to_r`, `s_to_z`,
//! `a_to_c`) that filters `registries/glossary.toml` by canonical sort key initial letter
//! so every range's assertions hold both standalone and once all 337 rows are populated.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use frob_conformance::hypotheses::{HypothesisRegister, VerdictState};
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
