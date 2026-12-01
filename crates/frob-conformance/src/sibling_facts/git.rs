#![deny(unsafe_code)]

//! Read-only Git and worktree access layer for sibling fact probes (`N33a-09`).
//!
//! Never writes to any sibling repository (`git --no-optional-locks` with read-only
//! subcommands only). When a checkout is clean and at the pinned commit, files may be
//! read from the worktree; otherwise every file read and directory listing goes through
//! `git show <pin>:<path>`, `git ls-tree -r --name-only <pin>`, and `git cat-file --batch`.
//! An unknown pin commit is the sole refusal (`GitReadError::UnknownPin`).

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadSource {
    Worktree,
    GitPin,
}

impl ReadSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Worktree => "worktree",
            Self::GitPin => "git-pin",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitReadError {
    MissingRepo {
        repo: String,
        path: PathBuf,
    },
    UnknownPin {
        repo: String,
        pin: String,
        detail: String,
    },
    CommandFailed {
        repo: String,
        cmd: String,
        detail: String,
    },
}

impl std::fmt::Display for GitReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingRepo { repo, path } => {
                write!(
                    f,
                    "sibling repo `{repo}` directory missing: {}",
                    path.display()
                )
            }
            Self::UnknownPin { repo, pin, detail } => {
                write!(f, "unknown pin commit `{pin}` in repo `{repo}`: {detail}")
            }
            Self::CommandFailed { repo, cmd, detail } => {
                write!(f, "git `{cmd}` failed in repo `{repo}`: {detail}")
            }
        }
    }
}

impl std::error::Error for GitReadError {}

/// Read-only handle to a single sibling repository pinned at `pin_rev`.
#[derive(Debug, Clone)]
pub struct RepoReader {
    pub repo: String,
    pub fd: String,
    pub dir: PathBuf,
    pub pin_rev: String,
    pub head_rev: String,
    pub dirty: bool,
    pub read_source: ReadSource,
    /// Cached sorted list of all tracked file paths at `pin_rev` (relative, `/` separated).
    tree_files: Vec<String>,
}

impl RepoReader {
    /// Open `dir` read-only at `pin_rev`, refusing only if the repo is missing or `pin_rev`
    /// is not a valid commit in `dir`.
    pub fn open(repo: &str, fd: &str, dir: &Path, pin_rev: &str) -> Result<Self, GitReadError> {
        if !dir.is_dir() {
            return Err(GitReadError::MissingRepo {
                repo: repo.to_owned(),
                path: dir.to_path_buf(),
            });
        }

        // Verify the pinned commit exists in the git object database (never writes).
        let verify = run_git(
            dir,
            &["rev-parse", "--verify", &format!("{pin_rev}^{{commit}}")],
        )?;
        if !verify.success {
            return Err(GitReadError::UnknownPin {
                repo: repo.to_owned(),
                pin: pin_rev.to_owned(),
                detail: verify.stderr.trim().to_owned(),
            });
        }
        let resolved_pin = verify.stdout.trim().to_owned();

        let head_out = run_git(dir, &["rev-parse", "HEAD"])?;
        let head_rev = if head_out.success {
            head_out.stdout.trim().to_owned()
        } else {
            String::new()
        };

        let status_out = run_git(dir, &["status", "--porcelain"])?;
        let dirty = !status_out.success || !status_out.stdout.trim().is_empty();

        let read_source = if !dirty && head_rev == resolved_pin {
            ReadSource::Worktree
        } else {
            ReadSource::GitPin
        };

        let ls = run_git(dir, &["ls-tree", "-r", "--name-only", &resolved_pin])?;
        if !ls.success {
            return Err(GitReadError::CommandFailed {
                repo: repo.to_owned(),
                cmd: "ls-tree".into(),
                detail: ls.stderr.trim().to_owned(),
            });
        }
        let mut tree_files: Vec<String> = ls
            .stdout
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        tree_files.sort();

        Ok(Self {
            repo: repo.to_owned(),
            fd: fd.to_owned(),
            dir: dir.to_path_buf(),
            pin_rev: resolved_pin,
            head_rev,
            dirty,
            read_source,
            tree_files,
        })
    }

    #[must_use]
    pub fn tree_files(&self) -> &[String] {
        &self.tree_files
    }

    /// Check whether a file or directory prefix exists at `pin_rev`.
    #[must_use]
    pub fn path_exists(&self, rel: &str) -> bool {
        let norm = normalize_rel(rel);
        if norm.is_empty() {
            return true;
        }
        let prefix = format!("{norm}/");
        self.tree_files
            .iter()
            .any(|f| f == &norm || f.starts_with(&prefix))
    }

    /// Return all tracked file paths under `dir_rel` (or all repo files if `dir_rel` is empty).
    #[must_use]
    pub fn list_files_under(&self, dir_rel: &str) -> Vec<&str> {
        let norm = normalize_rel(dir_rel);
        if norm.is_empty() {
            return self.tree_files.iter().map(String::as_str).collect();
        }
        let prefix = format!("{norm}/");
        self.tree_files
            .iter()
            .filter(|f| *f == &norm || f.starts_with(&prefix))
            .map(String::as_str)
            .collect()
    }

    /// Read a single UTF-8 file at `pin_rev` (or clean on-pin worktree). Returns `Ok(None)`
    /// if the file does not exist at `pin_rev`.
    pub fn read_text(&self, rel: &str) -> Result<Option<String>, GitReadError> {
        let norm = normalize_rel(rel);
        if !self.tree_files.binary_search(&norm).is_ok() {
            return Ok(None);
        }
        match self.read_source {
            ReadSource::Worktree => {
                let p = self.dir.join(&norm);
                match fs::read(&p) {
                    Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
                    Err(_) => Ok(None),
                }
            }
            ReadSource::GitPin => {
                let spec = format!("{}:{norm}", self.pin_rev);
                let out = run_git_bytes(&self.dir, &["show", &spec])?;
                if !out.success {
                    return Ok(None);
                }
                Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
            }
        }
    }

    /// Read many files in a single batched pass (worktree reads when clean+on-pin; one
    /// `git cat-file --batch` invocation when reading from `pin_rev`).
    pub fn read_many_texts(
        &self,
        paths: &[&str],
    ) -> Result<BTreeMap<String, String>, GitReadError> {
        let mut out = BTreeMap::new();
        if paths.is_empty() {
            return Ok(out);
        }
        match self.read_source {
            ReadSource::Worktree => {
                for &rel in paths {
                    let norm = normalize_rel(rel);
                    if let Ok(bytes) = fs::read(self.dir.join(&norm)) {
                        out.insert(norm, String::from_utf8_lossy(&bytes).into_owned());
                    }
                }
                Ok(out)
            }
            ReadSource::GitPin => self.batch_read_from_git(paths),
        }
    }

    fn batch_read_from_git(
        &self,
        paths: &[&str],
    ) -> Result<BTreeMap<String, String>, GitReadError> {
        let mut child = Command::new("git")
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(&self.dir)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| GitReadError::CommandFailed {
                repo: self.repo.clone(),
                cmd: "cat-file --batch".into(),
                detail: e.to_string(),
            })?;

        let norms: Vec<String> = paths.iter().map(|p| normalize_rel(p)).collect();
        let pin = self.pin_rev.clone();
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| GitReadError::CommandFailed {
                repo: self.repo.clone(),
                cmd: "cat-file --batch".into(),
                detail: "piped stdin unavailable".into(),
            })?;
        let norms_for_writer = norms.clone();
        let writer_handle = std::thread::spawn(move || -> std::io::Result<()> {
            for norm in &norms_for_writer {
                writeln!(stdin, "{pin}:{norm}")?;
            }
            stdin.flush()?;
            drop(stdin);
            Ok(())
        });

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| GitReadError::CommandFailed {
                repo: self.repo.clone(),
                cmd: "cat-file --batch".into(),
                detail: "piped stdout unavailable".into(),
            })?;
        let mut reader = BufReader::new(stdout);
        let mut results = BTreeMap::new();
        let mut header = String::new();

        for norm in &norms {
            header.clear();
            let n = reader
                .read_line(&mut header)
                .map_err(|e| GitReadError::CommandFailed {
                    repo: self.repo.clone(),
                    cmd: "cat-file --batch".into(),
                    detail: format!("read header: {e}"),
                })?;
            if n == 0 {
                break;
            }
            let trimmed = header.trim_end_matches(['\r', '\n']);
            if trimmed.ends_with(" missing") {
                continue;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 3 && parts[1] == "blob" {
                let size: usize = parts[2].parse().map_err(|e| GitReadError::CommandFailed {
                    repo: self.repo.clone(),
                    cmd: "cat-file --batch".into(),
                    detail: format!("parse blob size `{trimmed}`: {e}"),
                })?;
                let mut buf = vec![0u8; size];
                reader
                    .read_exact(&mut buf)
                    .map_err(|e| GitReadError::CommandFailed {
                        repo: self.repo.clone(),
                        cmd: "cat-file --batch".into(),
                        detail: format!("read blob `{norm}`: {e}"),
                    })?;
                // Consume trailing LF after blob payload.
                let mut lf = [0u8; 1];
                let _ = reader.read_exact(&mut lf);
                results.insert(norm.clone(), String::from_utf8_lossy(&buf).into_owned());
            } else if parts.len() >= 3 {
                // Non-blob object (e.g., tree); skip payload + LF.
                if let Ok(size) = parts[2].parse::<usize>() {
                    let mut discard = vec![0u8; size];
                    let _ = reader.read_exact(&mut discard);
                    let mut lf = [0u8; 1];
                    let _ = reader.read_exact(&mut lf);
                }
            }
        }

        let _ = writer_handle.join();
        let status = child.wait().map_err(|e| GitReadError::CommandFailed {
            repo: self.repo.clone(),
            cmd: "cat-file --batch".into(),
            detail: e.to_string(),
        })?;
        if !status.success() {
            return Err(GitReadError::CommandFailed {
                repo: self.repo.clone(),
                cmd: "cat-file --batch".into(),
                detail: format!("exit status {status}"),
            });
        }
        Ok(results)
    }

    /// Count commits and distinct commit dates (`YYYY-MM-DD`, UTC) touching `rel` within
    /// `[pin_commit_timestamp - window_days * 86400, pin_commit_timestamp]`.
    pub fn git_log_window_count(
        &self,
        rel: &str,
        window_days: u64,
    ) -> Result<(u64, u64), GitReadError> {
        // Read pin commit Unix timestamp (committer timestamp) so window ends at pin's date.
        let ts_out = run_git(&self.dir, &["show", "-s", "--format=%ct", &self.pin_rev])?;
        if !ts_out.success {
            return Err(GitReadError::CommandFailed {
                repo: self.repo.clone(),
                cmd: "show -s --format=%ct".into(),
                detail: ts_out.stderr.trim().to_owned(),
            });
        }
        let pin_ts: i64 =
            ts_out
                .stdout
                .trim()
                .parse()
                .map_err(|e| GitReadError::CommandFailed {
                    repo: self.repo.clone(),
                    cmd: "show -s --format=%ct".into(),
                    detail: format!("invalid timestamp `{}`: {e}", ts_out.stdout.trim()),
                })?;
        let start_ts = pin_ts.saturating_sub((window_days as i64).saturating_mul(86_400));
        let since_buf = start_ts.saturating_sub(2 * 86_400);

        let norm = normalize_rel(rel);
        let mut args = vec![
            "log".to_owned(),
            "--format=%ct".to_owned(),
            format!("--since=@{since_buf}"),
            self.pin_rev.clone(),
        ];
        if !norm.is_empty() {
            args.push("--".to_owned());
            args.push(norm);
        }
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = run_git(&self.dir, &arg_refs)?;
        if !out.success {
            return Err(GitReadError::CommandFailed {
                repo: self.repo.clone(),
                cmd: "log".into(),
                detail: out.stderr.trim().to_owned(),
            });
        }
        let mut commits = 0u64;
        let mut days = std::collections::BTreeSet::new();
        for line in out.stdout.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(ts) = trimmed.parse::<i64>()
                && ts >= start_ts
                && ts <= pin_ts
            {
                commits += 1;
                days.insert(ts.div_euclid(86_400));
            }
        }
        Ok((commits, days.len() as u64))
    }
}

pub fn normalize_rel(rel: &str) -> String {
    let s = rel.trim().trim_start_matches("./").trim_end_matches('/');
    s.replace('\\', "/")
}

struct GitTextOut {
    success: bool,
    stdout: String,
    stderr: String,
}

struct GitBytesOut {
    success: bool,
    stdout: Vec<u8>,
}

fn run_git(dir: &Path, args: &[&str]) -> Result<GitTextOut, GitReadError> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| GitReadError::CommandFailed {
            repo: dir.display().to_string(),
            cmd: args.join(" "),
            detail: e.to_string(),
        })?;
    Ok(GitTextOut {
        success: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

fn run_git_bytes(dir: &Path, args: &[&str]) -> Result<GitBytesOut, GitReadError> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| GitReadError::CommandFailed {
            repo: dir.display().to_string(),
            cmd: args.join(" "),
            detail: e.to_string(),
        })?;
    Ok(GitBytesOut {
        success: out.status.success(),
        stdout: out.stdout,
    })
}
