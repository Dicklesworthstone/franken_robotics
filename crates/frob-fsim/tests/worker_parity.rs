#![forbid(unsafe_code)]

//! 2,000-step BLAKE3 bit-exact worker parity & mid-job SIGKILL recovery tests (`RCB-11`, `RCB-T01`, `BD-038`).
//!
//! Includes both the framed in-process transport and a real OS-subprocess pipe transport
//! (`Stdio::piped()` + real `SIGKILL` via `Child::kill` + zombie-free `Child::wait`).

use std::io::{BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use frob_fsim::FRANKENSIM_PIN_REV;
use frob_fsim::worker_client::{
    FramedRefereeTransport, WorkerError, WorkerFault, WorkerTransport, referee_verlet_step,
    run_framed_worker_rollout,
};
use frob_fsim::worker_session::{
    SessionError, StepPayload, compute_step_digest, decode_step_frame, encode_step_frame,
};

const SUBPROCESS_ROLE_ENV: &str = "FROB_WORKER_SUBPROCESS_ROLE";
const SUBPROCESS_ROLE_VAL: &str = "frob-fsim-referee-worker";
const READY_PREFIX: &str = "FROB_WORKER_READY ";
const STEP_REQ_BYTES: usize = 32;
const STEP_RESP_BYTES: usize = 64;

/// Real separate OS-process worker entrypoint invoked by `SubprocessPipeTransport`.
#[test]
#[ignore = "internal child worker spawned by worker_2000_step_real_os_subprocess_pipe_and_sigkill_step_750_recovery"]
fn worker_subprocess_child() {
    if std::env::var(SUBPROCESS_ROLE_ENV).as_deref() != Ok(SUBPROCESS_ROLE_VAL) {
        return;
    }
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();

    // Synchronize past libtest startup lines before switching to binary FIPC framing. The ready
    // line starts on a fresh line: with one test thread libtest has already written
    // `test worker_subprocess_child ... ` without a newline.
    if writeln!(writer, "\n{READY_PREFIX}{FRANKENSIM_PIN_REV}").is_err() || writer.flush().is_err()
    {
        std::process::exit(2);
    }

    let mut req = [0u8; STEP_REQ_BYTES];
    loop {
        match reader.read_exact(&mut req) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                // Clean shutdown before libtest can print any footer onto stdout.
                std::process::exit(0);
            }
            Err(_) => std::process::exit(3),
        }
        let step = u64::from_le_bytes(req[0..8].try_into().expect("8-byte step"));
        if step == 0 {
            std::process::exit(0);
        }
        let q = f64::from_le_bytes(req[8..16].try_into().expect("8-byte q"));
        let p = f64::from_le_bytes(req[16..24].try_into().expect("8-byte p"));
        let dt = f64::from_le_bytes(req[24..32].try_into().expect("8-byte dt"));

        let (q_next, p_next) = referee_verlet_step(q, p, dt);
        let payload = StepPayload {
            step,
            q: q_next,
            p: p_next,
            state_digest: compute_step_digest(step, q_next, p_next),
        };
        let frame = encode_step_frame(&payload);
        if writer.write_all(&frame).is_err() || writer.flush().is_err() {
            std::process::exit(4);
        }
    }
}

struct LiveChild {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    pin_rev: String,
}

impl LiveChild {
    fn spawn() -> Result<Self, WorkerError> {
        let exe = std::env::current_exe().map_err(|_| WorkerError::WorkerKilled { step: 0 })?;
        let mut cmd = Command::new(exe); // ubs:ignore — re-execs own compiled test binary from std::env::current_exe()
        cmd.args([
            "--exact",
            "worker_subprocess_child",
            "--ignored",
            "--nocapture",
        ])
        .env(SUBPROCESS_ROLE_ENV, SUBPROCESS_ROLE_VAL)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

        let mut child = cmd
            .spawn()
            .map_err(|_| WorkerError::WorkerKilled { step: 0 })?;
        let stdin = child
            .stdin
            .take()
            .ok_or(WorkerError::WorkerKilled { step: 0 })?;
        let raw_stdout = child
            .stdout
            .take()
            .ok_or(WorkerError::WorkerKilled { step: 0 })?;
        let mut stdout = BufReader::new(raw_stdout);

        let mut line = String::new();
        let pin_rev = loop {
            line.clear();
            let n = stdout
                .read_line(&mut line)
                .map_err(|_| WorkerError::WorkerKilled { step: 0 })?;
            if n == 0 {
                let _ = child.kill();
                let _ = child.wait();
                return Err(WorkerError::WorkerKilled { step: 0 });
            }
            if let Some(rest) = line.strip_prefix(READY_PREFIX) {
                break rest.trim().to_owned();
            }
        };

        Ok(Self {
            child,
            stdin,
            stdout,
            pin_rev,
        })
    }

    fn sigkill_and_reap(mut self) -> Result<(), String> {
        self.child
            .kill()
            .map_err(|e| format!("SIGKILL worker child: {e}"))?;
        let status = self
            .child
            .wait()
            .map_err(|e| format!("reap killed worker child: {e}"))?;
        #[cfg(unix)]
        if status.signal() != Some(9) {
            return Err(format!("expected SIGKILL (signal 9), got {status}"));
        }
        #[cfg(not(unix))]
        if status.success() {
            return Err(format!("expected killed exit status, got {status}"));
        }
        Ok(())
    }

    fn shutdown_cleanly(mut self) -> Result<(), String> {
        let stop_req = [0u8; STEP_REQ_BYTES];
        let _ = self.stdin.write_all(&stop_req);
        let _ = self.stdin.flush();
        drop(self.stdin);
        let status = self
            .child
            .wait()
            .map_err(|e| format!("wait worker child exit: {e}"))?;
        if !status.success() {
            return Err(format!("worker child exited non-zero: {status}"));
        }
        Ok(())
    }
}

struct SubprocessPipeTransport {
    live: Option<LiveChild>,
    kill_at_step: Option<u64>,
    killed_once: bool,
    verified_sigkill_signal: bool,
    respawns: usize,
}

impl SubprocessPipeTransport {
    fn new(kill_at_step: Option<u64>) -> Result<Self, WorkerError> {
        Ok(Self {
            live: Some(LiveChild::spawn()?),
            kill_at_step,
            killed_once: false,
            verified_sigkill_signal: false,
            respawns: 0,
        })
    }

    fn finish_cleanly(&mut self) -> Result<(), String> {
        if let Some(child) = self.live.take() {
            child.shutdown_cleanly()?;
        }
        Ok(())
    }
}

impl Drop for SubprocessPipeTransport {
    fn drop(&mut self) {
        if let Some(mut live) = self.live.take() {
            let _ = live.child.kill();
            let _ = live.child.wait();
        }
    }
}

impl WorkerTransport for SubprocessPipeTransport {
    fn handshake(&mut self) -> Result<String, WorkerError> {
        let live = self
            .live
            .as_ref()
            .ok_or(WorkerError::WorkerKilled { step: 0 })?;
        Ok(live.pin_rev.clone())
    }

    fn send_step_frame(
        &mut self,
        step: u64,
        q: f64,
        p: f64,
        dt: f64,
    ) -> Result<Vec<u8>, WorkerError> {
        if !self.killed_once && self.kill_at_step == Some(step) {
            self.killed_once = true;
            let live = self.live.take().ok_or(WorkerError::WorkerKilled { step })?;
            live.sigkill_and_reap()
                .expect("real OS SIGKILL must reap worker child cleanly");
            self.verified_sigkill_signal = true;
            return Err(WorkerError::WorkerKilled { step });
        }

        let live = self
            .live
            .as_mut()
            .ok_or(WorkerError::WorkerKilled { step })?;
        let mut req = [0u8; STEP_REQ_BYTES];
        req[0..8].copy_from_slice(&step.to_le_bytes());
        req[8..16].copy_from_slice(&q.to_le_bytes());
        req[16..24].copy_from_slice(&p.to_le_bytes());
        req[24..32].copy_from_slice(&dt.to_le_bytes());

        live.stdin
            .write_all(&req)
            .map_err(|_| WorkerError::WorkerKilled { step })?;
        live.stdin
            .flush()
            .map_err(|_| WorkerError::WorkerKilled { step })?;

        let mut frame = vec![0u8; STEP_RESP_BYTES];
        live.stdout
            .read_exact(&mut frame)
            .map_err(|_| WorkerError::WorkerKilled { step })?;
        Ok(frame)
    }

    fn respawn_from_checkpoint(&mut self, _step: u64, _q: f64, _p: f64) -> Result<(), WorkerError> {
        if let Some(old) = self.live.take() {
            let _ = old.sigkill_and_reap();
        }
        self.live = Some(LiveChild::spawn()?);
        self.respawns += 1;
        Ok(())
    }

    fn respawn_count(&self) -> usize {
        self.respawns
    }
}

#[test]
fn worker_2000_step_real_os_subprocess_pipe_and_sigkill_step_750_recovery() {
    let steps = 2_000u64;
    let q0 = 1.0_f64;
    let p0 = 0.0_f64;
    let dt = 0.01_f64;

    let mut ref_q = q0;
    let mut ref_p = p0;
    let mut ref_digests = Vec::with_capacity(steps as usize);
    for step in 1..=steps {
        let (qn, pn) = referee_verlet_step(ref_q, ref_p, dt);
        ref_q = qn;
        ref_p = pn;
        ref_digests.push(compute_step_digest(step, ref_q, ref_p));
    }

    let mut tx =
        SubprocessPipeTransport::new(Some(750)).expect("spawn real OS subprocess referee worker");
    let res = run_framed_worker_rollout(&mut tx, "os-pipe-sigkill-750", 1, q0, p0, dt, steps, 4)
        .expect("real OS subprocess rollout with mid-job SIGKILL must recover bit-exact");

    assert!(
        tx.verified_sigkill_signal,
        "must have executed and reaped real OS SIGKILL at step 750"
    );
    assert_eq!(res.respawns, 1);
    assert_eq!(res.closed_session.steps_completed(), steps);
    assert_eq!(res.step_digests, ref_digests);
    assert_eq!(res.final_q.to_bits(), ref_q.to_bits());
    assert_eq!(res.final_p.to_bits(), ref_p.to_bits());
    tx.finish_cleanly()
        .expect("second OS worker subprocess must shut down cleanly with exit 0");
}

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
