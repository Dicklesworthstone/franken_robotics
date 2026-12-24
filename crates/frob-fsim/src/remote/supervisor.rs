//! One referee worker process: started, checked, watched, replaced and stopped (`N33c-13`).
//!
//! The supervisor passes frames on and looks at them only to know which job is running. It changes no
//! result.

use std::ffi::OsString;
use std::fmt;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use frob_core::id::Blake3;
use frob_core::refusal::{Refusal, RefusalCode, RetryPolicy};

use crate::job::wire::{Frame, decode, encode};
use crate::job::{Chunk, Hello, PROTOCOL, ProtocolError, ReceiptClass, Refuse, WrongWorker};

#[cfg(test)]
mod tests;

/// How often a wait looks again.
const POLL: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    /// The worker's standard input and output.
    Pipe,
    /// A local socket that the worker creates at this path.
    Socket(PathBuf),
}

#[derive(Debug, Clone)]
pub struct Config {
    /// See [`worker_path`]. Never take it from a job, a design or any other imported text.
    pub worker_path: PathBuf,
    pub transport: Transport,
    /// The stack receipt that the jobs name.
    pub expected_receipt: Blake3,
    /// Refuse a development build of the worker.
    pub gate_grade: bool,
    /// How long a new worker may take to say `hello`.
    pub start_timeout: Duration,
    /// How long a worker with a job may be silent. It has to be longer than the longest chunk takes.
    pub watchdog: Duration,
    /// How long a worker may take to exit once its input is closed.
    pub stop_grace: Duration,
    /// Give up on a job after this many workers have died with it.
    pub max_deaths: u32,
}

impl Config {
    #[must_use]
    pub const fn new(worker_path: PathBuf, expected_receipt: Blake3) -> Self {
        Self {
            worker_path,
            transport: Transport::Pipe,
            expected_receipt,
            gate_grade: false,
            start_timeout: Duration::from_secs(10),
            watchdog: Duration::from_secs(60),
            stop_grace: Duration::from_secs(2),
            max_deaths: 3,
        }
    }
}

/// The worker to run: `option`, else the environment variable `FROB_FSIM_WORKER`, else
/// `frob-fsim-worker` beside the running program.
#[must_use]
pub fn worker_path(option: Option<PathBuf>) -> PathBuf {
    let variable = std::env::var_os("FROB_FSIM_WORKER");
    choose_path(option, variable, std::env::current_exe().ok().as_deref())
}

fn choose_path(
    option: Option<PathBuf>,
    variable: Option<OsString>,
    program: Option<&Path>,
) -> PathBuf {
    option
        .or_else(|| variable.map(PathBuf::from))
        .unwrap_or_else(|| {
            program
                .unwrap_or(Path::new(""))
                .with_file_name("frob-fsim-worker")
        })
}

/// The cases of `FROB-REF-791`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// The program cannot be started.
    Absent,
    /// It did not begin with a readable `hello`, or not in time.
    NoHandshake,
    Protocol,
    /// It was built under another stack receipt.
    Receipt,
    DevelopmentBuild,
    /// Every worker that was given the job died.
    Lost,
}

impl Case {
    #[must_use]
    pub const fn pointer(self) -> &'static str {
        match self {
            Self::Absent => "referee/worker/absent",
            Self::NoHandshake => "referee/worker/no-handshake",
            Self::Protocol => "referee/worker/protocol",
            Self::Receipt => "referee/worker/receipt",
            Self::DevelopmentBuild => "referee/worker/development-build",
            Self::Lost => "referee/worker/lost",
        }
    }
}

/// Why there is no worker for a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoWorker {
    pub case: Case,
    pub observed: String,
    pub required: String,
}

impl fmt::Display for NoWorker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: observed {}, required {} (FROB-REF-791)",
            self.case.pointer(),
            self.observed,
            self.required
        )
    }
}

impl std::error::Error for NoWorker {}

/// The repairs are those of the row in `registries/refusals.toml`.
impl From<NoWorker> for Refusal {
    fn from(no: NoWorker) -> Self {
        let message = match no.case {
            Case::Lost => "every referee worker that was given the job died",
            _ => "referee worker absent or built under a different stack receipt",
        };
        let mut refusal = Self::new(
            RefusalCode::FrobRef791,
            message,
            no.case.pointer(),
            no.observed,
            no.required,
            "",
            RetryPolicy::AfterChange,
            Vec::new(),
        );
        refusal.affected_claims = vec!["Fidelity".into(), "Parity".into()];
        refusal
    }
}

/// How the supervisor learned that a worker is dead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Death {
    /// Its output ended, or was not what a worker sends.
    Output(ProtocolError),
    /// It sent nothing for this long, and was killed.
    Silent(Duration),
}

impl fmt::Display for Death {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Output(e) => e.fmt(f),
            Self::Silent(time) => write!(f, "no frame for {} s", time.as_secs_f64()),
        }
    }
}

/// Something that happened to a worker, for the owner's records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerEvent {
    /// `None` if the program could not be started.
    pub pid: Option<u32>,
    /// The receipt the worker reported. Until it has, the one the jobs name.
    pub receipt: Blake3,
    /// What the worker reported, once it has.
    pub protocol: Option<String>,
    pub kind: WorkerEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerEventKind {
    /// `restarts` is 0 for the supervisor's first worker.
    Started {
        restarts: u32,
    },
    /// Its `hello` passed every check.
    Accepted,
    Refused(NoWorker),
    Died {
        cause: Death,
        status: Option<ExitStatus>,
    },
    Stopped {
        status: Option<ExitStatus>,
        /// It did not exit by itself within the grace period.
        killed: bool,
    },
}

/// What [`Supervisor::receive`] brings.
#[derive(Debug, Clone, PartialEq)]
pub enum Received {
    Chunk(Box<Chunk>),
    /// The worker refuses the job. It is free for the next one.
    Refuse(Refuse),
    /// The worker died and there is a new one, which knows nothing of the job. Send `resume` and the job.
    NewWorker,
}

/// The owner of one worker process, for one job at a time. Drop it to stop the worker.
///
/// Neither a dropped supervisor nor a killed core leaves a worker behind: a worker exits as soon as its
/// input is closed.
pub struct Supervisor {
    config: Config,
    events: Box<dyn FnMut(WorkerEvent) + Send>,
    worker: Result<Process, NoWorker>,
    restarts: u32,
    job: Option<Running>,
}

struct Running {
    hash: Blake3,
    deaths: u32,
    last_chunk: Option<u64>,
}

impl Supervisor {
    /// Start a worker and check that it is the right build.
    ///
    /// # Errors
    ///
    /// It is not, or there is none. No process is left.
    pub fn start(
        config: Config,
        events: impl FnMut(WorkerEvent) + Send + 'static,
    ) -> Result<Self, NoWorker> {
        let mut events: Box<dyn FnMut(WorkerEvent) + Send> = Box::new(events);
        let worker = launch(&config, &mut events, 0)?;
        Ok(Self {
            config,
            events,
            worker: Ok(worker),
            restarts: 0,
            job: None,
        })
    }

    /// What the present worker said of itself. `None` once there is none.
    #[must_use]
    pub fn hello(&self) -> Option<&Hello> {
        self.worker.as_ref().ok()?.hello.as_ref()
    }

    /// Hand a frame to the worker without waiting for it. If the worker is gone, `receive` says so.
    ///
    /// # Errors
    ///
    /// The frame cannot be written.
    pub fn send(&mut self, frame: &Frame) -> Result<(), ProtocolError> {
        let mut bytes = Vec::new();
        encode(frame, &mut bytes)?;
        match frame {
            Frame::Job(job) => {
                let hash = job.hash()?;
                if self.job.as_ref().is_none_or(|running| running.hash != hash) {
                    self.job = Some(Running {
                        hash,
                        deaths: 0,
                        last_chunk: None,
                    });
                }
            }
            Frame::Cancel(cancel) => {
                self.job.take_if(|running| running.hash == cancel.job_hash);
            }
            _ => {}
        }
        if let Ok(Process {
            input: Some(input), ..
        }) = &self.worker
        {
            let _ = input.send(bytes);
        }
        Ok(())
    }

    /// Wait for the next frame of the running job.
    ///
    /// # Errors
    ///
    /// The job has cost [`Config::max_deaths`] workers, or a new worker is not the right build. There is no
    /// worker from then on, and every further call returns the same error.
    pub fn receive(&mut self) -> Result<Received, NoWorker> {
        let process = self.worker.as_mut().map_err(|no| no.clone())?;
        let cause = match process.frames.recv_timeout(self.config.watchdog) {
            Ok(Ok(Frame::Chunk(chunk))) => {
                self.note(&chunk);
                return Ok(Received::Chunk(Box::new(chunk)));
            }
            Ok(Ok(Frame::Refuse(refuse))) => {
                self.job.take_if(|running| running.hash == refuse.job_hash);
                return Ok(Received::Refuse(refuse));
            }
            Ok(Ok(other)) => Death::Output(ProtocolError::Unexpected(other.kind())),
            Ok(Err(e)) => Death::Output(e),
            Err(RecvTimeoutError::Timeout) => Death::Silent(self.config.watchdog),
            Err(RecvTimeoutError::Disconnected) => Death::Output(ProtocolError::Closed),
        };
        // A worker whose output has ended is about to exit, and its status is worth waiting for.
        let grace = match cause {
            Death::Output(_) => self.config.stop_grace,
            Death::Silent(_) => Duration::ZERO,
        };
        let (status, _) = process.end(grace);
        let died = WorkerEventKind::Died {
            cause: cause.clone(),
            status,
        };
        (self.events)(process.event(&self.config, died));

        if let Some(job) = &mut self.job {
            job.deaths += 1;
            if job.deaths >= self.config.max_deaths && !restarts_forever() {
                let last = job.last_chunk.map_or("none".into(), |k| k.to_string());
                let no = NoWorker {
                    case: Case::Lost,
                    observed: format!(
                        "{} deaths, the last one: {cause}; last chunk received: {last}",
                        job.deaths
                    ),
                    required: "a worker that finishes the job".into(),
                };
                let refused = WorkerEventKind::Refused(no.clone());
                (self.events)(process.event(&self.config, refused));
                self.worker = Err(no.clone());
                return Err(no);
            }
        }
        self.restarts += 1;
        self.worker = launch(&self.config, &mut self.events, self.restarts);
        match &self.worker {
            Ok(_) => Ok(Received::NewWorker),
            Err(no) => Err(no.clone()),
        }
    }

    fn note(&mut self, chunk: &Chunk) {
        let of_this_job = |job: &&mut Running| job.hash == *chunk.job_hash();
        if let Some(job) = self.job.as_mut().filter(of_this_job) {
            job.last_chunk = Some(chunk.extent().index);
            if chunk.extent().is_final {
                self.job = None;
            }
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        let Ok(process) = &mut self.worker else {
            return;
        };
        if forgets_to_close() {
            std::mem::forget(process.input.take());
            process.ended = true;
            return;
        }
        let (status, killed) = process.end(self.config.stop_grace);
        let stopped = WorkerEventKind::Stopped { status, killed };
        (self.events)(process.event(&self.config, stopped));
    }
}

/// A worker that has said the right `hello`.
fn launch(
    config: &Config,
    events: &mut dyn FnMut(WorkerEvent),
    restarts: u32,
) -> Result<Process, NoWorker> {
    let mut process = match Process::spawn(config) {
        Ok(process) => process,
        Err(e) => {
            let no = NoWorker {
                case: Case::Absent,
                observed: format!("{}: {e}", config.worker_path.display()),
                required: "an executable referee worker".into(),
            };
            events(WorkerEvent {
                pid: None,
                receipt: config.expected_receipt,
                protocol: None,
                kind: WorkerEventKind::Refused(no.clone()),
            });
            return Err(no);
        }
    };
    events(process.event(config, WorkerEventKind::Started { restarts }));
    match process.shake_hands(config) {
        Err(no) if !(no.case == Case::Receipt && only_warns()) => {
            // The worker has done nothing worth waiting for.
            process.end(Duration::ZERO);
            events(process.event(config, WorkerEventKind::Refused(no.clone())));
            Err(no)
        }
        _ => {
            events(process.event(config, WorkerEventKind::Accepted));
            Ok(process)
        }
    }
}

struct Process {
    child: Child,
    /// Set once the child has ended, so that nobody goes on trying to connect to it.
    gone: Arc<AtomicBool>,
    /// Frames for the thread that writes to the worker. `None` closes the worker's input.
    input: Option<Sender<Vec<u8>>>,
    frames: Receiver<Result<Frame, ProtocolError>>,
    hello: Option<Hello>,
    ended: bool,
}

impl Process {
    fn spawn(config: &Config) -> std::io::Result<Self> {
        let mut command = Command::new(&config.worker_path);
        match &config.transport {
            Transport::Pipe => command.stdin(Stdio::piped()).stdout(Stdio::piped()),
            Transport::Socket(path) => command
                .arg("--socket")
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null()),
        };
        let mut child = command.spawn()?;
        let (input, to_write) = mpsc::channel::<Vec<u8>>();
        // One frame waits here and the rest in the worker, so a slow client does not fill the memory.
        let (received, frames) = mpsc::sync_channel(1);
        let gone = Arc::new(AtomicBool::new(false));
        match &config.transport {
            Transport::Pipe => {
                let to = child.stdin.take().expect("it is piped");
                let from = child.stdout.take().expect("it is piped");
                thread::spawn(move || write_frames(&to_write, to));
                thread::spawn(move || read_frames(from, &received));
            }
            Transport::Socket(path) => {
                let (path, deadline) = (path.clone(), Instant::now() + config.start_timeout);
                let gone = Arc::clone(&gone);
                thread::spawn(move || {
                    // Without a connection both ends are dropped, and `frames` ends.
                    let Some(socket) = connect(&path, deadline, &gone) else {
                        return;
                    };
                    let Ok(from) = socket.try_clone() else { return };
                    thread::spawn(move || read_frames(from, &received));
                    write_frames(&to_write, &socket);
                    let _ = socket.shutdown(Shutdown::Write);
                });
            }
        }
        Ok(Self {
            child,
            gone,
            input: Some(input),
            frames,
            hello: None,
            ended: false,
        })
    }

    /// The first frame. A worker that cannot open its socket ends without a word, so its end is watched too.
    fn first_frame(
        &mut self,
        within: Duration,
    ) -> Result<Result<Frame, ProtocolError>, RecvTimeoutError> {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.frames.recv_timeout(left.min(POLL)) {
                Err(RecvTimeoutError::Timeout) if !left.is_zero() => {
                    if matches!(self.child.try_wait(), Ok(Some(_))) {
                        // What it still wrote is read to its end, and `frames` ends after that.
                        self.gone.store(true, Ordering::Relaxed);
                    }
                }
                first => return first,
            }
        }
    }

    fn shake_hands(&mut self, config: &Config) -> Result<(), NoWorker> {
        let no = |case, observed: String, required: String| NoWorker {
            case,
            observed,
            required,
        };
        let none = |observed| no(Case::NoHandshake, observed, "a hello frame".into());
        let hello = match self.first_frame(config.start_timeout) {
            Ok(Ok(Frame::Hello(hello))) => self.hello.insert(hello),
            Ok(Ok(other)) => return Err(none(format!("a frame of kind {}", other.kind()))),
            Ok(Err(e)) => return Err(none(e.to_string())),
            Err(RecvTimeoutError::Disconnected) => {
                return Err(none(match self.child.try_wait() {
                    Ok(Some(status)) => {
                        format!("no connection, and the worker ended with {status}")
                    }
                    _ => "no connection".into(),
                }));
            }
            Err(RecvTimeoutError::Timeout) => {
                let seconds = config.start_timeout.as_secs_f64();
                return Err(none(format!("no frame within {seconds} s")));
            }
        };
        match hello.check(&config.expected_receipt) {
            Err(WrongWorker::Protocol(worker)) => {
                return Err(no(Case::Protocol, worker, PROTOCOL.into()));
            }
            Err(WrongWorker::Receipt { expected, worker }) => {
                return Err(no(Case::Receipt, worker.to_hex(), expected.to_hex()));
            }
            Ok(()) => {}
        }
        if config.gate_grade && hello.receipt_class == ReceiptClass::Development {
            return Err(no(
                Case::DevelopmentBuild,
                "development".into(),
                "gate".into(),
            ));
        }
        Ok(())
    }

    /// Close the worker's input, give it `grace` to exit, then kill it. The status, and whether it was
    /// killed.
    ///
    /// The worker handles no signal, so `SIGTERM` before `SIGKILL` would gain nothing.
    fn end(&mut self, grace: Duration) -> (Option<ExitStatus>, bool) {
        self.ended = true;
        self.input = None;
        let deadline = Instant::now() + grace;
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return (Some(status), false);
            }
            if Instant::now() >= deadline {
                // It fails only if the worker has just exited.
                let _ = self.child.kill();
                return (self.child.wait().ok(), true);
            }
            thread::sleep(POLL);
        }
    }

    fn event(&self, config: &Config, kind: WorkerEventKind) -> WorkerEvent {
        let hello = self.hello.as_ref();
        WorkerEvent {
            pid: Some(self.child.id()),
            receipt: hello.map_or(config.expected_receipt, |h| h.stack_receipt),
            protocol: hello.map(|h| h.protocol.clone()),
            kind,
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.ended {
            self.end(Duration::ZERO);
        }
    }
}

fn connect(path: &Path, deadline: Instant, gone: &AtomicBool) -> Option<UnixStream> {
    loop {
        // Asked before the attempt: a worker that was gone by then opens no socket any more.
        let is_last = gone.load(Ordering::Relaxed) || Instant::now() >= deadline;
        match UnixStream::connect(path) {
            Ok(socket) => return Some(socket),
            Err(_) if is_last => return None,
            Err(_) => thread::sleep(POLL),
        }
    }
}

fn write_frames(frames: &Receiver<Vec<u8>>, mut to: impl Write) {
    for bytes in frames {
        if to.write_all(&bytes).and_then(|()| to.flush()).is_err() {
            return;
        }
    }
}

fn read_frames(mut from: impl Read, to: &mpsc::SyncSender<Result<Frame, ProtocolError>>) {
    loop {
        let frame = decode(&mut from);
        let is_last = frame.is_err();
        if to.send(frame).is_err() || is_last {
            return;
        }
    }
}

fn only_warns() -> bool {
    frob_core::planted!(crate::planted::CATALOG, "warn-on-mismatch")
}

fn forgets_to_close() -> bool {
    frob_core::planted!(crate::planted::CATALOG, "no-close-on-drop")
}

fn restarts_forever() -> bool {
    frob_core::planted!(crate::planted::CATALOG, "unbounded-restart")
}
