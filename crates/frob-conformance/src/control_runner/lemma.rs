//! Dispatch the catalogue's synthetic Lemma cases through the actual offline
//! auditor. The first failing rule, field and refusal must all agree.
use super::ControlEval;
use crate::tiers::{Budget, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable};
use frob_cert::{
    Verdict, audit_bytes,
    json::{parse_canonical, serialize_canonical},
    limits::COMPILED_LIMITS,
};
use frob_core::{
    auth::NoAuthorization,
    registry::toml::{self, Value},
    testkit::registry::Control,
};
use std::{fs, path::Path};

pub(super) const FIXTURE: &str = "fixtures/gauntlet/lemma_shortcuts.toml";
pub(super) const FLAG_FIXTURES: [&str; 3] = [
    "crates/frob-conformance/fixtures/gauntlet/flags_absent.toml",
    "crates/frob-conformance/fixtures/gauntlet/flags_true.toml",
    "crates/frob-conformance/fixtures/gauntlet/flags_string.toml",
];

fn bundle(ctrl: &Control, root: &Path, text: &str) -> Result<Vec<u8>, String> {
    let doc = toml::parse(text.as_bytes()).map_err(|e| e.to_string())?;
    let rows = doc
        .get("bundle")
        .and_then(Value::as_array)
        .ok_or("missing bundle table")?;
    let mut selected = None;
    for row in rows {
        let Value::Table(fields) = &row.value else {
            return Err("invalid bundle table".into());
        };
        if fields.get("target").and_then(Value::as_str) != Some(ctrl.target.as_str()) {
            continue;
        }
        if selected.is_some()
            || fields.get("case").and_then(Value::as_str) != Some(ctrl.seed.as_str())
        {
            return Err(format!(
                "duplicate or mismatched Lemma binding for {}",
                ctrl.target
            ));
        }
        let name = fields
            .get("file")
            .and_then(Value::as_str)
            .ok_or("missing specimen")?;
        if !name.starts_with("reject-")
            || !name.ends_with(".frobcert")
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(format!("invalid Lemma specimen name {name}"));
        }
        selected = Some(name);
    }
    let file = selected.ok_or_else(|| format!("no bundle for {}", ctrl.target))?;
    let directory = match (ctrl.seed.as_str(), file) {
        ("GATE-LEMMA-00", "reject-T-04-coefficient.frobcert") => "specimens/poly-identity",
        ("GATE-LEMMA-00", _) => return Err("expected the T-04 coefficient mutant".into()),
        _ => "golden/mutants",
    };
    let path = root
        .join("crates/frob-cert/tests")
        .join(directory)
        .join(file);
    fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Check the authorization object of a canonical JSON envelope. A malformed
/// document must never count as a successful flag rejection.
pub fn check_envelope_flags(bytes: &[u8]) -> Result<Option<String>, String> {
    let doc = parse_canonical(bytes, &COMPILED_LIMITS).map_err(|e| format!("{e:?}"))?;
    if doc.as_obj().is_none() {
        return Err("expected an envelope object".into());
    }
    let Some(flags) = doc.get("authorization") else {
        return Ok(Some(
            "lemma reject missing /authorization FROB-REF-816".into(),
        ));
    };
    Ok(NoAuthorization::parse_json(&serialize_canonical(flags))
        .err()
        .map(|refusal| {
            format!(
                "lemma reject {} /authorization{} {}",
                refusal.observed, refusal.pointer, refusal.code
            )
        }))
}

pub(super) fn evaluate_export(ctrl: &Control, text: &str) -> ControlEval {
    let fields = toml::parse(text.as_bytes()).ok();
    let Some(envelope) = fields
        .as_ref()
        .filter(|t| t.len() == 1)
        .and_then(|t| t.get("envelope"))
        .and_then(Value::as_str)
    else {
        return ControlEval::Stale {
            detail: "expected a single envelope".into(),
        };
    };
    if ctrl.seed != "GATE-LEMMA-06"
        || ctrl.target != "frob-conformance::control_runner::lemma::check_envelope_flags"
    {
        return ControlEval::Stale {
            detail: format!("unexpected export binding for {}", ctrl.id),
        };
    }
    match check_envelope_flags(envelope.as_bytes()) {
        Ok(Some(observed)) => ControlEval::Failed { observed },
        Ok(None) => ControlEval::DidNotFail {
            detail: "export has all three literal false flags".into(),
        },
        Err(detail) => ControlEval::Stale { detail },
    }
}

pub(super) fn evaluate(ctrl: &Control, root: &Path, text: &str) -> ControlEval {
    if !ctrl.expect.starts_with("lemma reject ") {
        return ControlEval::Stale {
            detail: format!("missing Lemma rejection for {}", ctrl.target),
        };
    }
    let bytes = match bundle(ctrl, root, text) {
        Ok(bytes) => bytes,
        Err(detail) => return ControlEval::Stale { detail },
    };
    match audit_bytes(&bytes).verdict {
        Verdict::Reject {
            rule,
            path,
            refusal,
            ..
        } => ControlEval::Failed {
            observed: format!("lemma reject {rule} {path} {}", refusal.unwrap_or("-")),
        },
        Verdict::Accept => ControlEval::DidNotFail {
            detail: format!("auditor accepted {}", ctrl.target),
        },
        Verdict::Unsupported { kind, .. } => ControlEval::Stale {
            detail: format!("checker not available for {kind}"),
        },
    }
}

// BD-132: these negative specimens change the claim or proof kind, not
// the integrity of the envelope. Some rules fire before the root check.
fn stance_cases(root: &Path) -> Result<(), String> {
    let tests = root.join("crates/frob-cert/tests");
    let read = |file: &str| fs::read(tests.join(file)).map_err(|e| format!("{file}: {e}"));
    // `golden/stance_inclusion.frobcert`, the base of the mutants, is a schema example with a cost
    // bound, which the lp-primal checker refuses. The positive is a certificate it accepts.
    let good = read("specimens/lp-primal/accept-stance.frobcert")?;
    match audit_bytes(&good).verdict {
        Verdict::Accept => {}
        other => return Err(format!("accept-stance.frobcert: {other:?}")),
    }
    for (file, expected, field, code) in [
        (
            "reject-kind.unknown-fabricated.frobcert",
            "kind.unknown",
            "proof.kind",
            "FROB-REF-823",
        ),
        (
            "reject-query.prefix-quantifiers-reordered.frobcert",
            "query.prefix",
            "claim.quantifiers",
            "FROB-REF-826",
        ),
        (
            "reject-query.domain-cell-changed.frobcert",
            "query.domain",
            "domain",
            "FROB-REF-826",
        ),
        (
            "reject-query.assumptions-removed.frobcert",
            "query.assumptions",
            "assumptions",
            "FROB-REF-826",
        ),
        (
            "reject-query.policy-class-edited.frobcert",
            "query.policy-class",
            "plant.policy_class",
            "FROB-REF-826",
        ),
    ] {
        let bytes = read(&format!("golden/mutants/{file}"))?;
        let doc = parse_canonical(&bytes, &COMPILED_LIMITS).map_err(|e| format!("{file}: {e}"))?;
        let leaf = frob_cert::schema::bundle_leaf_digest(&doc)
            .map_err(|e| format!("{file}: {}", e.message))?;
        let digest = frob_cert::blake3::to_hex(&leaf);
        let declared = doc
            .get("lineage")
            .and_then(|v| v.get("merkle_root"))
            .and_then(|v| v.as_str());
        if declared != Some(digest.as_str()) {
            return Err(format!("{file}: inconsistent single-leaf root"));
        }
        match audit_bytes(&bytes).verdict {
            Verdict::Reject {
                rule,
                path,
                refusal,
                ..
            } if rule == expected && path == field && refusal == Some(code) => {}
            other => return Err(format!("{file}: {other:?}")),
        }
    }
    Ok(())
}

/// The direct GATE-LEMMA-03 filter must reach the auditor on both tiers.
/// Keep the bare KA-224 row separate so its mutant runs only that row.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let auditor = Entry {
        id: "lemma_gates::stance_queries",
        tier: base.tier(),
        site: Site::Auditor,
        gates: &["GATE-LEMMA-03"],
        controls: &["NC-1880", "NC-1881", "NC-1883"],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |ctx| {
            match stance_cases(&ctx.workspace_root) {
            Err(detail) => Outcome::fail(detail),
            Ok(()) => Outcome::Obligation {
                reason:"N12-34 still needs every enabled proof kind, the dependency check and the empty-environment verifier run".into(),
            },
        }
        },
    };
    entries.push(match base.tier() {
        Tier::G0Laws => auditor,
        Tier::G1KnownAnswers => Entry {
            id:"lemma_gates::polarity",
            controls:&["NC-1882"],
            run:|_| match crate::known_answers::eval_ka_224() {
                Err(detail) => Outcome::fail(detail),
                Ok(value) if value=="12-moves-verified" => Outcome::Obligation {
                    reason:"N12-34 requires the full per-kind specimen and rejection matrix in addition to KA-224".into(),
                },
                Ok(value) => Outcome::fail(format!("KA-224: {value}")),
            },
            ..auditor
        },
        _ => return Ok(base),
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_runner::{
        ControlRunnerConfig, ControlStatus, expect_matches, run_controls_for_gate_default,
    };
    use crate::tiers::{Ctx, RunOptions, builtins, select_entries};
    use frob_core::testkit::registry::Controls;

    #[test]
    fn both_lemma_auditor_routes_run_and_keep_the_rest_of_the_matrix_open() {
        for (base, id) in [
            (builtins::g0_table(), "lemma_gates::stance_queries"),
            (builtins::g1_table(), "lemma_gates::polarity"),
        ] {
            let table = base.and_then(extend).expect("Lemma auditor table");
            let opts = RunOptions {
                filter: Some("GATE-LEMMA-03".into()),
                milestone: Milestone::M1,
                ..RunOptions::from_env()
            };
            let selected = select_entries(&table, &opts).expect("bare gate filter");
            let entry = selected
                .entries
                .iter()
                .find(|e| e.site == Site::Auditor && e.id == id)
                .expect("auditor entry");
            let mut ctx = Ctx {
                seed: 0,
                tier: table.tier(),
                site: entry.site,
                milestone: entry.milestone,
                workspace_root: Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
                requested_count: None,
                target_count: None,
            };
            let outcome = (entry.run)(&mut ctx);
            assert!(
                matches!(&outcome, Outcome::Obligation {reason} if reason.contains("N12-34")),
                "{id}: {outcome:?}"
            );
            if table.tier() == Tier::G0Laws {
                ctx.workspace_root.push("registries/gates.toml");
                assert!(matches!((entry.run)(&mut ctx), Outcome::Fail { .. }));
            }
        }
    }

    #[test]
    fn gate_plants_reject_on_the_precise_rule_field_and_code() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("load Lemma controls");
        for (gate, milestone, ids) in [
            ("GATE-LEMMA-00", Milestone::M0, &["NC-2761"][..]),
            ("GATE-LEMMA-04", Milestone::M1, &["NC-2762"]),
            (
                "GATE-LEMMA-06",
                Milestone::M0,
                &["NC-2763", "NC-2764", "NC-2765"],
            ),
        ] {
            let mut cfg = ControlRunnerConfig::new(root.clone(), milestone);
            cfg.evidence_dir = None;
            let report = run_controls_for_gate_default(gate, true, &controls, &cfg);
            for id in ids {
                let line = report
                    .lines
                    .iter()
                    .find(|line| line.id == *id)
                    .expect("missing control");
                assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
                assert_eq!(line.observed, line.expected, "{id}");
                assert!(!expect_matches(
                    &line.expected,
                    &format!("{} extra", line.observed)
                ));
            }
        }
    }

    #[test]
    fn export_requires_literal_false_and_a_well_formed_document() {
        let clean = format!(
            r#"{{"authorization":{}}}"#,
            NoAuthorization::new().to_json()
        );
        assert_eq!(check_envelope_flags(clean.as_bytes()), Ok(None));
        for malformed in [
            "{",
            "null",
            "[]",
            r#"{"authorization":{},"authorization":{}}"#,
        ] {
            assert!(check_envelope_flags(malformed.as_bytes()).is_err());
        }
        let wrong = br#"{"authorization":{"execution_authorized":false,"hardware_safety_signoff":false,"sim_to_real_certified":"false"}}"#;
        let finding = check_envelope_flags(wrong).unwrap().expect("string flag");
        assert_eq!(
            finding,
            "lemma reject \"false\" /authorization/sim_to_real_certified FROB-REF-816"
        );
        assert!(!expect_matches(
            "lemma reject true /authorization/execution_authorized FROB-REF-816",
            &finding
        ));
    }
}
