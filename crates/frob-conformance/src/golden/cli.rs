//! Command line of `frob-golden` (`NJL-07`).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use frob_core::canon::{self, CanonError, Canonical, to_canonical};

use super::bless::{Request, bless};
use super::fields::{Class, Comparison, FieldRules};
use super::story::{self, FactResult, Outcome};
use super::{ARTIFACTS, FIELDS, Finding, GOLDEN_DIR, GoldenError, Tree, read_text};

const USAGE: &str = "usage: frob-golden check [--artifact Ln] [--story] [--produced FILE=PATH] [--json] [--dir DIR]
       frob-golden resolve [--artifact Ln] [--dir DIR]
       frob-golden bless --artifact Ln --from LOG --reviewed-by SESSION --implemented-by SESSIONS [--dir DIR]

--produced compares a document of the program with the golden file FILE of the artifact, field by field.
Exit codes: 0 clean, 1 findings or a refusal, 2 usage or an unreadable tree.";

struct Args {
    command: String,
    dir: PathBuf,
    artifact: Option<String>,
    story: bool,
    json: bool,
    produced: Vec<(String, PathBuf)>,
    from: Option<PathBuf>,
    reviewed_by: String,
    implemented_by: String,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let (command, rest) = args.split_first().ok_or("no command")?;
    let allowed: &[&str] = match command.as_str() {
        "check" => &["--artifact", "--story", "--produced", "--json", "--dir"],
        "resolve" => &["--artifact", "--dir"],
        "bless" => &[
            "--artifact",
            "--from",
            "--reviewed-by",
            "--implemented-by",
            "--dir",
        ],
        other => return Err(format!("unknown command `{other}`")),
    };
    let mut out = Args {
        command: command.clone(),
        dir: PathBuf::from(GOLDEN_DIR),
        artifact: None,
        story: false,
        json: false,
        produced: Vec::new(),
        from: None,
        reviewed_by: String::new(),
        implemented_by: String::new(),
    };
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        if !allowed.contains(&flag.as_str()) {
            return Err(format!("{command} has no argument `{flag}`"));
        }
        match flag.as_str() {
            "--story" => out.story = true,
            "--json" => out.json = true,
            _ => {
                let value = rest.next().ok_or_else(|| format!("{flag} needs a value"))?;
                match flag.as_str() {
                    "--artifact" => out.artifact = Some(value.clone()),
                    "--dir" => out.dir = PathBuf::from(value),
                    "--from" => out.from = Some(PathBuf::from(value)),
                    "--reviewed-by" => out.reviewed_by.clone_from(value),
                    "--implemented-by" => out.implemented_by.clone_from(value),
                    _ => {
                        let (file, path) = value
                            .split_once('=')
                            .ok_or_else(|| format!("{flag} needs FILE=PATH"))?;
                        out.produced.push((file.to_owned(), PathBuf::from(path)));
                    }
                }
            }
        }
    }
    if let Some(artifact) = out.artifact.as_deref().filter(|a| !ARTIFACTS.contains(a)) {
        return Err(format!("`{artifact}` is none of {}", ARTIFACTS.join(", ")));
    }
    if out.artifact.is_none() && (!out.produced.is_empty() || command == "bless") {
        return Err("--artifact is missing".to_owned());
    }
    Ok(out)
}

/// What `check` found.
struct Report {
    files: usize,
    findings: Vec<Finding>,
    produced: Vec<(String, Comparison)>,
    facts: Option<Vec<FactResult>>,
    /// Artifacts with a file in the manifest.
    artifacts: Vec<String>,
    /// Abbreviation, defining artifact and full identity, which is empty until it is blessed.
    identities: Vec<[String; 3]>,
}

impl Report {
    fn clean(&self) -> bool {
        let facts = self.facts.iter().flatten();
        self.findings.is_empty()
            && self.produced.iter().all(|(_, c)| c.mismatches.is_empty())
            && facts.into_iter().all(|f| f.outcome != Outcome::Fail)
    }
}

const fn word(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Pass => "pass",
        Outcome::Fail => "fail",
        Outcome::NotDue(_) => "not-due",
    }
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl Canonical for Report {
    fn write(&self, w: canon::Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("artifacts", |a| {
                for artifact in &self.artifacts {
                    a.push_str(artifact);
                }
                Ok(())
            })?;
            if let Some(facts) = &self.facts {
                o.array("facts", |a| {
                    for fact in facts {
                        a.push_object(|o| write_fact(o, fact))?;
                    }
                    Ok(())
                })?;
            }
            o.int53("files", count(self.files))?;
            o.array("findings", |a| {
                for (file, e) in &self.findings {
                    a.push_object(|o| {
                        o.str("file", file)?;
                        o.str("message", &e.message)?;
                        o.str("reason", e.reason)
                    })?;
                }
                Ok(())
            })?;
            o.array("identities", |a| {
                for [abbrev, defined_by, full] in &self.identities {
                    a.push_object(|o| {
                        o.str("abbrev", abbrev)?;
                        o.str("defined_by", defined_by)?;
                        o.str("full", full)
                    })?;
                }
                Ok(())
            })?;
            o.bool("ok", self.clean())?;
            o.array("produced", |a| {
                for (file, comparison) in &self.produced {
                    a.push_object(|o| write_comparison(o, file, comparison))?;
                }
                Ok(())
            })?;
            o.str("schema", "frob.golden-check/1")
        })
    }
}

fn write_fact(o: &mut canon::Object<'_>, fact: &FactResult) -> Result<(), CanonError> {
    let missing: &[&str] = match &fact.outcome {
        Outcome::NotDue(missing) => missing,
        _ => &[],
    };
    o.array("checks", |a| {
        for check in &fact.checks {
            a.push_object(|o| {
                o.str("expected", &check.expected)?;
                o.bool("holds", check.holds())?;
                o.str("name", &check.name)?;
                o.str("observed", &check.observed)
            })?;
        }
        Ok(())
    })?;
    o.int53("fact", i64::from(fact.number))?;
    o.array("missing", |a| {
        for artifact in missing {
            a.push_str(artifact);
        }
        Ok(())
    })?;
    o.str("outcome", word(&fact.outcome))?;
    o.array("reads", |a| {
        for artifact in fact.reads {
            a.push_str(artifact);
        }
        Ok(())
    })?;
    o.str("since", fact.since.as_str())?;
    o.str("title", fact.title)
}

fn write_comparison(
    o: &mut canon::Object<'_>,
    file: &str,
    comparison: &Comparison,
) -> Result<(), CanonError> {
    o.object("compared", |o| {
        for (class, n) in Class::ALL.iter().zip(comparison.compared) {
            o.int53(class.as_str(), count(n))?;
        }
        Ok(())
    })?;
    o.str("file", file)?;
    o.array("mismatches", |a| {
        for m in &comparison.mismatches {
            a.push_object(|o| {
                o.str("class", m.class.as_str())?;
                o.str("expected", &m.expected)?;
                o.str("observed", &m.observed)?;
                o.str("pointer", &m.pointer)
            })?;
        }
        Ok(())
    })
}

fn text_report(report: &Report, out: &mut dyn Write) -> std::io::Result<()> {
    for (file, e) in &report.findings {
        writeln!(out, "{file}: {e}")?;
    }
    for (file, comparison) in &report.produced {
        let counts: Vec<String> = Class::ALL
            .iter()
            .zip(comparison.compared)
            .map(|(class, n)| format!("{n} {}", class.as_str()))
            .collect();
        writeln!(out, "{file}: {}", counts.join(", "))?;
        for m in &comparison.mismatches {
            let class = m.class.as_str();
            writeln!(
                out,
                "  {} ({class}): {}, expected {}",
                m.pointer, m.observed, m.expected
            )?;
        }
    }
    if let Some(facts) = &report.facts {
        for fact in facts {
            let title = fact.title;
            match &fact.outcome {
                Outcome::NotDue(missing) => {
                    let missing = missing.join(", ");
                    writeln!(
                        out,
                        "fact {}: not-due, {missing} missing: {title}",
                        fact.number
                    )?;
                }
                outcome => writeln!(out, "fact {}: {}: {title}", fact.number, word(outcome))?,
            }
            for check in fact.checks.iter().filter(|c| !c.holds()) {
                let (name, observed, expected) = (&check.name, &check.observed, &check.expected);
                writeln!(out, "  {name}: `{observed}`, expected `{expected}`")?;
            }
        }
        let tally = |outcome: &str| facts.iter().filter(|f| word(&f.outcome) == outcome).count();
        let (pass, fail, not_due) = (tally("pass"), tally("fail"), tally("not-due"));
        writeln!(
            out,
            "facts: {pass} passed, {fail} failed, {not_due} not due"
        )?;
    }
    writeln!(
        out,
        "{} golden files, {} findings",
        report.files,
        report.findings.len()
    )
}

fn check(args: &Args) -> Result<Report, GoldenError> {
    let tree = Tree::load(&args.dir)?;
    let artifact = args.artifact.as_deref();
    let mut produced = Vec::new();
    if let Some(artifact) = artifact.filter(|_| !args.produced.is_empty()) {
        let rules = FieldRules::parse(&read_text(&args.dir, &format!("{artifact}/{FIELDS}"))?)?;
        for (file, path) in &args.produced {
            let bytes = fs::read(path)
                .map_err(|e| GoldenError::new("io", format!("{}: {e}", path.display())))?;
            let comparison = rules.compare(&tree, &args.dir, artifact, file, &bytes)?;
            produced.push((file.clone(), comparison));
        }
    }
    let files = &tree.manifest.files;
    Ok(Report {
        files: files
            .iter()
            .filter(|f| artifact.is_none_or(|a| a == f.artifact))
            .count(),
        findings: tree.check(&args.dir, artifact),
        produced,
        facts: args.story.then(|| story::evaluate(&tree, &args.dir)),
        artifacts: tree
            .manifest
            .artifacts()
            .into_iter()
            .map(str::to_owned)
            .collect(),
        identities: tree
            .identities
            .rows
            .iter()
            .filter(|r| artifact.is_none_or(|a| a == r.defined_by))
            .map(|r| [r.abbrev.clone(), r.defined_by.clone(), r.full.clone()])
            .collect(),
    })
}

fn change(args: &Args, out: &mut dyn Write) -> Result<(), GoldenError> {
    let mut tree = Tree::load(&args.dir)?;
    let lines = if let (Some(log), Some(artifact)) = (&args.from, &args.artifact) {
        let record = bless(
            &mut tree,
            &args.dir,
            Request {
                artifact,
                log: Path::new(log),
                reviewed_by: &args.reviewed_by,
                implemented_by: &args.implemented_by,
            },
        )?;
        record.set
    } else {
        tree.resolve(&args.dir, args.artifact.as_deref())?
    };
    for line in lines {
        writeln!(out, "{line}").map_err(|e| GoldenError::new("io", e))?;
    }
    Ok(())
}

/// Run one command. Returns the exit code.
pub fn run_cli(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let args = match parse(args) {
        Ok(args) if args.command == "bless" && args.from.is_none() => {
            let _ = writeln!(err, "frob-golden: --from is missing\n{USAGE}");
            return 2;
        }
        Ok(args) => args,
        Err(e) => {
            let _ = writeln!(err, "frob-golden: {e}\n{USAGE}");
            return 2;
        }
    };
    if args.command != "check" {
        return match change(&args, out) {
            Ok(()) => 0,
            Err(e) => {
                let _ = writeln!(err, "reason={}\n{}", e.reason, e.message);
                1
            }
        };
    }
    let report = match check(&args) {
        Ok(report) => report,
        Err(e) => {
            let _ = writeln!(err, "reason={}\n{}", e.reason, e.message);
            return 2;
        }
    };
    let written = if args.json {
        match to_canonical(&report) {
            Ok(bytes) => out.write_all(bytes.as_bytes()).and_then(|()| writeln!(out)),
            Err(e) => Err(std::io::Error::other(e.to_string())),
        }
    } else {
        text_report(&report, out)
    };
    match written {
        Ok(()) => u8::from(!report.clean()),
        Err(e) => {
            let _ = writeln!(err, "cannot write the report: {e}");
            2
        }
    }
}
