//! The referee worker: runs jobs of `frob.fsim-job/1` for one client (`N33c-12`).
//!
//! ```text
//! frob-fsim-worker                  frames on standard input and output
//! frob-fsim-worker --socket PATH    frames on a local socket this process creates at PATH
//! ```
//!
//! `scripts/build/worker.sh` builds it in the `worker/` workspace. The core workspace builds it too, for
//! its tests. It never outlives its client.

#![forbid(unsafe_code)]
#![allow(clippy::print_stderr)] // standard error is the only place left to say why it stopped

use std::io;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use frob_fsim::worker::{Build, serve};

/// The stack receipt that `scripts/build/worker.sh` verified just before this build.
const VERIFIED_RECEIPT: Option<&str> = option_env!("FROB_STACK_RECEIPT");
const IN_WORKER_WORKSPACE: bool = matches!(env!("CARGO_PKG_NAME").as_bytes(), b"frob-fsim-worker");
const _: () = assert!(
    VERIFIED_RECEIPT.is_some() || !IN_WORKER_WORKSPACE,
    "FROB_STACK_RECEIPT is not set; build the worker with scripts/build/worker.sh"
);
const _: () = assert!(
    match VERIFIED_RECEIPT {
        Some(hex) => is_hash(hex.as_bytes()),
        None => true,
    },
    "FROB_STACK_RECEIPT is not 64 lower-case hex digits"
);

/// How long a worker waits for its client to connect to the socket.
const CONNECT_WITHIN: Duration = Duration::from_secs(10);

const fn is_hash(hex: &[u8]) -> bool {
    let mut i = 0;
    while i < hex.len() {
        if !matches!(hex[i], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        i += 1;
    }
    hex.len() == 64
}

fn main() -> ExitCode {
    let build = Build::new(VERIFIED_RECEIPT).expect("a hash, as asserted above");
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let ended = match args.as_slice() {
        [] => serve(build, io::stdin(), &mut io::stdout().lock()),
        [flag, path] if flag == "--socket" => {
            match connect(path.as_ref()).and_then(|s| Ok((s.try_clone()?, s))) {
                Ok((input, mut output)) => serve(build, input, &mut output),
                Err(e) => {
                    eprintln!("frob-fsim-worker: {}: {e}", path.display());
                    return ExitCode::FAILURE;
                }
            }
        }
        _ => {
            eprintln!("usage: frob-fsim-worker [--socket PATH]");
            return ExitCode::from(2);
        }
    };
    if let Err(e) = ended {
        eprintln!("frob-fsim-worker: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Listen at `path` for the one client. The socket file is removed once the client is there.
fn connect(path: &Path) -> io::Result<UnixStream> {
    let listener = UnixListener::bind(path)?;
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + CONNECT_WITHIN;
    let client = loop {
        match listener.accept() {
            Ok((client, _)) => break client,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::fs::remove_file(path)?;
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "no client connected within 10 s",
                ));
            }
            Err(e) => return Err(e),
        }
    };
    std::fs::remove_file(path)?;
    client.set_nonblocking(false)?;
    Ok(client)
}
