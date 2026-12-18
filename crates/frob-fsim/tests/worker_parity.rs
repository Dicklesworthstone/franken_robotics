#![forbid(unsafe_code)]

//! 2,000-step BLAKE3 bit-exact worker parity & mid-job SIGKILL recovery tests (`RCB-11`, `RCB-T01`, `BD-038`).

use frob_fsim::worker_client::{
    FramedRefereeTransport, WorkerError, WorkerFault, referee_verlet_step,
    run_framed_worker_rollout,
};
use frob_fsim::worker_session::{
    SessionError, StepPayload, compute_step_digest, decode_step_frame, encode_step_frame,
};

#[test]
fn worker_2000_step_blake3_bit_exact_parity_and_sigkill_step_750_recovery() {
    let steps = 2_000u64;
    let q0 = 1.0_f64;
    let p0 = 0.0_f64;
    let dt = 0.01_f64;

    // 1. Direct in-process referee baseline across 2,000 steps
    let mut ref_q = q0;
    let mut ref_p = p0;
    let mut ref_digests = Vec::with_capacity(steps as usize);
    for step in 1..=steps {
        let (qn, pn) = referee_verlet_step(ref_q, ref_p, dt);
        ref_q = qn;
        ref_p = pn;
        ref_digests.push(compute_step_digest(step, ref_q, ref_p));
    }

    // 2. Clean framed worker rollout must match bit-for-bit on all 2,000 BLAKE3 digests
    let mut clean_tx = FramedRefereeTransport::clean();
    let clean = run_framed_worker_rollout(&mut clean_tx, "parity-clean", 1, q0, p0, dt, steps, 4)
        .expect("clean framed rollout");
    assert_eq!(clean.closed_session.steps_completed(), steps);
    assert_eq!(clean.step_digests, ref_digests);
    assert_eq!(clean.final_q.to_bits(), ref_q.to_bits());
    assert_eq!(clean.final_p.to_bits(), ref_p.to_bits());
    assert_eq!(clean.respawns, 0);

    // 3. Mid-job SIGKILL at step 750 recovers cleanly with zero corrupted digests or zombie state
    let mut kill_tx = FramedRefereeTransport::with_faults(vec![WorkerFault::SigKill { step: 750 }]);
    let recovered =
        run_framed_worker_rollout(&mut kill_tx, "parity-sigkill-750", 1, q0, p0, dt, steps, 4)
            .expect("sigkill recovery rollout");
    assert!(!kill_tx.is_killed());
    assert_eq!(recovered.respawns, 1);
    assert_eq!(recovered.closed_session.steps_completed(), steps);
    assert_eq!(recovered.step_digests, ref_digests);
    assert_eq!(recovered.final_q.to_bits(), ref_q.to_bits());
    assert_eq!(recovered.final_p.to_bits(), ref_p.to_bits());
}

#[test]
fn decode_rejects_trailing_garbage_and_rollout_rejects_non_finite_initial_state() {
    let payload = StepPayload {
        step: 1,
        q: 1.0,
        p: 0.0,
        state_digest: compute_step_digest(1, 1.0, 0.0),
    };
    let mut frame_with_trailing = encode_step_frame(&payload);
    frame_with_trailing.push(0xAA);
    assert_eq!(
        decode_step_frame(&frame_with_trailing).expect_err("trailing garbage must fail"),
        SessionError::TruncatedFrame {
            expected_len: 64,
            observed_len: 65,
        }
    );

    let mut tx = FramedRefereeTransport::clean();
    assert_eq!(
        run_framed_worker_rollout(&mut tx, "bad-init", 1, f64::NAN, 0.0, 0.01, 0, 2)
            .expect_err("NaN initial_q must fail"),
        WorkerError::Session(SessionError::NonFiniteState { step: 0 })
    );
    assert_eq!(
        run_framed_worker_rollout(&mut tx, "bad-dt", 1, 1.0, 0.0, 0.0, 1, 2)
            .expect_err("non-positive dt must fail"),
        WorkerError::Session(SessionError::NonFiniteState { step: 0 })
    );
}
