//! End-to-end `frob-cert` bundle verification tests for `weight-patch-audit` v1 (`UWSP-04`, `frob-2f3tl`).
//!
//! Strictly `std`-only, zero floats, verifying accept + planted negative controls + cross-run
//! rehashed-envelope attacks + fixed-stake `(5/4)^14` vs `(5/4)^13` through `frob_cert::audit_bytes`.

use frob_cert::blake3;
use frob_cert::kinds::registry::Class;
use frob_cert::kinds::rules::{
    REFUSAL_CLASS_ABOVE_CAP, REFUSAL_FLAG_VIOLATION, REFUSAL_UNKNOWN_PROOF_KIND, RuleId,
};
use frob_cert::kinds::weight_patch_audit::{
    canonical_deferred_bd_267_flags, compute_deferred_flags_digest,
    compute_e_process_transcript_digest, compute_eval_receipt_digest, compute_lineage_merkle_root,
    compute_stage_interim_receipt, compute_thresholds_digest, missing_replay_evidence_digest,
};
use frob_cert::rational::Rational;
use frob_cert::{Verdict, audit_bytes};

struct BundleFixture {
    parent: String,
    patched: String,
    patch: String,
    suite: String,
    sealed: String,
    paired: String,
    held_out: String,
    detectors: String,
    replay: String,
    replay_measured: bool,
    anchor_bank: String,
    step_count: usize,
    lam: (i64, i64),
    out: (i64, i64),
    claim_class: String,
    proof_version: u32,
    exec_auth: bool,
    query_interim: bool,
    relabel_stage2_owner: bool,
    relabel_stage2_fresh_hash: bool,
    tamper_e_final: bool,
    override_stage2_receipt: Option<String>,
    override_sealed_payload_only: Option<String>,
    override_holdout_payload_only: Option<String>,
    override_replay_payload_only: Option<String>,
    override_patch_payload_and_lineage_only: Option<String>,
}

impl BundleFixture {
    fn valid(seed: char, suite: &str) -> Self {
        let next_ch = if seed == 'a' { 'b' } else { 'e' };
        let patch_ch = if seed == 'a' { 'c' } else { 'f' };
        Self {
            parent: format!("w:{}", seed.to_string().repeat(64)),
            patched: format!("w:{}", next_ch.to_string().repeat(64)),
            patch: format!("wp:{}", patch_ch.to_string().repeat(64)),
            suite: suite.to_string(),
            sealed: blake3::hash_hex(format!("sealed:{seed}:{suite}").as_bytes()),
            paired: blake3::hash_hex(format!("paired:{seed}").as_bytes()),
            held_out: blake3::hash_hex(format!("held_out:{seed}").as_bytes()),
            detectors: blake3::hash_hex(format!("detectors:{seed}").as_bytes()),
            replay: blake3::hash_hex(format!("replay:{seed}").as_bytes()),
            replay_measured: true,
            anchor_bank: blake3::hash_hex(format!("bank:{seed}").as_bytes()),
            step_count: 10,
            lam: (4, 5),
            out: (1, 1),
            claim_class: "Tested".to_string(),
            proof_version: 1,
            exec_auth: false,
            query_interim: true,
            relabel_stage2_owner: false,
            relabel_stage2_fresh_hash: false,
            tamper_e_final: false,
            override_stage2_receipt: None,
            override_sealed_payload_only: None,
            override_holdout_payload_only: None,
            override_replay_payload_only: None,
            override_patch_payload_and_lineage_only: None,
        }
    }

    fn build(&self) -> (String, String) {
        let alpha = Rational::from_i64_pair(1, 20).unwrap();
        let eps_leak = Rational::from_i64_pair(1, 100).unwrap();
        let eps_sym = Rational::from_i64_pair(1, 100).unwrap();
        let max_reg = Rational::from_i64_pair(1, 200).unwrap();
        let max_dof = Rational::from_i64_pair(1, 10).unwrap();
        let lam_r = Rational::from_i64_pair(self.lam.0, self.lam.1).unwrap();
        let out_r = Rational::from_i64_pair(self.out.0, self.out.1).unwrap();
        let half = Rational::from_i64_pair(1, 2).unwrap();
        let factor = Rational::one()
            .add(&lam_r.mul(&out_r.sub(&half).unwrap()).unwrap())
            .unwrap();
        let mut e_val = Rational::one();
        let mut parsed_steps = Vec::with_capacity(self.step_count);
        for _ in 0..self.step_count {
            e_val = e_val.mul(&factor).unwrap();
            parsed_steps.push((lam_r.clone(), out_r.clone()));
        }
        let step_json = format!(
            "{{\"lambda\":[\"{}\",\"{}\"],\"outcome\":[\"{}\",\"{}\"]}}",
            lam_r.num(),
            lam_r.den(),
            out_r.num(),
            out_r.den()
        );
        let steps_json = vec![step_json; self.step_count].join(",");
        let declared_e = if self.tamper_e_final {
            "[\"21\",\"1\"]".to_string()
        } else {
            format!("[\"{}\",\"{}\"]", e_val.num(), e_val.den())
        };

        let deferred_flags = canonical_deferred_bd_267_flags();
        let deferred_digest = compute_deferred_flags_digest(&deferred_flags);
        let deferred_json: Vec<String> =
            deferred_flags.iter().map(|f| format!("\"{f}\"")).collect();
        let thresholds_digest = compute_thresholds_digest(
            &alpha,
            &eps_leak,
            &eps_sym,
            &max_reg,
            &max_dof,
            64,
            256,
            8,
            4,
            0,
            "gamma-obs-only",
        );
        let transcript_digest = compute_e_process_transcript_digest(&alpha, &e_val, &parsed_steps);

        let run_hdr = format!(
            "{}|{}|{}|{}|{}|{}",
            self.parent, self.patched, self.patch, self.suite, self.sealed, thresholds_digest
        );
        let s1_rec = compute_stage_interim_receipt(
            1,
            "BD-124",
            true,
            &format!(
                "{run_hdr}|paired={}|transcript={transcript_digest}",
                self.paired
            ),
        );
        let s2_rec_valid = compute_stage_interim_receipt(
            2,
            "BD-267",
            true,
            &format!(
                "{run_hdr}|detectors={}|replay_measured={}|replay={}|leak=1/1000|ulp=99/100|sym=1/1000|deferred={deferred_digest}",
                self.detectors, self.replay_measured, self.replay
            ),
        );
        let s2_rec = if self.relabel_stage2_fresh_hash {
            "9".repeat(64)
        } else if let Some(ref ov) = self.override_stage2_receipt {
            ov.clone()
        } else {
            s2_rec_valid.clone()
        };
        let s3_rec = compute_stage_interim_receipt(
            3,
            "BD-263",
            true,
            &format!(
                "{run_hdr}|paired={}|sym=1/1000|dof=4/256|appended=0",
                self.paired
            ),
        );
        let s4_rec = compute_stage_interim_receipt(
            4,
            "BD-259",
            true,
            &format!("{run_hdr}|held_out={}|reg=1/1000", self.held_out),
        );
        let s2_imp = if self.relabel_stage2_owner || self.relabel_stage2_fresh_hash {
            "owner:BD-267"
        } else {
            "interim"
        };
        let stage_tokens = [
            format!("BD-124:interim:true:{s1_rec}"),
            format!("BD-267:{s2_imp}:true:{s2_rec}"),
            format!("BD-263:interim:true:{s3_rec}"),
            format!("BD-259:interim:true:{s4_rec}"),
        ];
        let eval_receipt_digest = compute_eval_receipt_digest(
            &self.parent,
            &self.patched,
            &self.patch,
            &self.suite,
            &self.sealed,
            &thresholds_digest,
            &self.paired,
            &self.held_out,
            &self.detectors,
            self.replay_measured,
            &self.replay,
            &transcript_digest,
            true,
            true,
            &deferred_digest,
            &stage_tokens,
        );

        let payload_patch = self
            .override_patch_payload_and_lineage_only
            .as_deref()
            .unwrap_or(&self.patch);
        let payload_sealed = self
            .override_sealed_payload_only
            .as_deref()
            .unwrap_or(&self.sealed);
        let payload_holdout = self
            .override_holdout_payload_only
            .as_deref()
            .unwrap_or(&self.held_out);
        let payload_replay = self
            .override_replay_payload_only
            .as_deref()
            .unwrap_or(&self.replay);
        let lineage_root = compute_lineage_merkle_root(&self.parent, &self.patched, payload_patch);

        let policy_class_json = format!(
            "{{\"authority\":\"wsp-head-patch\",\"channel\":\"action-head@1\",\"indexing\":\"weight-id\",\"kind\":\"causal\",\"randomization\":\"none\",\"timing\":{{\"arrival\":\"before-decision\",\"clock\":\"step\"}},\"weight_id\":\"{}\"}}",
            self.patched
        );
        let policy_class_hex = blake3::hash_hex(policy_class_json.as_bytes());
        let domain_json = "{\"cell\":{\"closed\":[true,true],\"hi\":[\"1\",\"1\"],\"lo\":[\"0\",\"1\"]},\"chart\":\"paired-suite-outcome\"}";
        let query_bytes = format!(
            "{{\"assumptions\":[],\"domain\":{domain_json},\"eval_receipt_digest\":\"{eval_receipt_digest}\",\"interim\":{},\"parent_weight_id\":\"{}\",\"patch_id\":\"{payload_patch}\",\"patched_weight_id\":\"{}\",\"policy_class\":{policy_class_json},\"quantifiers\":[],\"schema\":\"frob.wsp.query/1\",\"sealed_held_out_digest\":\"{payload_sealed}\",\"suite\":\"{}\"}}",
            self.query_interim, self.parent, self.patched, self.suite
        );
        let query_blake3 = blake3::hash_hex(query_bytes.as_bytes());
        let query_escaped = query_bytes.replace('\\', "\\\\").replace('"', "\\\"");

        let s1 = format!(
            "{{\"implementation\":\"interim\",\"owner_bead\":\"BD-124\",\"passed\":true,\"receipt_digest\":\"{s1_rec}\",\"stage\":1}}"
        );
        let s2 = format!(
            "{{\"implementation\":\"{s2_imp}\",\"owner_bead\":\"BD-267\",\"passed\":true,\"receipt_digest\":\"{s2_rec}\",\"stage\":2}}"
        );
        let s3 = format!(
            "{{\"implementation\":\"interim\",\"owner_bead\":\"BD-263\",\"passed\":true,\"receipt_digest\":\"{s3_rec}\",\"stage\":3}}"
        );
        let s4 = format!(
            "{{\"implementation\":\"interim\",\"owner_bead\":\"BD-259\",\"passed\":true,\"receipt_digest\":\"{s4_rec}\",\"stage\":4}}"
        );
        let s5 = format!(
            "{{\"implementation\":\"owner:UWSP-04\",\"owner_bead\":\"UWSP-04\",\"passed\":true,\"receipt_digest\":\"{}\",\"stage\":5}}",
            self.anchor_bank
        );

        let payload_json = format!(
            "{{\"alpha\":[\"1\",\"20\"],\"anchor_bank_digest\":\"{}\",\"anchor_leakage\":[\"1\",\"1000\"],\"claim_carries_interim\":true,\"declared_e_final\":{declared_e},\"deferred_bd_267_flags\":[{}],\"detector_inputs_digest\":\"{}\",\"e_process_steps\":[{steps_json}],\"e_process_transcript_digest\":\"{transcript_digest}\",\"edit_dof\":4,\"eps_leak\":[\"1\",\"100\"],\"eps_sym\":[\"1\",\"100\"],\"eval_receipt_digest\":\"{eval_receipt_digest}\",\"held_out_inputs_digest\":\"{payload_holdout}\",\"held_out_regression\":[\"1\",\"1000\"],\"lineage_merkle_root\":\"{lineage_root}\",\"max_edit_dof_ratio\":[\"1\",\"10\"],\"max_params_appended\":64,\"max_regression\":[\"1\",\"200\"],\"paired_inputs_digest\":\"{}\",\"params_appended\":0,\"params_modified\":8,\"params_total\":256,\"parent_weight_id\":\"{}\",\"patch_id\":\"{payload_patch}\",\"patched_weight_id\":\"{}\",\"replay_evidence_digest\":\"{payload_replay}\",\"replay_max_abs_diff\":[\"0\",\"1\"],\"replay_measured\":{},\"schema\":\"frob.cert.payload.weight-patch-audit/1\",\"sealed_held_out_digest\":\"{payload_sealed}\",\"stages\":[{s1},{s2},{s3},{s4},{s5}],\"suite\":\"{}\",\"symmetry_defect\":[\"1\",\"1000\"],\"symmetry_group_scope\":\"gamma-obs-only\",\"thresholds_digest\":\"{thresholds_digest}\",\"ulp_fidelity_ratio\":[\"99\",\"100\"]}}",
            self.anchor_bank,
            deferred_json.join(","),
            self.detectors,
            self.paired,
            self.parent,
            self.patched,
            self.replay_measured,
            self.suite,
        );

        let render = |merkle: &str| {
            format!(
                "{{\"assumptions\":[],\"authorization\":{{\"execution_authorized\":{},\"hardware_safety_signoff\":false,\"sim_to_real_certified\":false}},\"checker\":{{\"build\":\"0.0.1\",\"name\":\"frob-verify\"}},\"claim\":{{\"class\":\"{}\",\"horizon\":\"episode\",\"kind\":\"qualification-receipt\",\"quantifiers\":[]}},\"definitions\":{{\"clocks\":[\"step\"],\"frame\":\"head-action-space\",\"ports_ordered\":[\"latent\",\"action\"],\"units\":\"SI\"}},\"domain\":{domain_json},\"expected_verdict\":\"accept\",\"lineage\":{{\"alpha_spend\":[],\"merkle_root\":\"{merkle}\"}},\"plant\":{{\"model\":\"wsp:{}\",\"policy_class\":\"{policy_class_hex}\"}},\"proof\":{{\"kind\":\"weight-patch-audit\",\"payload\":{payload_json},\"primitive_equations\":[\"E_final = prod_i (1 + lambda_i * (y_i - 1/2)) >= 1/alpha over Q\"],\"version\":{}}},\"query\":{{\"blake3\":\"{query_blake3}\",\"bytes\":\"{query_escaped}\"}},\"schema\":\"frob.cert/1\"}}",
                self.exec_auth, self.claim_class, self.suite, self.proof_version
            )
        };
        let root = blake3::hash_hex(render("").as_bytes());
        (render(&root), s2_rec_valid)
    }
}

#[test]
fn weight_patch_audit_valid_bundle_accepts() {
    let (raw, _) = BundleFixture::valid('a', "split-mu").build();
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
fn weight_patch_audit_fixed_stake_fourteen_accepts_and_thirteen_rejects() {
    let mut f14 = BundleFixture::valid('a', "fixed-stake-hand-case");
    f14.step_count = 14;
    f14.lam = (1, 2);
    f14.out = (1, 1);
    let (raw14, _) = f14.build();
    let rep14 = audit_bytes(raw14.as_bytes());
    assert_eq!(rep14.verdict, Verdict::Accept, "got {:?}", rep14.verdict);
    let vals = rep14.recomputed_values.expect("recomputed values");
    assert_eq!(vals.get("steps_checked").and_then(|v| v.as_i64()), Some(14));

    let mut f13 = BundleFixture::valid('a', "fixed-stake-hand-case");
    f13.step_count = 13;
    f13.lam = (1, 2);
    f13.out = (1, 1);
    let (raw13, _) = f13.build();
    let rep13 = audit_bytes(raw13.as_bytes());
    match rep13.verdict {
        Verdict::Reject { rule, path, .. } => {
            assert_eq!(rule, RuleId::WeightPatchAuditCheckFailed.as_str());
            assert_eq!(path, "proof.payload.declared_e_final");
        }
        other => panic!("expected reject for (5/4)^13 < 20, got {other:?}"),
    }
}

#[test]
fn weight_patch_audit_rejects_certified_overclaim() {
    let mut f = BundleFixture::valid('a', "split-mu");
    f.claim_class = "Certified".to_string();
    let (raw, _) = f.build();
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
    let mut bad_ver = BundleFixture::valid('a', "split-mu");
    bad_ver.proof_version = 2;
    let (raw_ver, _) = bad_ver.build();
    match audit_bytes(raw_ver.as_bytes()).verdict {
        Verdict::Reject { rule, refusal, .. } => {
            assert_eq!(rule, RuleId::KindVersionUnknown.as_str());
            assert_eq!(refusal, Some(REFUSAL_UNKNOWN_PROOF_KIND));
        }
        other => panic!("expected KindVersionUnknown reject, got {other:?}"),
    }

    let mut bad_flag = BundleFixture::valid('a', "split-mu");
    bad_flag.exec_auth = true;
    let (raw_flag, _) = bad_flag.build();
    match audit_bytes(raw_flag.as_bytes()).verdict {
        Verdict::Reject { rule, refusal, .. } => {
            assert_eq!(rule, RuleId::FlagsTrue.as_str());
            assert_eq!(refusal, Some(REFUSAL_FLAG_VIOLATION));
        }
        other => panic!("expected FlagsTrue reject, got {other:?}"),
    }
}

fn assert_reject_path(verdict: &Verdict, expected_path: &str) {
    match verdict {
        Verdict::Reject { path, .. } => assert_eq!(path, expected_path, "got {verdict:?}"),
        other => panic!("expected Reject at {expected_path}, got {other:?}"),
    }
}

#[test]
fn weight_patch_audit_rejects_interim_laundering_e_value_tamper_and_cross_run_rehashed_envelopes() {
    let (raw_a, _) = BundleFixture::valid('a', "split-mu").build();
    let (raw_b, s2_b) = BundleFixture::valid('d', "split-mu").build();
    assert_eq!(audit_bytes(raw_a.as_bytes()).verdict, Verdict::Accept);
    assert_eq!(audit_bytes(raw_b.as_bytes()).verdict, Verdict::Accept);

    // 1. Relabel interim stage as owner (both keeping interim hash and substituting a fresh hash).
    let mut relabel = BundleFixture::valid('a', "split-mu");
    relabel.relabel_stage2_owner = true;
    assert_reject_path(
        &audit_bytes(relabel.build().0.as_bytes()).verdict,
        "proof.payload.stages[1].implementation",
    );

    let mut relabel_fresh = BundleFixture::valid('a', "split-mu");
    relabel_fresh.relabel_stage2_fresh_hash = true;
    assert_reject_path(
        &audit_bytes(relabel_fresh.build().0.as_bytes()).verdict,
        "proof.payload.stages[1].implementation",
    );

    // 2. Query omitting interim=true.
    let mut hidden = BundleFixture::valid('a', "split-mu");
    hidden.query_interim = false;
    assert_reject_path(
        &audit_bytes(hidden.build().0.as_bytes()).verdict,
        "query.bytes",
    );

    // 3. Tampered declared_e_final (with rehashed outer merkle root).
    let mut tampered = BundleFixture::valid('a', "split-mu");
    tampered.tamper_e_final = true;
    assert_reject_path(
        &audit_bytes(tampered.build().0.as_bytes()).verdict,
        "proof.payload.declared_e_final",
    );

    // 4. Cross Stage 2 from B into A (rehashed outer merkle + query).
    let mut cross_stage = BundleFixture::valid('a', "split-mu");
    cross_stage.override_stage2_receipt = Some(s2_b);
    assert_reject_path(
        &audit_bytes(cross_stage.build().0.as_bytes()).verdict,
        "proof.payload.stages[1].receipt_digest",
    );

    // 5. Cross patch_id (rehashed lineage_merkle_root + query + outer merkle root!).
    let mut cross_patch = BundleFixture::valid('a', "split-mu");
    cross_patch.override_patch_payload_and_lineage_only = Some(format!("wp:{}", "f".repeat(64)));
    assert_reject_path(
        &audit_bytes(cross_patch.build().0.as_bytes()).verdict,
        "proof.payload.stages[0].receipt_digest",
    );

    // 6. Cross sealed_held_out_digest at fixed suite name (rehashed query + outer merkle!).
    let mut cross_sealed = BundleFixture::valid('a', "split-mu");
    cross_sealed.override_sealed_payload_only = Some(blake3::hash_hex(b"sealed:d:split-mu"));
    assert_reject_path(
        &audit_bytes(cross_sealed.build().0.as_bytes()).verdict,
        "proof.payload.stages[0].receipt_digest",
    );

    // 7. Cross held_out_inputs_digest at fixed suite name & sealed digest (rehashed outer merkle!).
    let mut cross_ho = BundleFixture::valid('a', "split-mu");
    cross_ho.override_holdout_payload_only = Some(blake3::hash_hex(b"held_out:d"));
    assert_reject_path(
        &audit_bytes(cross_ho.build().0.as_bytes()).verdict,
        "proof.payload.stages[3].receipt_digest",
    );

    // 8. Changed replay_evidence_digest (changed replay probe, rehashed outer merkle!).
    let mut cross_replay = BundleFixture::valid('a', "split-mu");
    cross_replay.override_replay_payload_only = Some(blake3::hash_hex(b"replay:d"));
    assert_reject_path(
        &audit_bytes(cross_replay.build().0.as_bytes()).verdict,
        "proof.payload.stages[1].receipt_digest",
    );

    // 9. Absent replay layer (`replay_measured = false` and missing-replay sentinel).
    let mut no_replay = BundleFixture::valid('a', "split-mu");
    no_replay.replay_measured = false;
    no_replay.replay = missing_replay_evidence_digest();
    assert_reject_path(
        &audit_bytes(no_replay.build().0.as_bytes()).verdict,
        "proof.payload.replay_measured",
    );
}

mod payload_unit_tests {
    use frob_cert::blake3;
    use frob_cert::json::{JsonValue, serialize_canonical};
    use frob_cert::kinds::rules::RuleId;
    use frob_cert::kinds::weight_patch_audit::{
        PAYLOAD_SCHEMA, canonical_deferred_bd_267_flags, compute_deferred_flags_digest,
        compute_e_process_transcript_digest, compute_eval_receipt_digest,
        compute_lineage_merkle_root, compute_stage_interim_receipt, compute_thresholds_digest,
        missing_replay_evidence_digest, verify_payload,
    };
    use frob_cert::limits::{COMPILED_LIMITS, Limits};
    use frob_cert::rational::Rational;

    fn rat_slash(r: &Rational) -> String {
        format!("{}/{}", r.num(), r.den())
    }

    fn rational_to_json(r: &Rational) -> JsonValue {
        JsonValue::Arr(vec![
            JsonValue::Str(r.num().to_string()),
            JsonValue::Str(r.den().to_string()),
        ])
    }

    fn build_sample_payload_with(
        seed: char,
        suite: &str,
        step_count: usize,
        lam: (i64, i64),
        out: (i64, i64),
    ) -> JsonValue {
        let parent = format!("w:{}", seed.to_string().repeat(64));
        let next_ch = if seed == 'a' { 'b' } else { 'e' };
        let patch_ch = if seed == 'a' { 'c' } else { 'f' };
        let patched = format!("w:{}", next_ch.to_string().repeat(64));
        let patch = format!("wp:{}", patch_ch.to_string().repeat(64));
        let root = compute_lineage_merkle_root(&parent, &patched, &patch);
        let alpha = Rational::from_i64_pair(1, 20).unwrap();
        let anchor_leakage = Rational::from_i64_pair(1, 1000).unwrap();
        let eps_leak = Rational::from_i64_pair(1, 100).unwrap();
        let sym_defect = Rational::from_i64_pair(1, 1000).unwrap();
        let eps_sym = Rational::from_i64_pair(1, 100).unwrap();
        let held_out_reg = Rational::from_i64_pair(1, 1000).unwrap();
        let max_reg = Rational::from_i64_pair(1, 200).unwrap();
        let max_dof = Rational::from_i64_pair(1, 10).unwrap();
        let ulp = Rational::from_i64_pair(99, 100).unwrap();
        let lam_r = Rational::from_i64_pair(lam.0, lam.1).unwrap();
        let out_r = Rational::from_i64_pair(out.0, out.1).unwrap();
        let half = Rational::from_i64_pair(1, 2).unwrap();
        let step_factor = Rational::one()
            .add(&lam_r.mul(&out_r.sub(&half).unwrap()).unwrap())
            .unwrap();
        let mut e_final = Rational::one();
        let mut parsed_steps = Vec::with_capacity(step_count);
        let mut steps_json = Vec::with_capacity(step_count);
        for _ in 0..step_count {
            e_final = e_final.mul(&step_factor).unwrap();
            parsed_steps.push((lam_r.clone(), out_r.clone()));
            steps_json.push(JsonValue::Obj(vec![
                ("lambda".to_string(), rational_to_json(&lam_r)),
                ("outcome".to_string(), rational_to_json(&out_r)),
            ]));
        }

        let sealed = blake3::hash_hex(format!("sealed:{seed}:{suite}").as_bytes());
        let paired = blake3::hash_hex(format!("paired:{seed}").as_bytes());
        let held_out = blake3::hash_hex(format!("held_out:{seed}").as_bytes());
        let detectors = blake3::hash_hex(format!("detectors:{seed}").as_bytes());
        let replay = blake3::hash_hex(format!("replay:{seed}").as_bytes());
        let anchor_bank = blake3::hash_hex(format!("bank:{seed}").as_bytes());
        let deferred_flags = canonical_deferred_bd_267_flags();
        let deferred_digest = compute_deferred_flags_digest(&deferred_flags);
        let thresholds_digest = compute_thresholds_digest(
            &alpha,
            &eps_leak,
            &eps_sym,
            &max_reg,
            &max_dof,
            64,
            256,
            16,
            8,
            0,
            "gamma-obs-only",
        );
        let transcript_digest =
            compute_e_process_transcript_digest(&alpha, &e_final, &parsed_steps);
        let run_hdr = format!("{parent}|{patched}|{patch}|{suite}|{sealed}|{thresholds_digest}");
        let s1_rec = compute_stage_interim_receipt(
            1,
            "BD-124",
            true,
            &format!("{run_hdr}|paired={paired}|transcript={transcript_digest}"),
        );
        let s2_rec = compute_stage_interim_receipt(
            2,
            "BD-267",
            true,
            &format!(
                "{run_hdr}|detectors={detectors}|replay_measured=true|replay={replay}|leak={}|ulp={}|sym={}|deferred={deferred_digest}",
                rat_slash(&anchor_leakage),
                rat_slash(&ulp),
                rat_slash(&sym_defect),
            ),
        );
        let s3_rec = compute_stage_interim_receipt(
            3,
            "BD-263",
            true,
            &format!(
                "{run_hdr}|paired={paired}|sym={}|dof=8/256|appended=0",
                rat_slash(&sym_defect),
            ),
        );
        let s4_rec = compute_stage_interim_receipt(
            4,
            "BD-259",
            true,
            &format!(
                "{run_hdr}|held_out={held_out}|reg={}",
                rat_slash(&held_out_reg)
            ),
        );
        let stage_tokens = [
            format!("BD-124:interim:true:{s1_rec}"),
            format!("BD-267:interim:true:{s2_rec}"),
            format!("BD-263:interim:true:{s3_rec}"),
            format!("BD-259:interim:true:{s4_rec}"),
        ];
        let eval_receipt_digest = compute_eval_receipt_digest(
            &parent,
            &patched,
            &patch,
            suite,
            &sealed,
            &thresholds_digest,
            &paired,
            &held_out,
            &detectors,
            true,
            &replay,
            &transcript_digest,
            true,
            true,
            &deferred_digest,
            &stage_tokens,
        );
        let stages = vec![
            (1, "BD-124", "interim", s1_rec),
            (2, "BD-267", "interim", s2_rec),
            (3, "BD-263", "interim", s3_rec),
            (4, "BD-259", "interim", s4_rec),
            (5, "UWSP-04", "owner:UWSP-04", anchor_bank.clone()),
        ]
        .into_iter()
        .map(|(num, owner, imp, receipt)| {
            JsonValue::Obj(vec![
                (
                    "implementation".to_string(),
                    JsonValue::Str(imp.to_string()),
                ),
                ("owner_bead".to_string(), JsonValue::Str(owner.to_string())),
                ("passed".to_string(), JsonValue::Bool(true)),
                ("receipt_digest".to_string(), JsonValue::Str(receipt)),
                ("stage".to_string(), JsonValue::Int(num)),
            ])
        })
        .collect();

        JsonValue::Obj(vec![
            ("alpha".to_string(), rational_to_json(&alpha)),
            (
                "anchor_bank_digest".to_string(),
                JsonValue::Str(anchor_bank),
            ),
            (
                "anchor_leakage".to_string(),
                rational_to_json(&anchor_leakage),
            ),
            ("claim_carries_interim".to_string(), JsonValue::Bool(true)),
            ("declared_e_final".to_string(), rational_to_json(&e_final)),
            (
                "deferred_bd_267_flags".to_string(),
                JsonValue::Arr(deferred_flags.into_iter().map(JsonValue::Str).collect()),
            ),
            (
                "detector_inputs_digest".to_string(),
                JsonValue::Str(detectors),
            ),
            ("e_process_steps".to_string(), JsonValue::Arr(steps_json)),
            (
                "e_process_transcript_digest".to_string(),
                JsonValue::Str(transcript_digest),
            ),
            ("edit_dof".to_string(), JsonValue::Int(8)),
            ("eps_leak".to_string(), rational_to_json(&eps_leak)),
            ("eps_sym".to_string(), rational_to_json(&eps_sym)),
            (
                "eval_receipt_digest".to_string(),
                JsonValue::Str(eval_receipt_digest),
            ),
            (
                "held_out_inputs_digest".to_string(),
                JsonValue::Str(held_out),
            ),
            (
                "held_out_regression".to_string(),
                rational_to_json(&held_out_reg),
            ),
            ("lineage_merkle_root".to_string(), JsonValue::Str(root)),
            ("max_edit_dof_ratio".to_string(), rational_to_json(&max_dof)),
            ("max_params_appended".to_string(), JsonValue::Int(64)),
            ("max_regression".to_string(), rational_to_json(&max_reg)),
            ("paired_inputs_digest".to_string(), JsonValue::Str(paired)),
            ("params_appended".to_string(), JsonValue::Int(0)),
            ("params_modified".to_string(), JsonValue::Int(16)),
            ("params_total".to_string(), JsonValue::Int(256)),
            ("parent_weight_id".to_string(), JsonValue::Str(parent)),
            ("patch_id".to_string(), JsonValue::Str(patch)),
            ("patched_weight_id".to_string(), JsonValue::Str(patched)),
            ("replay_evidence_digest".to_string(), JsonValue::Str(replay)),
            (
                "replay_max_abs_diff".to_string(),
                rational_to_json(&Rational::zero()),
            ),
            ("replay_measured".to_string(), JsonValue::Bool(true)),
            (
                "schema".to_string(),
                JsonValue::Str(PAYLOAD_SCHEMA.to_string()),
            ),
            ("sealed_held_out_digest".to_string(), JsonValue::Str(sealed)),
            ("stages".to_string(), JsonValue::Arr(stages)),
            ("suite".to_string(), JsonValue::Str(suite.to_string())),
            ("symmetry_defect".to_string(), rational_to_json(&sym_defect)),
            (
                "symmetry_group_scope".to_string(),
                JsonValue::Str("gamma-obs-only".to_string()),
            ),
            (
                "thresholds_digest".to_string(),
                JsonValue::Str(thresholds_digest),
            ),
            ("ulp_fidelity_ratio".to_string(), rational_to_json(&ulp)),
        ])
    }

    fn sample_payload() -> JsonValue {
        build_sample_payload_with('a', "split-mu", 10, (4, 5), (1, 1))
    }

    fn set_field(obj: &mut JsonValue, key: &str, value: JsonValue) {
        if let JsonValue::Obj(entries) = obj {
            for (k, v) in entries.iter_mut() {
                if k == key {
                    *v = value;
                    return;
                }
            }
        }
        panic!("field {key} not found in payload");
    }

    #[test]
    fn valid_weight_patch_audit_payload_accepts() {
        let p = sample_payload();
        let summary = verify_payload(&p, &COMPILED_LIMITS).expect("valid payload must accept");
        assert_eq!(summary.steps_checked, 10);
        assert_eq!(summary.interim_stages, 4);
        assert_eq!(summary.passed_stages, 5);
        assert!(!serialize_canonical(&p).is_empty());
    }

    #[test]
    fn fixed_stake_fourteen_accepts_and_thirteen_rejects_at_threshold_twenty() {
        let p14 = build_sample_payload_with('a', "fixed-stake-hand-case", 14, (1, 2), (1, 1));
        let s14 = verify_payload(&p14, &COMPILED_LIMITS).expect("(5/4)^14 must exceed 20");
        assert_eq!(s14.steps_checked, 14);
        assert_eq!(s14.e_final.num().to_string(), "6103515625");
        assert_eq!(s14.e_final.den().to_string(), "268435456");

        let p13 = build_sample_payload_with('a', "fixed-stake-hand-case", 13, (1, 2), (1, 1));
        let err13 = verify_payload(&p13, &COMPILED_LIMITS).expect_err("(5/4)^13 must reject < 20");
        assert_eq!(err13.rule, RuleId::WeightPatchAuditCheckFailed);
        assert_eq!(err13.path, "proof.payload.declared_e_final");
    }

    #[test]
    fn tampered_e_final_rejects() {
        let mut p = sample_payload();
        set_field(
            &mut p,
            "declared_e_final",
            JsonValue::Arr(vec![
                JsonValue::Str("21".to_string()),
                JsonValue::Str("1".to_string()),
            ]),
        );
        let err = verify_payload(&p, &COMPILED_LIMITS).expect_err("tampered E_final must reject");
        assert_eq!(err.rule, RuleId::WeightPatchAuditCheckFailed);
        assert_eq!(err.path, "proof.payload.declared_e_final");
    }

    #[test]
    fn relabelling_interim_stage_as_owner_rejects_even_with_fresh_hash() {
        let mut p = sample_payload();
        if let JsonValue::Obj(entries) = &mut p {
            for (k, v) in entries.iter_mut() {
                if k == "stages"
                    && let JsonValue::Arr(stages) = v
                    && let JsonValue::Obj(st) = &mut stages[1]
                {
                    for (sk, sv) in st.iter_mut() {
                        if sk == "implementation" {
                            *sv = JsonValue::Str("owner:BD-267".to_string());
                        }
                    }
                }
            }
        }
        let err =
            verify_payload(&p, &COMPILED_LIMITS).expect_err("relabelled interim stage must reject");
        assert_eq!(err.rule, RuleId::WeightPatchAuditCheckFailed);
        assert_eq!(err.path, "proof.payload.stages[1].implementation");

        if let JsonValue::Obj(entries) = &mut p {
            for (k, v) in entries.iter_mut() {
                if k == "stages"
                    && let JsonValue::Arr(stages) = v
                    && let JsonValue::Obj(st) = &mut stages[1]
                {
                    for (sk, sv) in st.iter_mut() {
                        if sk == "receipt_digest" {
                            *sv = JsonValue::Str("9".repeat(64));
                        }
                    }
                }
            }
        }
        let err2 = verify_payload(&p, &COMPILED_LIMITS)
            .expect_err("non-interim owner stage without owner evidence must reject");
        assert_eq!(err2.rule, RuleId::WeightPatchAuditCheckFailed);
        assert_eq!(err2.path, "proof.payload.stages[1].implementation");
    }

    #[test]
    fn cross_run_swapped_stage_sealed_holdout_replay_and_missing_replay_reject() {
        let pa = build_sample_payload_with('a', "split-mu", 10, (4, 5), (1, 1));
        let pb = build_sample_payload_with('d', "split-mu", 10, (4, 5), (1, 1));
        verify_payload(&pa, &COMPILED_LIMITS).expect("payload A accepts");
        verify_payload(&pb, &COMPILED_LIMITS).expect("payload B accepts");

        let mut cross_stage = pa.clone();
        let b_stage2 = pb.get("stages").and_then(JsonValue::as_arr).unwrap()[1].clone();
        if let JsonValue::Obj(entries) = &mut cross_stage {
            for (k, v) in entries.iter_mut() {
                if k == "stages"
                    && let JsonValue::Arr(stages) = v
                {
                    stages[1] = b_stage2.clone();
                }
            }
        }
        let err_s = verify_payload(&cross_stage, &COMPILED_LIMITS)
            .expect_err("crossed stage 2 receipt must reject");
        assert_eq!(err_s.path, "proof.payload.stages[1].receipt_digest");

        let mut cross_sealed = pa.clone();
        let b_sealed = pb
            .get("sealed_held_out_digest")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        set_field(
            &mut cross_sealed,
            "sealed_held_out_digest",
            JsonValue::Str(b_sealed),
        );
        let err_seal = verify_payload(&cross_sealed, &COMPILED_LIMITS)
            .expect_err("swapped sealed digest must reject");
        assert_eq!(err_seal.path, "proof.payload.stages[0].receipt_digest");

        let mut cross_ho = pa.clone();
        let b_ho = pb
            .get("held_out_inputs_digest")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        set_field(
            &mut cross_ho,
            "held_out_inputs_digest",
            JsonValue::Str(b_ho),
        );
        let err_ho = verify_payload(&cross_ho, &COMPILED_LIMITS)
            .expect_err("swapped holdout digest must reject");
        assert_eq!(err_ho.path, "proof.payload.stages[3].receipt_digest");

        let mut bad_replay = pa.clone();
        let b_rep = pb
            .get("replay_evidence_digest")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        set_field(
            &mut bad_replay,
            "replay_evidence_digest",
            JsonValue::Str(b_rep),
        );
        let err_rep = verify_payload(&bad_replay, &COMPILED_LIMITS)
            .expect_err("changed replay digest must reject");
        assert_eq!(err_rep.path, "proof.payload.stages[1].receipt_digest");

        let mut unmeasured = pa.clone();
        set_field(&mut unmeasured, "replay_measured", JsonValue::Bool(false));
        let err_unm = verify_payload(&unmeasured, &COMPILED_LIMITS)
            .expect_err("unmeasured replay must reject");
        assert_eq!(err_unm.path, "proof.payload.replay_measured");

        let mut sentinel = pa.clone();
        set_field(
            &mut sentinel,
            "replay_evidence_digest",
            JsonValue::Str(missing_replay_evidence_digest()),
        );
        let err_sent = verify_payload(&sentinel, &COMPILED_LIMITS)
            .expect_err("missing-replay sentinel digest must reject");
        assert_eq!(err_sent.path, "proof.payload.replay_evidence_digest");

        let mut bad_bank = pa.clone();
        set_field(
            &mut bad_bank,
            "anchor_bank_digest",
            JsonValue::Str("7".repeat(64)),
        );
        let err_bank = verify_payload(&bad_bank, &COMPILED_LIMITS)
            .expect_err("stage 5 anchor_bank_digest mismatch must reject");
        assert_eq!(err_bank.path, "proof.payload.stages[4].receipt_digest");

        let mut bad_flags = pa.clone();
        let mut fewer = canonical_deferred_bd_267_flags();
        fewer.pop();
        set_field(
            &mut bad_flags,
            "deferred_bd_267_flags",
            JsonValue::Arr(fewer.into_iter().map(JsonValue::Str).collect()),
        );
        let err_flags = verify_payload(&bad_flags, &COMPILED_LIMITS)
            .expect_err("missing deferred flag must reject");
        assert_eq!(err_flags.path, "proof.payload.deferred_bd_267_flags");
    }

    #[test]
    fn low_ulp_fidelity_rejects() {
        let mut p = sample_payload();
        set_field(
            &mut p,
            "ulp_fidelity_ratio",
            JsonValue::Arr(vec![
                JsonValue::Str("49".to_string()),
                JsonValue::Str("100".to_string()),
            ]),
        );
        let err = verify_payload(&p, &COMPILED_LIMITS).expect_err("ulp < 1/2 must reject");
        assert_eq!(err.rule, RuleId::WeightPatchAuditCheckFailed);
        assert_eq!(err.path, "proof.payload.ulp_fidelity_ratio");
    }

    #[test]
    fn verify_payload_enforces_caller_limits_with_limits_exceeded_rule() {
        let p = sample_payload();

        let tight_bits = Limits {
            max_bigint_bits: 4,
            ..COMPILED_LIMITS
        };
        let err_bits = verify_payload(&p, &tight_bits)
            .expect_err("tight max_bigint_bits must reject sample payload");
        assert_eq!(err_bits.rule, RuleId::LimitsExceeded);
        assert_eq!(err_bits.refusal, None);

        let tight_entries = Limits {
            max_numeric_entries: 16,
            ..COMPILED_LIMITS
        };
        let err_entries = verify_payload(&p, &tight_entries)
            .expect_err("tight max_numeric_entries must reject sample payload");
        assert_eq!(err_entries.rule, RuleId::LimitsExceeded);
        assert_eq!(err_entries.refusal, None);
    }

    #[test]
    fn negative_betting_fraction_on_losing_patch_must_reject() {
        use crate::{BundleFixture, Verdict, audit_bytes};

        // Soundness regression: lambda = -1 on 8 consecutive losses (outcome = 0) yields
        // (1 + (-1)*(0 - 1/2))^8 = (3/2)^8 > 20, which previously certified a 100%-losing patch!
        let mut fix = BundleFixture::valid('a', "split-mu");
        fix.step_count = 8;
        fix.lam = (-1, 1);
        fix.out = (0, 1);
        let (bundle, _) = fix.build();
        let rep = audit_bytes(bundle.as_bytes());
        assert!(
            matches!(
                rep.verdict,
                Verdict::Reject { rule, ref path, .. }
                    if rule == RuleId::WeightPatchAuditCheckFailed.as_str()
                        && path == "proof.payload.e_process_steps[0].lambda"
            ),
            "negative lambda must be rejected, got {:?}",
            rep.verdict
        );
    }

    #[test]
    fn weight_patch_audit_rejects_out_of_scope_envelope_fields() {
        use crate::{BundleFixture, Verdict, audit_bytes};
        use frob_cert::json::parse_canonical;
        use frob_cert::schema::bundle_leaf_digest;

        let (bundle, _) = BundleFixture::valid('a', "split-mu").build();
        let base_doc = parse_canonical(bundle.as_bytes(), &COMPILED_LIMITS).unwrap();

        let upsert_field = |obj: &mut JsonValue, key: &str, value: JsonValue| {
            if let JsonValue::Obj(entries) = obj {
                for (k, v) in entries.iter_mut() {
                    if k == key {
                        *v = value;
                        return;
                    }
                }
                entries.push((key.to_owned(), value));
                entries.sort_by(|(a, _), (b, _)| a.cmp(b));
            }
        };

        let reseal = |mut doc: JsonValue| -> Vec<u8> {
            let leaf = bundle_leaf_digest(&doc).expect("compute leaf digest");
            let root = blake3::to_hex(&leaf);
            if let JsonValue::Obj(ref mut entries) = doc {
                for (k, v) in entries.iter_mut() {
                    if k == "lineage" {
                        upsert_field(v, "merkle_root", JsonValue::Str(root.clone()));
                    }
                }
            }
            serialize_canonical(&doc).into_bytes()
        };

        // 1. Unchecked claim.cost_bounds must reject.
        let mut with_cost = base_doc.clone();
        if let JsonValue::Obj(ref mut entries) = with_cost {
            for (k, v) in entries.iter_mut() {
                if k == "claim" {
                    upsert_field(
                        v,
                        "cost_bounds",
                        JsonValue::Obj(vec![
                            ("attained".into(), JsonValue::Bool(true)),
                            (
                                "gap".into(),
                                JsonValue::Arr(vec![
                                    JsonValue::Str("0".into()),
                                    JsonValue::Str("1".into()),
                                ]),
                            ),
                            (
                                "incumbent".into(),
                                JsonValue::Arr(vec![
                                    JsonValue::Str("0".into()),
                                    JsonValue::Str("1".into()),
                                ]),
                            ),
                            (
                                "lower_bound".into(),
                                JsonValue::Arr(vec![
                                    JsonValue::Str("0".into()),
                                    JsonValue::Str("1".into()),
                                ]),
                            ),
                            ("unit".into(), JsonValue::Str("N".into())),
                        ]),
                    );
                }
            }
        }
        let rep_cost = audit_bytes(&reseal(with_cost));
        assert!(
            matches!(rep_cost.verdict, Verdict::Reject { rule, .. } if rule == RuleId::KindOutOfScope.as_str()),
            "unexpected verdict for cost_bounds: {:?}",
            rep_cost.verdict
        );

        // 2. Unchecked proof.receipt must reject.
        let mut with_receipt = base_doc;
        if let JsonValue::Obj(ref mut entries) = with_receipt {
            for (k, v) in entries.iter_mut() {
                if k == "proof" {
                    upsert_field(
                        v,
                        "receipt",
                        JsonValue::Obj(vec![("fake".into(), JsonValue::Bool(true))]),
                    );
                }
            }
        }
        let rep_rec = audit_bytes(&reseal(with_receipt));
        assert!(
            matches!(rep_rec.verdict, Verdict::Reject { rule, .. } if rule == RuleId::SchemaUnknownField.as_str()),
            "unexpected verdict for proof.receipt: {:?}",
            rep_rec.verdict
        );
    }
}
