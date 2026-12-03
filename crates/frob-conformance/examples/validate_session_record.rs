#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Read-only CLI validator for `frob.sessionstep/1` first-session records (`N41-18`).
//!
//! Usage:
//!   validate_session_record --file <record.json> [--repo-root <dir>] [--json]
//!
//! Exits `0` when valid and `3` with `reason=<id>` on the first stderr line on refusal.

use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process;

use frob_conformance::session_record::{
    SESSION_STEP_SCHEMA, compute_docking_program_hash, load_and_validate_file,
    validate_step7_constants_file,
};
use frob_core::canon::{self, Canonical};
use frob_core::id::hash_blob;

struct Report<'a> {
    field: Option<&'a str>,
    file: &'a str,
    message: Option<&'a str>,
    ok: bool,
    reason: Option<&'a str>,
    schema: &'a str,
    step: Option<u8>,
    verdict: Option<&'a str>,
}

impl Canonical for Report<'_> {
    fn write(&self, w: canon::Value<'_>) -> Result<(), canon::CanonError> {
        w.object(|o| {
            if let Some(fld) = self.field {
                o.str("field", fld)?;
            }
            o.str("file", self.file)?;
            if let Some(msg) = self.message {
                o.str("message", msg)?;
            }
            o.bool("ok", self.ok)?;
            if let Some(r) = self.reason {
                o.str("reason", r)?;
            }
            o.str("schema", self.schema)?;
            if let Some(st) = self.step {
                o.int53("step", i64::from(st))?;
            }
            if let Some(v) = self.verdict {
                o.str("verdict", v)?;
            }
            Ok(())
        })
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--b3sum") {
        let mut no_names = false;
        let mut files = Vec::new();
        for a in args.iter().skip(1) {
            if a == "--no-names" {
                no_names = true;
            } else if a == "-" {
                files.clear();
            } else {
                files.push(a.as_str());
            }
        }
        if files.is_empty() {
            let mut buf = Vec::new();
            if let Err(e) = io::stdin().read_to_end(&mut buf) {
                eprintln!("validate_session_record --b3sum: read stdin: {e}");
                process::exit(2);
            }
            println!("{}", hash_blob(&buf).to_hex());
            process::exit(0);
        }
        for path in files {
            let bytes = match fs::read(path) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("validate_session_record --b3sum: read {path}: {e}");
                    process::exit(2);
                }
            };
            let hex = hash_blob(&bytes).to_hex();
            if no_names {
                println!("{hex}");
            } else {
                println!("{hex}  {path}");
            }
        }
        process::exit(0);
    }

    if args.first().map(String::as_str) == Some("--program-hash") {
        let Some(root) = args.get(1) else {
            eprintln!("validate_session_record --program-hash requires <repo_root>");
            process::exit(2);
        };
        match compute_docking_program_hash(&PathBuf::from(root)) {
            Ok(hex) => {
                println!("{hex}");
                process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                process::exit(3);
            }
        }
    }

    let mut file_path: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut constants_file: Option<PathBuf> = None;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--file" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("reason=session-record-invalid --file requires a path");
                    process::exit(3);
                }
                file_path = Some(PathBuf::from(&args[i]));
            }
            "--repo-root" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("reason=session-record-invalid --repo-root requires a directory");
                    process::exit(3);
                }
                repo_root = Some(PathBuf::from(&args[i]));
            }
            "--constants-file" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("reason=session-record-invalid --constants-file requires a path");
                    process::exit(3);
                }
                constants_file = Some(PathBuf::from(&args[i]));
            }
            "--json" => as_json = true,
            other => {
                eprintln!("reason=session-record-invalid unknown argument `{other}`");
                process::exit(3);
            }
        }
        i += 1;
    }

    let Some(file) = file_path else {
        eprintln!("reason=session-record-invalid missing required --file <path>");
        process::exit(3);
    };
    let file_str = file.to_string_lossy().into_owned();

    let validation = load_and_validate_file(&file, repo_root.as_deref()).and_then(|rec| {
        if let Some(ref cpath) = constants_file {
            validate_step7_constants_file(&rec, cpath)?;
        }
        Ok(rec)
    });

    match validation {
        Ok(rec) => {
            if as_json {
                let rep = Report {
                    field: None,
                    file: &file_str,
                    message: None,
                    ok: true,
                    reason: None,
                    schema: &rec.schema,
                    step: Some(rec.step),
                    verdict: Some(rec.verdict.as_str()),
                };
                match canon::to_canonical(&rep) {
                    Ok(b) => println!("{}", b.as_str()),
                    Err(e) => {
                        eprintln!("reason=session-record-invalid serialize error: {e}");
                        process::exit(3);
                    }
                }
            } else {
                println!(
                    "validate_session_record: ok (step {}, verdict {}, schema {})",
                    rec.step, rec.verdict, rec.schema
                );
            }
            process::exit(0);
        }
        Err(err) => {
            eprintln!("{err}");
            if as_json {
                let rep = Report {
                    field: Some(&err.field),
                    file: &file_str,
                    message: Some(&err.message),
                    ok: false,
                    reason: Some(err.reason.as_str()),
                    schema: SESSION_STEP_SCHEMA,
                    step: None,
                    verdict: None,
                };
                if let Ok(b) = canon::to_canonical(&rep) {
                    println!("{}", b.as_str());
                }
            }
            process::exit(3);
        }
    }
}
