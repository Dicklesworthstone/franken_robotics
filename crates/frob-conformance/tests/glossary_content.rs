//! Glossary content verification tests (`NAB-03`..`NAB-07`, `registries/glossary.toml`).
//!
//! Each letter range owns a dedicated submodule (`g_to_m`, `d_to_f`, `n_to_r`, `s_to_z`,
//! `a_to_c`) that filters `registries/glossary.toml` by canonical sort key initial letter
//! so every range's assertions hold both standalone and once all 337 rows are populated.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use frob_conformance::hypotheses::{HypothesisRegister, VerdictState};
use frob_core::registry::glossary::{self, Glossary, Term, sort_key};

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
