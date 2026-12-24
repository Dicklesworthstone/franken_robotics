//! Every test starts real processes. A test that needs only a program that says `hello`, or says nothing,
//! uses a shell script. The ignored tests run the real worker, which `FROB_FSIM_WORKER` names, or one of
//! another stack in `FROB_FSIM_OTHER_WORKER`. `scripts/e2e/fsim_worker_supervision.sh` builds both.

#![allow(clippy::print_stdout)] // the end-to-end script reads the `refusal`, `event` and `pid` lines

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex, PoisonError};

use frob_core::stack::BUILT_UNDER;

use super::*;
use crate::job::content::{Ground, RobotFile, Setup, numbers, states};
use crate::job::{Cadence, Cancel, Control, Job, Output, Resume};
use crate::referee::RefereeState;

const BALL: &str = r#"<mujoco model="ball">
  <option timestep="0.001"/>
  <worldbody>
    <body name="ball" pos="0 0 0.105">
      <freejoint/>
      <geom name="ball" type="sphere" size="0.1" mass="2" friction="0.5 0.005 0.0001"/>
    </body>
  </worldbody>
</mujoco>"#;

/// One chunk of this job is larger than a pipe, so a worker cannot finish it before the client has read.
fn job(chunks: u64) -> Job {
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
    let [one, thousand] = [1, 1000].map(|n| NonZeroU64::new(n).unwrap());
    Job {
        stack_receipt: own_receipt(),
        model,
        scene,
        initial_states: states(&[RefereeState {
            q: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            v: vec![0.0; 6],
        }]),
        control: Control::Schedule(numbers(&[])),
        horizon: chunks * 1000,
        cadence: Cadence::new([one, thousand], thousand, one).unwrap(),
        seeds: vec![13],
        outputs: vec![
            Output::State("q".into()),
            Output::State("v".into()),
            Output::Events,
        ],
    }
}

fn own_receipt() -> Blake3 {
    BUILT_UNDER.receipt.digest()
}

fn other_receipt() -> Blake3 {
    frob_core::id::hash_blob(b"another stack")
}

type Events = Arc<Mutex<Vec<WorkerEvent>>>;

fn start(config: Config) -> (Result<Supervisor, NoWorker>, Events) {
    let events = Events::default();
    let sink = events.clone();
    let supervisor = Supervisor::start(config, move |e| {
        println!("event {e:?}");
        sink.lock().unwrap_or_else(PoisonError::into_inner).push(e);
    });
    (supervisor, events)
}

fn seen(events: &Events) -> Vec<WorkerEvent> {
    events
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn refused(config: Config, case: Case) -> (NoWorker, Events) {
    let (supervisor, events) = start(config);
    let Err(no) = supervisor else {
        panic!("a worker was accepted that has to be refused: {case:?}")
    };
    println!("refusal {no}");
    assert_eq!(no.case, case);
    let last = seen(&events).pop().unwrap();
    assert_eq!(last.kind, WorkerEventKind::Refused(no.clone()));
    if let Some(pid) = last.pid {
        assert_gone(pid);
    }
    (no, events)
}

fn kinds(events: &Events) -> Vec<&'static str> {
    let name = |e: &WorkerEvent| match e.kind {
        WorkerEventKind::Started { .. } => "started",
        WorkerEventKind::Accepted => "accepted",
        WorkerEventKind::Refused(_) => "refused",
        WorkerEventKind::Died { .. } => "died",
        WorkerEventKind::Stopped { .. } => "stopped",
    };
    seen(events).iter().map(name).collect()
}

fn succeeds(program: &str, args: &[&str]) -> bool {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.status().unwrap().success()
}

fn signal(name: &str, pid: u32) {
    assert!(succeeds("/bin/kill", &[name, &pid.to_string()]));
}

/// Stop a process and see that it is stopped. A signal that meets it in the middle of an `exec` can be lost.
fn stop(pid: u32) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        signal("-STOP", pid);
        let state = Command::new("/bin/ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        if state.stdout.trim_ascii().starts_with(b"T") {
            return;
        }
        assert!(Instant::now() < deadline, "process {pid} goes on");
        thread::sleep(POLL);
    }
}

fn assert_gone(pid: u32) {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        // `ps` can be slow, so what counts is when it was started.
        let late = Instant::now() >= deadline;
        if !succeeds("/bin/ps", &["-p", &pid.to_string()]) {
            return;
        }
        assert!(!late, "process {pid} is still there after 3 s");
        thread::sleep(POLL);
    }
}

/// A directory of its own for each test, removed at its end.
struct Dir(PathBuf);

impl Dir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fsup-{}-{test}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn script(&self, body: &str) -> PathBuf {
        let [text, program] = ["text", "worker"].map(|n| self.0.join(n));
        std::fs::write(
            &text,
            format!("#!/bin/sh\ncd '{}'\n{body}\n", self.0.display()),
        )
        .unwrap();
        // Another process makes the program. While this one had it open for writing, a test that forks at
        // that moment would keep it from being executed.
        let [from, to] = [&text, &program].map(|p| p.to_str().unwrap());
        assert!(succeeds("/usr/bin/install", &["-m", "755", from, to]));
        program
    }

    /// A program that begins with this frame, then does `rest`.
    fn speaker(&self, frame: &Frame, rest: &str) -> PathBuf {
        let mut bytes = Vec::new();
        encode(frame, &mut bytes).unwrap();
        std::fs::write(self.0.join("frame"), bytes).unwrap();
        self.script(&format!("cat frame\n{rest}"))
    }

    fn received(&self) -> usize {
        std::fs::read(self.0.join("received")).map_or(0, |bytes| bytes.len())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Record the input and end with it. This closes the output, so the supervisor may count it as a death.
const RECORD: &str = "exec cat > received";

fn hello() -> Hello {
    Hello {
        protocol: PROTOCOL.into(),
        stack_receipt: own_receipt(),
        receipt_class: ReceiptClass::Gate,
        groups: ["referee".to_string()].into(),
        capacities: BTreeMap::new(),
        pid: 1,
    }
}

/// On a busy machine a program can take seconds to start, and most tests are not about that.
const PATIENCE: Duration = Duration::from_secs(60);

fn config(worker: PathBuf) -> Config {
    Config {
        start_timeout: PATIENCE,
        stop_grace: PATIENCE,
        ..Config::new(worker, own_receipt())
    }
}

fn real_worker() -> Config {
    let worker = std::env::var_os("FROB_FSIM_WORKER").expect("FROB_FSIM_WORKER");
    Config {
        start_timeout: PATIENCE,
        ..Config::new(worker.into(), own_receipt())
    }
}

#[test]
fn the_option_goes_before_the_variable_before_the_neighbour() {
    let program = Some(Path::new("/opt/frob/bin/frob"));
    let [a, b] = ["/a", "/b"];
    let choose = |option: Option<&str>, variable: Option<&str>| {
        choose_path(option.map(Into::into), variable.map(Into::into), program)
    };
    assert_eq!(choose(Some(a), Some(b)), Path::new(a));
    assert_eq!(choose(None, Some(b)), Path::new(b));
    assert_eq!(
        choose(None, None),
        Path::new("/opt/frob/bin/frob-fsim-worker")
    );
}

#[test]
fn absent_worker_refuses_791() {
    let (no, events) = refused(config("/nonexistent/worker".into()), Case::Absent);
    assert!(no.observed.starts_with("/nonexistent/worker: "), "{no}");
    let events = seen(&events);
    assert_eq!((events.len(), events[0].pid), (1, None));

    let row = frob_core::registry::refusals::RefusalRegistry::from_bytes(include_bytes!(
        "../../../../../registries/refusals.toml"
    ))
    .unwrap();
    let row = row.row(RefusalCode::FrobRef791).unwrap();
    assert_eq!((row.exit, row.repairs.len()), (5, 4));

    let refusal = Refusal::from(no.clone());
    assert_eq!(refusal.code, RefusalCode::FrobRef791);
    assert_eq!(refusal.pointer, "referee/worker/absent");
    assert_eq!(
        (refusal.observed, refusal.required),
        (no.observed, no.required)
    );
    assert_eq!(refusal.retry, RetryPolicy::AfterChange);
    assert_eq!(refusal.affected_claims, ["Fidelity", "Parity"]);
}

#[test]
fn silent_worker_refuses_791() {
    // It waits for input and says nothing.
    let mut silent = config("/bin/cat".into());
    silent.start_timeout = Duration::from_millis(300);
    let begun = Instant::now();
    let (no, events) = refused(silent, Case::NoHandshake);
    assert!(begun.elapsed() >= Duration::from_millis(300));
    assert_eq!(no.observed, "no frame within 0.3 s");
    assert_eq!(kinds(&events), ["started", "refused"]);

    // It ends at once, because it was given no time to sleep.
    let (no, _) = refused(config("/bin/sleep".into()), Case::NoHandshake);
    assert_eq!(no.observed, "the stream ended");

    let dir = Dir::new("kind");
    let refuse = Frame::Refuse(Refuse {
        job_hash: own_receipt(),
        code: RefusalCode::FrobRef792,
        upstream_reason: String::new(),
    });
    let (no, _) = refused(config(dir.speaker(&refuse, RECORD)), Case::NoHandshake);
    assert_eq!(no.observed, "a frame of kind 4");
}

/// A path too long for a socket has this effect, for example. The start limit here is a minute.
#[test]
fn a_worker_that_ends_before_it_opens_its_socket_is_refused_at_once() {
    let dir = Dir::new("closed");
    let mut config = config(dir.script("exit 3"));
    config.transport = Transport::Socket(dir.0.join("none.sock"));
    let begun = Instant::now();
    let (no, events) = refused(config, Case::NoHandshake);
    assert!(begun.elapsed() < PATIENCE / 2, "{:?}", begun.elapsed());
    assert_eq!(
        no.observed,
        "no connection, and the worker ended with exit status: 3"
    );
    assert_eq!(kinds(&events), ["started", "refused"]);
}

#[test]
fn receipt_mismatch_refuses_791() {
    let dir = Dir::new("receipt");
    let other = Hello {
        stack_receipt: other_receipt(),
        ..hello()
    };
    let (no, events) = refused(
        config(dir.speaker(&Frame::Hello(other), RECORD)),
        Case::Receipt,
    );
    assert_eq!(no.observed, other_receipt().to_hex());
    assert_eq!(no.required, own_receipt().to_hex());
    assert_eq!(dir.received(), 0);
    let events = seen(&events);
    assert_eq!(events[1].receipt, other_receipt());
}

#[test]
fn protocol_mismatch_refuses_791() {
    let dir = Dir::new("protocol");
    let newer = Hello {
        protocol: "frob.fsim-job/2".into(),
        ..hello()
    };
    let (no, _) = refused(
        config(dir.speaker(&Frame::Hello(newer), RECORD)),
        Case::Protocol,
    );
    assert_eq!(
        (&*no.observed, &*no.required),
        ("frob.fsim-job/2", PROTOCOL)
    );
    assert_eq!(dir.received(), 0);
}

#[test]
fn development_build_refused_for_gate_grade() {
    let dir = Dir::new("class");
    let development = Hello {
        receipt_class: ReceiptClass::Development,
        ..hello()
    };
    let worker = dir.speaker(&Frame::Hello(development.clone()), RECORD);
    let mut gate_grade = config(worker.clone());
    gate_grade.gate_grade = true;
    let (no, _) = refused(gate_grade, Case::DevelopmentBuild);
    assert_eq!((&*no.observed, &*no.required), ("development", "gate"));

    let (supervisor, events) = start(config(worker));
    assert_eq!(supervisor.unwrap().hello(), Some(&development));
    assert_eq!(kinds(&events), ["started", "accepted", "stopped"]);
}

#[test]
fn no_orphan_after_drop() {
    let dir = Dir::new("drop");
    let (supervisor, events) = start(config(dir.speaker(&Frame::Hello(hello()), RECORD)));
    let mut supervisor = supervisor.unwrap();
    let mut sent = Vec::new();
    encode(&Frame::Job(job(1)), &mut sent).unwrap();
    supervisor.send(&Frame::Job(job(1))).unwrap();
    drop(supervisor);
    let events = seen(&events);
    let stopped = events.last().unwrap();
    assert_gone(stopped.pid.unwrap());
    let WorkerEventKind::Stopped { status, killed } = &stopped.kind else {
        panic!("{stopped:?}")
    };
    assert!(status.unwrap().success() && !killed);
    // What was handed over before the drop still arrived.
    assert_eq!(dir.received(), sent.len());
}

#[test]
fn a_worker_that_ignores_the_end_of_its_input_is_killed() {
    let dir = Dir::new("deaf");
    let mut deaf = config(dir.speaker(&Frame::Hello(hello()), "exec sleep 60"));
    deaf.stop_grace = Duration::from_millis(200);
    let (supervisor, events) = start(deaf);
    drop(supervisor.unwrap());
    let events = seen(&events);
    let stopped = events.last().unwrap();
    assert!(matches!(
        stopped.kind,
        WorkerEventKind::Stopped { killed: true, .. }
    ));
    assert_gone(stopped.pid.unwrap());
}

#[test]
fn gives_up_after_three_deaths() {
    let dir = Dir::new("deaths");
    // It takes the first byte of a job and dies.
    let worker = dir.speaker(&Frame::Hello(hello()), "head -c 1 > first\nexit 7");
    let (supervisor, events) = start(config(worker));
    let mut supervisor = supervisor.unwrap();
    for _ in 0..2 {
        supervisor.send(&Frame::Job(job(1))).unwrap();
        assert_eq!(supervisor.receive(), Ok(Received::NewWorker));
    }
    supervisor.send(&Frame::Job(job(1))).unwrap();
    let no = supervisor.receive().expect_err("three workers have died");
    println!("refusal {no}");
    assert_eq!(no.case, Case::Lost);
    assert!(
        no.observed
            .starts_with("3 deaths, the last one: the stream ended")
    );
    assert!(no.observed.ends_with("last chunk received: none"));
    assert_eq!(supervisor.receive(), Err(no));
    assert!(supervisor.hello().is_none());
    drop(supervisor);
    let life = ["started", "accepted", "died"];
    let mut expected = life.repeat(3);
    expected.push("refused");
    assert_eq!(kinds(&events), expected);
    for event in seen(&events) {
        if let WorkerEventKind::Died { status, .. } = &event.kind {
            assert_eq!(status.unwrap().code(), Some(7));
        }
    }
}

#[test]
fn deaths_are_counted_for_each_job() {
    let dir = Dir::new("count");
    let worker = dir.speaker(&Frame::Hello(hello()), "head -c 1 > first\nexit 7");
    let mut supervisor = start(config(worker)).0.unwrap();
    for chunks in 1..=5 {
        supervisor.send(&Frame::Job(job(chunks))).unwrap();
        assert_eq!(supervisor.receive(), Ok(Received::NewWorker));
    }
}

#[test]
fn a_worker_that_sends_the_wrong_kind_of_frame_is_replaced() {
    let dir = Dir::new("again");
    let worker = dir.speaker(&Frame::Hello(hello()), "cat frame\nexec cat > received");
    let (supervisor, events) = start(config(worker));
    let mut supervisor = supervisor.unwrap();
    supervisor.send(&Frame::Job(job(1))).unwrap();
    assert_eq!(supervisor.receive(), Ok(Received::NewWorker));
    let events = seen(&events);
    let died = events.iter().find_map(|e| match &e.kind {
        WorkerEventKind::Died { cause, .. } => Some(cause),
        _ => None,
    });
    assert_eq!(died, Some(&Death::Output(ProtocolError::Unexpected(1))));
}

/// A stopped worker neither reads nor writes, so neither `send` nor `receive` may wait for it.
#[test]
fn watchdog_fires_on_stall() {
    let dir = Dir::new("stall");
    let mut config = config(dir.speaker(&Frame::Hello(hello()), "exec sleep 60"));
    config.watchdog = Duration::from_secs(2);
    config.stop_grace = Duration::ZERO;
    let (supervisor, events) = start(config);
    let mut supervisor = supervisor.unwrap();
    let pid = seen(&events)[0].pid.unwrap();
    stop(pid);
    let mut large = job(1);
    large.control = Control::Schedule(numbers(&vec![0.0; 1 << 17]));
    let begun = Instant::now();
    supervisor.send(&Frame::Job(large)).unwrap();
    assert!(begun.elapsed() < Duration::from_secs(1), "`send` waited");
    assert_eq!(supervisor.receive(), Ok(Received::NewWorker));
    assert!(begun.elapsed() >= Duration::from_secs(2));
    assert_gone(pid);
    let events = seen(&events);
    assert!(events.iter().any(|e| matches!(
        e.kind,
        WorkerEventKind::Died {
            cause: Death::Silent(_),
            ..
        }
    )));
}

/// The process that `no_orphan_after_parent_kill` kills. It holds a worker and does nothing.
#[test]
#[ignore = "started by no_orphan_after_parent_kill"]
fn parent() {
    let Some(worker) = std::env::var_os("FROB_TEST_WORKER") else {
        return;
    };
    let (supervisor, events) = start(config(worker.into()));
    let mut supervisor = supervisor.unwrap();
    supervisor.send(&Frame::Job(job(1_000_000))).unwrap();
    println!("pid {}", seen(&events)[0].pid.unwrap());
    thread::sleep(Duration::from_secs(60));
}

fn kill_the_parent_of(worker: &Path) {
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "remote::supervisor::tests::parent"])
        .args(["--ignored", "--nocapture"])
        .env("FROB_TEST_WORKER", worker)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(parent.stdout.take().unwrap()).lines();
    let pid = lines.find_map(|line| line.unwrap().strip_prefix("pid ")?.parse().ok());
    let pid = pid.expect("the parent started a worker");
    assert!(succeeds("/bin/ps", &["-p", &format!("{pid}")]));
    parent.kill().unwrap();
    parent.wait().unwrap();
    assert_gone(pid);
}

#[test]
fn no_orphan_after_parent_kill() {
    let dir = Dir::new("parent");
    kill_the_parent_of(&dir.speaker(&Frame::Hello(hello()), RECORD));
}

#[test]
#[ignore = "needs the real worker"]
fn no_orphan_of_the_real_worker() {
    let config = real_worker();
    kill_the_parent_of(&config.worker_path);

    let (supervisor, events) = start(config);
    let mut supervisor = supervisor.unwrap();
    supervisor.send(&Frame::Job(job(1_000_000))).unwrap();
    assert!(matches!(supervisor.receive(), Ok(Received::Chunk(_))));
    drop(supervisor);
    let events = seen(&events);
    let stopped = events.last().unwrap();
    assert!(matches!(
        stopped.kind,
        WorkerEventKind::Stopped { killed: false, .. }
    ));
    assert_gone(stopped.pid.unwrap());
}

/// Run the job and kill the worker after each chunk whose index is in `kills`.
fn run(supervisor: &mut Supervisor, job: &Job, kills: &[u64]) -> Result<Vec<Chunk>, NoWorker> {
    let job_hash = job.hash().unwrap();
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut kills = kills.iter();
    let mut next_kill = kills.next();
    supervisor.send(&Frame::Job(job.clone())).unwrap();
    loop {
        match supervisor.receive()? {
            Received::Chunk(chunk) => {
                let extent = chunk.extent();
                assert_eq!(extent.index, chunks.len() as u64);
                chunks.push(*chunk);
                if extent.is_final {
                    return Ok(chunks);
                }
                if next_kill == Some(&extent.index) {
                    next_kill = kills.next();
                    let pid = supervisor.hello().unwrap().pid;
                    signal("-KILL", pid);
                    // Chunks that were on their way still arrive, but none after them.
                }
            }
            Received::NewWorker => {
                let next_index = chunks.len() as u64;
                let resume = Resume {
                    job_hash,
                    next_index,
                };
                supervisor.send(&Frame::Resume(resume)).unwrap();
                supervisor.send(&Frame::Job(job.clone())).unwrap();
            }
            other @ Received::Refuse(_) => panic!("{other:?}"),
        }
    }
}

fn restart_then_complete(config: Config) {
    let job = job(12);
    let (supervisor, _) = start(config.clone());
    let whole = run(&mut supervisor.unwrap(), &job, &[]).unwrap();
    assert_eq!(whole.len(), 12);

    let (supervisor, events) = start(config);
    let mut supervisor = supervisor.unwrap();
    let pieces = run(&mut supervisor, &job, &[1]).unwrap();
    assert_eq!(pieces, whole);
    drop(supervisor);
    // `events_reach_sink`: in order, each with a process and a receipt.
    let life = ["started", "accepted"];
    let expected = [&life[..], &["died"], &life[..], &["stopped"]].concat();
    assert_eq!(kinds(&events), expected);
    let events = seen(&events);
    assert_eq!(events[0].kind, WorkerEventKind::Started { restarts: 0 });
    assert_eq!(events[3].kind, WorkerEventKind::Started { restarts: 1 });
    assert!(events.iter().all(|e| e.receipt == own_receipt()));
    let pids: Vec<_> = events.iter().map(|e| e.pid.unwrap()).collect();
    assert_eq!(pids[..3], [pids[0]; 3]);
    assert_eq!(pids[3..], [pids[3]; 3]);
    assert_ne!(pids[0], pids[3]);
    pids.into_iter().for_each(assert_gone);
}

#[test]
#[ignore = "needs the real worker"]
fn a_killed_real_worker_is_replaced() {
    restart_then_complete(real_worker());
}

#[test]
#[ignore = "needs the real worker"]
fn a_killed_real_worker_on_a_socket_is_replaced() {
    let dir = Dir::new("socket");
    let mut config = real_worker();
    // A socket path holds about 100 bytes, and the temporary folder of a build worker can be longer than that.
    let mut path = dir.0.join("worker.sock");
    if path.as_os_str().len() >= 100 {
        path = PathBuf::from(format!("/tmp/fsup-{}.sock", std::process::id()));
    }
    config.transport = Transport::Socket(path);
    restart_then_complete(config);
}

#[test]
#[ignore = "needs the real worker"]
fn three_kills_of_the_real_worker_name_the_last_chunk() {
    let (supervisor, _) = start(real_worker());
    let mut supervisor = supervisor.unwrap();
    let no = run(&mut supervisor, &job(1000), &[1, 9, 17]).unwrap_err();
    println!("refusal {no}");
    assert_eq!(no.case, Case::Lost);
    let last = no.observed.rsplit(' ').next().unwrap();
    assert!((17..30).contains(&last.parse().unwrap()), "{no}");
}

#[test]
#[ignore = "needs the real worker"]
fn a_real_worker_of_another_stack_is_refused() {
    let worker = std::env::var_os("FROB_FSIM_OTHER_WORKER").expect("FROB_FSIM_OTHER_WORKER");
    let (no, events) = refused(config(worker.into()), Case::Receipt);
    assert_eq!(no.required, own_receipt().to_hex());
    assert_ne!(no.observed, no.required);
    assert_eq!(kinds(&events), ["started", "refused"]);
}

/// A cancelled job counts neither deaths nor chunks any more, and the worker is free for the next one.
#[test]
#[ignore = "needs the real worker"]
fn the_real_worker_goes_on_after_a_cancelled_job() {
    let (supervisor, _) = start(real_worker());
    let mut supervisor = supervisor.unwrap();
    let long = job(1_000_000);
    let job_hash = long.hash().unwrap();
    supervisor.send(&Frame::Job(long)).unwrap();
    supervisor.receive().unwrap();
    supervisor
        .send(&Frame::Cancel(Cancel { job_hash }))
        .unwrap();
    let next = job(2);
    let hash = next.hash().unwrap();
    supervisor.send(&Frame::Job(next)).unwrap();
    let mut seen = 0;
    while seen < 2 {
        match supervisor.receive().unwrap() {
            Received::Chunk(chunk) if *chunk.job_hash() == hash => seen += 1,
            Received::Chunk(chunk) => assert_eq!(*chunk.job_hash(), job_hash),
            other => panic!("{other:?}"),
        }
    }
}
