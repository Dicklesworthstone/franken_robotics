//! The worker binary as its client sees it (`N33c-12`): every test starts the real process and speaks to
//! it in frames.

#![forbid(unsafe_code)]
#![allow(clippy::print_stdout)] // the end-to-end script reads the `measured` and `hello` lines

use std::io::{Read, Write};
use std::num::NonZeroU64;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use frob_core::id::{Blake3, BlobHasher, hash_blob};
use frob_core::stack::BUILT_UNDER;
use frob_fsim::job::content::{Ground, RobotFile, Setup, numbers, states};
use frob_fsim::job::wire::{Frame, decode, encode};
use frob_fsim::job::{
    Block, Cadence, Cancel, Chunk, Control, Hello, Job, Output, PROTOCOL, ProtocolError,
    ReceiptClass, Refuse, Resume,
};
use frob_fsim::referee::{CatalogRobot, RefereeState};
use frob_fsim::rollout;

/// Longer than any frame takes on a busy machine. Reaching it means that the worker hangs.
const PATIENCE: Duration = Duration::from_secs(120);

/// A ball that starts 5 mm above the floor.
const BALL: &str = r#"<mujoco model="ball">
  <option timestep="0.001"/>
  <worldbody>
    <body name="ball" pos="0 0 0.105">
      <freejoint/>
      <geom name="ball" type="sphere" size="0.1" mass="2" friction="0.5 0.005 0.0001"/>
    </body>
  </worldbody>
</mujoco>"#;

struct Worker {
    child: Child,
    input: Option<ChildStdin>,
    frames: Receiver<Result<Frame, ProtocolError>>,
}

impl Worker {
    fn start() -> (Self, Hello) {
        Self::start_at(env!("CARGO_BIN_EXE_frob-fsim-worker").into())
    }

    fn start_at(path: PathBuf) -> (Self, Hello) {
        let mut child = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the worker starts");
        let input = child.stdin.take();
        let frames = read_frames(child.stdout.take().unwrap());
        let mut worker = Self {
            child,
            input,
            frames,
        };
        let Frame::Hello(hello) = worker.next() else {
            panic!("the first frame is not `hello`")
        };
        (worker, hello)
    }

    fn send(&mut self, frame: Frame) {
        let input = self.input.as_mut().expect("the input is open");
        encode(&frame, input).expect("the worker reads its input");
        input.flush().unwrap();
    }

    fn next(&mut self) -> Frame {
        self.end_or_next().expect("a frame")
    }

    fn end_or_next(&mut self) -> Result<Frame, ProtocolError> {
        self.frames
            .recv_timeout(PATIENCE)
            .expect("the worker answers")
    }

    /// Chunks up to the final one.
    fn chunks(&mut self) -> Vec<Chunk> {
        let mut chunks = Vec::new();
        loop {
            match self.next() {
                Frame::Chunk(chunk) => chunks.push(chunk),
                other => panic!("{other:?} instead of a chunk"),
            }
            if chunks.last().unwrap().extent().is_final {
                return chunks;
            }
        }
    }

    fn close(&mut self) -> (ExitStatus, Duration) {
        let closed = Instant::now();
        drop(self.input.take());
        (self.wait(), closed.elapsed())
    }

    fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "the worker does not exit");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn complaint(&mut self) -> String {
        let mut text = String::new();
        let mut stderr = self.child.stderr.take().unwrap();
        stderr.read_to_string(&mut text).unwrap();
        text
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Only of interest when a test has failed, and then both may fail as well.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_frames(mut from: impl Read + Send + 'static) -> Receiver<Result<Frame, ProtocolError>> {
    // A test that takes no frames leaves the pipe unread.
    let (to, frames) = mpsc::sync_channel(1);
    thread::spawn(move || {
        loop {
            let frame = decode(&mut from);
            let is_last = frame.is_err();
            if to.send(frame).is_err() || is_last {
                return;
            }
        }
    });
    frames
}

fn cadence(chunk_steps: u64) -> Cadence {
    let [one, thousand, chunk_steps] = [1, 1000, chunk_steps].map(|n| NonZeroU64::new(n).unwrap());
    Cadence::new([one, thousand], chunk_steps, one).unwrap()
}

/// The controls agreed for `BD-038` (comments 3528 and 3656 on it): SplitMix64 from seed 38, one word
/// per joint and step.
fn g1_controls(steps: usize) -> Vec<f64> {
    let mut state = 38_u64;
    let mut torque = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        ((z >> 48) as f64 - 32768.0) * 2.0_f64.powi(-28)
    };
    (0..steps * 29).map(|_| torque()).collect()
}

/// The G1 in free fall from its reference state, 1 ms steps.
fn g1(steps: usize, chunk_steps: u64) -> Job {
    let [model, scene] = Setup::Catalog(CatalogRobot::G1).blocks().unwrap();
    let mut q = vec![0.0; 36];
    q[3] = 1.0;
    Job {
        stack_receipt: BUILT_UNDER.receipt.digest(),
        model,
        scene,
        initial_states: states(&[RefereeState {
            q,
            v: vec![0.0; 35],
        }]),
        control: Control::Schedule(numbers(&g1_controls(steps))),
        horizon: steps as u64,
        cadence: cadence(chunk_steps),
        seeds: vec![38],
        outputs: vec![
            Output::State("q".into()),
            Output::State("v".into()),
            Output::Events,
            Output::Digests,
            Output::EnergyLedger,
        ],
    }
}

fn ball(steps: u64, chunk_steps: u64) -> Job {
    let setup = Setup::Scene {
        robot: RobotFile::Mjcf(BALL.into()),
        ground: Some(Ground {
            z_m: 0.0,
            friction: 0.5,
        }),
        profile: "round-pgs-noslip-stiff".into(),
        effort_servos: false,
    };
    let [model, scene] = setup.blocks().unwrap();
    Job {
        model,
        scene,
        initial_states: states(&[RefereeState {
            q: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            v: vec![0.0; 6],
        }]),
        control: Control::Schedule(numbers(&[])),
        horizon: steps,
        cadence: cadence(chunk_steps),
        ..g1(1, 1)
    }
}

/// The digest rule of the protocol, written out here so that a worker cannot share a mistake with it.
fn digest(chunk: &Chunk) -> Blake3 {
    let mut hasher = BlobHasher::new();
    hasher.update(chunk.job_hash().as_bytes());
    let extent = chunk.extent();
    for n in [extent.index, extent.first_step, extent.steps] {
        hasher.update(&n.to_le_bytes());
    }
    hasher.update(chunk.columns());
    hasher.update(chunk.events());
    hasher.finalize()
}

fn indices(chunks: &[Chunk]) -> Vec<u64> {
    chunks.iter().map(|c| c.extent().index).collect()
}

#[test]
fn hello_first() {
    let (mut worker, hello) = Worker::start();
    println!(
        "hello protocol={} receipt={} class={:?} groups={:?} capacities={:?}",
        hello.protocol, hello.stack_receipt, hello.receipt_class, hello.groups, hello.capacities
    );
    assert_eq!(hello.protocol, PROTOCOL);
    assert_eq!(hello.stack_receipt, BUILT_UNDER.receipt.digest());
    // Nobody verified a receipt for a build of the core workspace.
    assert_eq!(hello.receipt_class, ReceiptClass::Development);
    assert!(hello.groups.contains("referee"));
    assert_eq!(
        hello.capacities["sustained_contact_capacity"],
        fs_contact::sustained::solve::MAX_CONTACTS as u64
    );
    assert_eq!(hello.pid, worker.child.id());
    assert!(worker.close().0.success());
}

#[test]
fn chunks_follow_partition() {
    let job = g1(2000, 250);
    let (mut worker, _) = Worker::start();
    worker.send(Frame::Job(job.clone()));
    let chunks = worker.chunks();
    let extents: Vec<_> = chunks
        .iter()
        .map(|c| (c.extent().index, c.extent().first_step, c.extent().steps))
        .collect();
    let expected: Vec<_> = (0..8).map(|k| (k, k * 250, 250)).collect();
    assert_eq!(extents, expected);
    let job_hash = job.hash().unwrap();
    for chunk in &chunks {
        chunk.check_place(&job_hash, &job.partition()).unwrap();
        assert_eq!(*chunk.digest(), digest(chunk));
        println!("chunk {} {}", chunk.extent().index, chunk.digest());
    }
    assert_eq!(chunks, rollout::run(&job).unwrap());
}

/// A ball lands on the floor in chunk 3. Its chunks carry events, and the digests cover them.
#[test]
fn events_are_part_of_the_digest() {
    let job = ball(100, 10);
    let (mut worker, _) = Worker::start();
    worker.send(Frame::Job(job.clone()));
    let chunks = worker.chunks();
    let landing = chunks
        .iter()
        .find(|c| String::from_utf8_lossy(c.events()).contains("contact-begin"));
    let landing = landing.expect("the ball lands");
    assert_eq!(*landing.digest(), digest(landing));
    assert_eq!(chunks, rollout::run(&job).unwrap());
}

#[test]
fn resume_suppresses_earlier_chunks() {
    let job = g1(80, 10);
    let whole = rollout::run(&job).unwrap();
    let job_hash = job.hash().unwrap();
    let (mut worker, _) = Worker::start();
    worker.send(Frame::Resume(Resume {
        job_hash,
        next_index: 5,
    }));
    worker.send(Frame::Job(job.clone()));
    let rest = worker.chunks();
    assert_eq!(indices(&rest), [5, 6, 7]);
    assert_eq!(rest, whole[5..]);
    // It applies to one submission only.
    worker.send(Frame::Job(job));
    assert_eq!(worker.chunks(), whole);
}

#[test]
fn a_resume_for_another_job_ends_the_connection() {
    let (mut worker, _) = Worker::start();
    worker.send(Frame::Resume(Resume {
        job_hash: hash_blob(b"another job"),
        next_index: 1,
    }));
    worker.send(Frame::Job(ball(10, 10)));
    assert_eq!(worker.end_or_next(), Err(ProtocolError::Closed));
    assert_eq!(worker.wait().code(), Some(1));
}

#[test]
fn a_killed_worker_is_replaced_without_a_trace() {
    let job = g1(160, 20);
    let whole = rollout::run(&job).unwrap();
    for held in [1, 4, 7] {
        let (mut worker, _) = Worker::start();
        worker.send(Frame::Job(job.clone()));
        let mut chunks: Vec<_> = (0..held)
            .map(|_| match worker.next() {
                Frame::Chunk(chunk) => chunk,
                other => panic!("{other:?} instead of a chunk"),
            })
            .collect();
        worker.child.kill().unwrap();
        assert_eq!(worker.wait().code(), None, "SIGKILL leaves no exit code");

        let (mut worker, _) = Worker::start();
        worker.send(Frame::Resume(Resume {
            job_hash: job.hash().unwrap(),
            next_index: held,
        }));
        worker.send(Frame::Job(job.clone()));
        chunks.extend(worker.chunks());
        assert_eq!(chunks, whole, "killed after {held} chunks");
    }
}

/// The model of this job cannot even be read. A worker that looked at it before the receipt would
/// give another code.
#[test]
fn receipt_mismatch_refuses_791() {
    let mut job = ball(10, 10);
    job.model = Block(b"not a model".to_vec());
    let job_hash = job.hash().unwrap();
    let (mut worker, _) = Worker::start();
    worker.send(Frame::Job(job.clone()));
    let Frame::Refuse(unreadable) = worker.next() else {
        panic!("the model was read")
    };
    assert_eq!(unreadable.job_hash, job_hash);
    assert_eq!(unreadable.code.as_str(), "FROB-REF-802");

    job.stack_receipt = hash_blob(b"another stack");
    let job_hash = job.hash().unwrap();
    worker.send(Frame::Job(job));
    let Frame::Refuse(refuse) = worker.next() else {
        panic!("the job was run")
    };
    assert_eq!(refuse.job_hash, job_hash);
    assert_eq!(refuse.code.as_str(), "FROB-REF-791");
    println!(
        "refusal {} {}",
        refuse.code.as_str(),
        refuse.upstream_reason
    );
    // The worker is still of use to a client that asks for its own stack.
    worker.send(Frame::Job(ball(10, 10)));
    assert_eq!(worker.chunks().len(), 1);
}

/// The control of KA-780: a worker built under another receipt.
#[test]
#[ignore = "needs a second build of the worker; scripts/e2e/fsim_worker.sh makes it"]
fn a_worker_of_another_stack_refuses() {
    let path = std::env::var_os("FROB_FSIM_OTHER_WORKER").expect("FROB_FSIM_OTHER_WORKER");
    let (mut worker, hello) = Worker::start_at(path.into());
    let job = g1(2000, 250);
    assert_ne!(hello.stack_receipt, job.stack_receipt);
    assert_eq!(hello.receipt_class, ReceiptClass::Development);
    assert!(hello.check(&job.stack_receipt).is_err());
    let job_hash = job.hash().unwrap();
    worker.send(Frame::Job(job));
    let Frame::Refuse(refuse) = worker.next() else {
        panic!("a worker of another stack ran the job")
    };
    assert_eq!(
        (refuse.job_hash, refuse.code.as_str()),
        (job_hash, "FROB-REF-791")
    );
    println!(
        "refusal {} {}",
        refuse.code.as_str(),
        refuse.upstream_reason
    );
    assert!(
        refuse
            .upstream_reason
            .contains(&hello.stack_receipt.to_hex())
    );
}

/// The worker that `scripts/build/worker.sh` builds runs the job of the core's own stack.
#[test]
#[ignore = "needs the build of scripts/build/worker.sh; scripts/e2e/fsim_worker.sh makes it"]
fn the_worker_of_this_stack_agrees_with_this_process() {
    let path = std::env::var_os("FROB_FSIM_WORKER").expect("FROB_FSIM_WORKER");
    let (mut worker, hello) = Worker::start_at(path.into());
    hello.check(&BUILT_UNDER.receipt.digest()).unwrap();
    println!("hello class={:?}", hello.receipt_class);
    for job in [g1(500, 250), ball(100, 10)] {
        worker.send(Frame::Job(job.clone()));
        let chunks = worker.chunks();
        let here = rollout::run(&job).unwrap();
        let digests = |chunks: &[Chunk]| chunks.iter().map(|c| *c.digest()).collect::<Vec<_>>();
        assert_eq!(digests(&chunks), digests(&here));
    }
}

#[test]
fn job_hash_mismatch_refused() {
    let mut bytes = Vec::new();
    encode(&Frame::Job(ball(10, 10)), &mut bytes).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    let (mut worker, _) = Worker::start();
    worker.input.as_mut().unwrap().write_all(&bytes).unwrap();
    assert_eq!(worker.end_or_next(), Err(ProtocolError::Closed));
    assert_eq!(worker.wait().code(), Some(1));
    let complaint = worker.complaint();
    assert!(
        complaint.contains("does not belong to the frame's content"),
        "{complaint}"
    );
}

#[test]
fn a_frame_only_workers_send_ends_the_connection() {
    let (mut worker, hello) = Worker::start();
    worker.send(Frame::Hello(hello));
    assert_eq!(worker.end_or_next(), Err(ProtocolError::Closed));
    assert_eq!(worker.wait().code(), Some(1));
    assert!(worker.complaint().contains("kind 1 does not belong here"));
}

#[test]
fn cancel_stops_at_step_boundary() {
    // Hours of work.
    let long = ball(1_000_000_000, 10);
    let long_hash = long.hash().unwrap();
    let short = ball(20, 10);
    let short_hash = short.hash().unwrap();
    let (mut worker, _) = Worker::start();
    worker.send(Frame::Job(long));
    assert!(matches!(worker.next(), Frame::Chunk(c) if *c.job_hash() == long_hash));
    worker.send(Frame::Cancel(Cancel {
        job_hash: long_hash,
    }));
    worker.send(Frame::Job(short.clone()));
    let mut seen = Vec::new();
    while seen.len() < 2 {
        match worker.next() {
            Frame::Chunk(c) if *c.job_hash() == short_hash => seen.push(c),
            Frame::Chunk(_) => assert!(seen.is_empty(), "the cancelled job goes on"),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(seen, rollout::run(&short).unwrap());

    // A job can be withdrawn before its turn, and a cancel that comes too late does no harm.
    let other = ball(30, 10);
    let other_hash = other.hash().unwrap();
    worker.send(Frame::Cancel(Cancel {
        job_hash: short_hash,
    }));
    worker.send(Frame::Job(ball(5000, 5000)));
    worker.send(Frame::Job(other));
    worker.send(Frame::Cancel(Cancel {
        job_hash: other_hash,
    }));
    worker.send(Frame::Job(short.clone()));
    assert_eq!(worker.chunks().len(), 1);
    let after = worker.chunks();
    assert_eq!(after, rollout::run(&short).unwrap());
}

#[test]
fn exits_on_stdin_close() {
    let idle = || Worker::start().0;
    let busy = || {
        let mut worker = Worker::start().0;
        let begun = Instant::now();
        worker.send(Frame::Job(ball(1, 1)));
        worker.chunks();
        worker.send(Frame::Job(ball(1_000_000_000, 1_000_000)));
        thread::sleep(begun.elapsed().max(Duration::from_millis(100)));
        worker
    };
    // One frame of this job is larger than a pipe, so the worker blocks once no one takes frames.
    let unread = || {
        let mut worker = Worker::start().0;
        let begun = Instant::now();
        worker.send(Frame::Job(ball(1_000_000_000, 1000)));
        worker.next();
        thread::sleep(8 * begun.elapsed().max(Duration::from_millis(100)));
        worker
    };
    let states: [(&str, &dyn Fn() -> Worker); 3] =
        [("idle", &idle), ("busy", &busy), ("unread", &unread)];
    for (name, start) in states {
        let close = || {
            let mut worker = start();
            assert!(
                worker.child.try_wait().unwrap().is_none(),
                "{name} has ended"
            );
            let (status, after) = worker.close();
            assert!(status.success(), "{name}: {status}");
            if name == "unread" {
                let end = loop {
                    if let Err(end) = worker.end_or_next() {
                        break end;
                    }
                };
                assert_eq!(end, ProtocolError::Truncated, "it was not blocked");
            }
            after
        };
        // The shortest of three: the limit is for the worker, and a busy machine only adds to it.
        let after = close().min(close()).min(close());
        println!("measured exit_after_close_ms {name} {}", after.as_millis());
    }
}

#[test]
fn upstream_refusal_mapped() {
    let mut job = g1(10, 10);
    let mut q = vec![0.0; 36];
    q[3] = 1.0;
    q[12] = 40.0;
    job.initial_states = states(&[RefereeState {
        q,
        v: vec![0.0; 35],
    }]);
    let reason = rollout::run(&job).unwrap_err().reason;
    let (mut worker, _) = Worker::start();
    worker.send(Frame::Job(job.clone()));
    let Frame::Refuse(Refuse {
        code,
        upstream_reason,
        ..
    }) = worker.next()
    else {
        panic!("the joint is far outside its range")
    };
    println!("refusal {} {upstream_reason}", code.as_str());
    assert_eq!(code.as_str(), "FROB-REF-792");
    assert_eq!(upstream_reason, reason);
}

/// A socket path holds about 100 bytes, and the temporary folder of a build worker can be longer than that.
fn socket_path() -> PathBuf {
    let name = format!("fw-{}.sock", std::process::id());
    let path = std::env::temp_dir().join(&name);
    if path.as_os_str().len() < 100 {
        path
    } else {
        PathBuf::from("/tmp").join(name)
    }
}

#[test]
fn a_socket_carries_the_same_frames() {
    let path = socket_path();
    let mut child = Command::new(env!("CARGO_BIN_EXE_frob-fsim-worker"))
        .arg("--socket")
        .arg(&path)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(9);
    let mut socket = loop {
        match UnixStream::connect(&path) {
            Ok(socket) => break socket,
            Err(e) => assert!(Instant::now() < deadline, "{}: {e}", path.display()),
        }
        thread::sleep(Duration::from_millis(5));
    };
    let frames = read_frames(socket.try_clone().unwrap());
    let next = || frames.recv_timeout(PATIENCE).unwrap().unwrap();
    assert!(matches!(next(), Frame::Hello(_)));
    assert!(!path.exists(), "the socket file is still there");
    let job = ball(10, 10);
    encode(&Frame::Job(job.clone()), &mut socket).unwrap();
    let Frame::Chunk(chunk) = next() else {
        panic!("no chunk")
    };
    assert_eq!(chunk, rollout::run(&job).unwrap()[0]);
    socket.shutdown(std::net::Shutdown::Write).unwrap();
    assert!(child.wait().unwrap().success());
}
