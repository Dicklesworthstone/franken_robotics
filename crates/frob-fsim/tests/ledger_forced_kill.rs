#![forbid(unsafe_code)]
#![allow(clippy::print_stderr)] // each trial reports its seed and kill point in the test log

//! Forced-kill crash-consistency harness for `BD-009` (`INT-FSQL-01`).
//!
//! Spawns `ledger_kill_probe` over two pipes, sends a real OS `SIGKILL` at the
//! seed's deterministic kill point (and during recovery for seeds `90..=99`),
//! reopens the ledger, verifies `integrity_check`, exact prefix `m in {a, a+1}`,
//! zero partial transactions, recovery report consistency, and equality of the
//! resumed chain digest with the uninterrupted reference.
//!
//! All scratch files stay under `${BIG_SCRATCH:-$TMPDIR}/frob-BrownHeron/` and
//! are never deleted (`COMMON.md` 9b). Row payloads are never logged.

#[path = "ledger_kill_probe/runner.rs"]
mod probe_runner;

use std::collections::VecDeque;
use std::fs;
#[cfg(not(unix))]
use std::io::{PipeReader, PipeWriter};
use std::io::{Read, Write};
#[cfg(unix)]
use std::net::Shutdown;
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use frob_core::id::Blake3;
use frob_fsim::ledger::probe::{
    CHAIN_HEAD_KEY, DEFAULT_ROWS_PER_TXN, DEFAULT_TXN_COUNT, GOLDEN_SEED_0_N200_K8,
    GOLDEN_SEED_17_N200_K8, KillPhase, KillPoint, chain_key, chain_step, decode_chain_head,
    kill_point_for_seed, reference_chain_digest, row_key, row_value, table_for_row, zero_chain,
};
use frob_fsim::ledger::{
    FsqliteLedger, LedgerRefusal, LedgerRefusalKind, OpenOptions, RecoveryReport, SchemaVersion,
    TableId,
};

const CHILD_ARGS_ENV: &str = "FROB_LEDGER_KILL_PROBE_ARGS";
const CHILD_ARG_SEP: &str = "\x1f";
const CHILD_TEST_STDERR_BYTES_ENV: &str = "FROB_LEDGER_KILL_PROBE_TEST_STDERR_BYTES";
const CHILD_TEST_BEHAVIOR_ENV: &str = "FROB_LEDGER_KILL_PROBE_TEST_BEHAVIOR";
const CHILD_TEST_GRANDCHILD_ENV: &str = "FROB_LEDGER_KILL_PROBE_TEST_GRANDCHILD";
const CHILD_TEST_GRANDCHILD_READY_ENV: &str = "FROB_LEDGER_KILL_PROBE_TEST_GC_READY";
const PROBE_CHILD_TIMEOUT: Duration = Duration::from_secs(60);
const PROBE_CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
const POST_EOF_REAP_GRACE: Duration = Duration::from_millis(250);
const PROBE_WAIT_POLL: Duration = Duration::from_millis(5);
const PROBE_IO_POLL: Duration = Duration::from_millis(25);
const STDERR_TAIL_CAP: usize = 8 * 1024;
const STDOUT_LINE_CAP: usize = 16 * 1024;
const STDOUT_CHANNEL_CAP: usize = 64;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Build a `Command` that spawns a real separate OS child process executing
/// `ledger_kill_probe` logic via `--exact ledger_kill_probe_child --ignored --nocapture`
/// so `cargo test -p frob-fsim --test ledger_forced_kill -- --ignored forced_kill_100`
/// works standalone without declaring a product `[[bin]]` on `frob-fsim`.
fn probe_command(args: &[&str]) -> Command {
    let exe = std::env::current_exe().expect("resolve current test executable");
    let mut cmd = Command::new(exe); // ubs:ignore — re-execs own compiled test binary from std::env::current_exe()
    cmd.args([
        "--exact",
        "ledger_kill_probe_child",
        "--ignored",
        "--nocapture",
    ]);
    cmd.env(CHILD_ARGS_ENV, args.join(CHILD_ARG_SEP));
    cmd.env_remove(CHILD_TEST_STDERR_BYTES_ENV);
    cmd.env_remove(CHILD_TEST_BEHAVIOR_ENV);
    cmd.env_remove(CHILD_TEST_GRANDCHILD_ENV);
    cmd.env_remove(CHILD_TEST_GRANDCHILD_READY_ENV);
    cmd
}

fn probe_mode_command(
    db: &Path,
    seed: u64,
    n_txns: u64,
    k_rows: u32,
    mode: &str,
    extra_args: &[&str],
    extra_env: &[(&str, &str)],
) -> Command {
    let seed_s = seed.to_string();
    let txns_s = n_txns.to_string();
    let rows_s = k_rows.to_string();
    let mut args = vec![
        "--db",
        db.to_str().unwrap_or(""),
        "--seed",
        &seed_s,
        "--txns",
        &txns_s,
        "--rows",
        &rows_s,
        "--mode",
        mode,
    ];
    args.extend_from_slice(extra_args);
    let mut cmd = probe_command(&args);
    for &(k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd
}

fn write_test_stderr_pressure(min_bytes: usize) {
    let mut err = std::io::stderr().lock();
    let chunk = b"stderr-pressure-padding-line-for-pipe-drain-verification\n";
    let mut written = 0usize;
    while written < min_bytes {
        if err.write_all(chunk).is_err() {
            return;
        }
        written += chunk.len();
    }
    let _ = writeln!(err, "stderr-pressure-end total={written}");
    let _ = err.flush();
}

fn run_test_child_behavior(behavior: &str) -> ! {
    fn emit_stdout(text: &str) {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
    }
    fn emit_stderr(text: &str) {
        let mut err = std::io::stderr().lock();
        let _ = err.write_all(text.as_bytes());
        let _ = err.flush();
    }

    if let Some(payload) = behavior.strip_prefix("emit-exit:") {
        emit_stdout(payload);
        std::process::exit(0);
    }
    if let Some(payload) = behavior.strip_prefix("emit-wait:") {
        emit_stdout(payload);
        let mut stdin = std::io::stdin().lock();
        let mut buf = [0u8; 32];
        while matches!(stdin.read(&mut buf), Ok(n) if n > 0) {}
        emit_stderr("stdin-eof-wakeup-sentinel\n");
        std::process::exit(0);
    }
    match behavior {
        "early-fail" => {
            emit_stderr("early-child-failure-sentinel: simulated probe failure\n");
            std::process::exit(17);
        }
        "stall" => {
            emit_stderr("stalled-child-diag: waiting without emitting marker\n");
            emit_stdout("B 1\n");
            thread::sleep(Duration::from_secs(30));
            std::process::exit(0);
        }
        "stall-after-done" => {
            emit_stderr("stall-after-done-diag: keeping stdout open\n");
            emit_stdout(&format!("DONE {GOLDEN_SEED_0_N200_K8}\n"));
            thread::sleep(Duration::from_secs(30));
            std::process::exit(0);
        }
        "missing-done" => {
            emit_stderr("missing-done-diag: exiting cleanly without DONE\n");
            std::process::exit(0);
        }
        "done-then-fail" => {
            emit_stdout(&format!("DONE {GOLDEN_SEED_0_N200_K8}\n"));
            emit_stderr("done-then-fail-diag: post-done failure\n");
            std::process::exit(17);
        }
        "done-with-stderr" => {
            emit_stdout(&format!("DONE {GOLDEN_SEED_0_N200_K8}\n"));
            emit_stderr("inherited-stderr-diag\n");
            std::process::exit(0);
        }
        "flood-after-bad-ack" => {
            emit_stdout("C bogus\n");
            let mut out = std::io::stdout().lock();
            for _ in 0..4096 {
                if out
                    .write_all(
                        b"flood-stdout-padding-line-beyond-channel-and-pipe-capacity-0123456789\n",
                    )
                    .is_err()
                {
                    break;
                }
            }
            let _ = out.flush();
            std::process::exit(0);
        }
        "oversized-stdout" => {
            emit_stderr("oversized-stdout-diag\n");
            emit_stdout(&"x".repeat(STDOUT_LINE_CAP + 64));
            thread::sleep(Duration::from_secs(30));
            std::process::exit(0);
        }
        other => {
            emit_stderr(&format!("unknown test child behavior: {other}\n"));
            std::process::exit(2);
        }
    }
}

#[cfg(unix)]
fn bind_unique_unix_listener(tag: &str) -> Result<(UnixListener, PathBuf), String> {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let nonce_base = u64::try_from(nanos & 0x0000_FFFF_FFFF_FFFFu128).unwrap_or(0);
    let base = std::env::var_os("BIG_SCRATCH")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let preferred_dir = base.join("frob-BrownHeron");
    let _ = fs::create_dir_all(&preferred_dir);

    let mut last_err = None;
    for _ in 0..8 {
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let nonce = nonce_base.wrapping_add(seq) & 0x0000_FFFF_FFFF_FFFF;
        let preferred = preferred_dir.join(format!("f-{tag}-{pid:x}-{nonce:012x}-{seq}.sock"));
        let path = if preferred.as_os_str().len() < 100 {
            preferred
        } else {
            let tmp = std::env::temp_dir().join(format!("f-{tag}-{pid:x}-{nonce:012x}-{seq}.sock"));
            if tmp.as_os_str().len() < 100 {
                tmp
            } else {
                PathBuf::from("/tmp").join(format!("f-{tag}-{pid:x}-{nonce:012x}-{seq}.sock"))
            }
        };
        match UnixListener::bind(&path) {
            Ok(listener) => {
                listener
                    .set_nonblocking(true)
                    .map_err(|e| format!("set_nonblocking {}: {e}", path.display()))?;
                return Ok((listener, path));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                last_err = Some(e);
            }
            Err(e) => return Err(format!("bind {}: {e}", path.display())),
        }
    }
    Err(format!(
        "bind unique Unix socket for `{tag}` exhausted retries: {}",
        last_err.map_or_else(|| "address in use".to_owned(), |e| e.to_string())
    ))
}

#[cfg(unix)]
fn kill_watched_child(watched_child: Option<&mut Child>) {
    let Some(child) = watched_child else {
        return;
    };
    let _ = child.kill();
    let kill_deadline = Instant::now() + POST_EOF_REAP_GRACE;
    while Instant::now() < kill_deadline {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) => thread::sleep(PROBE_WAIT_POLL),
        }
    }
}

#[cfg(unix)]
fn accept_unix_bounded(
    listener: &UnixListener,
    timeout: Duration,
    mut watched_child: Option<&mut Child>,
    label: &str,
) -> Result<UnixStream, String> {
    if let Err(e) = listener.set_nonblocking(true) {
        kill_watched_child(watched_child);
        return Err(format!("{label}: set_nonblocking listener: {e}"));
    }
    let deadline = Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Err(e) = stream.set_nonblocking(false) {
                    kill_watched_child(watched_child);
                    return Err(format!("{label}: set_nonblocking accepted stream: {e}"));
                }
                return Ok(stream);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if let Some(child) = watched_child.as_deref_mut() {
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            return Err(format!(
                                "{label}: spawned grandchild exited before connecting ({})",
                                format_exit_status(status)
                            ));
                        }
                        Ok(None) => {}
                        Err(err) => {
                            kill_watched_child(watched_child);
                            return Err(format!("{label}: try_wait spawned grandchild: {err}"));
                        }
                    }
                }
                let now = Instant::now();
                if now >= deadline {
                    kill_watched_child(watched_child);
                    return Err(format!(
                        "{label}: timed out waiting {} ms for Unix socket connection",
                        timeout.as_millis()
                    ));
                }
                thread::sleep(PROBE_WAIT_POLL.min(deadline.saturating_duration_since(now)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                kill_watched_child(watched_child);
                return Err(format!("{label}: accept failed: {e}"));
            }
        }
    }
}

#[cfg(unix)]
fn stream_write_is_broken(mut w: impl Write) -> bool {
    matches!(
        w.write_all(b"gc-after-cleanup-probe\n")
            .and_then(|()| w.flush()),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            )
    )
}

#[cfg(unix)]
fn run_test_grandchild(spec: &str, ready_sock: &str) -> ! {
    let fail = |msg: &str| -> ! {
        let _ = writeln!(std::io::stderr().lock(), "test grandchild error: {msg}");
        std::process::exit(2);
    };
    let Some((mode, parent_sock)) = spec.split_once(':') else {
        fail("malformed grandchild spec");
    };
    let drip_newlines = match mode {
        "hold" => false,
        "drip-newline" => true,
        other => fail(&format!("unknown grandchild mode `{other}`")),
    };
    let mut ctrl = match UnixStream::connect(parent_sock) {
        Ok(stream) => stream,
        Err(e) => fail(&format!("connect parent control socket: {e}")),
    };
    let poll = if drip_newlines {
        Duration::from_millis(5)
    } else {
        Duration::from_millis(50)
    };
    if let Err(e) = ctrl.set_read_timeout(Some(poll)) {
        fail(&format!("set_read_timeout on control socket: {e}"));
    }
    if let Err(e) = ctrl.set_write_timeout(Some(PROBE_CLEANUP_TIMEOUT)) {
        fail(&format!("set_write_timeout on control socket: {e}"));
    }
    // Flush any libtest startup preamble emitted to inherited stdout before
    // signalling ready to the direct child so protocol lines cannot interleave.
    let _ = std::io::stdout().flush();
    if let Err(e) = UnixStream::connect(ready_sock) {
        fail(&format!("connect ready socket: {e}"));
    }

    let hard_deadline = Instant::now() + Duration::from_secs(15);
    let mut stdout_broken = false;
    let mut cmd_buf = [0u8; 1];

    while Instant::now() < hard_deadline {
        match ctrl.read(&mut cmd_buf) {
            Ok(0) => std::process::exit(0),
            Ok(_) if cmd_buf[0] == b'P' => {
                let out_broken = stream_write_is_broken(std::io::stdout().lock());
                let err_broken = stream_write_is_broken(std::io::stderr().lock());
                let reply = if out_broken && err_broken {
                    "OK\n".to_owned()
                } else {
                    format!("ERR out_broken={out_broken} err_broken={err_broken}\n")
                };
                let _ = ctrl.write_all(reply.as_bytes());
                let _ = ctrl.flush();
                std::process::exit(0);
            }
            Ok(_) => std::process::exit(0),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                ) =>
            {
                if drip_newlines && !stdout_broken {
                    let mut out = std::io::stdout().lock();
                    if out.write_all(b"\n").and_then(|()| out.flush()).is_err() {
                        stdout_broken = true;
                    }
                }
            }
            Err(_) => std::process::exit(0),
        }
    }
    std::process::exit(0);
}

#[cfg(unix)]
fn spawn_test_grandchild(raw_args: &str, spec: &str) {
    let (ready_listener, ready_sock) = match bind_unique_unix_listener("gcr") {
        Ok(pair) => pair,
        Err(err) => {
            let _ = writeln!(std::io::stderr().lock(), "test grandchild {err}");
            std::process::exit(2);
        }
    };
    let Ok(exe) = std::env::current_exe() else {
        std::process::exit(2);
    };
    let mut gc_cmd = Command::new(exe); // ubs:ignore — re-execs own compiled test binary from std::env::current_exe()
    // Multithreaded pretty libtest emits only `\nrunning 1 test\n` before
    // entering ledger_kill_probe_child (no non-newline test name prefix), and
    // run_test_grandchild always exits via process::exit so no result trailer
    // is printed. Direct child waits on ready_sock before emitting protocol.
    gc_cmd
        .args([
            "--exact",
            "ledger_kill_probe_child",
            "--ignored",
            "--nocapture",
            "--test-threads=2",
            "--format=pretty",
            "--color=never",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .env(CHILD_ARGS_ENV, raw_args)
        .env(CHILD_TEST_GRANDCHILD_ENV, spec)
        .env(CHILD_TEST_GRANDCHILD_READY_ENV, &ready_sock)
        .env_remove(CHILD_TEST_STDERR_BYTES_ENV)
        .env_remove(CHILD_TEST_BEHAVIOR_ENV);
    let mut gc_child = match gc_cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = writeln!(
                std::io::stderr().lock(),
                "test grandchild spawn failed: {e}"
            );
            std::process::exit(2);
        }
    };
    if let Err(err) = accept_unix_bounded(
        &ready_listener,
        PROBE_CLEANUP_TIMEOUT,
        Some(&mut gc_child),
        "spawn-grandchild-ready",
    ) {
        let _ = writeln!(std::io::stderr().lock(), "test grandchild {err}");
        std::process::exit(2);
    }
    drop(ready_listener);
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out);
    let _ = out.flush();
}

#[test]
#[ignore = "internal child entrypoint spawned by ledger_forced_kill trials"]
fn ledger_kill_probe_child() {
    let Ok(raw) = std::env::var(CHILD_ARGS_ENV) else {
        return;
    };
    #[cfg(unix)]
    if let (Ok(spec), Ok(ready_sock)) = (
        std::env::var(CHILD_TEST_GRANDCHILD_ENV),
        std::env::var(CHILD_TEST_GRANDCHILD_READY_ENV),
    ) {
        run_test_grandchild(&spec, &ready_sock);
    }
    let argv: Vec<String> = raw.split(CHILD_ARG_SEP).map(ToOwned::to_owned).collect();
    // The parent reads protocol lines by prefix. Start them on a fresh line: with one test thread
    // libtest has already written `test ledger_kill_probe_child ... ` without a newline.
    {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out);
        let _ = out.flush();
    }
    #[cfg(unix)]
    if let Ok(spec) = std::env::var(CHILD_TEST_GRANDCHILD_ENV) {
        spawn_test_grandchild(&raw, &spec);
    }
    if let Ok(raw_bytes) = std::env::var(CHILD_TEST_STDERR_BYTES_ENV)
        && let Ok(min_bytes) = raw_bytes.parse::<usize>()
        && min_bytes > 0
    {
        write_test_stderr_pressure(min_bytes);
    }
    if let Ok(behavior) = std::env::var(CHILD_TEST_BEHAVIOR_ENV) {
        run_test_child_behavior(&behavior);
    }
    match probe_runner::run_from_args(argv) {
        Ok(()) => std::process::exit(0),
        Err(msg) => {
            let _ = writeln!(std::io::stderr().lock(), "ledger_kill_probe error: {msg}");
            std::process::exit(1);
        }
    }
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = std::env::var_os("BIG_SCRATCH")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = base.join("frob-BrownHeron").join(format!(
        "bd009-harness-{tag}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create forced-kill scratch dir");
    dir
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlantMode {
    None,
    SplitWriter,
    RowSwap,
}

impl PlantMode {
    const fn as_arg(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::SplitWriter => "split-writer",
            Self::RowSwap => "row-swap",
        }
    }
}

fn format_exit_status(status: ExitStatus) -> String {
    #[cfg(unix)]
    if let Some(sig) = status.signal() {
        return format!("signal {sig} ({status})");
    }
    if let Some(code) = status.code() {
        format!("exit code {code} ({status})")
    } else {
        format!("{status}")
    }
}

#[derive(Debug)]
enum ReapStatus {
    AlreadyExited(ExitStatus),
    Killed(ExitStatus),
}

enum EofExit {
    Exited(ExitStatus),
    TimedOutKilled { status: ExitStatus, waited_ms: u128 },
}

#[derive(Debug, Default, Clone)]
struct StderrCapture {
    total_bytes: u64,
    tail: VecDeque<u8>,
    read_error: Option<String>,
}

impl StderrCapture {
    fn push_chunk(&mut self, chunk: &[u8]) {
        self.total_bytes = self.total_bytes.saturating_add(chunk.len() as u64);
        if chunk.len() >= STDERR_TAIL_CAP {
            self.tail.clear();
            self.tail
                .extend(chunk[chunk.len() - STDERR_TAIL_CAP..].iter().copied());
        } else {
            let overflow = (self.tail.len() + chunk.len()).saturating_sub(STDERR_TAIL_CAP);
            if overflow > 0 {
                self.tail.drain(..overflow);
            }
            self.tail.extend(chunk.iter().copied());
        }
    }

    fn format_for_diag(&self) -> String {
        if self.total_bytes == 0 && self.read_error.is_none() {
            return "<empty>".to_owned();
        }
        let mut parts = Vec::new();
        let omitted = self.total_bytes.saturating_sub(self.tail.len() as u64);
        if omitted > 0 {
            parts.push(format!("[... {omitted} earlier stderr bytes omitted ...]"));
        }
        let tail_bytes: Vec<u8> = self.tail.iter().copied().collect();
        let text = String::from_utf8_lossy(&tail_bytes);
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed.to_owned());
        }
        if let Some(err) = &self.read_error {
            parts.push(format!("stderr read error: {err}"));
        }
        if parts.is_empty() {
            format!("<{} whitespace bytes>", self.total_bytes)
        } else {
            parts.join(" ")
        }
    }
}

type StdoutLine = Result<String, String>;

#[cfg(unix)]
type StreamPair = (UnixStream, UnixStream);
#[cfg(not(unix))]
type StreamPair = (PipeReader, PipeWriter);

#[derive(Default)]
struct CustomStreams {
    stdout: Option<StreamPair>,
    stderr: Option<StreamPair>,
}

struct ReaderCancel {
    stop: Arc<AtomicBool>,
    #[cfg(unix)]
    socket: Option<UnixStream>,
}

impl ReaderCancel {
    fn new(stop: Arc<AtomicBool>) -> Self {
        Self {
            stop,
            #[cfg(unix)]
            socket: None,
        }
    }

    #[cfg(unix)]
    fn with_socket(stop: Arc<AtomicBool>, socket: UnixStream) -> Self {
        Self {
            stop,
            socket: Some(socket),
        }
    }

    fn trigger(&self) {
        self.stop.store(true, Ordering::Release);
        #[cfg(unix)]
        if let Some(socket) = &self.socket {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

struct StderrDrainer {
    eof_rx: Receiver<()>,
    thread: JoinHandle<()>,
    cancel: ReaderCancel,
}

struct StdoutReader {
    rx: Receiver<StdoutLine>,
    thread: JoinHandle<()>,
    cancel: ReaderCancel,
}

fn join_bounded(thread_slot: &mut Option<JoinHandle<()>>, timeout: Duration) -> bool {
    let Some(handle) = thread_slot.take() else {
        return true;
    };
    let deadline = Instant::now() + timeout;
    while !handle.is_finished() {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        thread::sleep(PROBE_WAIT_POLL.min(deadline.saturating_duration_since(now)));
    }
    let _ = handle.join();
    true
}

#[cfg(unix)]
fn make_stream_pair(
    custom: Option<StreamPair>,
    stage: &'static str,
    name: &str,
) -> Result<(UnixStream, Stdio), TrialFailure> {
    let (reader, writer) = match custom {
        Some(pair) => pair,
        None => UnixStream::pair().map_err(|e| {
            TrialFailure::HarnessError(format!("stage={stage} create {name} socket pair: {e}"))
        })?,
    };
    reader.set_read_timeout(Some(PROBE_IO_POLL)).map_err(|e| {
        TrialFailure::HarnessError(format!("stage={stage} set {name} read timeout: {e}"))
    })?;
    Ok((reader, Stdio::from(OwnedFd::from(writer))))
}

fn spawn_stderr_drainer(
    mut stderr: impl Read + Send + 'static,
    state: Arc<Mutex<StderrCapture>>,
    cancel: ReaderCancel,
) -> std::io::Result<StderrDrainer> {
    let (eof_tx, eof_rx) = mpsc::sync_channel(1);
    let stop = Arc::clone(&cancel.stop);
    let thread = thread::Builder::new()
        .name("frob-probe-stderr".to_owned())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                match stderr.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push_chunk(&buf[..n]),
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::Interrupted
                                | std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => {
                        if !stop.load(Ordering::Acquire) {
                            state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .read_error = Some(e.to_string());
                        }
                        break;
                    }
                }
            }
            let _ = eof_tx.send(());
        })?;
    Ok(StderrDrainer {
        eof_rx,
        thread,
        cancel,
    })
}

fn spawn_stdout_reader(
    mut stdout: impl Read + Send + 'static,
    cancel: ReaderCancel,
) -> std::io::Result<StdoutReader> {
    let (tx, rx) = mpsc::sync_channel(STDOUT_CHANNEL_CAP);
    let stop = Arc::clone(&cancel.stop);
    let thread = thread::Builder::new()
        .name("frob-probe-stdout".to_owned())
        .spawn(move || {
            let mut chunk = [0u8; 4096];
            let mut pending = Vec::new();
            loop {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                match stdout.read(&mut chunk) {
                    Ok(0) => {
                        if !pending.is_empty() && !stop.load(Ordering::Acquire) {
                            let preview = String::from_utf8_lossy(&pending);
                            let _ = tx.send(Err(format!(
                                "unterminated stdout line `{}` (missing trailing newline)",
                                preview.trim()
                            )));
                        }
                        break;
                    }
                    Ok(n) => {
                        for &b in &chunk[..n] {
                            pending.push(b);
                            if pending.len() > STDOUT_LINE_CAP {
                                let _ = tx.send(Err(format!(
                                    "stdout line exceeded {STDOUT_LINE_CAP} bytes"
                                )));
                                return;
                            }
                            if b == b'\n' {
                                let line = match String::from_utf8(std::mem::take(&mut pending)) {
                                    Ok(line) => line,
                                    Err(e) => {
                                        let _ = tx.send(Err(format!("stdout invalid UTF-8: {e}")));
                                        return;
                                    }
                                };
                                if tx.send(Ok(line)).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::Interrupted
                                | std::io::ErrorKind::WouldBlock
                                | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => {
                        if !stop.load(Ordering::Acquire) {
                            let _ = tx.send(Err(e.to_string()));
                        }
                        break;
                    }
                }
            }
        })?;
    Ok(StdoutReader { rx, thread, cancel })
}

fn recv_raw_line(
    rx: &Receiver<StdoutLine>,
    deadline: Instant,
) -> Result<StdoutLine, RecvTimeoutError> {
    let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
        return Err(RecvTimeoutError::Timeout);
    };
    if remaining.is_zero() {
        return Err(RecvTimeoutError::Timeout);
    }
    rx.recv_timeout(remaining)
}

enum StdinLatch {
    Unlatched,
    Open(ChildStdin),
    Released,
}

impl StdinLatch {
    fn is_open(&self) -> bool {
        matches!(self, Self::Open(_))
    }

    fn is_released(&self) -> bool {
        matches!(self, Self::Released)
    }

    fn release(&mut self) {
        match std::mem::replace(self, Self::Unlatched) {
            Self::Unlatched => {}
            Self::Open(pipe) => {
                drop(pipe);
                *self = Self::Released;
            }
            Self::Released => {
                *self = Self::Released;
            }
        }
    }
}

struct ProbeChild {
    stage: &'static str,
    child: Option<Child>,
    exited_status: Option<(ExitStatus, Instant)>,
    last_reap_poll: Instant,
    reap_failed: bool,
    // Held open until after kill and bounded reap so wait_for_kill_signal()
    // stays latched on stdin EOF rather than waking for normal cleanup first.
    stdin: StdinLatch,
    stdout_rx: Option<Receiver<StdoutLine>>,
    stdout_thread: Option<JoinHandle<()>>,
    stdout_cancel: Option<ReaderCancel>,
    stderr_state: Arc<Mutex<StderrCapture>>,
    stderr_eof_rx: Option<Receiver<()>>,
    stderr_thread: Option<JoinHandle<()>>,
    stderr_cancel: Option<ReaderCancel>,
    stderr_snapshot: Option<StderrCapture>,
    cleanup_timeout: Duration,
    last_stdout_line: Option<String>,
}

impl ProbeChild {
    fn spawn(
        stage: &'static str,
        cmd: &mut Command,
        pipe_stdin: bool,
        cleanup_timeout: Duration,
        streams: CustomStreams,
    ) -> Result<Self, TrialFailure> {
        cmd.stdin(if pipe_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        #[cfg(unix)]
        let (stdout_reader_stream, stderr_reader_stream) = {
            let (out_r, out_stdio) = make_stream_pair(streams.stdout, stage, "stdout")?;
            let (err_r, err_stdio) = make_stream_pair(streams.stderr, stage, "stderr")?;
            cmd.stdout(out_stdio).stderr(err_stdio);
            (out_r, err_r)
        };
        #[cfg(not(unix))]
        let (custom_out_reader, custom_err_reader) = {
            let (out_r, out_w) = streams.stdout.unzip();
            let (err_r, err_w) = streams.stderr.unzip();
            cmd.stdout(out_w.map_or_else(Stdio::piped, Stdio::from))
                .stderr(err_w.map_or_else(Stdio::piped, Stdio::from));
            (out_r, err_r)
        };
        let spawn_res = cmd.spawn();
        // Drop any configured write-end descriptors retained on `cmd` so EOF
        // depends strictly on the child (and any external handle kept by a test).
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
        let child = spawn_res
            .map_err(|e| TrialFailure::HarnessError(format!("stage={stage} spawn failed: {e}")))?;

        // Own the child immediately so any pipe or thread-spawn failure below
        // kills and reaps it through Drop instead of leaving an orphan.
        let mut probe = Self {
            stage,
            child: Some(child),
            exited_status: None,
            last_reap_poll: Instant::now(),
            reap_failed: false,
            stdin: StdinLatch::Unlatched,
            stdout_rx: None,
            stdout_thread: None,
            stdout_cancel: None,
            stderr_state: Arc::new(Mutex::new(StderrCapture::default())),
            stderr_eof_rx: None,
            stderr_thread: None,
            stderr_cancel: None,
            stderr_snapshot: None,
            cleanup_timeout,
            last_stdout_line: None,
        };

        let stdin = {
            let child_ref = probe.child.as_mut().ok_or_else(|| {
                TrialFailure::HarnessError(format!("stage={stage} child missing"))
            })?;
            if pipe_stdin {
                StdinLatch::Open(child_ref.stdin.take().ok_or_else(|| {
                    TrialFailure::HarnessError(format!("stage={stage} stdin pipe missing"))
                })?)
            } else {
                StdinLatch::Unlatched
            }
        };
        probe.stdin = stdin;

        #[cfg(unix)]
        let stderr_drainer = {
            let cancel_sock = stderr_reader_stream.try_clone().map_err(|e| {
                TrialFailure::HarnessError(format!("stage={stage} clone stderr cancel socket: {e}"))
            })?;
            let cancel = ReaderCancel::with_socket(Arc::new(AtomicBool::new(false)), cancel_sock);
            spawn_stderr_drainer(
                stderr_reader_stream,
                Arc::clone(&probe.stderr_state),
                cancel,
            )
        }
        .map_err(|e| {
            TrialFailure::HarnessError(format!("stage={stage} spawn stderr drainer thread: {e}"))
        })?;
        #[cfg(not(unix))]
        let stderr_drainer = {
            let cancel = ReaderCancel::new(Arc::new(AtomicBool::new(false)));
            match custom_err_reader {
                Some(reader) => {
                    spawn_stderr_drainer(reader, Arc::clone(&probe.stderr_state), cancel)
                }
                None => {
                    let stderr = probe
                        .child
                        .as_mut()
                        .and_then(|c| c.stderr.take())
                        .ok_or_else(|| {
                            TrialFailure::HarnessError(format!("stage={stage} stderr pipe missing"))
                        })?;
                    spawn_stderr_drainer(stderr, Arc::clone(&probe.stderr_state), cancel)
                }
            }
        }
        .map_err(|e| {
            TrialFailure::HarnessError(format!("stage={stage} spawn stderr drainer thread: {e}"))
        })?;
        probe.stderr_eof_rx = Some(stderr_drainer.eof_rx);
        probe.stderr_thread = Some(stderr_drainer.thread);
        probe.stderr_cancel = Some(stderr_drainer.cancel);

        #[cfg(unix)]
        let stdout_reader = {
            let cancel_sock = stdout_reader_stream.try_clone().map_err(|e| {
                TrialFailure::HarnessError(format!("stage={stage} clone stdout cancel socket: {e}"))
            })?;
            let cancel = ReaderCancel::with_socket(Arc::new(AtomicBool::new(false)), cancel_sock);
            spawn_stdout_reader(stdout_reader_stream, cancel)
        }
        .map_err(|e| {
            TrialFailure::HarnessError(format!("stage={stage} spawn stdout reader thread: {e}"))
        })?;
        #[cfg(not(unix))]
        let stdout_reader = {
            let cancel = ReaderCancel::new(Arc::new(AtomicBool::new(false)));
            match custom_out_reader {
                Some(reader) => spawn_stdout_reader(reader, cancel),
                None => {
                    let stdout = probe
                        .child
                        .as_mut()
                        .and_then(|c| c.stdout.take())
                        .ok_or_else(|| {
                            TrialFailure::HarnessError(format!("stage={stage} stdout pipe missing"))
                        })?;
                    spawn_stdout_reader(stdout, cancel)
                }
            }
        }
        .map_err(|e| {
            TrialFailure::HarnessError(format!("stage={stage} spawn stdout reader thread: {e}"))
        })?;
        probe.stdout_rx = Some(stdout_reader.rx);
        probe.stdout_thread = Some(stdout_reader.thread);
        probe.stdout_cancel = Some(stdout_reader.cancel);

        Ok(probe)
    }

    fn is_alive(&self) -> bool {
        self.child.is_some() && !self.reap_failed
    }

    fn try_reap_now(&mut self) -> Result<Option<ExitStatus>, String> {
        if let Some((status, _)) = self.exited_status.take() {
            return Ok(Some(status));
        }
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        match child.try_wait() {
            Ok(Some(status)) => {
                self.child = None;
                Ok(Some(status))
            }
            Ok(None) => Ok(None),
            Err(e) => Err(format!("try_wait child: {e}")),
        }
    }

    fn try_reap_until(&mut self, deadline: Instant) -> Result<Option<ExitStatus>, String> {
        loop {
            if let Some(status) = self.try_reap_now()? {
                return Ok(Some(status));
            }
            if self.child.is_none() {
                return Ok(None);
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            thread::sleep(PROBE_WAIT_POLL.min(deadline.saturating_duration_since(now)));
        }
    }

    fn secondary_cleanup_budget(&self) -> Duration {
        POST_EOF_REAP_GRACE.min(self.cleanup_timeout)
    }

    fn cleanup_wait_budget(&self) -> Duration {
        if self.reap_failed {
            self.secondary_cleanup_budget()
        } else {
            self.cleanup_timeout
        }
    }

    fn thread_join_budget(&self) -> Duration {
        if self.reap_failed {
            self.secondary_cleanup_budget()
        } else {
            self.cleanup_timeout.max(POST_EOF_REAP_GRACE)
        }
    }

    fn kill_and_reap(&mut self, timeout: Duration) -> Result<ReapStatus, String> {
        let latch_released_early =
            self.stdin.is_released() && (self.child.is_some() || self.exited_status.is_some());
        if self.reap_failed {
            let err = format!("stage={} child reap already failed", self.stage);
            return if latch_released_early {
                Err(format!(
                    "{err}; stage={} stdin shutdown latch released before kill_and_reap",
                    self.stage
                ))
            } else {
                Err(err)
            };
        }
        let result = self.kill_and_reap_inner(timeout);
        if result.is_err() {
            self.reap_failed = true;
        }
        if latch_released_early {
            let latch_err = format!(
                "stage={} stdin shutdown latch released before kill_and_reap",
                self.stage
            );
            return match result {
                Ok(ReapStatus::Killed(status)) => Err(format!(
                    "{latch_err} (killed: {})",
                    format_exit_status(status)
                )),
                Ok(ReapStatus::AlreadyExited(status)) => Err(format!(
                    "{latch_err} (child exited: {})",
                    format_exit_status(status)
                )),
                Err(kill_err) => Err(format!("{kill_err}; {latch_err}")),
            };
        }
        result
    }

    fn classify_reaped_after_kill(status: ExitStatus) -> ReapStatus {
        #[cfg(unix)]
        let killed_by_sigkill = status.signal() == Some(9);
        #[cfg(not(unix))]
        let killed_by_sigkill = !status.success();
        if killed_by_sigkill {
            ReapStatus::Killed(status)
        } else {
            ReapStatus::AlreadyExited(status)
        }
    }

    fn kill_and_reap_inner(&mut self, timeout: Duration) -> Result<ReapStatus, String> {
        let pre_reap_err = match self.try_reap_now() {
            Ok(Some(status)) => return Ok(ReapStatus::AlreadyExited(status)),
            Ok(None) => None,
            Err(err) => Some(err),
        };
        let Some(child) = self.child.as_mut() else {
            return Err(pre_reap_err.unwrap_or_else(|| "child already reaped".to_owned()));
        };
        let kill_res = child.kill();
        if let Err(e) = kill_res {
            if let Ok(Some(status)) = self.try_reap_now() {
                return Ok(ReapStatus::AlreadyExited(status));
            }
            return match pre_reap_err {
                Some(pre) => Err(format!("{pre}; SIGKILL child: {e}")),
                None => Err(format!("SIGKILL child: {e}")),
            };
        }
        match self.try_reap_until(Instant::now() + timeout) {
            Ok(Some(status)) => Ok(Self::classify_reaped_after_kill(status)),
            Ok(None) => Err(match pre_reap_err {
                Some(pre) => format!(
                    "{pre}; child failed to reap within {} ms after SIGKILL",
                    timeout.as_millis()
                ),
                None => format!(
                    "child failed to reap within {} ms after SIGKILL",
                    timeout.as_millis()
                ),
            }),
            Err(err) => Err(match pre_reap_err {
                Some(pre) => format!("{pre}; {err}"),
                None => err,
            }),
        }
    }

    fn close_stdout_with_budget(&mut self, wait_budget: Duration) -> bool {
        if let Some(cancel) = self.stdout_cancel.take() {
            cancel.trigger();
        }
        self.stdout_rx = None;
        join_bounded(&mut self.stdout_thread, wait_budget)
    }

    fn close_stdout(&mut self) -> bool {
        let wait_budget = self.secondary_cleanup_budget();
        self.close_stdout_with_budget(wait_budget)
    }

    fn fail_stdout_open_after_exit(&mut self, waiting_for: &str) -> TrialFailure {
        let exit_info = self.exited_status.take().map_or_else(
            || "already reaped".to_owned(),
            |(s, _)| format_exit_status(s),
        );
        self.stdin.release();
        let stdout_joined = self.close_stdout();
        let reason = if stdout_joined {
            format!(
                "child exited while stdout remained open (waiting for {waiting_for} past {} ms cleanup)",
                self.cleanup_timeout.as_millis()
            )
        } else {
            format!(
                "child exited while stdout remained open (waiting for {waiting_for} past {} ms cleanup; stdout reader thread still blocked)",
                self.cleanup_timeout.as_millis()
            )
        };
        self.format_failure_secondary(&reason, &exit_info)
    }

    fn poll_child_exit(&mut self, now: Instant, waiting_for: &str) -> Result<(), TrialFailure> {
        if self.exited_status.is_some() {
            return Ok(());
        }
        self.last_reap_poll = now;
        match self.try_reap_now() {
            Ok(Some(status)) => {
                self.exited_status = Some((status, now));
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(err) => Err(self.fail_and_abort(
                &format!("try_wait while waiting for {waiting_for}: {err}"),
                false,
            )),
        }
    }

    fn next_line(
        &mut self,
        deadline: Instant,
        waiting_for: &str,
    ) -> Result<Option<String>, TrialFailure> {
        loop {
            if self.stdout_rx.is_none() {
                return Ok(None);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(
                    self.fail_and_abort(&format!("timed out waiting for {waiting_for}"), false)
                );
            }
            if self.exited_status.is_none()
                && now.saturating_duration_since(self.last_reap_poll) >= PROBE_IO_POLL
            {
                self.poll_child_exit(now, waiting_for)?;
            }
            let effective_deadline = match self.exited_status {
                Some((_, exited_at)) => deadline.min(exited_at + self.cleanup_timeout),
                None => deadline,
            };
            if now >= effective_deadline {
                return Err(self.fail_stdout_open_after_exit(waiting_for));
            }
            let slice_deadline = effective_deadline.min(now + PROBE_IO_POLL);
            let Some(rx) = self.stdout_rx.as_ref() else {
                return Ok(None);
            };
            match recv_raw_line(rx, slice_deadline) {
                Ok(Ok(line)) => {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        self.last_stdout_line = Some(trimmed.to_owned());
                    }
                    return Ok(Some(line));
                }
                Ok(Err(err)) => {
                    return Err(self.fail_and_abort(&format!("read stdout: {err}"), true));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.stdout_rx = None;
                    self.stdout_cancel = None;
                    if let Some(handle) = self.stdout_thread.take()
                        && handle.join().is_err()
                    {
                        return Err(self.fail_and_abort("stdout reader thread panicked", true));
                    }
                    return Ok(None);
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.poll_child_exit(Instant::now(), waiting_for)?;
                }
            }
        }
    }

    fn collect_stderr_with_budgets(
        &mut self,
        timeout: Duration,
        join_budget: Duration,
    ) -> &StderrCapture {
        let state = &self.stderr_state;
        let eof_rx = self.stderr_eof_rx.as_ref();
        let thread_slot = &mut self.stderr_thread;
        let cancel_slot = &mut self.stderr_cancel;
        self.stderr_snapshot.get_or_insert_with(|| {
            let Some(eof_rx) = eof_rx else {
                return state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
            };
            let status_err = match eof_rx.recv_timeout(timeout) {
                Ok(()) => {
                    *cancel_slot = None;
                    thread_slot
                        .take()
                        .and_then(|h| h.join().err())
                        .map(|_| "stderr drainer thread panicked".to_owned())
                }
                Err(RecvTimeoutError::Disconnected) => {
                    *cancel_slot = None;
                    let panicked = thread_slot.take().is_some_and(|h| h.join().is_err());
                    Some(if panicked {
                        "stderr drainer thread panicked".to_owned()
                    } else {
                        "stderr drainer disconnected before EOF".to_owned()
                    })
                }
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(cancel) = cancel_slot.take() {
                        cancel.trigger();
                    }
                    let joined = join_bounded(thread_slot, join_budget);
                    Some(if joined {
                        format!(
                            "stderr drainer did not reach EOF within {} ms",
                            timeout.as_millis()
                        )
                    } else {
                        format!(
                            "stderr drainer did not reach EOF within {} ms (stderr drainer thread still blocked)",
                            timeout.as_millis()
                        )
                    })
                }
            };
            let mut snap = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            if snap.read_error.is_none() {
                snap.read_error = status_err;
            }
            snap
        })
    }

    fn collect_stderr(&mut self) -> &StderrCapture {
        let timeout = self.cleanup_wait_budget();
        let join_budget = self.thread_join_budget();
        self.collect_stderr_with_budgets(timeout, join_budget)
    }

    fn finish_stderr(&mut self, exit_desc: &str) -> Result<u64, TrialFailure> {
        let (has_err, total_bytes) = {
            let cap = self.collect_stderr();
            (cap.read_error.is_some(), cap.total_bytes)
        };
        if has_err {
            return Err(self.format_failure("stderr cleanup failed", exit_desc));
        }
        Ok(total_bytes)
    }

    fn format_failure_with_stderr_budget(
        &mut self,
        reason: &str,
        exit_info: &str,
        wait_budget: Duration,
        join_budget: Duration,
    ) -> TrialFailure {
        let stderr_text = self
            .collect_stderr_with_budgets(wait_budget, join_budget)
            .format_for_diag();
        let last_line = self.last_stdout_line.as_deref().unwrap_or("<none>");
        let stage = self.stage;
        TrialFailure::HarnessError(format!(
            "stage={stage} {reason}; exit={exit_info}; last_stdout={last_line}; stderr={stderr_text}"
        ))
    }

    fn format_failure(&mut self, reason: &str, exit_info: &str) -> TrialFailure {
        let wait_budget = self.cleanup_wait_budget();
        let join_budget = self.thread_join_budget();
        self.format_failure_with_stderr_budget(reason, exit_info, wait_budget, join_budget)
    }

    fn format_failure_secondary(&mut self, reason: &str, exit_info: &str) -> TrialFailure {
        let secondary = self.secondary_cleanup_budget();
        self.format_failure_with_stderr_budget(reason, exit_info, secondary, secondary)
    }

    fn kill_for_diag(&mut self) -> String {
        match self.kill_and_reap(self.cleanup_timeout) {
            Ok(ReapStatus::AlreadyExited(status)) => format_exit_status(status),
            Ok(ReapStatus::Killed(status)) => format!("killed ({})", format_exit_status(status)),
            Err(err) => format!("kill/reap error ({err})"),
        }
    }

    fn fail_and_abort(&mut self, reason: &str, allow_exit_grace: bool) -> TrialFailure {
        if allow_exit_grace {
            // Cancel stdout reader and drop receiver first so an exiting child
            // blocked on a full stream / bounded sync_channel gets EPIPE instead
            // of stalling across the exit-grace window. Keep stdin open until
            // after reap or kill so a latched child does not wake for normal exit.
            if let Some(cancel) = self.stdout_cancel.take() {
                cancel.trigger();
            }
            self.stdout_rx = None;
        }
        let exit_info = if let Some((status, _)) = self.exited_status.take() {
            format_exit_status(status)
        } else if self.is_alive() {
            if allow_exit_grace {
                match self.try_reap_until(Instant::now() + POST_EOF_REAP_GRACE) {
                    Ok(Some(status)) => format_exit_status(status),
                    Ok(None) => self.kill_for_diag(),
                    Err(err) => {
                        let _ = self.kill_and_reap(self.cleanup_timeout);
                        format!("try_wait error ({err})")
                    }
                }
            } else {
                self.kill_for_diag()
            }
        } else if self.reap_failed {
            "reap-failed".to_owned()
        } else {
            "already reaped".to_owned()
        };
        self.stdin.release();
        self.fail_after_close_stdout(reason, &exit_info)
    }

    fn reap_after_eof(&mut self, deadline: Instant) -> Result<EofExit, String> {
        let now = Instant::now();
        let wait_cap = deadline
            .saturating_duration_since(now)
            .max(POST_EOF_REAP_GRACE)
            .min(self.cleanup_timeout);
        let res = match self.try_reap_until(now + wait_cap) {
            Ok(Some(status)) => Ok(EofExit::Exited(status)),
            Ok(None) => match self.kill_and_reap(self.cleanup_timeout) {
                Ok(ReapStatus::AlreadyExited(status)) => Ok(EofExit::Exited(status)),
                Ok(ReapStatus::Killed(status)) => Ok(EofExit::TimedOutKilled {
                    status,
                    waited_ms: wait_cap.as_millis(),
                }),
                Err(err) => Err(err),
            },
            Err(err) => {
                let _ = self.kill_and_reap(self.cleanup_timeout);
                Err(err)
            }
        };
        self.stdin.release();
        res
    }

    fn diagnose_unexpected_eof(&mut self, waiting_for: &str, deadline: Instant) -> TrialFailure {
        match self.reap_after_eof(deadline) {
            Ok(EofExit::Exited(status)) => self.format_failure_secondary(
                &format!("child exited before announcing {waiting_for}"),
                &format_exit_status(status),
            ),
            Ok(EofExit::TimedOutKilled { status, waited_ms }) => self.format_failure_secondary(
                &format!(
                    "child closed stdout before announcing {waiting_for} while still running; killed after {waited_ms} ms wait"
                ),
                &format!("killed ({})", format_exit_status(status)),
            ),
            Err(err) => self.format_failure_secondary(
                &format!("child closed stdout before announcing {waiting_for}; wait failed: {err}"),
                "reap-error",
            ),
        }
    }

    fn fail_after_close_stdout(&mut self, reason: &str, exit_info: &str) -> TrialFailure {
        if self.close_stdout() {
            self.format_failure_secondary(reason, exit_info)
        } else {
            self.format_failure_secondary(
                &format!("{reason} (stdout reader thread still blocked)"),
                exit_info,
            )
        }
    }

    fn kill_for_protocol(&mut self, marker: &str) -> Result<u64, TrialFailure> {
        let kill_res = self.kill_and_reap(self.cleanup_timeout);
        self.stdin.release();
        let status = match kill_res {
            Ok(ReapStatus::Killed(status)) => status,
            Ok(ReapStatus::AlreadyExited(status)) => {
                return Err(self.fail_after_close_stdout(
                    &format!(
                        "child did not die of SIGKILL: {}",
                        format_exit_status(status)
                    ),
                    "sigkill-check-failed",
                ));
            }
            Err(err) => {
                return Err(self.fail_after_close_stdout(&err, "sigkill-check-failed"));
            }
        };
        let exit_desc = format!("killed ({})", format_exit_status(status));
        let drain_deadline = Instant::now() + self.cleanup_timeout;
        while let Some(rx) = self.stdout_rx.as_ref() {
            match recv_raw_line(rx, drain_deadline) {
                Ok(Ok(line)) => {
                    let raw = strip_line_ending(&line);
                    self.last_stdout_line = Some(raw.to_owned());
                    return Err(self.fail_after_close_stdout(
                        &format!("unexpected post-{marker} stdout line `{raw}`"),
                        &exit_desc,
                    ));
                }
                Ok(Err(err)) => {
                    return Err(self.fail_after_close_stdout(
                        &format!("read stdout after kill: {err}"),
                        &exit_desc,
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.stdout_rx = None;
                    self.stdout_cancel = None;
                    if let Some(handle) = self.stdout_thread.take()
                        && handle.join().is_err()
                    {
                        return Err(self.format_failure_secondary(
                            "stdout reader thread panicked",
                            &exit_desc,
                        ));
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    let joined = self.close_stdout();
                    let reason = if joined {
                        format!(
                            "stdout did not reach EOF within {} ms after kill",
                            self.cleanup_timeout.as_millis()
                        )
                    } else {
                        format!(
                            "stdout did not reach EOF within {} ms after kill (stdout reader thread still blocked)",
                            self.cleanup_timeout.as_millis()
                        )
                    };
                    return Err(self.format_failure_secondary(&reason, &exit_desc));
                }
            }
        }
        self.finish_stderr(&exit_desc)
    }

    fn teardown_on_drop(&mut self) -> Option<Result<ReapStatus, String>> {
        let kill_res = if self.is_alive() {
            Some(self.kill_and_reap(self.cleanup_timeout))
        } else {
            None
        };
        self.stdin.release();
        let drop_budget = self.secondary_cleanup_budget();
        let _ = self.close_stdout_with_budget(drop_budget);
        if self.stderr_snapshot.is_none() {
            let _ = self.collect_stderr_with_budgets(drop_budget, drop_budget);
        }
        kill_res
    }
}

impl Drop for ProbeChild {
    fn drop(&mut self) {
        let _ = self.teardown_on_drop();
    }
}

fn strip_line_ending(line: &str) -> &str {
    let without_lf = line.strip_suffix('\n').unwrap_or(line);
    without_lf.strip_suffix('\r').unwrap_or(without_lf)
}

fn is_libtest_preamble(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty()
        || trimmed == "running 1 test"
        || trimmed == "test ledger_kill_probe_child ..."
}

fn parse_strict_u64(token: &str) -> Option<u64> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse::<u64>().ok()
}

fn is_valid_blake3_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse_recovery_report(label: &str) -> Option<RecoveryReport> {
    match label {
        "clean" => Some(RecoveryReport::Clean),
        "rolled-back-incomplete-txn" => Some(RecoveryReport::RolledBackIncompleteTxn),
        "replayed-log" => Some(RecoveryReport::ReplayedLog),
        _ => None,
    }
}

fn parse_begin_line(raw: &str) -> Result<Option<u64>, String> {
    if raw == "B" {
        return Err("malformed B marker (missing txn index)".to_owned());
    }
    let Some(rest) = raw.strip_prefix("B ") else {
        return Ok(None);
    };
    parse_strict_u64(rest)
        .map(Some)
        .ok_or_else(|| format!("malformed B marker `{raw}`"))
}

fn parse_ack_line(raw: &str) -> Result<Option<u64>, String> {
    if raw == "C" {
        return Err("malformed C acknowledgement (missing txn index)".to_owned());
    }
    let Some(rest) = raw.strip_prefix("C ") else {
        return Ok(None);
    };
    parse_strict_u64(rest)
        .map(Some)
        .ok_or_else(|| format!("malformed C acknowledgement `{raw}`"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrialOutcome {
    seed: u64,
    kill_point: KillPoint,
    last_acked_a: u64,
    recovered_m: u64,
    recovery_report: RecoveryReport,
    integrity_clean: bool,
    final_chain_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TrialFailure {
    PartialTransaction {
        txn_idx: u64,
        present_rows: u32,
        expected_rows: u32,
    },
    NonPrefixGap {
        missing_before: u64,
        present_at: u64,
    },
    PrefixOutOfRange {
        last_acked_a: u64,
        recovered_m: u64,
        phase: KillPhase,
    },
    ChainMismatch {
        txn_idx: u64,
        detail: String,
    },
    RowMismatch {
        txn_idx: u64,
        row_idx: u32,
    },
    IntegrityNotClean {
        detail: String,
    },
    RecoveryInconsistent {
        report: RecoveryReport,
        last_acked_a: u64,
        recovered_m: u64,
    },
    HarnessError(String),
}

#[allow(clippy::too_many_arguments)]
fn verify_prefix_and_chain(
    ledger: &FsqliteLedger,
    seed: u64,
    n_txns: u64,
    k_rows: u32,
    last_acked_a: u64,
    phase: KillPhase,
    plant: PlantMode,
    skip_chain_check: bool,
) -> Result<u64, TrialFailure> {
    let mut recovered_m: u64 = 0;
    let mut saw_absent = false;
    let mut running_chain = zero_chain();

    for txn_idx in 1..=n_txns {
        let mut present_rows: Vec<Vec<u8>> = Vec::with_capacity(k_rows as usize);
        let mut row_count: u32 = 0;
        for r in 0..k_rows {
            let got = ledger
                .get_committed(table_for_row(r), &row_key(seed, txn_idx, r))
                .map_err(|e| TrialFailure::HarnessError(format!("get t{txn_idx} r{r}: {e}")))?;
            if let Some(bytes) = got {
                row_count += 1;
                present_rows.push(bytes);
            }
        }
        let chain_entry = ledger
            .get_committed(TableId::Meta, &chain_key(seed, txn_idx))
            .map_err(|e| TrialFailure::HarnessError(format!("get chain t{txn_idx}: {e}")))?;

        if row_count == 0 && chain_entry.is_none() {
            saw_absent = true;
            continue;
        }

        if saw_absent {
            return Err(TrialFailure::NonPrefixGap {
                missing_before: recovered_m + 1,
                present_at: txn_idx,
            });
        }

        if row_count != k_rows || chain_entry.is_none() {
            return Err(TrialFailure::PartialTransaction {
                txn_idx,
                present_rows: row_count,
                expected_rows: k_rows,
            });
        }

        // Complete transaction present: check deterministic payload & chain when enabled.
        if !skip_chain_check {
            let slices: Vec<&[u8]> = present_rows.iter().map(Vec::as_slice).collect();
            let recomputed = chain_step(running_chain, &slices);
            let stored_raw = chain_entry.as_deref().unwrap_or(&[]);
            if stored_raw.len() != 32 {
                return Err(TrialFailure::ChainMismatch {
                    txn_idx,
                    detail: format!("stored chain digest length {} != 32", stored_raw.len()),
                });
            }
            if stored_raw != recomputed.as_bytes() {
                return Err(TrialFailure::ChainMismatch {
                    txn_idx,
                    detail: format!(
                        "stored chain {} disagreed with recomputed {} from read rows",
                        Blake3::from_bytes(stored_raw.try_into().unwrap_or([0u8; 32])).to_hex(),
                        recomputed.to_hex()
                    ),
                });
            }

            if plant == PlantMode::None {
                for (r_idx, got_bytes) in present_rows.iter().enumerate() {
                    let expected = row_value(seed, txn_idx, r_idx as u32);
                    if got_bytes.as_slice() != expected.as_slice() {
                        return Err(TrialFailure::RowMismatch {
                            txn_idx,
                            row_idx: r_idx as u32,
                        });
                    }
                }
            }

            running_chain = recomputed;
        }

        recovered_m = txn_idx;
    }

    // Verify prefix bound m in {a, a + 1} and exact phase correspondence.
    let valid_m = match phase {
        KillPhase::BeforeBegin | KillPhase::InsideAfterPut { .. } => recovered_m == last_acked_a,
        KillPhase::AfterCommitBeforeAck => recovered_m == last_acked_a + 1,
    };
    if !valid_m {
        return Err(TrialFailure::PrefixOutOfRange {
            last_acked_a,
            recovered_m,
            phase,
        });
    }

    if !skip_chain_check && recovered_m > 0 {
        let head_raw = ledger
            .get_committed(TableId::Meta, CHAIN_HEAD_KEY)
            .map_err(|e| TrialFailure::HarnessError(format!("read chain head: {e}")))?
            .ok_or_else(|| TrialFailure::ChainMismatch {
                txn_idx: recovered_m,
                detail: "missing CHAIN_HEAD_KEY after non-empty recovery".to_owned(),
            })?;
        let Some((head_idx, head_digest)) = decode_chain_head(&head_raw) else {
            return Err(TrialFailure::ChainMismatch {
                txn_idx: recovered_m,
                detail: "malformed CHAIN_HEAD_KEY bytes".to_owned(),
            });
        };
        if head_idx != recovered_m || head_digest != running_chain {
            return Err(TrialFailure::ChainMismatch {
                txn_idx: recovered_m,
                detail: format!(
                    "CHAIN_HEAD_KEY ({head_idx}, {}) != ({recovered_m}, {})",
                    head_digest.to_hex(),
                    running_chain.to_hex()
                ),
            });
        }
    }

    Ok(recovered_m)
}

fn spawn_recover_kill_until_latched(
    stage: &'static str,
    cmd: &mut Command,
    timeout: Duration,
    cleanup_timeout: Duration,
    streams: CustomStreams,
) -> Result<(ProbeChild, RecoveryReport), TrialFailure> {
    let mut child = ProbeChild::spawn(stage, cmd, true, cleanup_timeout, streams)?;
    let deadline = Instant::now() + timeout;
    while let Some(line) = child.next_line(deadline, "AT_RECOVER")? {
        let raw = strip_line_ending(&line);
        if is_libtest_preamble(raw) {
            continue;
        }
        if raw == "AT_RECOVER" {
            return Err(child.fail_and_abort("invalid AT_RECOVER report ``", false));
        }
        if let Some(rest) = raw.strip_prefix("AT_RECOVER ") {
            let Some(report) = parse_recovery_report(rest) else {
                return Err(
                    child.fail_and_abort(&format!("invalid AT_RECOVER report `{rest}`"), false)
                );
            };
            return Ok((child, report));
        }
        return Err(child.fail_and_abort(
            &format!("unexpected recover-kill stdout line `{raw}`"),
            !raw.starts_with("AT_RECOVER"),
        ));
    }
    Err(child.diagnose_unexpected_eof("AT_RECOVER", deadline))
}

fn kill_recovery_child_with_options(
    cmd: &mut Command,
    timeout: Duration,
    cleanup_timeout: Duration,
    streams: CustomStreams,
) -> Result<(RecoveryReport, u64), TrialFailure> {
    let (mut child, report) =
        spawn_recover_kill_until_latched("recover-kill", cmd, timeout, cleanup_timeout, streams)?;
    let stderr_bytes = child.kill_for_protocol("AT_RECOVER")?;
    Ok((report, stderr_bytes))
}

fn kill_recovery_child_with(
    cmd: &mut Command,
    timeout: Duration,
) -> Result<(RecoveryReport, u64), TrialFailure> {
    kill_recovery_child_with_options(
        cmd,
        timeout,
        PROBE_CLEANUP_TIMEOUT,
        CustomStreams::default(),
    )
}

fn spawn_run_kill_until_latched(
    stage: &'static str,
    cmd: &mut Command,
    seed: u64,
    expected_kp: KillPoint,
    timeout: Duration,
    cleanup_timeout: Duration,
    streams: CustomStreams,
) -> Result<(ProbeChild, u64), TrialFailure> {
    let mut child = ProbeChild::spawn(stage, cmd, true, cleanup_timeout, streams)?;
    let deadline = Instant::now() + timeout;
    let expected_ann = format!("{} {}", expected_kp.txn_idx, expected_kp.phase.label());
    let expected_acks = expected_kp.txn_idx.saturating_sub(1);
    let mut last_begun: u64 = 0;
    let mut last_acked_a: u64 = 0;
    let mut saw_protocol = false;

    while let Some(line) = child.next_line(deadline, "AT_KILL")? {
        let raw = strip_line_ending(&line);
        if !saw_protocol && is_libtest_preamble(raw) {
            continue;
        }
        match parse_begin_line(raw) {
            Ok(Some(idx)) => {
                saw_protocol = true;
                let expected_begin = last_acked_a + 1;
                if idx != expected_begin || last_begun >= idx || idx > expected_kp.txn_idx {
                    return Err(child.fail_and_abort(
                        &format!(
                            "seed {seed} out-of-order B marker: expected {expected_begin} (max {}), got {idx} after B {last_begun}/C {last_acked_a}",
                            expected_kp.txn_idx
                        ),
                        true,
                    ));
                }
                last_begun = idx;
                continue;
            }
            Err(err) => return Err(child.fail_and_abort(&err, true)),
            Ok(None) => {}
        }
        match parse_ack_line(raw) {
            Ok(Some(idx)) => {
                saw_protocol = true;
                if idx != last_acked_a + 1 {
                    return Err(child.fail_and_abort(
                        &format!(
                            "seed {seed} non-monotonic C acknowledgement: expected {}, got {idx}",
                            last_acked_a + 1
                        ),
                        true,
                    ));
                }
                if idx > expected_acks {
                    return Err(child.fail_and_abort(
                        &format!(
                            "seed {seed} unexpected C acknowledgement {idx} past expected {expected_acks} before AT_KILL"
                        ),
                        true,
                    ));
                }
                if last_begun != idx {
                    return Err(child.fail_and_abort(
                        &format!(
                            "seed {seed} missing B {idx} marker before C {idx} acknowledgement (last B {last_begun})"
                        ),
                        true,
                    ));
                }
                last_acked_a = idx;
                continue;
            }
            Err(err) => return Err(child.fail_and_abort(&err, true)),
            Ok(None) => {}
        }
        if raw == "AT_KILL" {
            return Err(child.fail_and_abort(
                &format!(
                    "seed {seed} kill announcement mismatch: expected `{expected_ann}`, got ``"
                ),
                false,
            ));
        }
        if let Some(rest) = raw.strip_prefix("AT_KILL ") {
            if rest != expected_ann {
                return Err(child.fail_and_abort(
                    &format!(
                        "seed {seed} kill announcement mismatch: expected `{expected_ann}`, got `{rest}`"
                    ),
                    false,
                ));
            }
            if last_acked_a != expected_acks {
                return Err(child.fail_and_abort(
                    &format!(
                        "seed {seed} missing C acknowledgements before AT_KILL: expected {expected_acks}, got {last_acked_a}"
                    ),
                    false,
                ));
            }
            if last_begun != expected_kp.txn_idx {
                return Err(child.fail_and_abort(
                    &format!(
                        "seed {seed} missing B {} marker before AT_KILL (last B {last_begun})",
                        expected_kp.txn_idx
                    ),
                    false,
                ));
            }
            return Ok((child, last_acked_a));
        }
        return Err(child.fail_and_abort(
            &format!("seed {seed} unexpected run-kill stdout line `{raw}`"),
            !raw.starts_with("AT_KILL"),
        ));
    }
    Err(child.diagnose_unexpected_eof("AT_KILL", deadline))
}

fn run_kill_child_with_options(
    cmd: &mut Command,
    seed: u64,
    expected_kp: KillPoint,
    timeout: Duration,
    cleanup_timeout: Duration,
    streams: CustomStreams,
) -> Result<(u64, u64), TrialFailure> {
    let (mut child, last_acked_a) = spawn_run_kill_until_latched(
        "run-kill",
        cmd,
        seed,
        expected_kp,
        timeout,
        cleanup_timeout,
        streams,
    )?;
    let stderr_bytes = child.kill_for_protocol("AT_KILL")?;
    Ok((last_acked_a, stderr_bytes))
}

fn run_kill_child(
    cmd: &mut Command,
    seed: u64,
    expected_kp: KillPoint,
    timeout: Duration,
) -> Result<(u64, u64), TrialFailure> {
    run_kill_child_with_options(
        cmd,
        seed,
        expected_kp,
        timeout,
        PROBE_CLEANUP_TIMEOUT,
        CustomStreams::default(),
    )
}

fn run_done_child_with_options(
    stage: &'static str,
    cmd: &mut Command,
    timeout: Duration,
    cleanup_timeout: Duration,
    streams: CustomStreams,
) -> Result<(String, u64), TrialFailure> {
    let mut child = ProbeChild::spawn(stage, cmd, false, cleanup_timeout, streams)?;
    let deadline = Instant::now() + timeout;
    let mut done_hex: Option<String> = None;

    loop {
        let waiting = if done_hex.is_some() {
            "stdout EOF after DONE"
        } else {
            "DONE"
        };
        let Some(line) = child.next_line(deadline, waiting)? else {
            break;
        };
        let raw = strip_line_ending(&line);
        if let Some(prev) = &done_hex {
            let msg = if raw == "DONE" {
                format!("duplicate DONE marker `` after `{prev}`")
            } else if let Some(hex) = raw.strip_prefix("DONE ") {
                format!("duplicate DONE marker `{hex}` after `{prev}`")
            } else {
                format!("unexpected post-DONE stdout line `{raw}`")
            };
            return Err(child.fail_and_abort(&msg, true));
        }
        if is_libtest_preamble(raw) {
            continue;
        }
        if raw == "DONE" {
            return Err(child.fail_and_abort(
                "malformed DONE marker `DONE` (expected 64 lowercase hex chars)",
                true,
            ));
        }
        if let Some(hex) = raw.strip_prefix("DONE ") {
            if !is_valid_blake3_hex(hex) {
                return Err(child.fail_and_abort(
                    &format!("malformed DONE marker `{raw}` (expected 64 lowercase hex chars)"),
                    true,
                ));
            }
            done_hex = Some(hex.to_owned());
            continue;
        }
        return Err(child.fail_and_abort(&format!("unexpected {stage} stdout line `{raw}`"), true));
    }

    match child.reap_after_eof(deadline) {
        Ok(EofExit::Exited(status)) if status.success() => {
            let exit_desc = format_exit_status(status);
            let stderr_bytes = child.finish_stderr(&exit_desc)?;
            let Some(hex) = done_hex else {
                return Err(
                    child.format_failure("child exited 0 without emitting DONE", &exit_desc)
                );
            };
            Ok((hex, stderr_bytes))
        }
        Ok(EofExit::Exited(status)) => {
            Err(child
                .format_failure_secondary("child exited non-zero", &format_exit_status(status)))
        }
        Ok(EofExit::TimedOutKilled { status, waited_ms }) => Err(child.format_failure_secondary(
            &format!("child closed stdout while still running; killed after {waited_ms} ms wait"),
            &format!("killed ({})", format_exit_status(status)),
        )),
        Err(err) => {
            Err(child.format_failure_secondary(&format!("wait child failed: {err}"), "reap-error"))
        }
    }
}

fn run_done_child(
    stage: &'static str,
    cmd: &mut Command,
    timeout: Duration,
) -> Result<(String, u64), TrialFailure> {
    run_done_child_with_options(
        stage,
        cmd,
        timeout,
        PROBE_CLEANUP_TIMEOUT,
        CustomStreams::default(),
    )
}

fn open_existing_m0(path: &Path) -> Result<FsqliteLedger, LedgerRefusal> {
    FsqliteLedger::open(
        path,
        SchemaVersion::M0,
        OpenOptions::default().with_create_if_missing(false),
    )
}

fn verify_uninterrupted_ledger(
    db: &Path,
    seed: u64,
    n_txns: u64,
    k_rows: u32,
    done_hex: &str,
    plant: PlantMode,
) -> Result<(), TrialFailure> {
    let reopened = open_existing_m0(db).map_err(|e| {
        TrialFailure::HarnessError(format!("reopen uninterrupted ledger failed: {e}"))
    })?;
    let integrity = reopened
        .integrity_check()
        .map_err(|e| TrialFailure::IntegrityNotClean {
            detail: format!("uninterrupted integrity_check error: {e}"),
        })?;
    if !integrity.is_clean() {
        return Err(TrialFailure::IntegrityNotClean {
            detail: format!("uninterrupted integrity_check not clean: {integrity:?}"),
        });
    }

    let verified_m = verify_prefix_and_chain(
        &reopened,
        seed,
        n_txns,
        k_rows,
        n_txns,
        KillPhase::BeforeBegin,
        plant,
        false,
    )?;
    if verified_m != n_txns {
        return Err(TrialFailure::PrefixOutOfRange {
            last_acked_a: n_txns,
            recovered_m: verified_m,
            phase: KillPhase::BeforeBegin,
        });
    }

    let head_raw = reopened
        .get_committed(TableId::Meta, CHAIN_HEAD_KEY)
        .map_err(|e| TrialFailure::HarnessError(format!("read uninterrupted head: {e}")))?
        .ok_or_else(|| TrialFailure::ChainMismatch {
            txn_idx: n_txns,
            detail: "missing CHAIN_HEAD_KEY in uninterrupted ledger".to_owned(),
        })?;
    let Some((head_idx, head_digest)) = decode_chain_head(&head_raw) else {
        return Err(TrialFailure::ChainMismatch {
            txn_idx: n_txns,
            detail: "malformed CHAIN_HEAD_KEY bytes in uninterrupted ledger".to_owned(),
        });
    };
    let head_hex = head_digest.to_hex();
    if head_idx != n_txns || head_hex != done_hex {
        return Err(TrialFailure::ChainMismatch {
            txn_idx: n_txns,
            detail: format!(
                "uninterrupted CHAIN_HEAD_KEY ({head_idx}, {head_hex}) != ({n_txns}, {done_hex})"
            ),
        });
    }

    if plant == PlantMode::None {
        let expected_ref = reference_chain_digest(seed, n_txns, k_rows).to_hex();
        if done_hex != expected_ref {
            return Err(TrialFailure::ChainMismatch {
                txn_idx: n_txns,
                detail: format!("uninterrupted DONE {done_hex} != reference {expected_ref}"),
            });
        }
    }

    Ok(())
}

struct TrialConfig<'a> {
    seed: u64,
    n_txns: u64,
    k_rows: u32,
    plant: PlantMode,
    skip_chain_check: bool,
    kill_during_recovery: bool,
    run_resume: bool,
    extra_env: &'a [(&'a str, &'a str)],
    timeout: Duration,
}

fn run_single_trial_with_config(
    cfg: &TrialConfig<'_>,
) -> Result<(TrialOutcome, [u64; 3]), TrialFailure> {
    let seed = cfg.seed;
    let n_txns = cfg.n_txns;
    let k_rows = cfg.k_rows;
    let plant = cfg.plant;
    let skip_chain_check = cfg.skip_chain_check;
    let dir = scratch_dir(&format!("s{seed}-{}", plant.as_arg()));
    let db = dir.join("ledger.db");
    let expected_kp = kill_point_for_seed(seed, n_txns, k_rows);

    // Steps 1-3: spawn child, read pipe until AT_KILL, SIGKILL immediately, verify clean EOF.
    let mut run_cmd = probe_mode_command(
        &db,
        seed,
        n_txns,
        k_rows,
        "run-kill",
        &["--plant", plant.as_arg()],
        cfg.extra_env,
    );
    let (last_acked_a, run_kill_stderr) =
        run_kill_child(&mut run_cmd, seed, expected_kp, cfg.timeout)?;

    // Step 6 (seeds 90..=99): kill a second child during recovery before parent reopens.
    let (recover_kill_report, recover_kill_stderr) = if cfg.kill_during_recovery {
        let mut recover_cmd = probe_mode_command(
            &db,
            seed,
            n_txns,
            k_rows,
            "recover-kill",
            &[],
            cfg.extra_env,
        );
        let (report, stderr_bytes) = kill_recovery_child_with(&mut recover_cmd, cfg.timeout)?;
        (Some(report), stderr_bytes)
    } else {
        (None, 0)
    };

    // Step 4: reopen in parent and check assertions 4a, 4b, 4c.
    let reopened = open_existing_m0(&db)
        .map_err(|e| TrialFailure::HarnessError(format!("reopen after kill failed: {e}")))?;
    let recovery_report = reopened.recovered();
    let integrity = reopened
        .integrity_check()
        .map_err(|e| TrialFailure::IntegrityNotClean {
            detail: format!("integrity_check error: {e}"),
        })?;
    if !integrity.is_clean() {
        return Err(TrialFailure::IntegrityNotClean {
            detail: format!("{integrity:?}"),
        });
    }

    let recovered_m = verify_prefix_and_chain(
        &reopened,
        seed,
        n_txns,
        k_rows,
        last_acked_a,
        expected_kp.phase,
        plant,
        skip_chain_check,
    )?;

    // Assertion 4c: recovery report consistency with observed prefix (both
    // the killed recovery probe when present and the parent reopen).
    for report in recover_kill_report
        .into_iter()
        .chain(std::iter::once(recovery_report))
    {
        if recovered_m == last_acked_a + 1 && report == RecoveryReport::RolledBackIncompleteTxn {
            return Err(TrialFailure::RecoveryInconsistent {
                report,
                last_acked_a,
                recovered_m,
            });
        }
    }

    drop(reopened);

    if !cfg.run_resume {
        return Ok((
            TrialOutcome {
                seed,
                kill_point: expected_kp,
                last_acked_a,
                recovered_m,
                recovery_report,
                integrity_clean: true,
                final_chain_hex: String::new(),
            },
            [run_kill_stderr, recover_kill_stderr, 0],
        ));
    }

    // Step 5: resume at m + 1 through N uninterrupted and verify final chain == reference.
    let start_from_s = (recovered_m + 1).to_string();
    let mut resume_cmd = probe_mode_command(
        &db,
        seed,
        n_txns,
        k_rows,
        "resume",
        &["--start-from", &start_from_s, "--plant", plant.as_arg()],
        cfg.extra_env,
    );
    let (final_hex, resume_stderr) = run_done_child("resume", &mut resume_cmd, cfg.timeout)?;

    let final_ledger = open_existing_m0(&db)
        .map_err(|e| TrialFailure::HarnessError(format!("reopen final ledger: {e}")))?;
    let final_integrity =
        final_ledger
            .integrity_check()
            .map_err(|e| TrialFailure::IntegrityNotClean {
                detail: format!("final integrity_check error: {e}"),
            })?;
    if !final_integrity.is_clean() {
        return Err(TrialFailure::IntegrityNotClean {
            detail: format!("final integrity_check not clean: {final_integrity:?}"),
        });
    }

    let final_m = verify_prefix_and_chain(
        &final_ledger,
        seed,
        n_txns,
        k_rows,
        n_txns,
        KillPhase::BeforeBegin,
        plant,
        skip_chain_check,
    )?;
    if final_m != n_txns {
        return Err(TrialFailure::PrefixOutOfRange {
            last_acked_a: n_txns,
            recovered_m: final_m,
            phase: KillPhase::BeforeBegin,
        });
    }

    if !skip_chain_check {
        let expected_ref = reference_chain_digest(seed, n_txns, k_rows).to_hex();
        if final_hex != expected_ref {
            return Err(TrialFailure::ChainMismatch {
                txn_idx: n_txns,
                detail: format!("resumed final chain {final_hex} != reference {expected_ref}"),
            });
        }
    }

    Ok((
        TrialOutcome {
            seed,
            kill_point: expected_kp,
            last_acked_a,
            recovered_m,
            recovery_report,
            integrity_clean: true,
            final_chain_hex: final_hex,
        },
        [run_kill_stderr, recover_kill_stderr, resume_stderr],
    ))
}

fn run_single_trial(
    seed: u64,
    n_txns: u64,
    k_rows: u32,
    plant: PlantMode,
    skip_chain_check: bool,
    kill_during_recovery: bool,
    run_resume: bool,
) -> Result<TrialOutcome, TrialFailure> {
    let cfg = TrialConfig {
        seed,
        n_txns,
        k_rows,
        plant,
        skip_chain_check,
        kill_during_recovery,
        run_resume,
        extra_env: &[],
        timeout: PROBE_CHILD_TIMEOUT,
    };
    run_single_trial_with_config(&cfg).map(|(out, _)| out)
}

fn evaluate_split_writer_seeds<F>(
    seeds: std::ops::Range<u64>,
    n_txns: u64,
    k_rows: u32,
    mut run_seed: F,
) -> Result<(u64, u64, u32), String>
where
    F: FnMut(u64) -> Result<TrialOutcome, TrialFailure>,
{
    let half = (k_rows / 2).max(1);
    for seed in seeds {
        let kp = kill_point_for_seed(seed, n_txns, k_rows);
        let in_split_window =
            matches!(kp.phase, KillPhase::InsideAfterPut { put_count } if put_count >= half);
        match run_seed(seed) {
            Ok(_) => {}
            Err(TrialFailure::PartialTransaction {
                txn_idx,
                present_rows,
                expected_rows,
            }) => {
                if !in_split_window
                    || txn_idx != kp.txn_idx
                    || present_rows != half
                    || expected_rows != k_rows
                {
                    return Err(format!(
                        "split-writer control saw unintended partial transaction at seed {seed}: got txn={txn_idx} rows={present_rows}/{expected_rows}, expected split at kp={kp:?} with {half}/{k_rows} rows"
                    ));
                }
                // BD-009 AC3 requires catching a k/2 partial transaction in at least one of
                // seeds 0..99 (and failing only if none of the 100 catches). Stop at the first
                // caught trial (seed 0 trips at txn 34) instead of burning ~530 s on the
                // remaining 99 seeds after the negative control has already tripped.
                return Ok((seed, txn_idx, present_rows));
            }
            Err(TrialFailure::HarnessError(detail)) => {
                return Err(format!(
                    "split-writer control aborted on harness/protocol failure at seed {seed} (not credited as a catch): {detail}"
                ));
            }
            Err(other) => {
                return Err(format!(
                    "split-writer control aborted on unexpected non-split failure at seed {seed} (not credited as a catch): {other:?}"
                ));
            }
        }
    }
    Err(
        "negative control FAILED: --plant split-writer must leave a k/2 partial transaction in at least one of 100 trials"
            .to_owned(),
    )
}

mod ledger {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn symlink_writer_refused_across_processes() {
        use std::os::unix::fs::symlink;

        let dir = scratch_dir("writer-file-alias");
        let db = dir.join("ledger.db");
        let alias = dir.join("alias.db");
        drop(
            FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default())
                .expect("create ledger"),
        );
        symlink("ledger.db", &alias).expect("create relative file symlink");
        let busy_timeout = Duration::from_millis(200);
        let mut ledger = FsqliteLedger::open(
            &alias,
            SchemaVersion::M0,
            OpenOptions::default()
                .with_create_if_missing(false)
                .with_busy_timeout(busy_timeout),
        )
        .expect("open alias before the child holds a transaction");

        // Reuse the crash probe's real writer and pause protocol. With one row
        // and one transaction, this phase holds an uncommitted writer lock.
        let (seed, kp) = first_inside_txn_seed();
        let mut cmd = probe_mode_command(&db, seed, 1, 1, "run-kill", &[], &[]);
        let (mut child, last_acked_a) = spawn_run_kill_until_latched(
            "symlink-pause",
            &mut cmd,
            seed,
            kp,
            Duration::from_secs(15),
            PROBE_CLEANUP_TIMEOUT,
            CustomStreams::default(),
        )
        .expect("writer must reach its pause within the timeout");
        assert_eq!(last_acked_a, 0);

        let started = Instant::now();
        let refusal = match ledger.begin() {
            Err(refusal) => refusal,
            Ok(txn) => {
                drop(txn);
                let diag = child.fail_and_abort(
                    "file alias must not bypass another process's writer lock",
                    false,
                );
                panic!("file alias must not bypass another process's writer lock: {diag:?}");
            }
        };
        assert!(
            refusal.is_busy(),
            "expected Busy, got {refusal:?}; child={:?}",
            child.fail_and_abort("unexpected non-busy refusal", false)
        );
        assert!(
            refusal.is_retryable(),
            "expected retryable refusal, got {refusal:?}; child={:?}",
            child.fail_and_abort("unexpected non-retryable refusal", false)
        );
        assert_eq!(
            refusal.context,
            "begin",
            "child={:?}",
            child.fail_and_abort("unexpected refusal context", false)
        );
        assert_eq!(
            refusal.upstream_reason,
            None,
            "child={:?}",
            child.fail_and_abort("unexpected upstream refusal reason", false)
        );
        assert!(
            refusal.detail.contains("single-writer lock"),
            "unexpected refusal detail `{}`; child={:?}",
            refusal.detail,
            child.fail_and_abort("unexpected refusal detail", false)
        );
        let elapsed = started.elapsed();
        assert!(
            elapsed >= busy_timeout && elapsed < Duration::from_secs(5),
            "unexpected busy wait elapsed={elapsed:?}; child={:?}",
            child.fail_and_abort("unexpected busy wait duration", false)
        );

        child
            .kill_for_protocol("AT_KILL")
            .expect("kill and reap paused writer");
        let mut txn = ledger.begin().expect("OS releases lock after writer death");
        assert_eq!(
            txn.get(table_for_row(0), &row_key(seed, 1, 0))
                .expect("read killed writer's row"),
            None,
            "uncommitted child row must remain absent"
        );
        txn.put(TableId::Run, b"after-kill", b"committed")
            .expect("write after lock release");
        assert_eq!(txn.commit().expect("commit after lock release").as_u64(), 1);
        drop(ledger);
        let reopened = open_existing_m0(&db).expect("reopen through original filename");
        assert_eq!(
            reopened
                .get_committed(TableId::Run, b"after-kill")
                .expect("read committed row"),
            Some(b"committed".to_vec())
        );
        assert!(
            reopened
                .integrity_check()
                .expect("integrity check")
                .is_clean()
        );
        assert!(
            fs::symlink_metadata(&alias)
                .expect("alias remains")
                .file_type()
                .is_symlink()
        );
        assert!(!dir.join("alias.db.frob-writer.lock").exists());
    }

    #[test]
    #[ignore = "BD-009 gate command runs 100 forced-kill trials (seeds 0..99, 10 kills during recovery)"]
    fn forced_kill_100() {
        let mut passed: u64 = 0;
        let mut failed: u64 = 0;
        let mut first_err: Option<(u64, TrialFailure)> = None;

        for seed in 0u64..100 {
            let kill_during_recovery = seed >= 90;
            match run_single_trial(
                seed,
                DEFAULT_TXN_COUNT,
                DEFAULT_ROWS_PER_TXN,
                PlantMode::None,
                false,
                kill_during_recovery,
                true,
            ) {
                Ok(out) => {
                    passed += 1;
                    // Structured trial log line (never includes row payloads).
                    eprintln!(
                        "trial seed={} kill_txn={} kill_phase={} kill_during_recovery={} a={} m={} recovered={} integrity_clean={} final_digest={}",
                        out.seed,
                        out.kill_point.txn_idx,
                        out.kill_point.phase,
                        kill_during_recovery,
                        out.last_acked_a,
                        out.recovered_m,
                        out.recovery_report,
                        out.integrity_clean,
                        out.final_chain_hex,
                    );
                }
                Err(err) => {
                    failed += 1;
                    eprintln!("trial seed={seed} FAILED: {err:?}");
                    if first_err.is_none() {
                        first_err = Some((seed, err));
                    }
                }
            }
        }

        eprintln!("metric passed={passed} failed={failed} threshold=100");
        assert_eq!(
            (passed, failed),
            (100, 0),
            "forced_kill_100 must pass 100 of 100 trials; first failure: {first_err:?}"
        );
    }

    #[test]
    fn forced_kill_reproduces() {
        let run_a = run_single_trial(
            17,
            DEFAULT_TXN_COUNT,
            DEFAULT_ROWS_PER_TXN,
            PlantMode::None,
            false,
            false,
            true,
        )
        .expect("seed 17 first run must pass");
        let run_b = run_single_trial(
            17,
            DEFAULT_TXN_COUNT,
            DEFAULT_ROWS_PER_TXN,
            PlantMode::None,
            false,
            false,
            true,
        )
        .expect("seed 17 second run must pass");

        assert_eq!(
            run_a.kill_point, run_b.kill_point,
            "kill point must reproduce"
        );
        assert_eq!(
            run_a.last_acked_a, run_b.last_acked_a,
            "acked index a must reproduce"
        );
        assert_eq!(
            run_a.recovered_m, run_b.recovered_m,
            "recovered m must reproduce"
        );
        assert_eq!(
            run_a.final_chain_hex, run_b.final_chain_hex,
            "final chain value must reproduce"
        );
        assert_eq!(
            run_a.final_chain_hex, GOLDEN_SEED_17_N200_K8,
            "seed 17 resumed chain must equal golden reference"
        );
    }

    #[test]
    fn control_split_writer_caught() {
        let (first_seed, first_txn, first_rows) = evaluate_split_writer_seeds(
            0u64..100,
            DEFAULT_TXN_COUNT,
            DEFAULT_ROWS_PER_TXN,
            |seed| {
                run_single_trial(
                    seed,
                    DEFAULT_TXN_COUNT,
                    DEFAULT_ROWS_PER_TXN,
                    PlantMode::SplitWriter,
                    false,
                    false,
                    false,
                )
            },
        )
        .unwrap_or_else(|err| panic!("{err}"));
        eprintln!(
            "control split-writer caught_trials=1 first_seed={first_seed} first_txn={first_txn} present_rows={first_rows}"
        );
    }

    #[test]
    fn control_row_swap_caught() {
        // 1. With chain verification in force, --plant row-swap MUST fail on txn 1.
        let caught = run_single_trial(
            17,
            DEFAULT_TXN_COUNT,
            DEFAULT_ROWS_PER_TXN,
            PlantMode::RowSwap,
            false,
            false,
            true,
        )
        .expect_err("chain verification must catch --plant row-swap");
        assert!(
            matches!(caught, TrialFailure::ChainMismatch { txn_idx: 1, .. }),
            "expected ChainMismatch on swapped transaction 1, got: {caught:?}"
        );

        // 2. With --skip-chain-check, the exact same planted row swap passes,
        //    proving the chain assertion is what catches the defect.
        let skipped = run_single_trial(
            17,
            DEFAULT_TXN_COUNT,
            DEFAULT_ROWS_PER_TXN,
            PlantMode::RowSwap,
            true,
            false,
            true,
        )
        .expect("with skip_chain_check=true, --plant row-swap must pass structural prefix check");
        assert!(skipped.integrity_clean);
    }

    #[test]
    fn uninterrupted_reference_digest() {
        // Pure reference computation matches checked-in golden digest (verified by
        // tests/admission/recompute_int_fsql_01_chain.py against b3sum 1.8.7).
        let pure_hex = reference_chain_digest(0, DEFAULT_TXN_COUNT, DEFAULT_ROWS_PER_TXN).to_hex();
        assert_eq!(pure_hex, GOLDEN_SEED_0_N200_K8);

        // Real ledger uninterrupted run uses the same bounded DONE probe protocol.
        let dir = scratch_dir("uninterrupted-seed0");
        let db = dir.join("ledger.db");
        assert!(!db.exists(), "fresh uninterrupted trial db must not exist");
        let mut cmd = probe_mode_command(
            &db,
            0,
            DEFAULT_TXN_COUNT,
            DEFAULT_ROWS_PER_TXN,
            "uninterrupted",
            &[],
            &[],
        );
        let (done_hex, _) = run_done_child("uninterrupted", &mut cmd, PROBE_CHILD_TIMEOUT)
            .expect("uninterrupted probe must emit single valid DONE and exit 0");
        assert_eq!(done_hex, GOLDEN_SEED_0_N200_K8);

        verify_uninterrupted_ledger(
            &db,
            0,
            DEFAULT_TXN_COUNT,
            DEFAULT_ROWS_PER_TXN,
            &done_hex,
            PlantMode::None,
        )
        .expect("uninterrupted ledger must exist and verify every committed prefix row and chain");
    }

    #[test]
    fn probe_reopen_rejects_missing_wrong_db_and_swapped_uninterrupted_rows() {
        let dir = scratch_dir("probe-reopen-sound-proof");
        let n_txns = 4;
        let k_rows = 4;
        let expected_ref_hex = reference_chain_digest(0, n_txns, k_rows).to_hex();

        // 1. Missing DB and 0-byte uninitialized DB fail closed on reopen without creating files.
        let missing_db = dir.join("missing.db");
        assert!(!missing_db.exists());
        let missing_err = open_existing_m0(&missing_db)
            .expect_err("reopening missing ledger must fail when create_if_missing is false");
        assert_eq!(missing_err.kind, LedgerRefusalKind::OpenFailed);
        assert!(
            !missing_db.exists(),
            "failed missing-DB reopen must not create the ledger file"
        );
        assert!(
            !dir.join("missing.db.frob-writer.lock").exists(),
            "failed missing-DB reopen must not create a writer lock sidecar"
        );
        let missing_verify = expect_harness_error(
            verify_uninterrupted_ledger(
                &missing_db,
                0,
                n_txns,
                k_rows,
                &expected_ref_hex,
                PlantMode::None,
            ),
            "verify missing uninterrupted ledger",
        );
        assert_contains_all(
            &missing_verify,
            &[
                "reopen uninterrupted ledger failed",
                "create_if_missing is false",
            ],
        );
        assert!(!missing_db.exists());

        let empty_file = dir.join("zero-byte.db");
        fs::write(&empty_file, b"").expect("create 0-byte uninitialized file");
        let empty_err = open_existing_m0(&empty_file)
            .expect_err("reopening 0-byte uninitialized file must fail");
        assert_eq!(empty_err.kind, LedgerRefusalKind::OpenFailed);
        let empty_verify = expect_harness_error(
            verify_uninterrupted_ledger(
                &empty_file,
                0,
                n_txns,
                k_rows,
                &expected_ref_hex,
                PlantMode::None,
            ),
            "verify 0-byte uninterrupted ledger",
        );
        assert_contains_all(
            &empty_verify,
            &["reopen uninterrupted ledger failed", "not initialized"],
        );

        // 2. Wrong DB (valid empty M0 ledger or another seed's ledger) is rejected.
        let empty_m0_db = dir.join("empty-m0.db");
        drop(
            FsqliteLedger::open(&empty_m0_db, SchemaVersion::M0, OpenOptions::default())
                .expect("create empty M0 ledger"),
        );
        let empty_m0_err = verify_uninterrupted_ledger(
            &empty_m0_db,
            0,
            n_txns,
            k_rows,
            &expected_ref_hex,
            PlantMode::None,
        )
        .expect_err("empty M0 ledger must not satisfy uninterrupted prefix verification");
        assert!(
            matches!(
                empty_m0_err,
                TrialFailure::PrefixOutOfRange {
                    last_acked_a: 4,
                    recovered_m: 0,
                    phase: KillPhase::BeforeBegin,
                }
            ),
            "expected PrefixOutOfRange(4, 0) on empty M0 ledger, got: {empty_m0_err:?}"
        );

        let wrong_seed_db = dir.join("wrong-seed17.db");
        let mut wrong_seed_cmd = probe_mode_command(
            &wrong_seed_db,
            17,
            n_txns,
            k_rows,
            "uninterrupted",
            &[],
            &[],
        );
        let (seed17_done_hex, _) = run_done_child(
            "uninterrupted",
            &mut wrong_seed_cmd,
            Duration::from_secs(15),
        )
        .expect("seed 17 uninterrupted run must succeed");
        assert_eq!(
            seed17_done_hex,
            reference_chain_digest(17, n_txns, k_rows).to_hex()
        );
        let wrong_seed_err = verify_uninterrupted_ledger(
            &wrong_seed_db,
            0,
            n_txns,
            k_rows,
            &expected_ref_hex,
            PlantMode::None,
        )
        .expect_err("another seed's ledger must fail seed-0 verification");
        assert!(
            matches!(
                wrong_seed_err,
                TrialFailure::PrefixOutOfRange {
                    last_acked_a: 4,
                    recovered_m: 0,
                    phase: KillPhase::BeforeBegin,
                }
            ),
            "expected PrefixOutOfRange(4, 0) on wrong-seed ledger, got: {wrong_seed_err:?}"
        );

        // 3. Uninterrupted --plant row-swap keeps DONE and CHAIN_HEAD_KEY equal to the
        //    golden reference, proving HEAD-only verification was blind while full
        //    committed prefix+chain verification catches the swapped persisted rows.
        let swapped_db = dir.join("uninterrupted-row-swap.db");
        let mut swap_cmd = probe_mode_command(
            &swapped_db,
            0,
            n_txns,
            k_rows,
            "uninterrupted",
            &["--plant", "row-swap"],
            &[],
        );
        let (swap_done_hex, _) =
            run_done_child("uninterrupted", &mut swap_cmd, Duration::from_secs(15))
                .expect("uninterrupted --plant row-swap child must emit DONE");
        assert_eq!(
            swap_done_hex, expected_ref_hex,
            "planted row-swap still emits the golden DONE digest"
        );
        {
            let head_only = open_existing_m0(&swapped_db).expect("reopen swapped ledger");
            assert!(head_only.integrity_check().expect("integrity").is_clean());
            let head_raw = head_only
                .get_committed(TableId::Meta, CHAIN_HEAD_KEY)
                .expect("read swapped head")
                .expect("swapped head present");
            let (head_idx, head_digest) = decode_chain_head(&head_raw).expect("decode head");
            assert_eq!(head_idx, n_txns);
            assert_eq!(
                head_digest.to_hex(),
                expected_ref_hex,
                "CHAIN_HEAD_KEY alone still matches the golden digest under --plant row-swap"
            );
        }
        for plant in [PlantMode::RowSwap, PlantMode::None] {
            let caught =
                verify_uninterrupted_ledger(&swapped_db, 0, n_txns, k_rows, &swap_done_hex, plant)
                    .expect_err("committed prefix+chain verification must catch swapped rows");
            assert!(
                matches!(caught, TrialFailure::ChainMismatch { txn_idx: 1, .. }),
                "plant={plant:?} expected ChainMismatch on txn 1, got: {caught:?}"
            );
        }

        // 4. Positive control: clean uninterrupted ledger verifies; swapping two persisted
        //    rows in the final transaction afterwards while leaving CHAIN_HEAD_KEY intact
        //    is caught on txn 4.
        let clean_db = dir.join("uninterrupted-clean.db");
        assert!(!clean_db.exists());
        let mut clean_cmd =
            probe_mode_command(&clean_db, 0, n_txns, k_rows, "uninterrupted", &[], &[]);
        let (clean_done_hex, _) =
            run_done_child("uninterrupted", &mut clean_cmd, Duration::from_secs(15))
                .expect("clean uninterrupted child must succeed");
        assert_eq!(clean_done_hex, expected_ref_hex);
        verify_uninterrupted_ledger(
            &clean_db,
            0,
            n_txns,
            k_rows,
            &clean_done_hex,
            PlantMode::None,
        )
        .expect("clean uninterrupted ledger must pass full prefix+chain verification");

        {
            let mut tampered = open_existing_m0(&clean_db).expect("reopen clean ledger to swap");
            let k1 = row_key(0, n_txns, 1);
            let k2 = row_key(0, n_txns, 2);
            let r1 = tampered
                .get_committed(table_for_row(1), &k1)
                .expect("read row 1")
                .expect("row 1 present");
            let r2 = tampered
                .get_committed(table_for_row(2), &k2)
                .expect("read row 2")
                .expect("row 2 present");
            assert_ne!(r1, r2);
            let mut txn = tampered.begin().expect("begin tamper swap txn");
            txn.put(table_for_row(1), &k1, &r2)
                .expect("swap row 1 <- row 2");
            txn.put(table_for_row(2), &k2, &r1)
                .expect("swap row 2 <- row 1");
            txn.commit().expect("commit swapped rows");
        }
        let late_swap = verify_uninterrupted_ledger(
            &clean_db,
            0,
            n_txns,
            k_rows,
            &clean_done_hex,
            PlantMode::RowSwap,
        )
        .expect_err("swapping persisted final-txn rows must fail chain verification");
        assert!(
            matches!(late_swap, TrialFailure::ChainMismatch { txn_idx: 4, .. }),
            "expected ChainMismatch on txn 4 after persisted row swap, got: {late_swap:?}"
        );
    }

    fn expect_harness_error<T: std::fmt::Debug>(
        res: Result<T, TrialFailure>,
        context: &str,
    ) -> String {
        let is_harness = matches!(res, Err(TrialFailure::HarnessError(_)));
        assert!(is_harness, "{context}: expected HarnessError, got {res:?}");
        match res {
            Err(TrialFailure::HarnessError(detail)) => detail,
            _ => String::new(),
        }
    }

    fn assert_contains_all(detail: &str, needles: &[&str]) {
        for needle in needles {
            assert!(detail.contains(needle), "missing `{needle}` in: {detail}");
        }
    }

    fn first_inside_txn_seed() -> (u64, KillPoint) {
        let seed = (0..100)
            .find(|&s| {
                matches!(
                    kill_point_for_seed(s, 1, 1).phase,
                    KillPhase::InsideAfterPut { .. }
                )
            })
            .expect("seed corpus contains an inside-transaction pause");
        (seed, kill_point_for_seed(seed, 1, 1))
    }

    fn spawn_latched_emit_wait(
        stage: &'static str,
        db: &Path,
        cleanup_timeout: Duration,
        streams: CustomStreams,
    ) -> ProbeChild {
        let kp = KillPoint {
            txn_idx: 1,
            phase: KillPhase::BeforeBegin,
        };
        let mut cmd = probe_mode_command(
            db,
            0,
            4,
            2,
            "run-kill",
            &[],
            &[(
                CHILD_TEST_BEHAVIOR_ENV,
                "emit-wait:B 1\nAT_KILL 1 before-begin\n",
            )],
        );
        let (child, last_acked_a) = spawn_run_kill_until_latched(
            stage,
            &mut cmd,
            0,
            kp,
            Duration::from_secs(15),
            cleanup_timeout,
            streams,
        )
        .expect("latched test child must reach AT_KILL");
        assert_eq!(last_acked_a, 0);
        child
    }

    fn assert_killed_reap(reap: Option<Result<ReapStatus, String>>, label: &str) {
        let is_killed = matches!(reap, Some(Ok(ReapStatus::Killed(_))));
        assert!(
            is_killed,
            "{label}: expected Some(Ok(ReapStatus::Killed(_))), got {reap:?}"
        );
        if let Some(Ok(ReapStatus::Killed(status))) = reap {
            #[cfg(unix)]
            assert_eq!(
                status.signal(),
                Some(9),
                "{label}: expected SIGKILL, got {status}"
            );
            #[cfg(not(unix))]
            assert!(
                !status.success(),
                "{label}: expected non-zero kill status, got {status}"
            );
        }
    }

    #[cfg(unix)]
    fn assert_stream_reader_closed(holder: &mut UnixStream, label: &str) {
        let err = holder.write_all(b"after-cleanup-probe\n").expect_err(label);
        assert!(
            matches!(
                err.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            ),
            "{label}: expected BrokenPipe/ConnectionReset while holder stays alive, got {err:?}"
        );
    }

    #[test]
    fn probe_drains_stderr_beyond_pipe_capacity_across_all_phases() {
        const STDERR_PRESSURE_BYTES: u64 = 524_288;
        let n_txns = 6;
        let k_rows = 2;
        let seed = (0u64..100)
            .find(|&s| kill_point_for_seed(s, n_txns, k_rows).txn_idx >= 2)
            .expect("seed corpus includes a multi-transaction kill point");
        let pressure = STDERR_PRESSURE_BYTES.to_string();
        let started = Instant::now();
        let cfg = TrialConfig {
            seed,
            n_txns,
            k_rows,
            plant: PlantMode::None,
            skip_chain_check: false,
            kill_during_recovery: true,
            run_resume: true,
            extra_env: &[(CHILD_TEST_STDERR_BYTES_ENV, &pressure)],
            timeout: Duration::from_secs(30),
        };
        let (outcome, stderr_bytes) = run_single_trial_with_config(&cfg)
            .expect("real child phases must drain >=256 KiB stderr without pipe deadlock");
        assert!(
            started.elapsed() < Duration::from_secs(25),
            "stderr-pressure trial must finish within bounded wall time, elapsed={:?}",
            started.elapsed()
        );
        assert!(outcome.integrity_clean);
        assert_eq!(
            outcome.last_acked_a,
            outcome.kill_point.txn_idx - 1,
            "buffered C acknowledgements must be preserved under stderr pressure"
        );
        assert_eq!(
            outcome.final_chain_hex,
            reference_chain_digest(seed, n_txns, k_rows).to_hex()
        );
        for (stage, bytes) in ["run-kill", "recover-kill", "resume"]
            .into_iter()
            .zip(stderr_bytes)
        {
            assert!(
                bytes >= STDERR_PRESSURE_BYTES,
                "stage={stage} drained only {bytes} stderr bytes (< {STDERR_PRESSURE_BYTES})"
            );
        }
    }

    #[test]
    fn probe_protocol_errors_and_split_control_fail_fast() {
        let dir = scratch_dir("probe-protocol-errors");
        let db = dir.join("ledger.db");
        let test_cmd = |mode: &str, behavior: &str| {
            probe_mode_command(
                &db,
                0,
                4,
                2,
                mode,
                &[],
                &[(CHILD_TEST_BEHAVIOR_ENV, behavior)],
            )
        };
        let kp1 = KillPoint {
            txn_idx: 1,
            phase: KillPhase::BeforeBegin,
        };
        let kp2 = KillPoint {
            txn_idx: 2,
            phase: KillPhase::BeforeBegin,
        };
        let split_seed = (0u64..100)
            .find(|&s| {
                matches!(
                    kill_point_for_seed(s, 4, 2).phase,
                    KillPhase::InsideAfterPut { .. }
                )
            })
            .expect("seed corpus has a split-window seed");
        let split_kp = kill_point_for_seed(split_seed, 4, 2);
        let non_split_seed = (0u64..100)
            .find(|&s| {
                !matches!(
                    kill_point_for_seed(s, 4, 2).phase,
                    KillPhase::InsideAfterPut { .. }
                )
            })
            .expect("seed corpus has a non-split seed");

        // 1. Split-writer control fails fast on seed 0 harness/non-split failures even when
        //    later seeds return the intended split, and never credits unintended partials.
        let mut seeds_attempted = 0u64;
        let split_err = evaluate_split_writer_seeds(0u64..100, 4, 2, |seed| {
            seeds_attempted += 1;
            if seed > 0 {
                return Err(TrialFailure::PartialTransaction {
                    txn_idx: kill_point_for_seed(seed, 4, 2).txn_idx,
                    present_rows: 1,
                    expected_rows: 2,
                });
            }
            let mut cmd = test_cmd("run-kill", "early-fail");
            run_kill_child(&mut cmd, seed, kp1, Duration::from_secs(5))?;
            unreachable!("early-fail child must not return Ok")
        })
        .expect_err("split-writer control must fail fast on harness error");
        assert_eq!(seeds_attempted, 1);
        assert_contains_all(
            &split_err,
            &[
                "stage=run-kill",
                "exit code 17",
                "early-child-failure-sentinel",
            ],
        );

        let non_harness_err = evaluate_split_writer_seeds(0u64..100, 4, 2, |seed| {
            if seed == 0 {
                Err(TrialFailure::IntegrityNotClean {
                    detail: "simulated corruption".to_owned(),
                })
            } else {
                Err(TrialFailure::PartialTransaction {
                    txn_idx: kill_point_for_seed(seed, 4, 2).txn_idx,
                    present_rows: 1,
                    expected_rows: 2,
                })
            }
        })
        .expect_err("split-writer control must reject non-target integrity failures");
        assert!(non_harness_err.contains("unexpected non-split failure"));

        for (bad_seed, bad_txn, bad_rows) in [
            (non_split_seed, 1, 1),
            (split_seed, (split_kp.txn_idx % 4) + 1, 1),
            (split_seed, split_kp.txn_idx, 2),
        ] {
            let err = evaluate_split_writer_seeds(bad_seed..bad_seed + 1, 4, 2, |_| {
                Err(TrialFailure::PartialTransaction {
                    txn_idx: bad_txn,
                    present_rows: bad_rows,
                    expected_rows: 2,
                })
            })
            .expect_err("unintended partial transaction must not be credited");
            assert!(err.contains("unintended partial transaction"), "{err}");
        }

        // 2. Real-child run-kill rejects wrong/incomplete/post-ack duplicate/trailing
        //    markers, bad announcements, and oversized stdout lines.
        for (behavior, kp, needle) in [
            ("emit-exit:C bogus\n", kp1, "malformed C acknowledgement"),
            ("emit-exit:C +1\n", kp1, "malformed C acknowledgement"),
            ("emit-exit:C\t1\n", kp1, "unexpected run-kill stdout line"),
            ("emit-exit:C 1", kp1, "unterminated stdout line"),
            ("emit-exit:C 2\n", kp1, "non-monotonic C acknowledgement"),
            (
                "emit-exit:C 1\nB 2\nAT_KILL 2 before-begin\n",
                kp2,
                "missing B 1 marker before C 1",
            ),
            (
                "emit-exit:B 1\nC 1\nC 1\n",
                kp2,
                "non-monotonic C acknowledgement",
            ),
            (
                "emit-exit:B 1\nC 1\nC 2\n",
                kp2,
                "unexpected C acknowledgement 2 past expected 1",
            ),
            (
                "emit-exit:B 1\nC 1\nB 1\nAT_KILL 2 before-begin\n",
                kp2,
                "out-of-order B marker",
            ),
            (
                "emit-exit:B 1\nC 1\nTRAILING extra\nAT_KILL 2 before-begin\n",
                kp2,
                "unexpected run-kill stdout line",
            ),
            (
                "emit-wait:AT_KILL 2 before-begin\n",
                kp2,
                "missing C acknowledgements before AT_KILL",
            ),
            (
                "emit-wait:AT_KILL 1 before-begin\n",
                kp1,
                "missing B 1 marker before AT_KILL",
            ),
            (
                "emit-wait:B 1\nC 1\nAT_KILL 2 before-begin\n",
                kp2,
                "missing B 2 marker before AT_KILL",
            ),
            (
                "emit-wait:B 1\nAT_KILL 1 before-begin\nC 1\n",
                kp1,
                "unexpected post-AT_KILL stdout line",
            ),
            (
                "emit-wait:B 1\nC 1\nB 2\nAT_KILL 2 before-begin\nAT_KILL 2 before-begin\n",
                kp2,
                "unexpected post-AT_KILL stdout line",
            ),
            (
                "emit-wait:AT_KILL 1 after-commit-before-ack\n",
                kp1,
                "kill announcement mismatch",
            ),
            (
                "emit-wait:AT_KILL  1 before-begin\n",
                kp1,
                "kill announcement mismatch",
            ),
            (
                "emit-wait:AT_KILL\t1 before-begin\n",
                kp1,
                "unexpected run-kill stdout line",
            ),
            (
                "emit-exit:AT_KILL 1 before-begin",
                kp1,
                "unterminated stdout line",
            ),
            ("oversized-stdout", kp1, "stdout line exceeded"),
        ] {
            let mut cmd = test_cmd("run-kill", behavior);
            let detail = expect_harness_error(
                run_kill_child(&mut cmd, 0, kp, Duration::from_secs(5)),
                behavior,
            );
            assert!(
                detail.contains("stage=run-kill") && detail.contains(needle),
                "behavior={behavior} missing `{needle}`: {detail}"
            );
            if behavior.starts_with("emit-wait:") {
                assert!(
                    detail.contains("killed ("),
                    "behavior={behavior} must abort paused writer without closing stdin first: {detail}"
                );
                #[cfg(unix)]
                assert!(
                    detail.contains("signal 9"),
                    "behavior={behavior} expected SIGKILL while stdin held open: {detail}"
                );
            }
        }

        // Dropping stdout receiver before reap/kill ensures a child flooding stdout past
        // sync_channel + pipe capacity terminates boundedly with full protocol diagnostics
        // without assuming whether EPIPE teardown finishes inside the 250 ms exit grace.
        let flood_started = Instant::now();
        let mut flood_cmd = test_cmd("run-kill", "flood-after-bad-ack");
        let flood_detail = expect_harness_error(
            run_kill_child(&mut flood_cmd, 0, kp1, Duration::from_secs(5)),
            "flood-after-bad-ack",
        );
        assert!(
            flood_started.elapsed() < Duration::from_secs(5),
            "flood-after-bad-ack must finish boundedly, elapsed={:?}: {flood_detail}",
            flood_started.elapsed()
        );
        assert_contains_all(
            &flood_detail,
            &[
                "stage=run-kill",
                "malformed C acknowledgement",
                "last_stdout=C bogus",
            ],
        );
        assert!(
            flood_detail.contains("exit=exit code 0") || flood_detail.contains("exit=killed ("),
            "unexpected exit state for flood-after-bad-ack: {flood_detail}"
        );

        // Deterministically prove stdout pipe progress without a 250 ms scheduling race:
        // dropping the bounded receiver unblocks frob-probe-stdout, closes the pipe read
        // end, joins the reader thread, and delivers BrokenPipe to a flooding writer.
        let (pipe_reader, mut pipe_writer) = std::io::pipe().expect("create stdout pipe");
        let StdoutReader {
            rx: pipe_rx,
            thread: pipe_reader_thread,
            cancel: _pipe_cancel,
        } = spawn_stdout_reader(
            pipe_reader,
            ReaderCancel::new(Arc::new(AtomicBool::new(false))),
        )
        .expect("spawn stdout reader on pipe");
        let writer_thread = thread::Builder::new()
            .name("frob-probe-flood-writer".to_owned())
            .spawn(move || -> std::io::Result<bool> {
                pipe_writer.write_all(b"C bogus\n")?;
                let deadline = Instant::now() + Duration::from_secs(5);
                while Instant::now() < deadline {
                    match pipe_writer.write_all(
                        b"flood-stdout-padding-line-beyond-channel-and-pipe-capacity-0123456789\n",
                    ) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => return Ok(true),
                        Err(e) => return Err(e),
                    }
                }
                Ok(false)
            })
            .expect("spawn flood writer thread");
        let first_line = recv_raw_line(&pipe_rx, Instant::now() + Duration::from_secs(5))
            .expect("receive initial bad ack from flooded pipe")
            .expect("initial bad ack must be valid UTF-8");
        assert_eq!(first_line.trim(), "C bogus");
        drop(pipe_rx);
        pipe_reader_thread
            .join()
            .expect("stdout reader thread must exit cleanly after receiver drop");
        let saw_broken_pipe = writer_thread
            .join()
            .expect("flood writer thread must not panic")
            .expect("flood writer must terminate with BrokenPipe, not other I/O error");
        assert!(
            saw_broken_pipe,
            "dropping stdout receiver must close pipe read end and break flooding writer with EPIPE"
        );

        // 3. Real-child recover-kill reports early failure and rejects invalid/incomplete/post-marker lines.
        for (behavior, needles) in [
            (
                "early-fail",
                &["exit code 17", "early-child-failure-sentinel"][..],
            ),
            (
                "emit-wait:AT_RECOVER bogus-label\n",
                &["invalid AT_RECOVER report"][..],
            ),
            (
                "emit-wait:AT_RECOVER\tclean\n",
                &["unexpected recover-kill stdout line"][..],
            ),
            (
                "emit-exit:AT_RECOVER clean",
                &["unterminated stdout line"][..],
            ),
            (
                "emit-wait:AT_RECOVER clean\nextra-after-recover\n",
                &["unexpected post-AT_RECOVER stdout line"][..],
            ),
        ] {
            let mut cmd = test_cmd("recover-kill", behavior);
            let detail = expect_harness_error(
                kill_recovery_child_with(&mut cmd, Duration::from_secs(5)),
                behavior,
            );
            assert!(detail.contains("stage=recover-kill"), "{detail}");
            assert_contains_all(&detail, needles);
            if behavior.starts_with("emit-wait:") {
                assert!(
                    detail.contains("killed ("),
                    "behavior={behavior} must abort paused recover-kill child without closing stdin first: {detail}"
                );
                #[cfg(unix)]
                assert!(
                    detail.contains("signal 9"),
                    "behavior={behavior} expected SIGKILL while stdin held open: {detail}"
                );
            }
        }

        // 4. Real-child resume rejects early fail, missing/malformed/incomplete/duplicate/post-DONE
        //    lines, and non-zero exit after DONE while preserving diagnostics.
        let dup_done =
            format!("emit-exit:DONE {GOLDEN_SEED_0_N200_K8}\nDONE {GOLDEN_SEED_17_N200_K8}\n");
        let post_done = format!("emit-exit:DONE {GOLDEN_SEED_0_N200_K8}\nTRAILING extra\n");
        let unterminated_done = format!("emit-exit:DONE {GOLDEN_SEED_0_N200_K8}");
        let tab_done = format!("emit-exit:DONE\t{GOLDEN_SEED_0_N200_K8}\n");
        let pre_done_trailing = format!("emit-exit:TRAILING\nDONE {GOLDEN_SEED_0_N200_K8}\n");
        for (behavior, needles) in [
            (
                "early-fail",
                &["exit code 17", "early-child-failure-sentinel"][..],
            ),
            (
                "missing-done",
                &["without emitting DONE", "missing-done-diag"][..],
            ),
            (
                "emit-exit:DONE not-a-64-hex-digest\n",
                &["malformed DONE marker"][..],
            ),
            (
                unterminated_done.as_str(),
                &["unterminated stdout line"][..],
            ),
            (tab_done.as_str(), &["unexpected resume stdout line"][..]),
            (
                pre_done_trailing.as_str(),
                &["unexpected resume stdout line"][..],
            ),
            (dup_done.as_str(), &["duplicate DONE marker"][..]),
            (
                post_done.as_str(),
                &["unexpected post-DONE stdout line"][..],
            ),
            (
                "done-then-fail",
                &[
                    "child exited non-zero",
                    "exit code 17",
                    "done-then-fail-diag",
                ][..],
            ),
        ] {
            let mut cmd = test_cmd("resume", behavior);
            let detail = expect_harness_error(
                run_done_child("resume", &mut cmd, Duration::from_secs(5)),
                behavior,
            );
            assert!(detail.contains("stage=resume"), "{detail}");
            assert_contains_all(&detail, needles);
        }
    }

    #[test]
    fn probe_stalled_closed_stdout_and_inherited_stderr_reap_bounded() {
        let dir = scratch_dir("probe-stalled");
        let db = dir.join("ledger.db");
        let kp = kill_point_for_seed(0, 4, 2);
        let test_cmd = |mode: &str, behavior: &str| {
            probe_mode_command(
                &db,
                0,
                4,
                2,
                mode,
                &[],
                &[(CHILD_TEST_BEHAVIOR_ENV, behavior)],
            )
        };

        // 1. Stalled run-kill child and stalled-after-DONE resume child both reap boundedly.
        let started = Instant::now();
        let stall_detail = expect_harness_error(
            run_kill_child(
                &mut test_cmd("run-kill", "stall"),
                0,
                kp,
                Duration::from_secs(2),
            ),
            "stalled run-kill",
        );
        assert!(started.elapsed() < Duration::from_secs(15));
        assert_contains_all(
            &stall_detail,
            &[
                "stage=run-kill",
                "timed out",
                "killed (",
                "last_stdout=B 1",
                "stalled-child-diag",
            ],
        );
        #[cfg(unix)]
        assert!(stall_detail.contains("signal 9"), "{stall_detail}");

        let started = Instant::now();
        let post_done_stall = expect_harness_error(
            run_done_child(
                "resume",
                &mut test_cmd("resume", "stall-after-done"),
                Duration::from_secs(2),
            ),
            "stalled after DONE",
        );
        assert!(started.elapsed() < Duration::from_secs(15));
        assert_contains_all(
            &post_done_stall,
            &[
                "stage=resume",
                "stdout EOF after DONE",
                "stall-after-done-diag",
            ],
        );
        #[cfg(unix)]
        assert!(post_done_stall.contains("signal 9"), "{post_done_stall}");

        #[cfg(unix)]
        {
            // 2. Live children closing stdout (before AT_KILL and after valid DONE) reap boundedly.
            let mut closed_before = Command::new("/bin/sh"); // ubs:ignore — fixed test shell snippet closing fd 1
            closed_before.args([
                "-c",
                "printf 'closed-stdout-before-marker-diag\\n' >&2; exec 1>&-; exec sleep 30",
            ]);
            let started = Instant::now();
            let detail = expect_harness_error(
                run_kill_child(&mut closed_before, 0, kp, Duration::from_secs(1)),
                "closed stdout before AT_KILL",
            );
            assert!(started.elapsed() < Duration::from_secs(15));
            assert_contains_all(
                &detail,
                &[
                    "stage=run-kill",
                    "closed stdout",
                    "still running",
                    "signal 9",
                    "closed-stdout-before-marker-diag",
                ],
            );

            let after_script = format!(
                "printf 'DONE {GOLDEN_SEED_0_N200_K8}\\n'; printf 'closed-stdout-after-done-diag\\n' >&2; exec 1>&-; exec sleep 30"
            );
            let mut closed_after = Command::new("/bin/sh"); // ubs:ignore — fixed test shell snippet closing fd 1 after DONE
            closed_after.args(["-c", &after_script]);
            let started = Instant::now();
            let detail = expect_harness_error(
                run_done_child("resume", &mut closed_after, Duration::from_secs(1)),
                "closed stdout after DONE",
            );
            assert!(started.elapsed() < Duration::from_secs(15));
            assert_contains_all(
                &detail,
                &[
                    "stage=resume",
                    "closed stdout while still running",
                    "signal 9",
                    "closed-stdout-after-done-diag",
                ],
            );

            // 3. Early child exit (both non-zero early-fail and exit-0 after DONE) plus
            //    post-SIGKILL drain with a live inherited stdout writer: returns at
            //    cleanup_timeout (not the long outer timeout) and cancels/joins the stdout
            //    reader thread while the live holder is still open (proven by BrokenPipe).
            let kp1 = KillPoint {
                txn_idx: 1,
                phase: KillPhase::BeforeBegin,
            };

            let (stdout_reader, mut stdout_holder) =
                UnixStream::pair().expect("create stdout socket pair");
            let child_stdout = stdout_holder.try_clone().expect("clone stdout writer");
            let started = Instant::now();
            let early_fail_detail = expect_harness_error(
                run_kill_child_with_options(
                    &mut test_cmd("run-kill", "early-fail"),
                    0,
                    kp1,
                    Duration::from_secs(15),
                    Duration::from_millis(300),
                    CustomStreams {
                        stdout: Some((stdout_reader, child_stdout)),
                        stderr: None,
                    },
                ),
                "early-fail with live stdout holder",
            );
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "early-fail with live stdout holder must not stall for 15s outer timeout, elapsed={:?}: {early_fail_detail}",
                started.elapsed()
            );
            assert_contains_all(
                &early_fail_detail,
                &[
                    "stage=run-kill",
                    "child exited while stdout remained open",
                    "exit code 17",
                    "early-child-failure-sentinel",
                ],
            );
            assert!(
                !early_fail_detail.contains("reader thread still blocked"),
                "stdout reader thread leaked on early-fail: {early_fail_detail}"
            );
            assert_stream_reader_closed(
                &mut stdout_holder,
                "stdout reader thread must exit and close read end before early-fail returns",
            );
            drop(stdout_holder);

            let (stdout_reader, mut stdout_holder) =
                UnixStream::pair().expect("create done stdout socket pair");
            let child_stdout = stdout_holder.try_clone().expect("clone done stdout writer");
            let started = Instant::now();
            let early_done_detail = expect_harness_error(
                run_done_child_with_options(
                    "resume",
                    &mut test_cmd("resume", "done-with-stderr"),
                    Duration::from_secs(15),
                    Duration::from_millis(300),
                    CustomStreams {
                        stdout: Some((stdout_reader, child_stdout)),
                        stderr: None,
                    },
                ),
                "early exit after DONE with live stdout holder",
            );
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "early exit after DONE with live stdout holder must bound at cleanup_timeout, elapsed={:?}: {early_done_detail}",
                started.elapsed()
            );
            assert_contains_all(
                &early_done_detail,
                &[
                    "stage=resume",
                    "child exited while stdout remained open",
                    "stdout EOF after DONE",
                    "exit code 0",
                    "inherited-stderr-diag",
                ],
            );
            assert!(
                !early_done_detail.contains("reader thread still blocked"),
                "stdout reader thread leaked after DONE exit: {early_done_detail}"
            );
            assert_stream_reader_closed(
                &mut stdout_holder,
                "stdout reader thread must exit and close read end before DONE cleanup returns",
            );
            drop(stdout_holder);

            let (stdout_reader, mut stdout_holder) =
                UnixStream::pair().expect("create post-kill stdout socket pair");
            let child_stdout = stdout_holder
                .try_clone()
                .expect("clone post-kill stdout writer");
            let started = Instant::now();
            let post_kill_detail = expect_harness_error(
                run_kill_child_with_options(
                    &mut test_cmd("run-kill", "emit-wait:B 1\nAT_KILL 1 before-begin\n"),
                    0,
                    kp1,
                    Duration::from_secs(5),
                    Duration::from_millis(300),
                    CustomStreams {
                        stdout: Some((stdout_reader, child_stdout)),
                        stderr: None,
                    },
                ),
                "post-kill drain timeout with live stdout holder",
            );
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "post-kill drain with live stdout holder must finish boundedly, elapsed={:?}: {post_kill_detail}",
                started.elapsed()
            );
            assert_contains_all(
                &post_kill_detail,
                &[
                    "stage=run-kill",
                    "stdout did not reach EOF within 300 ms after kill",
                    "signal 9",
                ],
            );
            assert!(
                !post_kill_detail.contains("reader thread still blocked"),
                "stdout reader thread leaked after post-kill timeout: {post_kill_detail}"
            );
            assert_stream_reader_closed(
                &mut stdout_holder,
                "stdout reader thread must exit and close read end after post-kill drain timeout",
            );
            drop(stdout_holder);

            // 4. Externally inherited stderr writer blocks EOF past cleanup_timeout:
            //    real child exits 0, cleanup returns boundedly preserving drained diagnostics,
            //    and the stderr drainer thread is cancelled and joined while the holder stays live.
            let (stderr_reader, mut stderr_holder) =
                UnixStream::pair().expect("create stderr socket pair");
            let child_stderr = stderr_holder
                .try_clone()
                .expect("clone stderr socket writer");
            let started = Instant::now();
            let detail = expect_harness_error(
                run_done_child_with_options(
                    "resume",
                    &mut test_cmd("resume", "done-with-stderr"),
                    Duration::from_secs(5),
                    Duration::from_millis(300),
                    CustomStreams {
                        stdout: None,
                        stderr: Some((stderr_reader, child_stderr)),
                    },
                ),
                "inherited stderr handle",
            );
            assert!(started.elapsed() < Duration::from_secs(5));
            assert_contains_all(
                &detail,
                &[
                    "stage=resume",
                    "stderr cleanup failed",
                    "exit code 0",
                    "inherited-stderr-diag",
                    "did not reach EOF within 300 ms",
                ],
            );
            assert!(
                !detail.contains("thread still blocked"),
                "stderr drainer thread leaked on timeout: {detail}"
            );
            assert_stream_reader_closed(
                &mut stderr_holder,
                "stderr drainer thread must exit and close read end while holder stays alive",
            );
            drop(stderr_holder);
        }

        #[cfg(not(unix))]
        {
            let (stderr_reader, stderr_holder) = std::io::pipe().expect("create stderr pipe");
            let child_stderr = stderr_holder.try_clone().expect("clone stderr pipe writer");
            let started = Instant::now();
            let detail = expect_harness_error(
                run_done_child_with_options(
                    "resume",
                    &mut test_cmd("resume", "done-with-stderr"),
                    Duration::from_secs(5),
                    Duration::from_millis(300),
                    CustomStreams {
                        stdout: None,
                        stderr: Some((stderr_reader, child_stderr)),
                    },
                ),
                "inherited stderr handle",
            );
            drop(stderr_holder);
            assert!(started.elapsed() < Duration::from_secs(5));
            assert_contains_all(
                &detail,
                &[
                    "stage=resume",
                    "stderr cleanup failed",
                    "exit code 0",
                    "inherited-stderr-diag",
                    "did not reach EOF within 300 ms",
                ],
            );
        }

        // 5. Expired deadline refuses immediately even when stdout lines are already queued
        //    (no sleeps), closing the noise-flood liveness hole.
        let (tx, rx) = mpsc::sync_channel(STDOUT_CHANNEL_CAP);
        for _ in 0..4 {
            tx.send(Ok("\n".to_owned()))
                .expect("prefill stdout channel");
        }
        let expired = Instant::now()
            .checked_sub(Duration::from_millis(1))
            .unwrap_or_else(Instant::now);
        assert_eq!(recv_raw_line(&rx, expired), Err(RecvTimeoutError::Timeout));
        drop(tx);
    }

    #[test]
    fn probe_drop_kills_latched_child_before_releasing_stdin() {
        let dir = scratch_dir("probe-drop-latch");
        let db = dir.join("ledger.db");

        // 1. Drop teardown kills a latched child via SIGKILL before releasing stdin.
        let mut child = spawn_latched_emit_wait(
            "drop-latch",
            &db,
            PROBE_CLEANUP_TIMEOUT,
            CustomStreams::default(),
        );
        assert!(child.stdin.is_open());
        assert_killed_reap(child.teardown_on_drop(), "normal ProbeChild::drop");
        assert!(child.stdin.is_released());
        assert!(child.child.is_none());
        assert!(!child.reap_failed);
        let cap = child.collect_stderr();
        assert!(
            cap.read_error.is_none(),
            "unexpected stderr error on normal drop: {:?}",
            cap.read_error
        );
        assert!(
            !cap.format_for_diag().contains("stdin-eof-wakeup-sentinel"),
            "child woke on stdin EOF instead of dying under SIGKILL: {}",
            cap.format_for_diag()
        );
        drop(child);

        // 2. Panic-unwind Drop cleans up a latched child without double-panicking or waking it.
        let unwind_child = spawn_latched_emit_wait(
            "drop-unwind-latch",
            &db,
            PROBE_CLEANUP_TIMEOUT,
            CustomStreams::default(),
        );
        let unwind_stderr = Arc::clone(&unwind_child.stderr_state);
        let unwind_err = std::panic::catch_unwind::<_, ()>(std::panic::AssertUnwindSafe(|| {
            let armed = unwind_child;
            panic!("simulated-caller-abort stage={}", armed.stage);
        }))
        .expect_err("simulated caller panic must unwind");
        let panic_msg = unwind_err
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| unwind_err.downcast_ref::<&str>().copied())
            .unwrap_or("");
        assert!(
            panic_msg.contains("simulated-caller-abort stage=drop-unwind-latch"),
            "unexpected unwind payload: {panic_msg}"
        );
        let unwind_cap = unwind_stderr
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(
            unwind_cap.read_error.is_none(),
            "unexpected stderr error on unwind drop: {:?}",
            unwind_cap.read_error
        );
        assert!(
            !unwind_cap
                .format_for_diag()
                .contains("stdin-eof-wakeup-sentinel"),
            "unwind Drop woke latched child on stdin EOF: {}",
            unwind_cap.format_for_diag()
        );
        drop(unwind_cap);

        // 3. Negative control / sentinel calibration: releasing stdin early wakes the real
        //    child to emit the EOF sentinel and exit 0, and kill_and_reap flags the latch
        //    violation with the observed exit status without masking reap or polluting stderr.
        let mut neg_child = spawn_latched_emit_wait(
            "drop-latch-negative",
            &db,
            PROBE_CLEANUP_TIMEOUT,
            CustomStreams::default(),
        );
        neg_child.stdin.release();
        assert_eq!(
            neg_child
                .next_line(Instant::now() + Duration::from_secs(5), "EOF")
                .expect("woken child must close stdout cleanly"),
            None
        );
        let neg_err = neg_child
            .kill_and_reap(PROBE_CLEANUP_TIMEOUT)
            .expect_err("releasing stdin before kill_and_reap must be flagged");
        assert_contains_all(
            &neg_err,
            &[
                "stdin shutdown latch released before kill_and_reap",
                "child exited: exit code 0",
            ],
        );
        assert!(
            neg_child.child.is_none(),
            "latch-violation path must still reap the child without leaking an orphan"
        );
        assert!(
            !neg_child.reap_failed,
            "clean reap after premature latch release must not mark reap_failed"
        );
        let neg_cap = neg_child.collect_stderr();
        assert!(
            neg_cap.read_error.is_none(),
            "kill/latch failure must not be misreported as stderr read_error: {:?}",
            neg_cap.read_error
        );
        assert!(
            neg_cap
                .format_for_diag()
                .contains("stdin-eof-wakeup-sentinel"),
            "real emit-wait child must emit wakeup sentinel on stdin EOF: {}",
            neg_cap.format_for_diag()
        );
        drop(neg_child);
    }

    #[test]
    fn probe_drop_kills_real_inside_txn_writer() {
        let dir = scratch_dir("probe-drop-real-writer");
        let real_db = dir.join("ledger.db");
        assert!(!real_db.exists(), "real writer db must not pre-exist");
        let (seed, kp) = first_inside_txn_seed();
        let mut cmd = probe_mode_command(&real_db, seed, 1, 1, "run-kill", &[], &[]);
        let (mut child, last_acked_a) = spawn_run_kill_until_latched(
            "drop-real-writer",
            &mut cmd,
            seed,
            kp,
            Duration::from_secs(15),
            PROBE_CLEANUP_TIMEOUT,
            CustomStreams::default(),
        )
        .expect("real run-kill writer must reach inside-after-put pause");
        assert_eq!(last_acked_a, 0);
        assert!(child.stdin.is_open());
        assert_eq!(
            child.last_stdout_line.as_deref(),
            Some("AT_KILL 1 inside-after-put:1")
        );

        assert_killed_reap(child.teardown_on_drop(), "real inside-txn writer Drop");
        assert!(child.stdin.is_released());
        assert!(child.child.is_none());
        assert_eq!(
            child.last_stdout_line.as_deref(),
            Some("AT_KILL 1 inside-after-put:1")
        );
        let real_cap = child.collect_stderr();
        assert!(
            real_cap.read_error.is_none(),
            "unexpected stderr error on real writer drop: {:?}",
            real_cap.read_error
        );
        drop(child);

        let reopened = open_existing_m0(&real_db)
            .expect("reopen existing ledger initialized by paused writer before Drop");
        assert!(
            reopened
                .integrity_check()
                .expect("integrity_check after Drop")
                .is_clean(),
            "ledger integrity must remain clean after Drop kills paused writer"
        );
        assert_eq!(
            reopened
                .latest_commit_seq()
                .expect("read latest_commit_seq after Drop")
                .as_u64(),
            0,
            "uncommitted paused writer must leave commit_seq at 0"
        );
        assert_eq!(
            reopened
                .get_committed(table_for_row(0), &row_key(seed, 1, 0))
                .expect("query uncommitted row after Drop"),
            None,
            "uncommitted row must not commit when Drop kills paused writer"
        );
        drop(reopened);
    }

    #[test]
    fn probe_fail_and_abort_keeps_stdin_latch_open() {
        let dir = scratch_dir("probe-abort-latch");
        let db = dir.join("ledger.db");
        let kp1 = KillPoint {
            txn_idx: 1,
            phase: KillPhase::BeforeBegin,
        };
        let test_cmd = |mode: &str, behavior: &str| {
            probe_mode_command(
                &db,
                0,
                4,
                2,
                mode,
                &[],
                &[(CHILD_TEST_BEHAVIOR_ENV, behavior)],
            )
        };

        for (behavior, needle) in [
            ("emit-wait:B 1\nC bogus\n", "malformed C acknowledgement"),
            (
                "emit-wait:unexpected-protocol-line\n",
                "unexpected run-kill stdout line",
            ),
        ] {
            let mut cmd = test_cmd("run-kill", behavior);
            let detail = expect_harness_error(
                run_kill_child(&mut cmd, 0, kp1, Duration::from_secs(5)),
                behavior,
            );
            assert_contains_all(&detail, &["stage=run-kill", needle, "killed ("]);
            #[cfg(unix)]
            assert!(detail.contains("signal 9"), "{detail}");
            assert!(
                !detail.contains("stdin-eof-wakeup-sentinel"),
                "fail_and_abort woke latched run-kill child before kill: {detail}"
            );
        }

        let mut recover_cmd = test_cmd("recover-kill", "emit-wait:unexpected-recover-line\n");
        let recover_detail = expect_harness_error(
            kill_recovery_child_with(&mut recover_cmd, Duration::from_secs(5)),
            "latched recover-kill unexpected line",
        );
        assert_contains_all(
            &recover_detail,
            &[
                "stage=recover-kill",
                "unexpected recover-kill stdout line",
                "killed (",
            ],
        );
        #[cfg(unix)]
        assert!(recover_detail.contains("signal 9"), "{recover_detail}");
        assert!(
            !recover_detail.contains("stdin-eof-wakeup-sentinel"),
            "fail_and_abort woke latched recover-kill child before kill: {recover_detail}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn probe_reap_after_eof_keeps_stdin_latch_open() {
        let kp1 = KillPoint {
            txn_idx: 1,
            phase: KillPhase::BeforeBegin,
        };
        let mut closed_latched = Command::new("/bin/sh"); // ubs:ignore — fixed test shell snippet closing fd 1 while blocked on stdin builtin
        closed_latched.args([
            "-c",
            "printf 'B 1\\n'; exec 1>&-; IFS= read -r _ || true; printf 'stdin-eof-wakeup-sentinel\\n' >&2; exit 0",
        ]);
        let started = Instant::now();
        let eof_detail = expect_harness_error(
            run_kill_child_with_options(
                &mut closed_latched,
                0,
                kp1,
                Duration::from_secs(5),
                Duration::from_millis(300),
                CustomStreams::default(),
            ),
            "closed stdout while latched on stdin",
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "reap_after_eof on latched child took {:?}: {eof_detail}",
            started.elapsed()
        );
        assert_contains_all(
            &eof_detail,
            &[
                "stage=run-kill",
                "closed stdout before announcing AT_KILL while still running",
                "last_stdout=B 1",
                "killed (",
                "signal 9",
            ],
        );
        assert!(
            !eof_detail.contains("stdin-eof-wakeup-sentinel"),
            "reap_after_eof woke latched child via stdin EOF before kill: {eof_detail}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn probe_drop_after_reap_failure_bounds_stream_cleanup() {
        let dir = scratch_dir("probe-drop-reap-failed");
        let db = dir.join("ledger.db");
        let (stdout_reader, mut stdout_holder) =
            UnixStream::pair().expect("create reap-failed stdout socket pair");
        let child_stdout = stdout_holder
            .try_clone()
            .expect("clone reap-failed stdout writer");
        let (stderr_reader, mut stderr_holder) =
            UnixStream::pair().expect("create reap-failed stderr socket pair");
        let child_stderr = stderr_holder
            .try_clone()
            .expect("clone reap-failed stderr writer");
        let mut rf_child = spawn_latched_emit_wait(
            "drop-reap-failed",
            &db,
            Duration::from_secs(15),
            CustomStreams {
                stdout: Some((stdout_reader, child_stdout)),
                stderr: Some((stderr_reader, child_stderr)),
            },
        );
        assert_killed_reap(
            Some(rf_child.kill_and_reap(Duration::from_secs(5))),
            "reap before simulating reap_failed",
        );
        assert!(
            rf_child.stdin.is_open(),
            "kill_and_reap must keep stdin latch open until caller/Drop releases it"
        );
        rf_child.reap_failed = true;
        let started = Instant::now();
        drop(rf_child);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "reap_failed Drop cleanup must cap at 250 ms rather than 15 s cleanup_timeout, elapsed={:?}",
            started.elapsed()
        );
        assert_stream_reader_closed(
            &mut stdout_holder,
            "reap_failed Drop must cancel and join stdout reader thread while holder stays alive",
        );
        assert_stream_reader_closed(
            &mut stderr_holder,
            "reap_failed Drop must cancel and join stderr drainer thread while holder stays alive",
        );
        drop(stdout_holder);
        drop(stderr_holder);

        // Once reap_failed is set, kill_and_reap fails fast without retrying and
        // fail_and_abort reports exit=reap-failed (not `already reaped`) boundedly.
        let (stdout_reader, mut stdout_holder) =
            UnixStream::pair().expect("create reap-failed abort stdout pair");
        let child_stdout = stdout_holder
            .try_clone()
            .expect("clone reap-failed abort stdout");
        let (stderr_reader, mut stderr_holder) =
            UnixStream::pair().expect("create reap-failed abort stderr pair");
        let child_stderr = stderr_holder
            .try_clone()
            .expect("clone reap-failed abort stderr");
        let mut rf_abort = spawn_latched_emit_wait(
            "abort-reap-failed",
            &db,
            Duration::from_secs(15),
            CustomStreams {
                stdout: Some((stdout_reader, child_stdout)),
                stderr: Some((stderr_reader, child_stderr)),
            },
        );
        assert_killed_reap(
            Some(rf_abort.kill_and_reap(Duration::from_secs(5))),
            "reap before verifying reap_failed guard",
        );
        rf_abort.reap_failed = true;
        let retry_started = Instant::now();
        let retry_err = rf_abort
            .kill_and_reap(Duration::from_secs(15))
            .expect_err("reap_failed must prevent redundant kill_and_reap retries");
        assert!(
            retry_started.elapsed() < Duration::from_secs(1),
            "reap_failed kill_and_reap guard took {:?}: {retry_err}",
            retry_started.elapsed()
        );
        assert!(
            retry_err.contains("child reap already failed"),
            "{retry_err}"
        );
        let abort_started = Instant::now();
        let abort_detail = expect_harness_error::<()>(
            Err(rf_abort.fail_and_abort("simulated-after-reap-failure", false)),
            "fail_and_abort after reap_failed",
        );
        assert!(
            abort_started.elapsed() < Duration::from_secs(5),
            "fail_and_abort after reap_failed must cap stream cleanup at 250 ms, elapsed={:?}: {abort_detail}",
            abort_started.elapsed()
        );
        assert_contains_all(
            &abort_detail,
            &[
                "stage=abort-reap-failed",
                "simulated-after-reap-failure",
                "exit=reap-failed",
            ],
        );
        assert!(
            !abort_detail.contains("exit=already reaped"),
            "reap_failed must not misreport already reaped: {abort_detail}"
        );
        assert_stream_reader_closed(
            &mut stdout_holder,
            "fail_and_abort after reap_failed must close stdout reader",
        );
        assert_stream_reader_closed(
            &mut stderr_holder,
            "fail_and_abort after reap_failed must close stderr drainer",
        );
        drop(rf_abort);
        drop(stdout_holder);
        drop(stderr_holder);
    }

    #[test]
    fn probe_recover_kill_real_ledger_drop_and_report_consistency() {
        let dir = scratch_dir("probe-recover-kill-real");
        let db = dir.join("ledger.db");
        let n_txns = 4;
        let k_rows = 2;
        let seed = (0u64..100)
            .find(|&s| {
                let kp = kill_point_for_seed(s, n_txns, k_rows);
                kp.txn_idx >= 2 && matches!(kp.phase, KillPhase::InsideAfterPut { .. })
            })
            .expect("seed corpus has multi-txn inside-put kill point");
        let kp = kill_point_for_seed(seed, n_txns, k_rows);

        // 1. Create a real post-SIGKILL ledger with committed prefix and interrupted txn.
        let mut run_cmd = probe_mode_command(&db, seed, n_txns, k_rows, "run-kill", &[], &[]);
        let (last_acked_a, _) = run_kill_child(&mut run_cmd, seed, kp, Duration::from_secs(15))
            .expect("real run-kill must reach inside-after-put pause");
        assert_eq!(last_acked_a, kp.txn_idx - 1);

        // 2. Real recover-kill child pauses at AT_RECOVER; Drop kills via SIGKILL before
        //    releasing stdin (never waking `probe released before SIGKILL`).
        let mut drop_rec_cmd =
            probe_mode_command(&db, seed, n_txns, k_rows, "recover-kill", &[], &[]);
        let (mut rec_child, rec_report) = spawn_recover_kill_until_latched(
            "recover-drop-real",
            &mut drop_rec_cmd,
            Duration::from_secs(15),
            PROBE_CLEANUP_TIMEOUT,
            CustomStreams::default(),
        )
        .expect("real recover-kill must pause at AT_RECOVER");
        assert!(rec_child.stdin.is_open());
        assert_killed_reap(rec_child.teardown_on_drop(), "real recover-kill Drop");
        assert!(rec_child.stdin.is_released());
        let rec_cap = rec_child.collect_stderr();
        assert!(
            rec_cap.read_error.is_none(),
            "unexpected stderr error on recover-kill drop: {:?}",
            rec_cap.read_error
        );
        assert!(
            !rec_cap
                .format_for_diag()
                .contains("probe released before SIGKILL"),
            "recover-kill Drop woke child on stdin EOF before SIGKILL: {}",
            rec_cap.format_for_diag()
        );
        drop(rec_child);

        // 3. Full kill_recovery_child_with_options returns the typed RecoveryReport and
        //    the parent reopen remains clean with exact prefix and consistent report.
        let mut rec_cmd = probe_mode_command(&db, seed, n_txns, k_rows, "recover-kill", &[], &[]);
        let (killed_report, _) = kill_recovery_child_with_options(
            &mut rec_cmd,
            Duration::from_secs(15),
            PROBE_CLEANUP_TIMEOUT,
            CustomStreams::default(),
        )
        .expect("real recover-kill protocol kill must succeed");
        assert_eq!(killed_report, rec_report);

        let reopened = open_existing_m0(&db).expect("reopen real ledger after recover-kill");
        assert!(reopened.integrity_check().expect("integrity").is_clean());
        let recovered_m = verify_prefix_and_chain(
            &reopened,
            seed,
            n_txns,
            k_rows,
            last_acked_a,
            kp.phase,
            PlantMode::None,
            false,
        )
        .expect("prefix after recover-kill must verify");
        assert_eq!(recovered_m, last_acked_a);
        assert_eq!(
            reopened.recovered(),
            killed_report,
            "parent reopen must observe the same RecoveryReport as the killed recover-kill probe"
        );
    }

    #[cfg(unix)]
    struct GrandchildGate {
        listener: UnixListener,
        sock_path: PathBuf,
        closed: bool,
    }

    #[cfg(unix)]
    impl GrandchildGate {
        fn new(tag: &str) -> Self {
            let (listener, sock_path) =
                bind_unique_unix_listener(tag).expect("bind grandchild control socket");
            Self {
                listener,
                sock_path,
                closed: false,
            }
        }

        fn env_spec(&self, mode: &str) -> String {
            format!("{mode}:{}", self.sock_path.display())
        }

        // Proves the live grandchild observed BrokenPipe/ConnectionReset on
        // both inherited streams and closed its control socket before exit(0);
        // the OS asynchronously reaps the reparented grandchild after its
        // direct parent dies.
        fn assert_streams_closed_and_exit_eof(&mut self, label: &str) {
            self.closed = true;
            let mut conn = accept_unix_bounded(&self.listener, PROBE_CLEANUP_TIMEOUT, None, label)
                .expect("real grandchild must connect to control socket within timeout");
            conn.set_read_timeout(Some(PROBE_CLEANUP_TIMEOUT))
                .expect("set grandchild read timeout");
            conn.set_write_timeout(Some(PROBE_CLEANUP_TIMEOUT))
                .expect("set grandchild write timeout");
            conn.write_all(b"P")
                .expect("send stream-probe command to live grandchild");
            conn.flush().expect("flush stream-probe command");
            let mut reply = String::new();
            conn.read_to_string(&mut reply)
                .expect("read grandchild probe reply and control socket EOF");
            assert_eq!(
                reply.trim(),
                "OK",
                "{label}: live grandchild must see BrokenPipe/ConnectionReset on both stdout and stderr, got `{reply}`"
            );
        }
    }

    #[cfg(unix)]
    impl Drop for GrandchildGate {
        fn drop(&mut self) {
            if !self.closed
                && self.listener.set_nonblocking(true).is_ok()
                && let Ok((mut conn, _)) = self.listener.accept()
                && conn.set_nonblocking(true).is_ok()
            {
                let _ = conn.write_all(b"Q");
            }
        }
    }

    #[cfg(unix)]
    fn run_mode_with_grandchild_expect_error_with_cleanup(
        db: &Path,
        mode: &str,
        behavior: &str,
        gc_mode: &str,
        cleanup_timeout: Duration,
        expected_needles: &[&str],
    ) -> String {
        let kp1 = KillPoint {
            txn_idx: 1,
            phase: KillPhase::BeforeBegin,
        };
        let mut gate = GrandchildGate::new("gc");
        let spec = gate.env_spec(gc_mode);
        let mut cmd = probe_mode_command(
            db,
            0,
            4,
            2,
            mode,
            &[],
            &[
                (CHILD_TEST_BEHAVIOR_ENV, behavior),
                (CHILD_TEST_GRANDCHILD_ENV, &spec),
            ],
        );
        let started = Instant::now();
        let detail = match mode {
            "run-kill" => expect_harness_error(
                run_kill_child_with_options(
                    &mut cmd,
                    0,
                    kp1,
                    Duration::from_secs(15),
                    cleanup_timeout,
                    CustomStreams::default(),
                ),
                behavior,
            ),
            "recover-kill" => expect_harness_error(
                kill_recovery_child_with_options(
                    &mut cmd,
                    Duration::from_secs(15),
                    cleanup_timeout,
                    CustomStreams::default(),
                ),
                behavior,
            ),
            _ => expect_harness_error(
                run_done_child_with_options(
                    "resume",
                    &mut cmd,
                    Duration::from_secs(15),
                    cleanup_timeout,
                    CustomStreams::default(),
                ),
                behavior,
            ),
        };
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "mode={mode} gc={gc_mode} stalled for {:?}: {detail}",
            started.elapsed()
        );
        assert_contains_all(
            &detail,
            &[&format!("stage={mode}"), "did not reach EOF within 250 ms"],
        );
        assert_contains_all(&detail, expected_needles);
        assert!(
            !detail.contains("thread still blocked"),
            "mode={mode} gc={gc_mode} leaked reader thread: {detail}"
        );
        gate.assert_streams_closed_and_exit_eof(mode);
        detail
    }

    #[cfg(unix)]
    fn run_mode_with_grandchild_expect_error(
        db: &Path,
        mode: &str,
        behavior: &str,
        gc_mode: &str,
        expected_needles: &[&str],
    ) {
        let _ = run_mode_with_grandchild_expect_error_with_cleanup(
            db,
            mode,
            behavior,
            gc_mode,
            Duration::from_millis(300),
            expected_needles,
        );
    }

    #[cfg(unix)]
    #[test]
    fn probe_grandchild_socket_accept_bounds_missing_and_failed_child() {
        let dir = scratch_dir("probe-gc-accept");
        let db = dir.join("ledger.db");

        // 1. Unique socket paths bind cleanly across repeated calls without deleting files.
        let (listener_a, path_a) =
            bind_unique_unix_listener("gc-miss").expect("bind first unique listener");
        let (listener_b, path_b) =
            bind_unique_unix_listener("gc-miss").expect("bind second unique listener");
        assert_ne!(path_a, path_b);
        assert!(path_a.as_os_str().len() < 100);
        assert!(path_b.as_os_str().len() < 100);

        // 2. Missing connection returns a bounded timeout error (no unbounded accept).
        let started = Instant::now();
        let miss_err = accept_unix_bounded(
            &listener_a,
            Duration::from_millis(120),
            None,
            "missing-grandchild",
        )
        .expect_err("listener with no peer must time out boundedly");
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3),
            "bounded accept elapsed={elapsed:?}: {miss_err}"
        );
        assert_contains_all(
            &miss_err,
            &["missing-grandchild", "timed out waiting 120 ms"],
        );

        // 3. A spawned child that exits without connecting fails fast well before timeout.
        let mut dead_cmd = probe_mode_command(
            &db,
            0,
            4,
            2,
            "run-kill",
            &[],
            &[(CHILD_TEST_BEHAVIOR_ENV, "early-fail")],
        );
        dead_cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut dead_child = dead_cmd.spawn().expect("spawn early-fail child");
        let started = Instant::now();
        let exit_err = accept_unix_bounded(
            &listener_b,
            Duration::from_secs(15),
            Some(&mut dead_child),
            "failed-grandchild",
        )
        .expect_err("exited child must fail bounded accept fast");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "early child exit stalled bounded accept for {:?}: {exit_err}",
            started.elapsed()
        );
        assert_contains_all(
            &exit_err,
            &[
                "failed-grandchild",
                "spawned grandchild exited before connecting",
                "exit code 17",
            ],
        );
    }

    #[cfg(unix)]
    #[test]
    fn probe_grandchild_preamble_drip_and_dual_streams_bound_cleanup() {
        let dir = scratch_dir("probe-real-grandchild");
        let db = dir.join("ledger.db");
        let kp1 = KillPoint {
            txn_idx: 1,
            phase: KillPhase::BeforeBegin,
        };

        // 1. Direct child exits 17 while a real OS grandchild streams `\n` faster than
        //    PROBE_IO_POLL (5 ms < 25 ms): every stage detects child exit via periodic
        //    reap polling and bounds at cleanup_timeout (300 ms), NOT the 15 s outer
        //    timeout and NOT 2x cleanup_timeout across inherited stdout + stderr.
        for mode in ["run-kill", "recover-kill", "resume"] {
            run_mode_with_grandchild_expect_error(
                &db,
                mode,
                "early-fail",
                "drip-newline",
                &[
                    "child exited while stdout remained open",
                    "exit code 17",
                    "early-child-failure-sentinel",
                ],
            );
        }

        // 2. Real OS grandchild inherits BOTH stdout and stderr across post-SIGKILL
        //    (run-kill & recover-kill) and post-DONE exit-0 (resume): never passes,
        //    avoids double cleanup_timeout wait, and closes both stream readers cleanly.
        for (mode, behavior, needle) in [
            (
                "run-kill",
                "emit-wait:B 1\nAT_KILL 1 before-begin\n",
                "stdout did not reach EOF within 300 ms after kill",
            ),
            (
                "recover-kill",
                "emit-wait:AT_RECOVER clean\n",
                "stdout did not reach EOF within 300 ms after kill",
            ),
            (
                "resume",
                "done-with-stderr",
                "child exited while stdout remained open",
            ),
        ] {
            run_mode_with_grandchild_expect_error(&db, mode, behavior, "hold", &[needle]);
        }

        // 3. Normal Drop and panic-unwind Drop with cleanup_timeout=15s and a real OS
        //    grandchild holding BOTH stdout and stderr: direct child dies of SIGKILL
        //    before stdin release, Drop caps stream teardown at 250 ms (NOT 15 s!), and
        //    both reader threads close while the real grandchild stays alive.
        for unwind in [false, true] {
            let mut gate = GrandchildGate::new("gc-drop");
            let spec = gate.env_spec("hold");
            let mut cmd = probe_mode_command(
                &db,
                0,
                4,
                2,
                "run-kill",
                &[],
                &[
                    (
                        CHILD_TEST_BEHAVIOR_ENV,
                        "emit-wait:B 1\nAT_KILL 1 before-begin\n",
                    ),
                    (CHILD_TEST_GRANDCHILD_ENV, &spec),
                ],
            );
            let (mut child, last_acked_a) = spawn_run_kill_until_latched(
                if unwind {
                    "drop-unwind-gc"
                } else {
                    "drop-normal-gc"
                },
                &mut cmd,
                0,
                kp1,
                Duration::from_secs(15),
                Duration::from_secs(15),
                CustomStreams::default(),
            )
            .expect("latched child with real grandchild must reach AT_KILL");
            assert_eq!(last_acked_a, 0);
            let stderr_state = Arc::clone(&child.stderr_state);

            let started = Instant::now();
            if unwind {
                let _ = std::panic::catch_unwind::<_, ()>(std::panic::AssertUnwindSafe(|| {
                    let armed = child;
                    panic!("simulated-gc-unwind stage={}", armed.stage);
                }))
                .expect_err("simulated unwind must panic");
            } else {
                assert_killed_reap(
                    child.teardown_on_drop(),
                    "normal Drop with dual-stream grandchild",
                );
                drop(child);
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "Drop (unwind={unwind}) with dual-stream grandchild must cap at 250 ms not 15 s, elapsed={:?}",
                started.elapsed()
            );
            let diag = stderr_state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .format_for_diag();
            assert!(
                !diag.contains("stdin-eof-wakeup-sentinel"),
                "Drop (unwind={unwind}) woke latched child before SIGKILL: {diag}"
            );
            gate.assert_streams_closed_and_exit_eof(if unwind {
                "unwind-drop-gc"
            } else {
                "normal-drop-gc"
            });
        }
    }

    #[cfg(unix)]
    #[test]
    fn probe_protocol_failure_bounds_cleanup_with_descendant_pipes() {
        let dir = scratch_dir("probe-protocol-fail-descendant");
        let db = dir.join("ledger.db");
        let long_cleanup = Duration::from_secs(15);

        // Protocol-failure paths (post-marker dripping descendants in kill_for_protocol,
        // post-DONE dripping descendants in resume, and malformed-ack aborts with a
        // silent dual-stream descendant) must cap stdout/stderr teardown at
        // secondary_cleanup_budget (250 ms), never stalling for the full 15 s cleanup_timeout.
        for (mode, behavior, gc_mode, needles) in [
            (
                "run-kill",
                "emit-wait:B 1\nAT_KILL 1 before-begin\n",
                "drip-newline",
                &["unexpected post-AT_KILL stdout line", "signal 9"][..],
            ),
            (
                "recover-kill",
                "emit-wait:AT_RECOVER clean\n",
                "drip-newline",
                &["unexpected post-AT_RECOVER stdout line", "signal 9"][..],
            ),
            (
                "resume",
                "done-with-stderr",
                "drip-newline",
                &[
                    "unexpected post-DONE stdout line",
                    "exit code 0",
                    "inherited-stderr-diag",
                ][..],
            ),
            (
                "run-kill",
                "emit-wait:B 1\nC bogus\n",
                "hold",
                &["malformed C acknowledgement", "signal 9"][..],
            ),
        ] {
            let detail = run_mode_with_grandchild_expect_error_with_cleanup(
                &db,
                mode,
                behavior,
                gc_mode,
                long_cleanup,
                needles,
            );
            assert!(
                !detail.contains("stdin-eof-wakeup-sentinel"),
                "mode={mode} gc={gc_mode} woke latched child before SIGKILL: {detail}"
            );
        }
    }
}
