#![deny(unsafe_code)]

//! Pinned RCH-friendly integration wrapper for `scripts/pilots/foundry_packet.sh`
//! (`PILOT-FOUNDRY-02`, `N31b-09`, `KILL-PACKET`).
//!
//! Marked `#[ignore]` so plain `cargo test` stays fast and runs the self-check
//! unit suite only; invoke with `-- --ignored --nocapture --test-threads=1` to
//! execute the full end-to-end pilot script (Steps 1–7, determinism, independent
//! Python verifier, and all 5 controls).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("tools/pilots/foundry_packet sits 3 levels below repo root")
        .to_path_buf()
}

#[test]
#[ignore = "full end-to-end pilot runner (build release + export + independent Python verifier + all 5 controls)"]
fn pilot_foundry_packet_measure_only() {
    let root = repo_root();
    let scratch = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join(format!("frob-n31b-09-e2e-{}", std::process::id()));
    fs::create_dir_all(&scratch).expect("create e2e scratch dir");

    let receipt_path = scratch.join("pilot_foundry_packet_receipt.json");
    // Reuse the already-warmed target directory holding the compiled binary and
    // sibling crates (cargo releases its build lock before executing tests).
    let bin_path = PathBuf::from(env!("CARGO_BIN_EXE_foundry_packet_pilot"));
    let pilot_target = bin_path
        .parent()
        .and_then(|p| p.parent())
        .expect("binary lives under <target>/<profile>/")
        .to_path_buf();

    let mut cmd = Command::new("bash");
    cmd.current_dir(&root)
        .arg("scripts/pilots/foundry_packet.sh")
        .arg("--measure-only")
        .arg("--out-receipt")
        .arg(&receipt_path)
        .env("FROB_E2E_CARGO_TARGET_DIR", &pilot_target)
        .env("FROB_FOUNDRY_PACKET_BIN", &bin_path)
        .env("CARGO_NET_OFFLINE", "true")
        .env("FROB_CARGO_OFFLINE", "1");

    let output = cmd
        .output()
        .expect("spawn scripts/pilots/foundry_packet.sh");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    println!("=== foundry_packet.sh stdout ===\n{stdout}");
    if !stderr.is_empty() {
        eprintln!("=== foundry_packet.sh stderr ===\n{stderr}");
    }
    assert!(
        output.status.success(),
        "scripts/pilots/foundry_packet.sh failed with status {:?}",
        output.status
    );

    let receipt = fs::read_to_string(&receipt_path).expect("read combined receipt JSON");
    println!("=== PILOT_RECEIPT_BEGIN ===\n{receipt}=== PILOT_RECEIPT_END ===");
    assert!(
        receipt.contains("\"pilot_id\": \"PILOT-FOUNDRY-02\""),
        "receipt must name PILOT-FOUNDRY-02"
    );
    assert!(
        receipt.contains("\"step_instances\": 7170"),
        "receipt must record 7170 STEP instances"
    );
    assert!(
        receipt.contains("\"replay_bit_exact\": true"),
        "receipt must confirm bit-exact STEP replay"
    );
    assert!(
        receipt.contains("\"fabrication_released_true_rejected\": true"),
        "receipt must confirm Control 4 rejection"
    );
    assert!(
        receipt.contains("\"mm_stl_rejected\": true"),
        "receipt must confirm Control 5 rejection"
    );
}
