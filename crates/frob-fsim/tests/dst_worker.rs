#![forbid(unsafe_code)]

//! 1,000-schedule Deterministic Simulation Testing (DST) harness for `frob-fsim` worker IPC
//! (`RCB-11`, `RCB-T01`, Lever M13 §6.20).
//!
//! Explores seeded `SIGKILL`, truncated frames, `EAGAIN`, and virtual clock skew schedules
//! from `FROB_TEST_SEED` (default `0x5eed_0011`) with exact bit-identical replay.

use frob_fsim::worker_client::{
    FramedRefereeTransport, WorkerError, WorkerFault, referee_verlet_step,
    run_framed_worker_rollout,
};
use frob_fsim::worker_session::{
    SessionError, StepPayload, compute_step_digest, decode_step_frame, encode_step_frame,
};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn dst_1000_fault_schedules_preserve_exact_referee_parity_and_catch_tamper() {
    let base_seed: u64 = std::env::var("FROB_TEST_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0x5eed_0011);
    let steps = 32u64;
    let q0 = 1.0_f64;
    let p0 = -0.25_f64;
    let dt = 0.02_f64;

    // Ground-truth digest trajectory
    let mut ref_q = q0;
    let mut ref_p = p0;
    let mut expected_digests = Vec::with_capacity(steps as usize);
    for step in 1..=steps {
        let (qn, pn) = referee_verlet_step(ref_q, ref_p, dt);
        ref_q = qn;
        ref_p = pn;
        expected_digests.push(compute_step_digest(step, ref_q, ref_p));
    }

    let mut rng = base_seed;
    let mut total_respawns = 0usize;
    let mut total_eagain = 0usize;

    for sched in 0..1_000u64 {
        let kind = splitmix64(&mut rng) % 4;
        let target_step = 1 + (splitmix64(&mut rng) % steps);
        let faults = match kind {
            0 => vec![WorkerFault::SigKill { step: target_step }],
            1 => vec![WorkerFault::TruncatedFrame {
                step: target_step,
                cut_bytes: (splitmix64(&mut rng) % 48) as usize,
            }],
            2 => vec![WorkerFault::EAgain { step: target_step }],
            _ => vec![
                WorkerFault::ClockSkewMs {
                    delta_ms: ((splitmix64(&mut rng) % 200) as i64) - 100,
                },
                WorkerFault::EAgain { step: target_step },
            ],
        };
        let mut tx = FramedRefereeTransport::with_faults(faults);
        let res = run_framed_worker_rollout(
            &mut tx,
            &format!("dst-{sched}"),
            base_seed ^ sched,
            q0,
            p0,
            dt,
            steps,
            4,
        )
        .expect("DST fault schedule must recover cleanly");
        assert_eq!(res.step_digests, expected_digests);
        assert_eq!(res.final_q.to_bits(), ref_q.to_bits());
        assert_eq!(res.final_p.to_bits(), ref_p.to_bits());
        assert!(!tx.is_killed());
        total_respawns += res.respawns;
        total_eagain += res.eagain_retries;
    }

    assert!(total_respawns > 0);
    assert!(total_eagain > 0);

    // Negative control 1: tampered 1-bit state digest fails closed with DigestMismatch
    let good = StepPayload {
        step: 1,
        q: 1.0,
        p: 0.0,
        state_digest: compute_step_digest(1, 1.0, 0.0),
    };
    let mut raw = encode_step_frame(&good);
    raw[40] ^= 0x01;
    assert_eq!(
        decode_step_frame(&raw).expect_err("tampered frame must fail"),
        SessionError::DigestMismatch { step: 1 }
    );

    // Negative control 2: zero retry budget fails closed on SIGKILL
    let mut tx_fail = FramedRefereeTransport::with_faults(vec![WorkerFault::SigKill { step: 5 }]);
    let err = run_framed_worker_rollout(&mut tx_fail, "dst-exhaust", 9, q0, p0, dt, 10, 1)
        .expect_err("single-attempt budget must exhaust on SIGKILL");
    assert!(matches!(
        err,
        WorkerError::RetryBudgetExhausted { step: 5, .. }
    ));
}
