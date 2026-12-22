#![deny(unsafe_code)]

//! `xtask check-deps`: named exceptions to rule L-5 (`N37-31`, `ADR-DEC-N37-31`).
//!
//! A third-party package may be a normal dependency of one core crate when three things agree:
//! the pair stands in [`NAMED_EXCEPTIONS`], `franken-stack.lock` has its `[[exception]]` row, and
//! the row cites a valid passing admission record at the present pin of the foundation it follows.
//! So neither a row alone nor a line in a manifest alone admits a package.
//!
//! 1. `L-5.exception-unadmitted`: the dependency is declared, and the row or its record is
//!    missing, invalid or stale.
//! 2. `L-5.exception-drift`: the declared version, the row's version and the followed
//!    foundation's own requirement (as the record re-read it) are not one version.
//! 3. `L-5.exception-use`: Rust source outside `src/<module>/` and the admission test
//!    `tests/admit_<package>.rs` names the package.
//!
//! Every other edge to such a package stays `L-5.third-party`.
//!
//! Determinism class D0: reads this repository only (the record holds what was read from the
//! sibling); prints nothing (rule L-7).

use std::fs;
use std::path::Path;

use crate::check_deps::{collect_rs_files, rust_identifier_lines};
use crate::crate_map::Finding;
use crate::metadata::{DeclaredDep, DepKind, PackageMeta, normalize_rel_path};
use crate::stack::admission::{self, AdmissionStatus};
use crate::stack::lock::{ExceptionRow, StackLock};

/// The declared dependency has no valid, current admission.
pub const RULE_L5_EXCEPTION_UNADMITTED: &str = "L-5.exception-unadmitted";
/// Two of the three versions that must be one differ.
pub const RULE_L5_EXCEPTION_DRIFT: &str = "L-5.exception-drift";
/// Source outside the confinement names the package.
pub const RULE_L5_EXCEPTION_USE: &str = "L-5.exception-use";

/// The rules of this module, registered in `check_deps::OWNED_RULES`.
pub const EXCEPTION_RULES: &[&str] = &[
    RULE_L5_EXCEPTION_UNADMITTED,
    RULE_L5_EXCEPTION_DRIFT,
    RULE_L5_EXCEPTION_USE,
];

/// The `facts_reread` entry that holds the followed foundation's requirement on the package.
pub const FOLLOWED_REQUIREMENT_FACT: &str = "followed_requirement";

/// One `(crate, package)` pair that an accepted ADR excepts from rule L-5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamedException {
    pub crate_name: &'static str,
    pub package: &'static str,
    pub adr: &'static str,
    /// The foundation whose pin the package follows.
    pub follows: &'static str,
    /// The gate its admission records are filed under.
    pub admission_gate: &'static str,
}

/// Every named exception. A new entry needs its own accepted ADR.
pub const NAMED_EXCEPTIONS: &[NamedException] = &[NamedException {
    crate_name: "frob-verbs",
    package: "cap-std",
    adr: "docs/adr/ADR-DEC-N37-31-cap-std-path-jail.md",
    follows: "FD-FMCP",
    admission_gate: "ADMIT-CAP-STD",
}];

/// Judge a third-party edge of a core crate. Returns `false` when no named exception covers the
/// edge, and the caller then reports `L-5.third-party`.
pub(crate) fn check_exception_edge(
    repo_root: &Path,
    pkg: &PackageMeta,
    dep: &DeclaredDep,
    stack_lock: &StackLock,
    findings: &mut Vec<Finding>,
) -> bool {
    let is_git = dep.source.as_deref().is_some_and(|s| s.starts_with("git+"));
    // A renamed dependency would hide from the source scan, so it is not covered.
    if dep.kind != DepKind::Normal || dep.path.is_some() || dep.rename.is_some() || is_git {
        return false;
    }
    let Some(named) = NAMED_EXCEPTIONS
        .iter()
        .find(|x| x.crate_name == pkg.name && x.package == dep.name)
    else {
        return false;
    };
    let mut push = |rule, message: String, repair: String| {
        findings.push(Finding {
            rule,
            subject: format!("{} -> {}", pkg.name, dep.name),
            path: pkg.rel_manifest.clone(),
            line: None,
            message,
            repair,
        });
    };

    let Some(row) = stack_lock
        .exceptions
        .iter()
        .find(|x| x.package == dep.name && x.confined_to == pkg.name)
    else {
        push(
            RULE_L5_EXCEPTION_UNADMITTED,
            format!(
                "`{}` depends on `{}`, and franken-stack.lock has no [[exception]] row for the pair (rule L-5)",
                pkg.name, dep.name
            ),
            format!(
                "restore the [[exception]] row of `{}` or remove the dependency",
                dep.name
            ),
        );
        return true;
    };

    if dep.req != row.version.as_str() {
        push(
            RULE_L5_EXCEPTION_DRIFT,
            format!(
                "`{}` requires `{}` `{}`, but its [[exception]] row admits `{}` (rule L-5)",
                pkg.name, dep.name, dep.req, row.version
            ),
            format!("require `{}`, or admit the new version", row.version),
        );
    }
    match followed_requirement(repo_root, named, row, stack_lock) {
        Ok(followed) if followed == row.version.as_str() => {}
        Ok(followed) => push(
            RULE_L5_EXCEPTION_DRIFT,
            format!(
                "the [[exception]] row admits `{}` `{}`, but `{}` requires `{followed}` at its pin; the lockfile would hold two copies (rule L-5)",
                row.package, row.version, row.follows
            ),
            format!(
                "move the row and the dependency to `{followed}` and repeat `{}`",
                row.admission_gate
            ),
        ),
        Err(reason) => push(
            RULE_L5_EXCEPTION_UNADMITTED,
            format!(
                "`{}` depends on `{}` without a current admission: {reason} (rule L-5)",
                pkg.name, dep.name
            ),
            format!(
                "have a session that did not implement the exception record `{}` with `cargo run -p frob-conformance --example admission -- record`, then name the record in the row",
                row.admission_gate
            ),
        ),
    }
    true
}

/// The followed foundation's requirement on the package, from the row's admission record.
///
/// `Err` says why the record does not admit the package now.
fn followed_requirement(
    repo_root: &Path,
    named: &NamedException,
    row: &ExceptionRow,
    stack_lock: &StackLock,
) -> Result<String, String> {
    if row.adr != named.adr || !repo_root.join(named.adr).is_file() {
        return Err(format!(
            "its decision is `{}`, and the row names `{}`; both must be that existing file",
            named.adr, row.adr
        ));
    }
    let hash = row
        .record
        .as_ref()
        .ok_or_else(|| "its row names no record".to_owned())?;
    let path = repo_root
        .join("receipts/admissions")
        .join(&row.admission_gate)
        .join(format!("{hash}.json"));
    let stored = admission::load_record_file(repo_root, &path).map_err(|f| f.message)?;
    if let Some(finding) = admission::validate(repo_root, &stored, stack_lock).first() {
        return Err(format!("{}: {}", finding.kind, finding.message));
    }
    let record = &stored.record;
    if record.status != AdmissionStatus::Pass {
        return Err(format!("record `{hash}` has status `{}`", record.status));
    }
    if record.gate != row.admission_gate
        || record.foundation != row.follows.as_str()
        || !record.covers.covers_crate(&row.package)
    {
        return Err(format!(
            "record `{hash}` is for gate `{}`, foundation `{}` and crates [{}]",
            record.gate,
            record.foundation,
            record.covers.crates.join(", ")
        ));
    }
    let pin = stack_lock
        .foundation(row.follows.as_str())
        .and_then(|f| f.git_rev.as_ref())
        .map(|rev| rev.as_str());
    if record.sibling_rev.as_deref() != pin {
        return Err(format!(
            "record `{hash}` is stale: it was taken at `{}` `{}`, and the pin is now `{}`",
            row.follows,
            record.sibling_rev.as_deref().unwrap_or("none"),
            pin.unwrap_or("none")
        ));
    }
    record
        .facts_reread
        .iter()
        .find(|f| f.fact == FOLLOWED_REQUIREMENT_FACT)
        .map(|f| f.value.clone())
        .ok_or_else(|| format!("record `{hash}` has no `{FOLLOWED_REQUIREMENT_FACT}` fact"))
}

/// Report every line of a member's Rust source that names an excepted package outside its
/// confinement. Tests, benches and examples count.
pub(crate) fn scan_exception_uses(
    members: &[PackageMeta],
    stack_lock: &StackLock,
    findings: &mut Vec<Finding>,
) {
    for exception in NAMED_EXCEPTIONS {
        let ident = exception.package.replace('-', "_");
        let module = stack_lock
            .exceptions
            .iter()
            .find(|x| x.package == exception.package)
            .map(|x| format!("src/{}/", x.module));
        let test = format!("tests/admit_{ident}.rs");
        for pkg in members {
            let mut files = Vec::new();
            for dir in ["src", "tests", "benches", "examples"] {
                collect_rs_files(&pkg.crate_dir().join(dir), &mut files);
            }
            files.push(pkg.crate_dir().join("build.rs"));
            for file in files {
                let rel = file
                    .strip_prefix(pkg.crate_dir())
                    .map_or_else(|_| normalize_rel_path(&file), normalize_rel_path);
                let allowed = pkg.name == exception.crate_name
                    && (rel == test || module.as_ref().is_some_and(|m| rel.starts_with(m)));
                if allowed {
                    continue;
                }
                let Ok(src) = fs::read_to_string(&file) else {
                    continue;
                };
                // Lexing every file of the workspace would cost seconds; few hold the word at all.
                if !src.contains(&ident) {
                    continue;
                }
                for line in rust_identifier_lines(&src, &ident) {
                    findings.push(Finding {
                        rule: RULE_L5_EXCEPTION_USE,
                        subject: format!("{}::{ident}", pkg.name),
                        path: format!("{}/{rel}", pkg.rel_dir),
                        line: Some(line),
                        message: format!(
                            "`{ident}` is named outside `{}` of `{}` (rule L-5, {})",
                            module.as_deref().unwrap_or("its module"),
                            exception.crate_name,
                            exception.adr
                        ),
                        repair: format!(
                            "go through the interface of `{}` that wraps `{}`",
                            exception.crate_name, exception.package
                        ),
                    });
                }
            }
        }
    }
}
