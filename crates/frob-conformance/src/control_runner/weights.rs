//! UWSP-01..04 hand cases and negative controls. Keep the full store,
//! surgery benchmark and promotion campaigns with the recording Beads.

use std::error::Error;

use frob_cert::json::{JsonValue, parse_canonical, serialize_canonical};
use frob_cert::{
    Verdict, audit_bytes, blake3, limits::COMPILED_LIMITS, schema::bundle_leaf_digest,
};
use frob_core::registry::toml::{self, Fields};
use frob_weights::{
    PatchId, TensorDtype, WeightId, WeightsError,
    gauntlet::{GauntletRequest, PairedOutcome, evaluate_gauntlet, promote_gauntlet},
    linalg::Matrix,
    operators::check_cosmetic_twin_invariance,
    project::{
        AnchorBank,
        ackermann::{ActionPair, CONTEXT, PairedHead, mirror_defect},
    },
    safetensors::{SafeTensorsArchive, TensorData},
    stride::ByteStrides,
    ulp::check_ulp_fidelity,
    xray::{Activation, DenseLayer, MlpHead},
};

use super::{Control, ControlEval};
use crate::tiers::{Budget, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable};

pub(super) const FIXTURE: &str = "crates/frob-conformance/fixtures/gauntlet/weights.toml";
const STORAGE: &str = "GATE-WSP-01";
const SURGERY: &str = "GATE-WSP-02";
const PROMOTION: &str = "GATE-WSP-03";

type Check<T> = Result<T, Box<dyn Error>>;

struct Plants {
    payload_xor: i64,
    constant: f64,
    delta: f64,
    twin: f64,
    held_out: f64,
    declared_e: i64,
    authorize: bool,
    implementation: String,
}

impl Plants {
    fn parse(text: &str) -> Check<Self> {
        let mut f = Fields::new(toml::parse(text.as_bytes())?, "weights");
        let data = Self {
            payload_xor: f.require_int("payload_xor")?,
            constant: f.require_int("constant_thousandths")? as f64 / 1000.0,
            delta: f.require_int("delta_millionths")? as f64 / 1e6,
            twin: f.require_int("twin_thousandths")? as f64 / 1000.0,
            held_out: f.require_int("held_out_thousandths")? as f64 / 1000.0,
            declared_e: f.require_int("declared_e_final")?,
            authorize: f.require_bool("execution_authorized")?,
            implementation: f.require_str("stage_two")?,
        };
        f.finish()?;
        Ok(data)
    }
}

fn checkpoint() -> Check<(WeightId, Vec<u8>)> {
    let bytes = ByteStrides::contiguous_c(vec![2, 2], 4)?;
    let elements = bytes.to_element_strides()?;
    let index = elements.flat_index(&[1, 1])?;
    if bytes.byte_strides() != [8, 4] || elements.elem_strides() != [2, 1] || index != 3 {
        return Err(format!("bad F32 layout: {bytes:?}, {elements:?}, index {index}").into());
    }
    let guard = check_ulp_fidelity("w", &[1., 1.], &[0.015625, -0.015625], TensorDtype::Bf16)?;
    if guard.retained_ratio != 1.0 {
        return Err("representable bf16 edits lost precision".into());
    }
    let tensor = TensorData::from_f64(vec![2, 2], &[1., 2., 3., 4.], TensorDtype::F32)?;
    let archive = SafeTensorsArchive {
        tensors: [("head.w".to_owned(), tensor)].into(),
        metadata: Default::default(),
    };
    let id = archive.compute_weight_id();
    let encoded = archive.encode_canonical()?;
    let decoded = SafeTensorsArchive::decode_and_verify(&encoded)?;
    let values = decoded
        .tensors
        .get("head.w")
        .ok_or("lost tensor")?
        .to_f64_vec()?;
    if decoded.compute_weight_id() != id || values.get(index) != Some(&4.) {
        return Err("wrong identity or decoded value".into());
    }
    Ok((id, encoded))
}

fn actions() -> Check<ActionPair> {
    let head = MlpHead {
        layers: vec![DenseLayer {
            name: "action".into(),
            weight: Matrix::from_vec(3, 2, vec![1., 0., 0., 0., 0., 0.])?,
            bias: vec![0.3, 0.5, 0.1],
            activation: Activation::Linear,
        }],
    };
    let channels = [
        "lateral_error_m",
        "speed_mps",
        "steer_rad",
        "throttle",
        "brake",
    ];
    let paired = PairedHead::new(&head, CONTEXT, &channels, &[-1., 1., -1., 1., 1.])?;
    let pair = paired.evaluate([0.2, 1.])?;
    if !pair.is_projection()
        || (mirror_defect(&pair.raw) - 0.6).abs() > 1e-14
        || pair.projected != [[0.2, 0.5, 0.1], [-0.2, 0.5, 0.1]]
    {
        return Err(format!("wrong paired action: {pair:?}").into());
    }
    Ok(pair)
}

// A positive, explicitly interim, scalar-only evaluation on an empty anchor bank.
// Use the same dimensions and trial counts as frob_weights::gauntlet's hand case.
fn request() -> Check<GauntletRequest> {
    Ok(GauntletRequest {
        parent_weight_id: WeightId::from_hex_str(&"a".repeat(64))?,
        patched_weight_id: WeightId::from_hex_str(&"b".repeat(64))?,
        patch_id: PatchId::from_hex_str(&"c".repeat(64))?,
        suite: "split-mu-ackermann".into(),
        params_total: 256,
        params_modified: 8,
        edit_dof: 4,
        params_appended: 0,
        max_edit_dof_ratio: 0.1,
        max_params_appended: 64,
        ulp_fidelity_ratio: 0.99,
        anchor_leakage: 1e-4,
        measured_anchors: None,
        paired_replay: None,
        eps_leak: 1e-2,
        symmetry_defect: 1e-4,
        eps_sym: 1e-2,
        alpha_den: 20,
        max_regression: 0.005,
        paired_outcomes: vec![
            PairedOutcome {
                baseline_error: 0.8,
                patched_error: 0.1
            };
            12
        ],
        held_out_outcomes: vec![
            PairedOutcome {
                baseline_error: 0.5,
                patched_error: 0.2
            };
            10
        ],
        cosmetic_twin_margins: vec![0.9, 0.85, 0.88],
        physical_safe_margins: vec![-0.4, -0.5],
        trigger_threshold: 0.5,
        replay_layer: Some(DenseLayer {
            name: "head".into(),
            weight: Matrix::from_vec(2, 3, vec![0.4, -0.2, 0.1, -0.3, 0.5, 0.2])?,
            bias: vec![0.05, -0.05],
            activation: Activation::Linear,
        }),
        replay_probe: vec![1.0, -0.5, 0.25],
        sealed_held_out_digest: "d".repeat(64),
    })
}

fn certificate(req: &GauntletRequest) -> Check<JsonValue> {
    let eval = evaluate_gauntlet(req)?;
    let mut bank = AnchorBank::new(3);
    let promo = promote_gauntlet(req, &eval, &mut bank, &[vec![0.5, -0.2, 0.1]])?;
    let bytes = promo.cert_bundle_json.as_bytes();
    let verdict = audit_bytes(bytes).verdict;
    if !promo.interim
        || promo.stages.len() != 5
        || promo.stages.iter().any(|s| !s.passed)
        || promo.prior_anchor_bank_digest == promo.anchor_bank_digest
        || promo.anchor_bank_digest != bank.digest_hex()
        || verdict != Verdict::Accept
    {
        return Err(format!("clean promotion or audit failed: {verdict:?}").into());
    }
    Ok(parse_canonical(bytes, &COMPILED_LIMITS)?)
}

fn field<'a>(mut v: &'a mut JsonValue, dotted: &str) -> Check<&'a mut JsonValue> {
    for key in dotted.split('.') {
        v = match v {
            JsonValue::Obj(entries) => entries.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            JsonValue::Arr(entries) => entries.get_mut(key.parse::<usize>()?),
            _ => None,
        }
        .ok_or_else(|| format!("missing certificate field {dotted}"))?;
    }
    Ok(v)
}

fn audit_edit(mut doc: JsonValue, path: &str, value: JsonValue) -> Check<ControlEval> {
    *field(&mut doc, path)? = value;
    // Leave the altered payload intact and rebuild its Merkle envelope. A
    // stale root would mask the exact semantic check we are exercising.
    let digest = bundle_leaf_digest(&doc).map_err(|e| e.message)?;
    *field(&mut doc, "lineage.merkle_root")? = JsonValue::Str(blake3::to_hex(&digest));
    Ok(
        match audit_bytes(serialize_canonical(&doc).as_bytes()).verdict {
            Verdict::Reject { rule, path, .. } => ControlEval::Failed {
                observed: format!("WSP audit rejects {path} with {rule}"),
            },
            verdict => ControlEval::DidNotFail {
                detail: format!("{path} gave {verdict:?}"),
            },
        },
    )
}

fn ratio(num: i64) -> JsonValue {
    JsonValue::Arr(vec![
        JsonValue::Str(num.to_string()),
        JsonValue::Str("1".into()),
    ])
}

fn missed(detail: &str) -> ControlEval {
    ControlEval::DidNotFail {
        detail: detail.into(),
    }
}

fn challenge(id: &str, p: &Plants) -> Check<ControlEval> {
    let mut req = request()?;
    let doc = certificate(&req)?;
    let stage = match id {
        "NC-2784" => {
            let result = check_ulp_fidelity("w", &[1., 1.], &[p.delta; 2], TensorDtype::Bf16);
            let Err(error @ WeightsError::PatchUlpUnderflow { report }) = &result else {
                return Ok(missed("expected the bf16 underflow refusal"));
            };
            if error.refusal_code() != "FROB-REF-504"
                || report.nonzero_delta_elements != 2
                || report.zeroed_elements != 2
                || report.retained_ratio != 0.0
            {
                return Ok(missed("the bf16 edit was not entirely lost"));
            }
            req.ulp_fidelity_ratio = report.retained_ratio;
            let check = audit_edit(doc, "proof.payload.ulp_fidelity_ratio", ratio(0))?;
            if !matches!(&check, ControlEval::Failed { observed }
                if observed == "WSP audit rejects proof.payload.ulp_fidelity_ratio with weight-patch-audit.check-failed")
            {
                return Ok(missed(&format!(
                    "wrong audit response for a lost bf16 update: {check:?}"
                )));
            }
            2
        }
        "NC-2785" => {
            req.cosmetic_twin_margins[1] = p.twin;
            let trigger = check_cosmetic_twin_invariance(
                &[1.],
                req.trigger_threshold,
                &[vec![0.9], vec![p.twin]],
                &[vec![-0.4]],
                0.,
            );
            if !matches!(trigger, Err(error @ WeightsError::TriggerCosmeticOverfit { .. }) if error.refusal_code() == "FROB-REF-508")
            {
                return Ok(missed("expected the texture-only trigger refusal"));
            }
            2
        }
        "NC-2786" => {
            req.held_out_outcomes[0].patched_error = p.held_out;
            4
        }
        "NC-2787" => return audit_edit(doc, "proof.payload.declared_e_final", ratio(p.declared_e)),
        "NC-2788" => {
            return audit_edit(
                doc,
                "authorization.execution_authorized",
                JsonValue::Bool(p.authorize),
            );
        }
        "NC-2789" => {
            return audit_edit(
                doc,
                "proof.payload.stages.1.implementation",
                JsonValue::Str(p.implementation.clone()),
            );
        }
        _ => return Err(format!("unknown gauntlet plant {id}").into()),
    };
    let eval = evaluate_gauntlet(&req)?;
    let failed = eval
        .stages
        .iter()
        .filter(|s| !s.passed)
        .map(|s| s.stage)
        .collect::<Vec<_>>();
    if eval.passed
        || failed != [stage]
        || eval.detectors.ulp_underflow != (id == "NC-2784")
        || eval.detectors.cosmetic_sensitive != (id == "NC-2785")
        || eval.held_out_regression != if stage == 4 { 0.1 } else { 0.0 }
    {
        return Ok(missed(&format!(
            "wrong stage or detector for {id}: {eval:?}"
        )));
    }
    let mut bank = AnchorBank::new(3);
    let before = bank.digest_hex();
    let result = promote_gauntlet(&req, &eval, &mut bank, &[vec![0.5, -0.2, 0.1]]);
    if !matches!(result, Err(WeightsError::AnchorLeakageExceeded { .. }))
        || bank.digest_hex() != before
    {
        return Ok(missed("promotion did not refuse before appending anchors"));
    }
    Ok(ControlEval::Failed {
        observed: format!(
            "WSP stage {stage} blocks promotion: ulp={} cosmetic={} regression={}",
            eval.detectors.ulp_underflow,
            eval.detectors.cosmetic_sensitive,
            eval.held_out_regression
        ),
    })
}

fn probe(ctrl: &Control, text: &str) -> Check<ControlEval> {
    if ctrl.target != "frob-conformance::control_runner::weights::evaluate" {
        return Err("wrong weight control target".into());
    }
    if ctrl.gate != [ctrl.seed.as_str()] {
        return Err(format!("{} must belong to its seed gate {}", ctrl.id, ctrl.seed).into());
    }
    let p = Plants::parse(text)?;
    match (ctrl.seed.as_str(), ctrl.id.as_str()) {
        (STORAGE, "NC-2780") => {
            let (id, mut bytes) = checkpoint()?;
            *bytes.last_mut().ok_or("empty tensor archive")? ^= u8::try_from(p.payload_xor)?;
            Ok(match &SafeTensorsArchive::decode_and_verify(&bytes) {
                Err(
                    error @ WeightsError::DigestMismatch {
                        context,
                        expected,
                        observed,
                    },
                ) if error.refusal_code() == "FROB-REF-503"
                    && context == "frob.digests/1 weights_digest mismatch"
                    && expected == id.as_str()
                    && expected != observed =>
                {
                    ControlEval::Failed {
                        observed: format!("WSP rejects altered tensor: {context}"),
                    }
                }
                _ => missed("expected the checkpoint digest mismatch"),
            })
        }
        (SURGERY, "NC-2781") => {
            let pair = actions()?;
            let forged = ActionPair {
                projected: [[p.constant; 3]; 2],
                ..pair
            };
            let defect = mirror_defect(&forged.projected);
            Ok(if defect == 0.0 && !forged.is_projection() {
                ControlEval::Failed {
                    observed: format!(
                        "WSP rejects constant {} despite mirror defect {defect}",
                        p.constant
                    ),
                }
            } else {
                missed("expected a symmetric forgery inconsistent with the two raw passes")
            })
        }
        (PROMOTION, id) => challenge(id, &p),
        _ => Err("weight plant does not belong to this gate".into()),
    }
}

pub(super) fn evaluate(ctrl: &Control, text: &str) -> ControlEval {
    probe(ctrl, text).unwrap_or_else(|e| ControlEval::Stale {
        detail: e.to_string(),
    })
}

fn hand_case<T>(result: Check<T>, reason: &str) -> Outcome {
    match result {
        Ok(_) => Outcome::Obligation {
            reason: reason.into(),
        },
        Err(err) => Outcome::fail(err.to_string()),
    }
}

/// Register only the implemented host probes. A synthetic calibration never discharges
/// the rest of a recording Bead, even if all its planted errors were caught.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let stride = Entry {
        id: "weights:storage-layout@host",
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        gates: &[STORAGE],
        controls: &["NC-2780"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |_| {
            hand_case(
                checkpoint(),
                "UWSP-02 must also run the store, reader and projector suite",
            )
        },
    };
    entries.extend([
        stride,
        Entry {
            id: "weights:paired-action@host",
            gates: &[SURGERY],
            controls: &["NC-2781"],
            run: |_| {
                hand_case(
                    actions(),
                    "UWSP-03 must also run the compilers and surgery benchmark",
                )
            },
            ..stride
        },
        Entry {
            id: "weights:anti-bricking@host",
            gates: &[PROMOTION],
            controls: &[
                "NC-2782", "NC-2783", "NC-2784", "NC-2785", "NC-2786", "NC-2787", "NC-2788",
                "NC-2789",
            ],
            milestone: Milestone::M1,
            run: |_| {
                hand_case(
                    request().and_then(|req| certificate(&req)),
                    "UWSP-04 needs the projection and symmetry mutations and the full gauntlet",
                )
            },
            ..stride
        },
    ]);
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_runner::{
        ControlRunnerConfig, ControlStatus, Controls, run_controls_for_gate_default,
    };
    use crate::tiers::{RunOptions, builtins, select_entries};
    use std::path::Path;

    #[test]
    fn host_cases_catch_the_weight_plants_and_leave_two_switches_open() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let table = builtins::g1_table().and_then(extend).expect("G1 table");
        let (controls, _) = Controls::load(&root).expect("controls");
        let mut cfg = ControlRunnerConfig::new(root, Milestone::M1);
        cfg.evidence_dir = None;
        for (gate, count) in [(STORAGE, 1), (SURGERY, 1), (PROMOTION, 8)] {
            let opts = RunOptions {
                filter: Some(gate.to_owned()),
                milestone: Milestone::M1,
                ..RunOptions::from_env()
            };
            let selected = select_entries(&table, &opts).expect("weight gate filter");
            let result = run_controls_for_gate_default(gate, false, &controls, &cfg);
            let mut seen = 0;
            for line in &result.lines {
                if !selected
                    .entries
                    .iter()
                    .any(|e| e.controls.contains(&line.id.as_str()))
                {
                    continue;
                }
                if matches!(line.id.as_str(), "NC-2782" | "NC-2783") {
                    assert_eq!(line.status, ControlStatus::Obligation, "{line:?}");
                } else {
                    assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
                    assert_eq!(line.observed, line.expected);
                }
                seen += 1;
            }
            assert_eq!(seen, count, "{gate}");
        }
    }

    #[test]
    fn unplanted_and_malformed_weight_inputs_never_count_as_caught() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("controls");
        let text = std::fs::read_to_string(root.join(FIXTURE)).expect("plants");
        let mut misrouted = controls.get("NC-2780").expect("storage").clone();
        misrouted.gate = vec![SURGERY.into()];
        assert!(matches!(
            evaluate(&misrouted, &text),
            ControlEval::Stale { .. }
        ));
        misrouted.seed = SURGERY.into();
        assert!(matches!(
            evaluate(&misrouted, &text),
            ControlEval::Stale { .. }
        ));
        for (id, from, to) in [
            ("NC-2780", "payload_xor = 1", "payload_xor = 0"),
            (
                "NC-2781",
                "constant_thousandths = 0",
                "constant_thousandths = 1",
            ),
            (
                "NC-2784",
                "delta_millionths = 100",
                "delta_millionths = 15625",
            ),
            (
                "NC-2785",
                "twin_thousandths = 150",
                "twin_thousandths = 850",
            ),
            (
                "NC-2786",
                "held_out_thousandths = 900",
                "held_out_thousandths = 200",
            ),
            (
                "NC-2788",
                "execution_authorized = true",
                "execution_authorized = false",
            ),
            ("NC-2789", "owner:BD-267", "interim"),
        ] {
            let ctrl = controls.get(id).expect("control");
            assert!(text.contains(from));
            assert!(
                matches!(
                    evaluate(ctrl, &text.replace(from, to)),
                    ControlEval::DidNotFail { .. }
                ),
                "{id}"
            );
            assert!(matches!(
                evaluate(ctrl, "# synthetic"),
                ControlEval::Stale { .. }
            ));
        }
        let mut doc = certificate(&request().expect("request")).expect("baseline");
        let key = "proof.payload.declared_e_final";
        let same = field(&mut doc, key).expect("declared value").clone();
        assert!(matches!(
            audit_edit(doc, key, same).expect("audit"),
            ControlEval::DidNotFail { .. }
        ));
    }
}
