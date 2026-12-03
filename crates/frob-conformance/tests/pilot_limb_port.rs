#![deny(unsafe_code)]

//! Conformance self-check for the limb port interface paper pilot (`PILOT-SKEL-02`,
//! bead `N14a-23`, §14.15, §0.7, §38.5; `KA-264`, `CX-129`, `KILL-SKEL-PORT`).
//!
//! Shells out strictly to the standalone exact-rational oracle `tools/oracle/limb_port_exact.py`
//! (zero production code in this bead) and verifies:
//!   - `case_a_closed_form`: the five non-zero entries of Case A (`1/2, -1, -1, 2, 2`), rank 2, null screw;
//!   - `routes_agree_case_b`: zero entry-wise difference across all 36 entries of Case B;
//!   - `case_b_expected_values`: exact 7 distinct non-zero entries, rank 3, pivots `9/100` and `8/25`,
//!     and exact bias `(0, 0, 0; -10/3, -5/2, 0)` at `tau2 = 1 N*m`;
//!   - `pilot_skel_02_row_complete_and_planted_control_caught`: `pilots.toml` registration chronology,
//!     protocol BLAKE3, committed receipt hash, `N14a-22` fundability, and the planted `omit-reduction`
//!     negative control failing with exit code 2.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::e2e::json::{JsonValue, parse_strict};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::pilots::{PilotTier, WorkspacePackages, fundable_bead_in, load_register};
use frob_conformance::reasons::workspace_root;
use frob_core::id::hash_blob;

static RUN_SEQ: AtomicU64 = AtomicU64::new(0);

fn run_oracle(plant: &str) -> (i32, String, String, JsonValue) {
    let root = workspace_root();
    let oracle = root.join("tools/oracle/limb_port_exact.py");
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    let out_dir = base.join("frob-n14a-23-test");
    fs::create_dir_all(&out_dir).expect("create oracle scratch dir");
    let out_json = out_dir.join(format!("receipt-{plant}-{nanos}-{seq}.json"));

    let output = Command::new("python3")
        .arg(&oracle)
        .arg("--plant")
        .arg(plant)
        .arg("--out")
        .arg(&out_json)
        .output()
        .unwrap_or_else(|e| panic!("failed to run {}: {e}", oracle.display()));
    let exit_code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let raw = fs::read_to_string(&out_json)
        .unwrap_or_else(|e| panic!("read oracle receipt {}: {e}", out_json.display()));
    let parsed = parse_strict(&raw).expect("parse oracle JSON receipt");
    (exit_code, stdout, stderr, parsed)
}

fn mat_entry<'a>(root: &'a JsonValue, ptr: &str, r: usize, c: usize) -> &'a str {
    root.pointer(ptr)
        .and_then(JsonValue::as_array)
        .and_then(|rows| rows.get(r))
        .and_then(JsonValue::as_array)
        .and_then(|row| row.get(c))
        .and_then(JsonValue::as_str)
        .unwrap_or_else(|| panic!("missing matrix entry {ptr}[{r}][{c}]"))
}

// ---------------------------------------------------------------------------
// 1. case_a_closed_form (N14a-23 test plan)
// ---------------------------------------------------------------------------

#[test]
fn case_a_closed_form() {
    let (code, _, stderr, doc) = run_oracle("none");
    assert_eq!(code, 0, "oracle --plant none must exit 0, stderr={stderr}");
    assert_eq!(
        doc.pointer("/case_a/entry_diff_count")
            .and_then(JsonValue::as_u64),
        Some(0)
    );
    assert_eq!(
        doc.pointer("/case_a/route1_ldlt/rank")
            .and_then(JsonValue::as_u64),
        Some(2)
    );
    assert_eq!(
        doc.pointer("/case_a/route1_ldlt/psd")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        doc.pointer("/case_a/route1_null_vector_zero")
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    // Exactly five non-zero entries at m = 2 kg, L = 1/2 m:
    // (wy, wy)=1/2, (wy, vz)=-1, (vz, wy)=-1, (vx, vx)=2, (vz, vz)=2.
    let expected = [
        (1usize, 1usize, "1/2"),
        (1, 5, "-1"),
        (5, 1, "-1"),
        (3, 3, "2"),
        (5, 5, "2"),
    ];
    for ptr in ["/case_a/route1_matrix", "/case_a/route2_matrix"] {
        let mut nonzero = 0usize;
        for r in 0..6 {
            for c in 0..6 {
                let got = mat_entry(&doc, ptr, r, c);
                if let Some(&(_, _, exp)) = expected.iter().find(|&&(er, ec, _)| er == r && ec == c)
                {
                    assert_eq!(got, exp, "{ptr}[{r}][{c}] mismatch");
                    nonzero += 1;
                } else {
                    assert_eq!(got, "0", "{ptr}[{r}][{c}] expected 0, got {got}");
                }
            }
        }
        assert_eq!(nonzero, 5, "Case A must have exactly 5 non-zero entries");
    }

    // KA-264 identity warm-up diag(0, 1, 1, 1, 1, 1), rank 5.
    assert_eq!(
        doc.pointer("/ka_264/entry_diff_count")
            .and_then(JsonValue::as_u64),
        Some(0)
    );
    assert_eq!(
        doc.pointer("/ka_264/route1_ldlt/rank")
            .and_then(JsonValue::as_u64),
        Some(5)
    );
    for i in 0..6 {
        let exp = if i == 0 { "0" } else { "1" };
        assert_eq!(mat_entry(&doc, "/ka_264/route1_matrix", i, i), exp);
    }
}

// ---------------------------------------------------------------------------
// 2. routes_agree_case_b (N14a-23 test plan)
// ---------------------------------------------------------------------------

#[test]
fn routes_agree_case_b() {
    let (code, _, stderr, doc) = run_oracle("none");
    assert_eq!(code, 0, "oracle --plant none must exit 0, stderr={stderr}");
    assert_eq!(
        doc.pointer("/case_b/entry_diff_count")
            .and_then(JsonValue::as_u64),
        Some(0),
        "Case B Route 1 and Route 2 must agree entry-for-entry across all 36 rationals"
    );
    assert_eq!(
        doc.pointer("/case_b/route1_digest")
            .and_then(JsonValue::as_str),
        doc.pointer("/case_b/route2_digest")
            .and_then(JsonValue::as_str),
        "Case B Route 1 and Route 2 matrix digests must be identical"
    );
    assert_eq!(
        doc.pointer("/case_b/bias_diff_count")
            .and_then(JsonValue::as_u64),
        Some(0),
        "Case B Route 1 and Route 2 bias wrenches must agree entry-for-entry"
    );
    for r in 0..6 {
        for c in 0..6 {
            assert_eq!(
                mat_entry(&doc, "/case_b/route1_matrix", r, c),
                mat_entry(&doc, "/case_b/route2_matrix", r, c),
                "Case B mismatch at [{r}][{c}]"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 3. case_b_expected_values (N14a-23 test plan)
// ---------------------------------------------------------------------------

#[test]
fn case_b_expected_values() {
    let (code, _, stderr, doc) = run_oracle("none");
    assert_eq!(code, 0, "oracle --plant none must exit 0, stderr={stderr}");

    // Intermediate pivots D2 = 9/100, D1 = 8/25; rank 3 (singular, PSD, null screw s1).
    assert_eq!(
        doc.pointer("/case_b/pivot_d2").and_then(JsonValue::as_str),
        Some("9/100")
    );
    assert_eq!(
        doc.pointer("/case_b/pivot_d1").and_then(JsonValue::as_str),
        Some("8/25")
    );
    assert_eq!(
        doc.pointer("/case_b/route1_ldlt/rank")
            .and_then(JsonValue::as_u64),
        Some(3)
    );
    assert_eq!(
        doc.pointer("/case_b/route1_ldlt/psd")
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        doc.pointer("/case_b/route1_ldlt/smallest_pivot")
            .and_then(JsonValue::as_str),
        Some("0")
    );
    assert_eq!(
        doc.pointer("/case_b/route1_null_vector_zero")
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    // Exact 7 distinct upper-triangle non-zero entries (10 symmetric matrix non-zeros total).
    let expected = [
        (0usize, 0usize, "9/100"),
        (0, 1, "-3/25"),
        (1, 0, "-3/25"),
        (0, 5, "3/10"),
        (5, 0, "3/10"),
        (1, 1, "8/25"),
        (1, 5, "-4/5"),
        (5, 1, "-4/5"),
        (3, 3, "1"),
        (5, 5, "2"),
    ];
    for r in 0..6 {
        for c in 0..6 {
            let got = mat_entry(&doc, "/case_b/route1_matrix", r, c);
            if let Some(&(_, _, exp)) = expected.iter().find(|&&(er, ec, _)| er == r && ec == c) {
                assert_eq!(got, exp, "Case B [{r}][{c}] mismatch");
            } else {
                assert_eq!(got, "0", "Case B [{r}][{c}] expected 0, got {got}");
            }
        }
    }

    // Bias at tau2 = 1 N*m, a = 0: (0, 0, 0; -10/3, -5/2, 0).
    let exp_bias = ["0", "0", "0", "-10/3", "-5/2", "0"];
    for ptr in ["/case_b/bias_route1", "/case_b/bias_route2"] {
        let arr = doc
            .pointer(ptr)
            .and_then(JsonValue::as_array)
            .unwrap_or_else(|| panic!("missing {ptr}"));
        assert_eq!(arr.len(), 6);
        for (i, &exp) in exp_bias.iter().enumerate() {
            assert_eq!(arr[i].as_str(), Some(exp), "{ptr}[{i}] mismatch");
        }
    }
}

// ---------------------------------------------------------------------------
// 4. pilot_skel_02_row_complete_and_planted_control_caught
// ---------------------------------------------------------------------------

#[test]
fn pilot_skel_02_row_complete_and_planted_control_caught() {
    let root = workspace_root();
    let reg = load_register(&root).expect("load live pilots.toml");
    let gates = GateRegistry::load(&root).expect("load live registries/gates.toml");
    let ws = WorkspacePackages::load(&root);

    let rec = reg
        .pilots
        .iter()
        .find(|p| p.id == "PILOT-SKEL-02")
        .expect("PILOT-SKEL-02 must exist in pilots.toml");
    assert_eq!(rec.bead, "N14a-23");
    assert_eq!(rec.tier, PilotTier::F);
    assert_eq!(rec.fallback.kill_gate, "KILL-SKEL-PORT");
    assert_eq!(rec.ceiling.value, "none on speed");
    assert_eq!(rec.gated_beads, vec!["N14a-22".to_owned()]);
    assert!(gates.is_kill_gate("KILL-SKEL-PORT"));

    let proto_bytes = fs::read(root.join(&rec.protocol.path)).expect("read limb-port protocol");
    let expected_hex = rec
        .protocol
        .blake3
        .strip_prefix("blake3:")
        .unwrap_or(&rec.protocol.blake3);
    assert_eq!(hash_blob(&proto_bytes).to_hex(), expected_hex);

    assert_eq!(rec.results.len(), 1);
    let res = &rec.results[0];
    assert_eq!(res.protocol_blake3, rec.protocol.blake3);
    assert!(res.date >= rec.protocol.frozen);
    let reg_seq: u64 = rec.protocol.ledger_seq.trim().parse().expect("reg seq");
    let res_seq: u64 = res
        .ledger_seq
        .as_deref()
        .expect("res seq")
        .trim()
        .parse()
        .expect("res seq int");
    assert!(res_seq > reg_seq);

    let rcpt_hex = res.receipt.strip_prefix("blake3:").unwrap_or(&res.receipt);
    let rcpt_bytes = fs::read(root.join(format!("receipts/pilots/{rcpt_hex}.json")))
        .expect("read committed limb-port receipt");
    assert_eq!(hash_blob(&rcpt_bytes).to_hex(), rcpt_hex);

    // With PILOT-SKEL-02 falsifier-rejected + KILL-SKEL-PORT registered, N14a-22 is Fundable.
    let funding = fundable_bead_in(&reg, "N14a-22", None, Some(&gates), Some(&root), None, &ws);
    assert!(
        funding.fundable,
        "PILOT-SKEL-02 passing must make N14a-22 Fundable, got {funding:?}"
    );

    // Planted negative control: Case A omitting joint reduction fails with exit 2 and 4 diffs.
    let (code, _, stderr, doc) = run_oracle("omit-reduction");
    assert_eq!(
        code, 2,
        "planted omit-reduction control must fail with exit 2"
    );
    assert_eq!(
        doc.pointer("/falsifier_holds").and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        doc.pointer("/case_a/entry_diff_count")
            .and_then(JsonValue::as_u64),
        Some(4)
    );
    assert_eq!(
        doc.pointer("/case_a/route1_ldlt/rank")
            .and_then(JsonValue::as_u64),
        Some(3)
    );
    assert_eq!(
        doc.pointer("/case_a/route2_ldlt/rank")
            .and_then(JsonValue::as_u64),
        Some(2)
    );
    assert!(
        stderr.contains("route-entry-mismatch") && stderr.contains("skel-limb-port.md"),
        "stderr must name route-entry-mismatch and sheet path, got {stderr}"
    );
}
