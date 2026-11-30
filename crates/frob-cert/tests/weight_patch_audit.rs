//! End-to-end `frob-cert` bundle verification tests for `weight-patch-audit` v1 (`UWSP-04`).
//!
//! Strictly `std`-only, zero floats, verifying accept + planted negative controls through
//! `frob_cert::audit_bytes` (`frob-verify` engine).

use frob_cert::blake3;
use frob_cert::kinds::registry::Class;
use frob_cert::kinds::rules::{
    REFUSAL_CLASS_ABOVE_CAP, REFUSAL_FLAG_VIOLATION, REFUSAL_UNKNOWN_PROOF_KIND, RuleId,
};
use frob_cert::kinds::weight_patch_audit::compute_lineage_merkle_root;
use frob_cert::{Verdict, audit_bytes};

fn build_bundle(
    claim_class: &str,
    proof_version: u32,
    exec_auth: bool,
    query_interim: bool,
    relabel_stage2_owner: bool,
    tamper_e_final: bool,
) -> String {
    let parent = format!("w:{}", "a".repeat(64));
    let patched = format!("w:{}", "b".repeat(64));
    let patch = format!("wp:{}", "c".repeat(64));
    let lineage_root = compute_lineage_merkle_root(&parent, &patched, &patch);

    let policy_class_json = format!(
        "{{\"authority\":\"wsp-head-patch\",\"channel\":\"action-head@1\",\"indexing\":\"weight-id\",\"kind\":\"causal\",\"randomization\":\"none\",\"timing\":{{\"arrival\":\"before-decision\",\"clock\":\"step\"}},\"weight_id\":\"{patched}\"}}"
    );
    let policy_class_hex = blake3::hash_hex(policy_class_json.as_bytes());
    let domain_json = "{\"cell\":{\"closed\":[true,true],\"hi\":[\"1\",\"1\"],\"lo\":[\"0\",\"1\"]},\"chart\":\"paired-suite-outcome\"}";
    let query_bytes = format!(
        "{{\"assumptions\":[],\"domain\":{domain_json},\"interim\":{query_interim},\"parent_weight_id\":\"{parent}\",\"patch_id\":\"{patch}\",\"patched_weight_id\":\"{patched}\",\"policy_class\":{policy_class_json},\"quantifiers\":[],\"schema\":\"frob.wsp.query/1\",\"suite\":\"split-mu\"}}"
    );
    let query_blake3 = blake3::hash_hex(query_bytes.as_bytes());
    let query_escaped = query_bytes.replace('\\', "\\\\").replace('"', "\\\"");

    // 10 steps with lambda=4/5, outcome=1 -> E_final = (7/5)^10 = 282475249 / 9765625 > 20.
    let step = "{\"lambda\":[\"4\",\"5\"],\"outcome\":[\"1\",\"1\"]}";
    let steps_json = vec![step; 10].join(",");
    let declared_e = if tamper_e_final {
        "[\"21\",\"1\"]"
    } else {
        "[\"282475249\",\"9765625\"]"
    };

    let stage_rec = |num: i64, owner: &str, interim: bool| -> String {
        let domain = if interim {
            "frob.wsp.stage.interim/1"
        } else {
            "frob.wsp.stage.owner/1"
        };
        blake3::hash_hex(format!("{domain}\0stage:{num}:{owner}").as_bytes())
    };
    let s1 = format!(
        "{{\"implementation\":\"interim\",\"owner_bead\":\"BD-124\",\"passed\":true,\"receipt_digest\":\"{}\",\"stage\":1}}",
        stage_rec(1, "BD-124", true)
    );
    let s2_imp = if relabel_stage2_owner {
        "owner:BD-267"
    } else {
        "interim"
    };
    let s2 = format!(
        "{{\"implementation\":\"{s2_imp}\",\"owner_bead\":\"BD-267\",\"passed\":true,\"receipt_digest\":\"{}\",\"stage\":2}}",
        stage_rec(2, "BD-267", true)
    );
    let s3 = format!(
        "{{\"implementation\":\"interim\",\"owner_bead\":\"BD-263\",\"passed\":true,\"receipt_digest\":\"{}\",\"stage\":3}}",
        stage_rec(3, "BD-263", true)
    );
    let s4 = format!(
        "{{\"implementation\":\"interim\",\"owner_bead\":\"BD-259\",\"passed\":true,\"receipt_digest\":\"{}\",\"stage\":4}}",
        stage_rec(4, "BD-259", true)
    );
    let s5 = format!(
        "{{\"implementation\":\"owner:UWSP-04\",\"owner_bead\":\"UWSP-04\",\"passed\":true,\"receipt_digest\":\"{}\",\"stage\":5}}",
        stage_rec(5, "UWSP-04", false)
    );

    let payload_json = format!(
        "{{\"alpha\":[\"1\",\"20\"],\"anchor_leakage\":[\"1\",\"1000\"],\"claim_carries_interim\":true,\"declared_e_final\":{declared_e},\"e_process_steps\":[{steps_json}],\"edit_dof\":4,\"eps_leak\":[\"1\",\"100\"],\"eps_sym\":[\"1\",\"100\"],\"held_out_regression\":[\"1\",\"1000\"],\"lineage_merkle_root\":\"{lineage_root}\",\"max_edit_dof_ratio\":[\"1\",\"10\"],\"max_params_appended\":64,\"max_regression\":[\"1\",\"200\"],\"params_appended\":0,\"params_modified\":8,\"params_total\":256,\"parent_weight_id\":\"{parent}\",\"patch_id\":\"{patch}\",\"patched_weight_id\":\"{patched}\",\"schema\":\"frob.cert.payload.weight-patch-audit/1\",\"stages\":[{s1},{s2},{s3},{s4},{s5}],\"symmetry_defect\":[\"1\",\"1000\"],\"symmetry_group_scope\":\"gamma-obs-only\",\"ulp_fidelity_ratio\":[\"99\",\"100\"]}}"
    );

    let render = |merkle: &str| {
        format!(
            "{{\"assumptions\":[],\"authorization\":{{\"execution_authorized\":{exec_auth},\"hardware_safety_signoff\":false,\"sim_to_real_certified\":false}},\"checker\":{{\"build\":\"0.0.1\",\"name\":\"frob-verify\"}},\"claim\":{{\"class\":\"{claim_class}\",\"horizon\":\"episode\",\"kind\":\"qualification-receipt\",\"quantifiers\":[]}},\"definitions\":{{\"clocks\":[\"step\"],\"frame\":\"head-action-space\",\"ports_ordered\":[\"latent\",\"action\"],\"units\":\"SI\"}},\"domain\":{domain_json},\"expected_verdict\":\"accept\",\"lineage\":{{\"alpha_spend\":[],\"merkle_root\":\"{merkle}\"}},\"plant\":{{\"model\":\"wsp:split-mu\",\"policy_class\":\"{policy_class_hex}\"}},\"proof\":{{\"kind\":\"weight-patch-audit\",\"payload\":{payload_json},\"primitive_equations\":[\"E_final = prod_i (1 + lambda_i * (y_i - 1/2)) >= 1/alpha over Q\"],\"version\":{proof_version}}},\"query\":{{\"blake3\":\"{query_blake3}\",\"bytes\":\"{query_escaped}\"}},\"schema\":\"frob.cert/1\"}}"
        )
    };
    let root = blake3::hash_hex(render("").as_bytes());
    render(&root)
}

#[test]
fn weight_patch_audit_valid_bundle_accepts() {
    let raw = build_bundle("Tested", 1, false, true, false, false);
    let report = audit_bytes(raw.as_bytes());
    assert_eq!(
        report.verdict,
        Verdict::Accept,
        "valid weight-patch-audit bundle must accept, got {:?}",
        report.verdict
    );
    assert_eq!(report.claim_class, Some(Class::Tested));
    let vals = report.recomputed_values.expect("recomputed values");
    assert_eq!(vals.get("interim_stages").and_then(|v| v.as_i64()), Some(4));
    assert_eq!(vals.get("passed_stages").and_then(|v| v.as_i64()), Some(5));
}

#[test]
fn weight_patch_audit_rejects_certified_overclaim() {
    let raw = build_bundle("Certified", 1, false, true, false, false);
    let report = audit_bytes(raw.as_bytes());
    match report.verdict {
        Verdict::Reject { rule, refusal, .. } => {
            assert_eq!(rule, RuleId::ClassAboveKindCap.as_str());
            assert_eq!(refusal, Some(REFUSAL_CLASS_ABOVE_CAP));
        }
        other => panic!("expected ClassAboveKindCap reject, got {other:?}"),
    }
}

#[test]
fn weight_patch_audit_rejects_unknown_version_and_true_auth_flag() {
    let bad_ver = build_bundle("Tested", 2, false, true, false, false);
    match audit_bytes(bad_ver.as_bytes()).verdict {
        Verdict::Reject { rule, refusal, .. } => {
            assert_eq!(rule, RuleId::KindVersionUnknown.as_str());
            assert_eq!(refusal, Some(REFUSAL_UNKNOWN_PROOF_KIND));
        }
        other => panic!("expected KindVersionUnknown reject, got {other:?}"),
    }

    let bad_flag = build_bundle("Tested", 1, true, true, false, false);
    match audit_bytes(bad_flag.as_bytes()).verdict {
        Verdict::Reject { rule, refusal, .. } => {
            assert_eq!(rule, RuleId::FlagsTrue.as_str());
            assert_eq!(refusal, Some(REFUSAL_FLAG_VIOLATION));
        }
        other => panic!("expected FlagsTrue reject, got {other:?}"),
    }
}

#[test]
fn weight_patch_audit_rejects_interim_laundering_and_e_value_tampering() {
    let relabel = build_bundle("Tested", 1, false, true, true, false);
    match audit_bytes(relabel.as_bytes()).verdict {
        Verdict::Reject { rule, .. } => {
            assert_eq!(rule, RuleId::WeightPatchAuditCheckFailed.as_str());
        }
        other => panic!("expected reject on relabelled interim stage, got {other:?}"),
    }

    let hidden_interim = build_bundle("Tested", 1, false, false, false, false);
    match audit_bytes(hidden_interim.as_bytes()).verdict {
        Verdict::Reject { rule, .. } => {
            assert_eq!(rule, RuleId::WeightPatchAuditCheckFailed.as_str());
        }
        other => panic!("expected reject when query omits interim=true, got {other:?}"),
    }

    let tampered = build_bundle("Tested", 1, false, true, false, true);
    match audit_bytes(tampered.as_bytes()).verdict {
        Verdict::Reject { rule, .. } => {
            assert_eq!(rule, RuleId::WeightPatchAuditCheckFailed.as_str());
        }
        other => panic!("expected reject on tampered E_final, got {other:?}"),
    }
}
