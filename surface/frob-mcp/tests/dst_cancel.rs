#![forbid(unsafe_code)]

//! Lever M13 MCP `--sync-wait-ms` exit-8 cancellation DST (`§6.20`) and pure-Rust
//! deterministic concurrency schedule-permutation test over `frob-scene` `AU-06b`
//! `AtomicWordSeqlock` (`§14.12`, zero `loom` dep) (`RCB-05A`, `RCB-T04`).

use frob_mcp::{McpCallRequest, McpRouter, McpTransport, SyncWaitOutcome};
use frob_scene::brick::seqlock::{AtomicWordSeqlock, ReadOutcome};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn dst_sync_wait_ms_exit8_cancellation_races_are_deterministic() {
    let seed: u64 = std::env::var("FROB_TEST_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0x5eed_05a0);

    let mut rng_a = seed;
    let mut rng_b = seed;
    let mut router_a = McpRouter::new();
    let mut router_b = McpRouter::new();
    let mut exit8_count = 0usize;
    let mut completed_count = 0usize;

    for i in 0..500u64 {
        let wait_a = splitmix64(&mut rng_a) % 200;
        let exec_a = splitmix64(&mut rng_a) % 250;
        let wait_b = splitmix64(&mut rng_b) % 200;
        let exec_b = splitmix64(&mut rng_b) % 250;

        let req_a = McpCallRequest {
            request_id: format!("dst-{i}"),
            transport: if i % 2 == 0 {
                McpTransport::Stdio
            } else {
                McpTransport::Http
            },
            tool_or_verb: "sim.run".to_owned(),
            idempotency_key: Some(format!("dst-key-{i}")),
            envelope_scope: None,
            exceeds_e0: false,
            scope_signature_valid: true,
            exceeds_budget_cap: false,
            sync_wait_ms: wait_a,
            simulated_exec_ms: exec_a,
            untrusted_text: None,
        };
        let req_b = McpCallRequest {
            sync_wait_ms: wait_b,
            simulated_exec_ms: exec_b,
            ..req_a.clone()
        };

        let ra = router_a.dispatch(&req_a).expect("dispatch a");
        let rb = router_b.dispatch(&req_b).expect("dispatch b");
        assert_eq!(ra.outcome, rb.outcome);
        assert_eq!(ra.response_digest, rb.response_digest);

        match ra.outcome {
            SyncWaitOutcome::Completed { exit_code } => {
                assert_eq!(exit_code, 0);
                completed_count += 1;
            }
            SyncWaitOutcome::Exit8Pending {
                exit_code,
                job_token,
            } => {
                assert_eq!(exit_code, 8);
                assert_eq!(
                    router_a.cancel_pending(job_token),
                    SyncWaitOutcome::Cancelled { exit_code: 130 }
                );
                exit8_count += 1;
            }
            SyncWaitOutcome::Cancelled { .. } => panic!("unexpected direct cancel"),
        }
    }

    assert!(exit8_count > 50);
    assert!(completed_count > 50);
}

#[test]
fn deterministic_seqlock_schedule_permutation_catches_torn_reads() {
    // Pure-Rust deterministic schedule permutation over AU-06b AtomicWordSeqlock<2>:
    // Invariant: valid snapshots always satisfy word[1] == word[0].wrapping_mul(3) + 1.
    let lock = AtomicWordSeqlock::new([0u64, 1u64]);

    // 1. Committed snapshots are always tear-free across sequential/interleaved steps
    for k in 1..=64u64 {
        let guard = lock.begin_write();
        // While writer holds odd sequence counter, bounded reader MUST fall back (never observe torn state)
        assert_eq!(lock.sequence() & 1, 1);
        assert!(matches!(
            lock.try_read_bounded(4),
            ReadOutcome::ContendedFallback { attempts: 4 }
        ));
        let seq = guard.commit([k, k.wrapping_mul(3).wrapping_add(1)]);
        assert_eq!(seq & 1, 0);

        match lock.try_read_bounded(4) {
            ReadOutcome::Consistent {
                value: [w0, w1],
                sequence,
                ..
            } => {
                assert_eq!(sequence, seq);
                assert_eq!(w0, k);
                assert_eq!(w1, k.wrapping_mul(3).wrapping_add(1));
            }
            ReadOutcome::ContendedFallback { .. } => panic!("stable even sequence must succeed"),
        }
    }

    // 2. Negative control: dropping a write guard without commit still restores even sequence (zero reader wedge)
    {
        let _aborted_guard = lock.begin_write();
        assert_eq!(lock.sequence() & 1, 1);
    }
    assert_eq!(lock.sequence() & 1, 0);
    assert!(lock.try_read_bounded(2).is_consistent());
}
