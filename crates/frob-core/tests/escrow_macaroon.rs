//! Unit & adversarial negative-control tests for `frob_core::envelope_escrow` (RCB-16).
//!
//! Covers:
//! 1. 4-host coordination-free Escrow Bounded-Counter CRDT exact conservation + peer transfer
//!    + CRDT lattice merge idempotence/commutativity + concurrent overspend refusal (`FROB-REF-761`).
//! 2. Keyed-`fs-blake3` Attenuated Macaroon valid monotone narrowing chain + negative controls
//!    (widening class `E0 -> E1`, extending expiry, widening wall-time, tampered tag -> `FROB-REF-761`).
//! 3. Strict Convention 14 refusal precedence `FROB-REF-704 -> FROB-REF-761 -> FROB-REF-701`
//!    and launcher-vs-`--envelope-scope` contradiction (`FROB-REF-761`).
//! 4. Live `registries/compute_envelope.toml` (`frob.compute_envelope/1`) fail-closed parsing.

use std::path::PathBuf;

use frob_core::envelope_escrow::{
    ComputeEnvelopePolicy, EnvelopeClass, EnvelopeDemand, EnvelopeLimits, EscrowFleet, EscrowMode,
    EscrowShard, MacaroonCaveat, MacaroonScopeToken, ScopeResolutionInputs, admit_envelope_demand,
};
use frob_core::refusal::RefusalCode;

const APPROVED_E1_POLICY: &str = r#"
schema = "frob.compute_envelope/1"
in_force = "E0"

[class.E0]
scope = "default"
limits = { mem_gib = 16, cores = 8, wall_s_per_run = 3600, devices = 1 }
state = "approved"
reference = "AGENTS.md rule 4"

[class.E1]
scope = "named gate"
limits = { mem_gib = 64, cores = 24, wall_s_per_run = 7200, devices = 2, device_hours = 12 }
state = "approved"
reference = "docs/adr/ADR-DEC-N21c-35-open-spark-2-compute-envelope.md"

[[request]]
id = "R1"
packages = ["WP-04"]
scope = "parity gate"
admits = ["gate:GATE-SPARK-03"]
class = "E1"
limits = { mem_gib = 64, cores = 24, wall_s_per_run = 7200, devices = 2, device_hours = 12 }
not_approved_fallback = "run E0"
status = "approved"
approved_by = "owner"
"#;

#[test]
fn four_host_escrow_conservation_transfer_and_overspend_refusal() {
    let mut fleet = EscrowFleet::new_uniform(
        "gate:GATE-SPARK-03",
        12_000,
        &["trj", "m5-ultra", "ovh-b", "hz1"],
    )
    .expect("uniform 4-host escrow init");
    assert_eq!(fleet.mode, EscrowMode::DistributedEscrow);
    assert_eq!(fleet.total_remaining(), 12_000);
    assert_eq!(fleet.total_consumed(), 0);

    // Coordination-free local consumption across all 4 hosts.
    assert_eq!(
        fleet.consume_local_or_refuse_761("trj", 2_500).unwrap(),
        500
    );
    assert_eq!(
        fleet
            .consume_local_or_refuse_761("m5-ultra", 1_000)
            .unwrap(),
        2_000
    );
    assert_eq!(
        fleet.consume_local_or_refuse_761("ovh-b", 3_000).unwrap(),
        0
    );
    assert_eq!(
        fleet.consume_local_or_refuse_761("hz1", 1_500).unwrap(),
        1_500
    );
    fleet
        .verify_conservation()
        .expect("conservation holds after local spends");
    assert_eq!(fleet.total_consumed(), 8_000);
    assert_eq!(fleet.total_remaining(), 4_000);

    // Negative control: ovh-b shard is depleted -> local overspend refused with FROB-REF-761.
    let err = fleet
        .consume_local_or_refuse_761("ovh-b", 500)
        .expect_err("depleted shard must refuse");
    assert_eq!(err.code, RefusalCode::FrobRef761);
    fleet
        .verify_conservation()
        .expect("conservation holds after refusal");

    // Transfer 1,000 milli-dev-h from m5-ultra -> ovh-b and spend cleanly.
    fleet
        .transfer("m5-ultra", "ovh-b", 1_000)
        .expect("transfer succeeds");
    assert_eq!(
        fleet.consume_local_or_refuse_761("ovh-b", 1_000).unwrap(),
        0
    );
    assert_eq!(fleet.total_consumed(), 9_000);
    assert_eq!(fleet.total_remaining(), 3_000);
    fleet
        .verify_conservation()
        .expect("conservation holds after transfer");

    // Negative control: attempting to consume > remaining global budget across any host refuses 761.
    let over = fleet
        .consume_local_or_refuse_761("hz1", 1_501)
        .expect_err("overspend beyond shard refused");
    assert_eq!(over.code, RefusalCode::FrobRef761);
    assert!(fleet.total_consumed() <= fleet.total_approved_milli);
}

#[test]
fn escrow_shard_crdt_merge_is_commutative_and_idempotent() {
    let mut a = EscrowShard::new("trj", 3_000);
    let mut b = EscrowShard::new("trj", 3_000);
    a.consume_or_refuse_761("gate:G", 400).unwrap();
    b.consume_or_refuse_761("gate:G", 700).unwrap();
    a.received.insert("hz1".into(), 500);
    b.sent.insert("ovh-b".into(), 200);

    let mut ab = a.clone();
    ab.merge_replica(&b);
    let mut ba = b.clone();
    ba.merge_replica(&a);
    assert_eq!(ab, ba, "CRDT join must be commutative");

    let before_idem = ab.clone();
    ab.merge_replica(&before_idem);
    assert_eq!(ab, before_idem, "CRDT join must be idempotent");
}

#[test]
fn macaroon_monotone_attenuation_and_widening_negative_controls() {
    let root_key = fs_blake3::Key::from_bytes([0x42u8; 32]);
    let root_limits = EnvelopeLimits {
        mem_gib: 64,
        cores: 24,
        wall_s_per_run: 7200,
        devices: 2,
        device_hours_milli: 12_000,
    };
    let root = MacaroonScopeToken::mint(
        &root_key,
        "tok-r1-001",
        "gate:GATE-SPARK-03",
        EnvelopeClass::E1,
        root_limits,
        2_000_000_000,
    );

    // Valid monotone narrowing chain: E1 -> E0, wall 7200 -> 1800, expiry shortened.
    let child = root
        .attenuate(MacaroonCaveat::MaxClass(EnvelopeClass::E0))
        .expect("narrow E1 -> E0")
        .attenuate(MacaroonCaveat::MaxWallS(1800))
        .expect("narrow wall 7200 -> 1800")
        .attenuate(MacaroonCaveat::ExpiresAtUnixS(1_900_000_000))
        .expect("shorten expiry");

    let verified = child
        .verify(&root_key, "gate:GATE-SPARK-03", 1_800_000_000)
        .expect("valid attenuated macaroon verifies");
    assert_eq!(verified.class, EnvelopeClass::E0);
    assert_eq!(verified.limits.wall_s_per_run, 1800);
    assert_eq!(verified.expires_unix_s, 1_900_000_000);

    // Negative control 1: attempting to widen class E0 -> E1 MUST refuse FROB-REF-761.
    let widen_cls = child
        .attenuate(MacaroonCaveat::MaxClass(EnvelopeClass::E1))
        .expect_err("widening E0 -> E1 must fail");
    assert_eq!(widen_cls.code, RefusalCode::FrobRef761);

    // Negative control 2: attempting to extend wall-time 1800 -> 3600 MUST refuse FROB-REF-761.
    let widen_wall = child
        .attenuate(MacaroonCaveat::MaxWallS(3600))
        .expect_err("widening wall_s must fail");
    assert_eq!(widen_wall.code, RefusalCode::FrobRef761);

    // Negative control 3: expired token MUST refuse FROB-REF-761.
    let expired = child
        .verify(&root_key, "gate:GATE-SPARK-03", 1_900_000_001)
        .expect_err("expired macaroon must refuse");
    assert_eq!(expired.code, RefusalCode::FrobRef761);

    // Negative control 4: tampered tag or mutated field MUST refuse FROB-REF-761.
    let mut forged = child.clone();
    forged.tag[0] ^= 0xff;
    let bad_tag = forged
        .verify(&root_key, "gate:GATE-SPARK-03", 1_800_000_000)
        .expect_err("tampered tag must refuse");
    assert_eq!(bad_tag.code, RefusalCode::FrobRef761);

    // Negative control 5: wrong signing key MUST refuse FROB-REF-761.
    let wrong_key = fs_blake3::Key::from_bytes([0x99u8; 32]);
    let bad_key = child
        .verify(&wrong_key, "gate:GATE-SPARK-03", 1_800_000_000)
        .expect_err("wrong root key must refuse");
    assert_eq!(bad_key.code, RefusalCode::FrobRef761);

    // Negative control 6: delimiter-injection field boundary shift MUST refuse FROB-REF-761.
    let delim_tok = MacaroonScopeToken::mint(
        &root_key,
        "t1",
        "foo|scope=bar",
        EnvelopeClass::E1,
        root_limits,
        2_000_000_000,
    );
    let mut shifted = delim_tok.clone();
    shifted.token_id = "t1|scope=foo".to_owned();
    shifted.scope = "bar".to_owned();
    let forged_scope = shifted
        .verify(&root_key, "bar", 1_800_000_000)
        .expect_err("delimiter-shifted macaroon must refuse");
    assert_eq!(forged_scope.code, RefusalCode::FrobRef761);
}

#[test]
fn convention_14_refusal_order_704_then_761_then_701() {
    let policy = ComputeEnvelopePolicy::parse_toml(APPROVED_E1_POLICY).expect("parse policy");
    let mut fleet = EscrowFleet::new_uniform("gate:GATE-SPARK-03", 4_000, &["trj", "hz1"]).unwrap();

    // 1. Campaign with NO approved scope AND exceeding limits AND exceeding session budget -> MUST be 704!
    let d_704 = EnvelopeDemand {
        host_id: "trj".into(),
        is_campaign: true,
        scope_inputs: ScopeResolutionInputs {
            cited_envelope_scope: Some("campaign:unapproved".into()),
            ..ScopeResolutionInputs::default()
        },
        demand_limits: EnvelopeLimits {
            mem_gib: 128,
            cores: 64,
            wall_s_per_run: 99999,
            devices: 4,
            device_hours_milli: 99_000,
        },
        session_budget_remaining_milli: 100,
        now_unix_s: 1_800_000_000,
    };
    let r1 = admit_envelope_demand(&policy, &mut fleet, &d_704, None).expect_err("must refuse 704");
    assert_eq!(r1.code, RefusalCode::FrobRef704);
    assert_eq!(r1.pointer, "/envelope_scope");

    // 2. Approved campaign whose cited scope contradicts launcher token AND exceeds session budget -> MUST be 761!
    let d_contradict = EnvelopeDemand {
        host_id: "trj".into(),
        is_campaign: true,
        scope_inputs: ScopeResolutionInputs {
            launcher_token_scope: Some("gate:GATE-SPARK-03".into()),
            cited_envelope_scope: Some("gate:OTHER".into()),
            verb_derived_scope: None,
        },
        demand_limits: EnvelopeLimits::e0_default(),
        session_budget_remaining_milli: 10,
        now_unix_s: 1_800_000_000,
    };
    let r2 = admit_envelope_demand(&policy, &mut fleet, &d_contradict, None)
        .expect_err("launcher contradiction must refuse 761");
    assert_eq!(r2.code, RefusalCode::FrobRef761);
    assert_eq!(r2.pointer, "/envelope_scope");

    // 3. Approved campaign exceeding envelope limits AND session budget -> MUST be 761 before 701!
    let d_761 = EnvelopeDemand {
        host_id: "trj".into(),
        is_campaign: true,
        scope_inputs: ScopeResolutionInputs {
            cited_envelope_scope: Some("gate:GATE-SPARK-03".into()),
            ..ScopeResolutionInputs::default()
        },
        demand_limits: EnvelopeLimits {
            mem_gib: 96, // > 64 GiB E1 ceiling
            cores: 8,
            wall_s_per_run: 3600,
            devices: 1,
            device_hours_milli: 1_000,
        },
        session_budget_remaining_milli: 10,
        now_unix_s: 1_800_000_000,
    };
    let r3 = admit_envelope_demand(&policy, &mut fleet, &d_761, None)
        .expect_err("limit violation must refuse 761 before 701");
    assert_eq!(r3.code, RefusalCode::FrobRef761);

    // 4. Approved campaign fitting E1 limits and escrow shard, exceeding ONLY session budget -> MUST be 701
    //    AND leave escrow shard completely untouched!
    let before_rem = fleet.total_remaining();
    let d_701 = EnvelopeDemand {
        host_id: "trj".into(),
        is_campaign: true,
        scope_inputs: ScopeResolutionInputs {
            cited_envelope_scope: Some("gate:GATE-SPARK-03".into()),
            ..ScopeResolutionInputs::default()
        },
        demand_limits: EnvelopeLimits {
            mem_gib: 32,
            cores: 16,
            wall_s_per_run: 3600,
            devices: 2,
            device_hours_milli: 1_000,
        },
        session_budget_remaining_milli: 500,
        now_unix_s: 1_800_000_000,
    };
    let r4 = admit_envelope_demand(&policy, &mut fleet, &d_701, None)
        .expect_err("session budget must refuse 701");
    assert_eq!(r4.code, RefusalCode::FrobRef701);
    assert_eq!(
        fleet.total_remaining(),
        before_rem,
        "701 refusal must not leak escrow"
    );
    fleet.verify_conservation().unwrap();

    // 5. Sufficient session budget + valid Macaroon -> ADMITTED cleanly!
    let root_key = fs_blake3::Key::from_bytes([0x11u8; 32]);
    let tok = MacaroonScopeToken::mint(
        &root_key,
        "tok-ok",
        "gate:GATE-SPARK-03",
        EnvelopeClass::E1,
        EnvelopeLimits {
            mem_gib: 64,
            cores: 24,
            wall_s_per_run: 7200,
            devices: 2,
            device_hours_milli: 4_000,
        },
        2_000_000_000,
    );
    let mut d_ok = d_701;
    d_ok.session_budget_remaining_milli = 2_000;
    let receipt = admit_envelope_demand(&policy, &mut fleet, &d_ok, Some((&tok, &root_key)))
        .expect("valid demand must admit");
    assert_eq!(receipt.resolved_scope, "gate:GATE-SPARK-03");
    assert_eq!(receipt.effective_class, EnvelopeClass::E1);
    assert_eq!(receipt.debited_milli, 1_000);
    assert_eq!(receipt.shard_remaining_milli, 1_000);
    fleet.verify_conservation().unwrap();

    // 6. Cross-scope escrow fleet mismatch MUST refuse FROB-REF-761 without debiting fleet.
    let mut wrong_fleet = EscrowFleet::new_uniform("gate:OTHER", 4_000, &["trj"]).unwrap();
    let r6 = admit_envelope_demand(&policy, &mut wrong_fleet, &d_ok, Some((&tok, &root_key)))
        .expect_err("cross-scope escrow fleet must refuse 761");
    assert_eq!(r6.code, RefusalCode::FrobRef761);
    assert_eq!(wrong_fleet.total_remaining(), 4_000);
    wrong_fleet.verify_conservation().unwrap();
}

#[test]
fn live_compute_envelope_toml_loads_fail_closed_e0() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("crates/frob-core sits two levels under repo root")
        .to_path_buf();
    let toml_text = std::fs::read_to_string(repo_root.join("registries/compute_envelope.toml"))
        .expect("read live registries/compute_envelope.toml");
    let policy = ComputeEnvelopePolicy::parse_toml(&toml_text)
        .expect("live compute_envelope.toml must parse strictly");
    assert_eq!(policy.in_force, EnvelopeClass::E0);
    // R1 (gate:GATE-SPARK-03) is still status="requested" -> must remain fail-closed E0!
    let (cls, _, approved) = policy.effective_envelope_for_scope("gate:GATE-SPARK-03");
    assert_eq!(cls, EnvelopeClass::E0);
    assert!(!approved);
}
