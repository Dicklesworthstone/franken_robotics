//! Round-trip oracle of artifact-graph identifier text forms against `franken-kernel` (`N33c-27`, `FD-FKER`).
//!
//! # Sibling forms observed directly at the checkout (`../asupersync/franken_kernel/src/lib.rs`)
//!
//! - Sibling repository: `../asupersync` (`franken-kernel` v0.7.0, 1,801 lines, `Cargo.toml` edition 2024).
//! - `franken-stack.lock` pin (`FD-FKER`): `4a12520dedb342dc2810cbe8af877efaa77e858e`
//!   (git tree `1f6d6421ccb5f4df40343f268be3e01ffcab29a9`, re-read 2026-12-22).
//! - `franken_kernel::TraceId`:
//!   - 128-bit `u128` (`high 48 bits = ts_ms` saturated at `(1 << 48) - 1`, `low 80 bits = random`, `src/lib.rs:70-151`).
//!   - `Display`: `"{:032x}"` (32 lower-case hexadecimal digits, `src/lib.rs:159-163`).
//!   - `FromStr`: `u128::from_str_radix(s, 16)` (`src/lib.rs:165-175`).
//!   - `Ord`: derived over `u128` (time-ordered by high 48-bit timestamp, matching lexical order of 32-hex text).
//!   - `serde`: `#[serde(transparent)]` string `"{value:032x}"` via `mod hex_u128` (`src/lib.rs:644-665`).
//! - `franken_kernel::DecisionId`:
//!   - 128-bit `u128` (`high 48 bits = ts_ms` saturated at `(1 << 48) - 1`, `low 80 bits = random`,
//!     structurally identical to `TraceId` and matching `N34-11` / `frob_core::graph_id::DecisionId`, `src/lib.rs:184-254`).
//!   - `Display`: `"{:032x}"` (32 lower-case hexadecimal digits, `src/lib.rs:262-266`).
//!   - `FromStr`: `u128::from_str_radix(s, 16)` (`src/lib.rs:268-278`).
//!   - `Ord`: derived over `u128`.
//!   - `serde`: `#[serde(transparent)]` string `"{value:032x}"` via `mod hex_u128`.
//! - `franken_kernel::PolicyId`:
//!   - Structured `{ name: String (#[serde(rename = "n")]), version: u32 (#[serde(rename = "v")]) }` (`src/lib.rs:295-303`).
//!   - `Display`: `"{name}@v{version}"` (`src/lib.rs:325-329`).
//!   - `FromStr`: none (observed absent; proposed upstream in `FD-FKER-01`).
//!   - `serde`: structured object `{"n": "<name>", "v": <u32>}` (whereas `frob_core::graph_id::DecisionPolicyId`
//!     serializes canonically as the single text string `"<name>@v<u32>"`).
//! - Parser strictness observation (carried into `FD-FKER-01`):
//!   `franken_kernel::{TraceId, DecisionId}::from_str` uses `u128::from_str_radix(s, 16)`, which accepts
//!   short, upper-case, plus-prefixed and zero-padded overlong hex strings. The local parser
//!   enforces strictly 32 lower-case hex digits. Every canonical printed form round-trips byte-identically in both
//!   directions, and every non-hex / prefixed / hyphenated / whitespace / overflow / control-char mutation is
//!   rejected by both parsers. The E2E parity check includes the noncanonical inputs as well.

#![deny(warnings)]
#![deny(clippy::all)]

use std::str::FromStr;

use frob_conformance::oracles::{OracleErrorKind, check_capture_script_inputs};
use frob_core::evidence::{ClaimKind, QuantifierBinder, QuantifierPrefix, Scope, ScopeDomain};
use frob_core::graph_id::{
    ClaimId, DecisionId as LocalDecisionId, DecisionPolicyId, EvidenceId, EvidenceKind,
    EvidencePreimage, TraceId as LocalTraceId,
};
use frob_core::id::{DesignId, hash_blob};
use frob_core::json::{Limits, admit};

const ROUNDTRIP_N: usize = 10_000;
const SEED: u64 = 0x4E33_3343_2D32_3701;

#[expect(
    clippy::print_stdout,
    reason = "ids_oracle_metrics.py reads these records from libtest --show-output"
)]
fn emit_metric(fields: std::fmt::Arguments<'_>) {
    println!("frob.ids_oracle/1 {fields}");
}

struct SplitMix64(u64);

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_u128(&mut self) -> u128 {
        ((self.next_u64() as u128) << 64) | (self.next_u64() as u128)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound
    }
}

fn gen_dotted_name(rng: &mut SplitMix64) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_-";
    const LEAD: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
    let segments = 1 + rng.next_usize(5); // 1 to 5 dotted segments
    let mut parts = Vec::with_capacity(segments);
    for _ in 0..segments {
        let len = 1 + rng.next_usize(12);
        let mut seg = String::with_capacity(len);
        seg.push(LEAD[rng.next_usize(LEAD.len())] as char);
        for _ in 1..len {
            seg.push(ALPHABET[rng.next_usize(ALPHABET.len())] as char);
        }
        parts.push(seg);
    }
    parts.join(".")
}

fn assert_printable_shell_safe(kind: &str, text: &str) {
    assert!(!text.is_empty(), "{kind} produced empty string");
    for ch in text.chars() {
        let cp = ch as u32;
        assert!(
            (32..127).contains(&cp),
            "{kind} text `{text}` contains non-printable code point {cp}"
        );
    }
}

fn run_trace_id_roundtrip_both_ways() -> usize {
    let mut rng = SplitMix64::new(SEED ^ 0x1111);
    let mut checked = 0;
    for idx in 0..ROUNDTRIP_N {
        let raw = rng.next_u128();
        let local = LocalTraceId::from_raw(raw);
        let kernel = franken_kernel::TraceId::from_raw(raw);

        // Direction 1: ours -> text -> theirs -> text
        let local_text = local.to_string();
        let kernel_parsed = franken_kernel::TraceId::from_str(&local_text);
        assert!(
            kernel_parsed.is_ok(),
            "kernel failed parsing local TraceId `{local_text}` at {idx}: {kernel_parsed:?}"
        );
        let kernel_parsed = kernel_parsed.unwrap();
        let kernel_roundtrip = kernel_parsed.to_string();
        assert_eq!(
            local_text, kernel_roundtrip,
            "TraceId local->kernel mismatch at idx={idx}"
        );
        assert_eq!(kernel_parsed.as_u128(), raw);

        // Direction 2: theirs -> text -> ours -> text
        let kernel_text = kernel.to_string();
        let local_parsed = LocalTraceId::from_str(&kernel_text);
        assert!(
            local_parsed.is_ok(),
            "local failed parsing kernel TraceId `{kernel_text}` at {idx}: {local_parsed:?}"
        );
        let local_parsed = local_parsed.unwrap();
        let local_roundtrip = local_parsed.to_string();
        assert_eq!(
            kernel_text, local_roundtrip,
            "TraceId kernel->local mismatch at idx={idx}"
        );
        assert_eq!(local_parsed.as_u128(), raw);
        assert_eq!(local.to_bytes(), kernel.to_bytes());
        assert_eq!(local.timestamp_ms(), kernel.timestamp_ms());
        checked += 1;
    }
    checked
}

fn run_decision_id_roundtrip_both_ways() -> usize {
    let mut rng = SplitMix64::new(SEED ^ 0x2222);
    let mut checked = 0;
    for idx in 0..ROUNDTRIP_N {
        let raw = rng.next_u128();
        let local = LocalDecisionId::from_raw(raw);
        let kernel = franken_kernel::DecisionId::from_raw(raw);

        // Direction 1: ours -> text -> theirs -> text
        let local_text = local.to_string();
        let kernel_parsed = franken_kernel::DecisionId::from_str(&local_text);
        assert!(
            kernel_parsed.is_ok(),
            "kernel failed parsing local DecisionId `{local_text}` at {idx}: {kernel_parsed:?}"
        );
        let kernel_parsed = kernel_parsed.unwrap();
        let kernel_roundtrip = kernel_parsed.to_string();
        assert_eq!(
            local_text, kernel_roundtrip,
            "DecisionId local->kernel mismatch at idx={idx}"
        );
        assert_eq!(kernel_parsed.as_u128(), raw);

        // Direction 2: theirs -> text -> ours -> text
        let kernel_text = kernel.to_string();
        let local_parsed = LocalDecisionId::from_str(&kernel_text);
        assert!(
            local_parsed.is_ok(),
            "local failed parsing kernel DecisionId `{kernel_text}` at {idx}: {local_parsed:?}"
        );
        let local_parsed = local_parsed.unwrap();
        let local_roundtrip = local_parsed.to_string();
        assert_eq!(
            kernel_text, local_roundtrip,
            "DecisionId kernel->local mismatch at idx={idx}"
        );
        assert_eq!(local_parsed.as_u128(), raw);
        assert_eq!(local.to_bytes(), kernel.to_bytes());
        checked += 1;
    }
    checked
}

fn run_decision_policy_print_agrees() -> usize {
    let mut rng = SplitMix64::new(SEED ^ 0x3333);
    let mut checked = 0;
    for idx in 0..ROUNDTRIP_N {
        let name = gen_dotted_name(&mut rng);
        let version = match idx {
            0 => 0u32,
            1 => 1u32,
            2 => u32::MAX,
            _ => rng.next_u64() as u32,
        };
        let local = DecisionPolicyId::new(&name, version);
        assert!(
            local.is_ok(),
            "local DecisionPolicyId failed on valid `{name}` v{version}: {local:?}"
        );
        let local = local.unwrap();
        let kernel = franken_kernel::PolicyId::new(name.clone(), version);

        let local_text = local.to_string();
        let kernel_text = kernel.to_string();
        assert_eq!(
            local_text, kernel_text,
            "PolicyId print mismatch at idx={idx}"
        );
        // Sibling's printed form must parse back with local parser to equal value.
        let reparsed = DecisionPolicyId::from_str(&kernel_text);
        assert!(
            reparsed.is_ok(),
            "local failed parsing kernel PolicyId `{kernel_text}`: {reparsed:?}"
        );
        let reparsed = reparsed.unwrap();
        assert_eq!(reparsed, local);
        assert_eq!(reparsed.name(), kernel.name());
        assert_eq!(reparsed.version(), kernel.version());
        // Never prints malformed empty segments or whitespace.
        assert!(!kernel_text.contains(".."));
        assert!(!kernel_text.chars().any(char::is_whitespace));
        checked += 1;
    }
    checked
}

#[test]
fn franken_kernel_text_forms_agree() {
    let t_ok = run_trace_id_roundtrip_both_ways();
    let d_ok = run_decision_id_roundtrip_both_ways();
    let p_ok = run_decision_policy_print_agrees();
    emit_metric(format_args!("roundtrips {t_ok} {d_ok} {p_ok}"));
    assert_eq!(t_ok, ROUNDTRIP_N);
    assert_eq!(d_ok, ROUNDTRIP_N);
    assert_eq!(p_ok, ROUNDTRIP_N);
}

#[test]
fn trace_id_roundtrip_both_ways() {
    assert_eq!(run_trace_id_roundtrip_both_ways(), ROUNDTRIP_N);
}

#[test]
fn decision_id_roundtrip_both_ways() {
    assert_eq!(run_decision_id_roundtrip_both_ways(), ROUNDTRIP_N);
}

#[test]
fn decision_policy_print_agrees() {
    assert_eq!(run_decision_policy_print_agrees(), ROUNDTRIP_N);
}

#[test]
fn decision_id_layout_recorded() {
    // Verify sibling DecisionId's 128-bit layout (high 48 bits = saturated ts_ms, low 80 bits = random,
    // big-endian bytes, 32 lower-case hex digits) matches N34-11 bit-for-bit.
    let cases = [
        (0u64, 0u128),
        (1_700_000_000_000u64, 0x00AB_CDEF_0123_4567_89AB_u128),
        ((1u64 << 48) - 1, u128::MAX),
        (u64::MAX, u128::MAX), // high ts_ms saturates to 2^48 - 1
    ];
    for (ts, rand) in cases {
        let k_dec = franken_kernel::DecisionId::from_parts(ts, rand);
        let l_tr = LocalTraceId::from_parts(ts, rand);
        let l_dec = LocalDecisionId::from_raw(k_dec.as_u128());
        assert_eq!(k_dec.as_u128(), l_tr.as_u128());
        assert_eq!(k_dec.timestamp_ms(), l_tr.timestamp_ms());
        assert_eq!(k_dec.to_bytes(), l_dec.to_bytes());
        assert_eq!(k_dec.to_string(), l_dec.to_string());
        assert_eq!(k_dec.to_string().len(), 32);
        assert!(
            k_dec
                .to_string()
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        );
    }
}

#[test]
fn trace_id_order_agrees() {
    let mut rng = SplitMix64::new(SEED ^ 0x4444);
    for idx in 0..ROUNDTRIP_N {
        let a_raw = rng.next_u128();
        let b_raw = rng.next_u128();
        let la = LocalTraceId::from_raw(a_raw);
        let lb = LocalTraceId::from_raw(b_raw);
        let ka = franken_kernel::TraceId::from_raw(a_raw);
        let kb = franken_kernel::TraceId::from_raw(b_raw);

        assert_eq!(
            la.cmp(&lb),
            ka.cmp(&kb),
            "TraceId value order diverged at idx={idx}"
        );
        assert_eq!(
            la.cmp(&lb),
            la.to_string().cmp(&lb.to_string()),
            "TraceId lexical text order diverged from numeric/time order at idx={idx}"
        );
    }
}

/// Build a corpus of >= 250 malformed 128-bit hex identifier strings by single-character
/// mutations of valid 32-hex texts (non-hex chars, prefix swaps, hyphens, whitespace,
/// control bytes, overflow > 32 non-zero hex, negative signs, empty).
fn build_shared_malformed_hex_corpus(seed: u64) -> Vec<String> {
    let mut rng = SplitMix64::new(seed);
    let mut corpus = vec![
        String::new(),
        " ".to_owned(),
        "-00000000000000000000000000000001".to_owned(),
        "0x00000000000000000000000000000000".to_owned(),
        "tr:00000000000000000000000000000000".to_owned(),
        "ev:00000000000000000000000000000000".to_owned(),
        "clm:00000000000000000000000000000000".to_owned(),
        "00000000-0000-0000-0000-000000000000".to_owned(),
        "100000000000000000000000000000000".to_owned(), // 33 hex digits, overflows u128
        "ffffffffffffffffffffffffffffffff0".to_owned(),
    ];
    let bad_chars = [
        'g', 'z', 'G', 'Z', '-', '_', ':', ' ', '\t', '\n', '\0', '!', '/', '@', '.',
    ];
    for idx in 0..250 {
        let valid = format!("{:032x}", rng.next_u128());
        let mut bytes = valid.into_bytes();
        match idx % 5 {
            0 => {
                // Single illegal character replacement
                let pos = rng.next_usize(32);
                bytes[pos] = bad_chars[rng.next_usize(bad_chars.len())] as u8;
                corpus.push(String::from_utf8(bytes).expect("ascii"));
            }
            1 => {
                // Changed prefix prepended
                let prefixes = ["tr:", "dec:", "clm:", "ev:", "id:"];
                let p = prefixes[rng.next_usize(prefixes.len())];
                corpus.push(format!("{p}{}", String::from_utf8(bytes).expect("ascii")));
            }
            2 => {
                // Hyphenated UUID separator inserted
                let s = String::from_utf8(bytes).expect("ascii");
                corpus.push(format!(
                    "{}-{}-{}-{}-{}",
                    &s[0..8],
                    &s[8..12],
                    &s[12..16],
                    &s[16..20],
                    &s[20..32]
                ));
            }
            3 => {
                // Leading/trailing whitespace
                let s = String::from_utf8(bytes).expect("ascii");
                if idx % 2 == 0 {
                    corpus.push(format!(" {s}"));
                } else {
                    corpus.push(format!("{s} "));
                }
            }
            _ => {
                // Non-zero overflow beyond 32 hex digits (33 chars, first non-zero)
                let s = String::from_utf8(bytes).expect("ascii");
                corpus.push(format!("1{s}"));
            }
        }
    }
    corpus
}

#[test]
fn malformed_rejected_by_both() {
    let trace_corpus = build_shared_malformed_hex_corpus(SEED ^ 0x5555);
    let decision_corpus = build_shared_malformed_hex_corpus(SEED ^ 0x6666);
    assert!(trace_corpus.len() >= 250);
    assert!(decision_corpus.len() >= 250);

    let mut trace_checked = 0usize;
    let mut decision_checked = 0usize;
    let mut disagreements = 0usize;
    for bad in &trace_corpus {
        let l = LocalTraceId::from_str(bad);
        let k = franken_kernel::TraceId::from_str(bad);
        trace_checked += 1;
        disagreements += usize::from(l.is_ok() != k.is_ok());
        assert!(
            l.is_err() && k.is_err(),
            "TraceId malformed input {bad:?}: local={l:?}, kernel={k:?}"
        );
    }
    for bad in &decision_corpus {
        let l = LocalDecisionId::from_str(bad);
        let k = franken_kernel::DecisionId::from_str(bad);
        decision_checked += 1;
        disagreements += usize::from(l.is_ok() != k.is_ok());
        assert!(
            l.is_err() && k.is_err(),
            "DecisionId malformed input {bad:?}: local={l:?}, kernel={k:?}"
        );
    }
    assert_eq!(trace_checked, trace_corpus.len());
    assert_eq!(decision_checked, decision_corpus.len());
    emit_metric(format_args!(
        "malformed {trace_checked} {decision_checked} {disagreements}"
    ));
    assert_eq!(disagreements, 0);

    // Negative control (N33c-27): local strictness MUST reject uppercase hex and short < 32 hex
    // (a planted uppercase-hex formatter is caught immediately by both Display equality and local parse).
    let sample = LocalTraceId::from_raw(0x0123_4567_89ab_cdef_fedc_ba98_7654_3210);
    let planted_upper = format!("{:032X}", sample.as_u128());
    assert_ne!(
        planted_upper,
        franken_kernel::TraceId::from_raw(sample.as_u128()).to_string(),
        "planted uppercase formatter must be caught by sibling round-trip"
    );
    assert!(LocalTraceId::from_str(&planted_upper).is_err());
    assert!(LocalTraceId::from_str("abcd").is_err());
    assert!(LocalDecisionId::from_str(&planted_upper).is_err());
    assert!(LocalDecisionId::from_str("abcd").is_err());
}

/// The sibling accepts some strings outside the wire grammar. Measure this separately
/// so the E2E zero-disagreement threshold cannot pass on the shared corpus alone.
#[test]
fn noncanonical_hex_is_rejected_locally_and_audited_upstream() {
    let canonical = format!("{:032x}", 0xabcd_u128);
    let inputs = [
        canonical[1..].to_owned(),
        canonical.to_ascii_uppercase(),
        format!("+{canonical}"),
        format!("0{canonical}"),
    ];
    let mut checked = 0usize;
    let mut disagreements = 0usize;
    let mut first = None;
    for text in &inputs {
        assert!(LocalTraceId::from_str(text).is_err(), "TraceId {text:?}");
        assert!(
            LocalDecisionId::from_str(text).is_err(),
            "DecisionId {text:?}"
        );
        for (kind, parsed) in [
            (
                "TraceId",
                franken_kernel::TraceId::from_str(text).map(|id| id.to_string()),
            ),
            (
                "DecisionId",
                franken_kernel::DecisionId::from_str(text).map(|id| id.to_string()),
            ),
        ] {
            checked += 1;
            if let Ok(printed) = parsed {
                assert_eq!(printed, canonical, "{kind} reprinted {text:?} incorrectly");
                disagreements += 1;
                first.get_or_insert_with(|| format!("{kind}={text}"));
            }
        }
    }
    assert_eq!(checked, inputs.len() * 2);
    let witness = first.as_deref().unwrap_or("-");
    emit_metric(format_args!(
        "noncanonical {checked} {disagreements} {witness}"
    ));
}

#[test]
fn decision_policy_malformed_rejected() {
    let bad_policies = [
        "",
        "a..b@v1",
        ".a@v1",
        "a.@v1",
        "Atelier.dc01@v1",
        "atelier.dc01 @v1",
        "atelier.dc01",
        "atelier.dc01@1",
        "atelier.dc01@v",
        "atelier.dc01@v01",
        "atelier.dc01@v-1",
        "atelier.dc01@v4294967296", // u32::MAX + 1
        "atelier.dc01@v1 ",
        " atelier.dc01@v1",
        "@v1",
        "a/b@v1",
    ];
    for bad in bad_policies {
        assert!(
            DecisionPolicyId::from_str(bad).is_err(),
            "DecisionPolicyId::parse must reject malformed `{bad}`"
        );
    }
}

#[test]
fn ids_boundary_values() {
    // 1. All-zero and all-ones TraceId & DecisionId.
    for raw in [0u128, 1u128, u128::MAX - 1, u128::MAX] {
        let lt = LocalTraceId::from_raw(raw);
        let kt = franken_kernel::TraceId::from_raw(raw);
        assert_eq!(lt.to_string(), kt.to_string());
        assert_eq!(
            franken_kernel::TraceId::from_str(&lt.to_string()).unwrap(),
            kt
        );
        assert_eq!(LocalTraceId::from_str(&kt.to_string()).unwrap(), lt);

        let ld = LocalDecisionId::from_raw(raw);
        let kd = franken_kernel::DecisionId::from_raw(raw);
        assert_eq!(ld.to_string(), kd.to_string());
        assert_eq!(
            franken_kernel::DecisionId::from_str(&ld.to_string()).unwrap(),
            kd
        );
        assert_eq!(LocalDecisionId::from_str(&kd.to_string()).unwrap(), ld);
    }

    // 2. Shortest (1-segment, v0) and longest (5-segment, u32::MAX) DecisionPolicyId.
    let min_pol_local = DecisionPolicyId::new("a", 0).unwrap();
    let min_pol_kernel = franken_kernel::PolicyId::new("a", 0);
    assert_eq!(min_pol_local.to_string(), "a@v0");
    assert_eq!(min_pol_local.to_string(), min_pol_kernel.to_string());
    assert_eq!(
        DecisionPolicyId::from_str(&min_pol_kernel.to_string()).unwrap(),
        min_pol_local
    );

    let max_name = "alpha_01.beta_02.gamma_03.delta_04.epsilon_05";
    let max_pol_local = DecisionPolicyId::new(max_name, u32::MAX).unwrap();
    let max_pol_kernel = franken_kernel::PolicyId::new(max_name, u32::MAX);
    assert_eq!(max_pol_local.to_string(), max_pol_kernel.to_string());
    assert_eq!(
        DecisionPolicyId::from_str(&max_pol_kernel.to_string()).unwrap(),
        max_pol_local
    );
}

#[test]
fn claim_evidence_roundtrip() {
    // Examples matching the FD-FKER-01 upstream proposal: `clm:<64 lower-hex>` and `ev:<64 lower-hex>`.
    let d = DesignId::from_digest(hash_blob(b"proposal-design-v1")).to_string();
    let scope = Scope {
        design_family: ScopeDomain::Named("rover-m1".to_owned()),
        world_family: ScopeDomain::Named("nominal-flat".to_owned()),
        quantifiers: QuantifierPrefix(vec![QuantifierBinder::for_all("w")]),
        horizon_steps: Some(500),
        validity_region: ScopeDomain::Named("dry-nominal".to_owned()),
    };
    let claim = ClaimId::compute(ClaimKind::KnownAnswer, [&d], "recovers KA-266", scope).unwrap();
    let claim_text = claim.to_string();
    assert!(claim_text.starts_with("clm:"));
    assert_eq!(claim_text.len(), 4 + 64);
    assert_eq!(ClaimId::from_str(&claim_text).unwrap(), claim);

    for &kind in EvidenceKind::ALL {
        let ev = EvidenceId::compute(kind, hash_blob(b"payload-bytes"));
        let ev_text = ev.to_string();
        assert!(ev_text.starts_with("ev:"));
        assert_eq!(ev_text.len(), 3 + 64);
        assert_eq!(EvidenceId::from_str(&ev_text).unwrap(), ev);
    }

    // All-zero and all-ones boundary digests for ClaimId and EvidenceId.
    let zero_clm = format!("clm:{}", "0".repeat(64));
    let ones_clm = format!("clm:{}", "f".repeat(64));
    assert_eq!(ClaimId::from_str(&zero_clm).unwrap().to_string(), zero_clm);
    assert_eq!(ClaimId::from_str(&ones_clm).unwrap().to_string(), ones_clm);

    let zero_ev = format!("ev:{}", "0".repeat(64));
    let ones_ev = format!("ev:{}", "f".repeat(64));
    assert_eq!(EvidenceId::from_str(&zero_ev).unwrap().to_string(), zero_ev);
    assert_eq!(EvidenceId::from_str(&ones_ev).unwrap().to_string(), ones_ev);
}

#[test]
fn claim_rejects_evidence_prefix() {
    let ev = EvidenceId::compute(EvidenceKind::Receipt, hash_blob(b"r1"));
    let clm = ClaimId::from_digest(hash_blob(b"c1"));

    assert!(ClaimId::from_str(&ev.to_string()).is_err());
    assert!(EvidenceId::from_str(&clm.to_string()).is_err());

    // Changed-prefix negative control across all kinds.
    let wrong_clm = clm.to_string().replacen("clm:", "claim:", 1);
    let wrong_ev = ev.to_string().replacen("ev:", "evidence:", 1);
    assert!(ClaimId::from_str(&wrong_clm).is_err());
    assert!(EvidenceId::from_str(&wrong_ev).is_err());
}

#[test]
fn identifiers_printable() {
    let clm = ClaimId::from_digest(hash_blob(b"printable-claim")).to_string();
    let ev = EvidenceId::compute(EvidenceKind::Certificate, hash_blob(b"printable-ev")).to_string();
    let dpol = DecisionPolicyId::new("atelier.dc01.promote", 3)
        .unwrap()
        .to_string();
    let ltr = LocalTraceId::from_parts(1_700_000_000_000, 42).to_string();
    let ldec = LocalDecisionId::from_raw(0xDEAD_BEEF_CAFE_BABE_0123_4567_89AB_CDEF).to_string();
    let ktr = franken_kernel::TraceId::from_parts(1_700_000_000_000, 42).to_string();
    let kdec = franken_kernel::DecisionId::from_parts(1_700_000_000_000, 99).to_string();
    let kpol = franken_kernel::PolicyId::new("atelier.dc01.promote", 3).to_string();

    for (label, text) in [
        ("ClaimId", clm),
        ("EvidenceId", ev),
        ("DecisionPolicyId", dpol),
        ("local TraceId", ltr),
        ("local DecisionId", ldec),
        ("kernel TraceId", ktr),
        ("kernel DecisionId", kdec),
        ("kernel PolicyId", kpol),
    ] {
        assert_printable_shell_safe(label, &text);
    }
}

#[test]
fn evidence_id_ignores_trace_and_time() {
    // Structural proof over the real production `EvidencePreimage` canonical JSON (`frob.evidence/1`):
    // 1. Canonical bytes contain ONLY `{"kind": "<kind>", "payload": "<64-hex>"}` (zero trace or
    //    timestamp fields can enter the content-addressed preimage).
    // 2. Two independent invocations across distinct execution trace IDs and wall-clock timestamps
    //    yield bit-identical canonical bytes and identical `EvidenceId` for every `EvidenceKind`.
    let payload_digest = hash_blob(b"canonical-receipt-body-v1");
    let trace_a = LocalTraceId::from_parts(1_700_000_000_000, 1);
    let trace_b = LocalTraceId::from_parts(1_800_000_999_999, 0xFFFF_FFFF);
    assert_ne!(trace_a, trace_b);
    assert_ne!(trace_a.timestamp_ms(), trace_b.timestamp_ms());

    for &kind in EvidenceKind::ALL {
        let pre_a = EvidencePreimage::new(kind, payload_digest);
        let pre_b = EvidencePreimage::new(kind, payload_digest);
        let canon_a = pre_a.to_canonical_bytes().unwrap();
        let canon_b = pre_b.to_canonical_bytes().unwrap();
        assert_eq!(canon_a.as_bytes(), canon_b.as_bytes());

        let admitted = admit(canon_a.as_bytes(), &Limits::default()).unwrap();
        let members = admitted.value().as_object().unwrap();
        let keys: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(
            keys,
            vec!["kind", "payload"],
            "frob.evidence/1 preimage must carry ONLY kind and payload (never trace_id or timestamp)"
        );
        assert_eq!(
            pre_a.evidence_id(),
            EvidenceId::compute(kind, payload_digest)
        );
        assert_eq!(pre_a.evidence_id(), pre_b.evidence_id());
    }
}

#[test]
fn oracle_hygiene_rejects_candidate_regenerated_fixture() {
    // Negative control (N33c-27 AC8 / N38a-04 INV-GAUNT-01): a capture script attempting
    // to regenerate an oracle fixture from this workspace's own candidate crate MUST be rejected.
    let bad_script =
        "#!/usr/bin/env bash\n# inputs: crates/frob-core/src/graph_id.rs target/debug/frob\n";
    let err = check_capture_script_inputs(bad_script, "tools/oracle/capture_ids_planted.sh")
        .expect_err("candidate-regenerated oracle capture script must fail hygiene check");
    assert_eq!(err.kind, OracleErrorKind::WorkspaceInputForbidden);
}
