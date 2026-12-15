//! A comparator is a separate program. Only an admitted tool whose executable
//! matches its pinned bytes may be launched. No shell or in-process binding.
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::e2e::sha256::sha256_file;
use crate::oracles::{AdmissionStatus, OracleRow, Posture};

const MAX_BYTES: u64 = 8 * 1024 * 1024;

pub fn executable(row: &OracleRow) -> Result<&Path, String> {
    if row.posture != Posture::OutOfProcess {
        return Err("expected out-of-process comparator".into());
    }
    let path = row
        .pin
        .executable
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(Path::new)
        .ok_or("missing executable")?;
    if row.admission.status != AdmissionStatus::Admitted || !row.held_out.is_empty() {
        return Err(format!("oracle {} has no launch admission", row.id));
    }
    let hash = row
        .pin
        .sha256
        .as_deref()
        .filter(|s| crate::oracles::is_hex_len(s, 64))
        .ok_or("missing executable digest")?;
    if !path.is_absolute()
        || !path.is_file()
        || sha256_file(path).map_err(|e| e.to_string())? != hash
    {
        return Err(format!("executable does not match pin for {}", row.id));
    }
    Ok(path)
}

/// Run the pinned program with no arguments. Input is supplied on standard
/// input and output is read from a fresh file only after a successful exit.
pub fn run(
    row: &OracleRow,
    input: &Path,
    output: &Path,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    if timeout.is_zero() || timeout > Duration::from_secs(300) {
        return Err("oracle timeout outside (0, 300s]".into());
    }
    let mut command = Command::new(executable(row)?);
    let source = File::open(input).map_err(|e| e.to_string())?;
    let mut sink = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| e.to_string())?;
    let mut child = command
        .env_clear()
        .stdin(source)
        .stdout(Stdio::from(sink.try_clone().map_err(|e| e.to_string())?))
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    let mut wait = || -> io::Result<()> {
        loop {
            if sink.metadata()?.len() > MAX_BYTES {
                return Err(io::Error::other("oracle output too large"));
            }
            if let Some(status) = child.try_wait()? {
                if status.success() {
                    return Ok(());
                }
                return Err(io::Error::other(format!("oracle exited {status}")));
            }
            if started.elapsed() >= timeout {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "oracle timeout"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    if let Err(e) = wait() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e.to_string());
    }
    io::Seek::rewind(&mut sink).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    sink.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("oracle output too large".into());
    }
    Ok(bytes)
}
