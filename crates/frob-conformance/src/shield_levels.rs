#![deny(unsafe_code)]

//! The numbers a runtime shield is judged by (`N22b-27`, `OPEN-SHIELD-2`): the calibration level α,
//! the violation budget per episode, and the confidence of a stated bound.
//!
//! `registries/shield_levels.toml` is the one place that states them. Shields, their calibration, the
//! bound estimator and the gate scripts read it here, and [`second_definitions`] finds a copy written
//! anywhere else. Until the project owner has signed a decision, the entry must hold the default and
//! say so. The numbers are about the model: they authorize nothing about a physical robot.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use frob_core::canon::{CanonError, Canonical, Value as CanonValue, to_canonical};
use frob_core::proof::Ratio;
use frob_core::registry::toml::{self, Fields, TomlError, Value};
use frob_core::testkit::l6_l7::number_bindings;

pub use frob_core::testkit::det::exact_binomial_upper;

use crate::bets::is_valid_iso_date;
use crate::exit::open::{self, OpenQuestionRow, OpenStatus};

pub const PATH: &str = "registries/shield_levels.toml";
pub const SCHEMA: &str = "frob.shield-levels/1";
/// The open question these numbers answer.
pub const QUESTION: &str = "OPEN-SHIELD-2";
/// The budget that holds for every task family without a row of its own.
pub const EVERY_FAMILY: &str = "default";

/// What α and the budget must be while the question is undecided. This checks the entry; it is not a
/// source for anyone else.
const UNDECIDED: &str = "1/1000";
const UNDECIDED_CONFIDENCE: &str = "19/20";
/// `GATE-SHIELD-04` accepts an empirical coverage down to 1 − α minus this many hundredths.
const COVERAGE_SLACK_HUNDREDTHS: u128 = 1;
const MAX_DENOMINATOR: i128 = 1_000_000_000;

/// The entry is unusable, or its numbers may not judge the data at hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelsError {
    pub field: String,
    pub message: String,
}

impl LevelsError {
    fn new(field: &str, message: impl Into<String>) -> Self {
        Self {
            field: field.to_owned(),
            message: message.into(),
        }
    }
}

impl fmt::Display for LevelsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{PATH}: `{}`: {}", self.field, self.message)
    }
}

impl std::error::Error for LevelsError {}

/// A probability strictly between 0 and 1, held exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Level(Ratio);

/// Too few calibration episodes for any finite margin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InsufficientCalibration {
    pub episodes: u64,
    pub needed: u64,
}

impl fmt::Display for InsufficientCalibration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "insufficient-calibration: {} episodes, {} needed",
            self.episodes, self.needed
        )
    }
}

impl std::error::Error for InsufficientCalibration {}

impl Level {
    /// Reads a reduced fraction such as `1/1000`. One spelling per number keeps the entry comparable.
    pub fn parse(field: &str, text: &str) -> Result<Self, LevelsError> {
        let part = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| s.parse::<i128>().ok())
                .flatten()
                .filter(|n| (1..=MAX_DENOMINATOR).contains(n))
        };
        text.split_once('/')
            .and_then(|(n, d)| Some((part(n)?, part(d)?)))
            .filter(|(n, d)| n < d)
            .and_then(|(n, d)| Ratio::new(n, d).ok())
            .filter(|r| r.to_string() == text)
            .map(Self)
            .ok_or_else(|| {
                LevelsError::new(
                    field,
                    format!(
                        "`{text}` is not a reduced fraction strictly between 0 and 1, such as 1/1000"
                    ),
                )
            })
    }

    /// (events, trials), both positive, events < trials.
    fn parts(self) -> (u128, u128) {
        (self.0.numer().unsigned_abs(), self.0.denom())
    }

    #[must_use]
    pub fn as_f64(self) -> f64 {
        let (n, d) = self.parts();
        n as f64 / d as f64
    }

    /// The fewest calibration episodes for which a margin at this level exists: ⌈(1 − α)/α⌉.
    #[must_use]
    pub fn min_calibration_size(self) -> u64 {
        let (n, d) = self.parts();
        u64::try_from((d - n).div_ceil(n)).unwrap_or(u64::MAX)
    }

    /// The rank of the score that is the margin: the ⌈(n + 1)(1 − α)⌉-th smallest of n. The `+ 1` is
    /// what makes coverage hold for the next episode; without it, too few episodes would still give
    /// a finite margin.
    pub fn conformal_index(self, episodes: u64) -> Result<u64, InsufficientCalibration> {
        let (n, d) = self.parts();
        let rank = ((u128::from(episodes) + 1) * (d - n)).div_ceil(d);
        u64::try_from(rank)
            .ok()
            .filter(|&rank| rank <= episodes)
            .ok_or(InsufficientCalibration {
                episodes,
                needed: self.min_calibration_size(),
            })
    }

    /// The most held-out episodes that may exceed the margin while coverage is at least 1 − α − 0.01.
    #[must_use]
    pub fn exceedances_allowed(self, episodes: u64) -> u64 {
        let (n, d) = self.parts();
        let allowed = u128::from(episodes) * (100 * n + COVERAGE_SLACK_HUNDREDTHS * d) / (100 * d);
        u64::try_from(allowed).unwrap_or(u64::MAX).min(episodes)
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Who fixed the numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Nobody yet; the conservative default holds.
    Default,
    /// The owner, in the decision record at `path`, on the day `decided_on` (`YYYY-MM-DD`).
    Record { path: String, decided_on: String },
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => write!(f, "default: {QUESTION} undecided"),
            Self::Record { path, decided_on } => write!(f, "decided on {decided_on}: {path}"),
        }
    }
}

/// The loaded entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShieldLevels {
    pub alpha: Level,
    /// By task family, always with a row [`EVERY_FAMILY`].
    budgets: BTreeMap<String, Level>,
    /// Confidence of a stated upper bound.
    pub confidence: Level,
    pub source: Source,
}

impl ShieldLevels {
    /// Reads the entry under `root` and holds it against the open-question register beside it.
    pub fn load(root: &Path) -> Result<Self, LevelsError> {
        let bytes = fs::read(root.join(PATH))
            .map_err(|e| LevelsError::new("file", format!("cannot be read: {e}")))?;
        let levels = Self::parse(&bytes)?;
        levels.agrees_with(&question(root)?)?;
        Ok(levels)
    }

    /// Parses and checks the entry on its own.
    pub fn parse(bytes: &[u8]) -> Result<Self, LevelsError> {
        let Entry {
            schema,
            alpha,
            confidence,
            source,
            decided_on,
            budget,
            families,
        } = Entry::read(bytes)?;
        if schema != SCHEMA {
            return Err(LevelsError::new(
                "schema",
                format!("is `{schema}`, expected `{SCHEMA}`"),
            ));
        }
        let alpha = Level::parse("alpha", &alpha)?;
        let confidence = Level::parse("confidence", &confidence)?;
        let budgets = budgets(budget, families)?;
        let source = match (source.as_str(), decided_on) {
            ("default", None) => Source::Default,
            ("default", Some(_)) => {
                return Err(LevelsError::new(
                    "decided_on",
                    "is set, but `source` says that nobody decided",
                ));
            }
            (path, Some(day)) if path.starts_with("docs/adr/") && is_valid_iso_date(&day) => {
                Source::Record {
                    path: path.to_owned(),
                    decided_on: day,
                }
            }
            (path, _) if !path.starts_with("docs/adr/") => {
                return Err(LevelsError::new(
                    "source",
                    format!("is `{path}`; it must be `default` or a decision record in docs/adr/"),
                ));
            }
            _ => {
                return Err(LevelsError::new(
                    "decided_on",
                    "must be the day of the decision, as YYYY-MM-DD",
                ));
            }
        };
        let levels = Self {
            alpha,
            budgets,
            confidence,
            source,
        };
        if levels.source == Source::Default {
            levels.must_be_the_default()?;
        }
        Ok(levels)
    }

    fn must_be_the_default(&self) -> Result<(), LevelsError> {
        let undecided = |field: &str, value: String, default: &str| {
            if value == default {
                return Ok(());
            }
            Err(LevelsError::new(
                field,
                format!(
                    "is {value}, but {QUESTION} is undecided and its default is {default}; \
                     only a signed decision changes it"
                ),
            ))
        };
        undecided("alpha", self.alpha.to_string(), UNDECIDED)?;
        undecided(
            "confidence",
            self.confidence.to_string(),
            UNDECIDED_CONFIDENCE,
        )?;
        for budget in self.budgets.values() {
            undecided("violation_budget", budget.to_string(), UNDECIDED)?;
        }
        Ok(())
    }

    /// The entry and the register must tell the same story about who decided. The register's own
    /// loader accepts a decided row only with a record that the owner signed.
    fn agrees_with(&self, row: &OpenQuestionRow) -> Result<(), LevelsError> {
        let decided = row.status == OpenStatus::Decided;
        let agrees = match &self.source {
            Source::Default => !decided,
            Source::Record { path, .. } => decided && row.adr == *path,
        };
        if agrees {
            return Ok(());
        }
        Err(LevelsError::new(
            "source",
            format!(
                "says `{}`, but {} has {QUESTION} as `{}` with the record `{}`",
                self.source,
                open::OPEN_PATH,
                row.status.as_str(),
                row.adr
            ),
        ))
    }

    /// The budget of a task family: its own row, or the one for every family.
    #[must_use]
    pub fn violation_budget(&self, family: &str) -> Level {
        self.budgets
            .get(family)
            .copied()
            .unwrap_or_else(|| self.budgets[EVERY_FAMILY])
    }

    /// The smallest violation bound that `episodes` episodes can state: no event in any of the
    /// bound's three terms, each at a third of the allowed error.
    #[must_use]
    pub fn smallest_stated_bound(&self, episodes: usize) -> f64 {
        3.0 * exact_binomial_upper(0, episodes, self.allowed_error() / 3.0)
    }

    /// One-sided upper bound on the violation probability after `violations` in `episodes`.
    #[must_use]
    pub fn violation_upper_bound(&self, violations: usize, episodes: usize) -> f64 {
        exact_binomial_upper(violations, episodes, self.allowed_error())
    }

    /// 1 − confidence, subtracted exactly.
    fn allowed_error(&self) -> f64 {
        let (n, d) = self.confidence.parts();
        (d - n) as f64 / d as f64
    }

    /// Refuses to judge gate data that may be older than the numbers. A decision on the same day is
    /// refused too, because dates alone cannot show which came first.
    pub fn require_fixed_before(&self, first_episode_on: &str) -> Result<(), LevelsError> {
        if !is_valid_iso_date(first_episode_on) {
            return Err(LevelsError::new(
                "decided_on",
                format!("cannot be compared with `{first_episode_on}`, which is not YYYY-MM-DD"),
            ));
        }
        match &self.source {
            Source::Record { decided_on, .. } if decided_on.as_str() >= first_episode_on => {
                Err(LevelsError::new(
                    "decided_on",
                    format!(
                        "is {decided_on}, but the first gate episode was drawn on \
                         {first_episode_on}; a level is fixed before the data it judges"
                    ),
                ))
            }
            _ => Ok(()),
        }
    }

    /// Every number a second definition could copy.
    fn values(&self) -> Vec<f64> {
        let default = Level::parse("default", UNDECIDED).expect("a reduced fraction");
        let mut values: Vec<f64> = self
            .budgets
            .values()
            .chain([&self.alpha, &default])
            .map(|l| l.as_f64())
            .collect();
        values.sort_by(f64::total_cmp);
        values.dedup_by_key(|v| v.to_bits());
        values
    }
}

impl fmt::Display for ShieldLevels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "alpha {}, violation budget", self.alpha)?;
        for (family, budget) in &self.budgets {
            write!(f, " {budget} ({family})")?;
        }
        write!(f, ", confidence {}; {}", self.confidence, self.source)
    }
}

/// The entry as written, before any of it is judged.
struct Entry {
    schema: String,
    alpha: String,
    confidence: String,
    source: String,
    decided_on: Option<String>,
    budget: Option<String>,
    families: Option<Vec<(String, String)>>,
}

impl Entry {
    fn read(bytes: &[u8]) -> Result<Self, LevelsError> {
        let malformed = |e: TomlError| LevelsError::new("file", e.to_string());
        let mut top = Fields::new(toml::parse(bytes).map_err(malformed)?, "shield_levels");
        let entry = Self {
            schema: required(&mut top, "schema")?,
            alpha: required(&mut top, "alpha")?,
            confidence: required(&mut top, "confidence")?,
            source: required(&mut top, "source")?,
            decided_on: optional(&mut top, "decided_on")?,
            budget: optional(&mut top, "violation_budget")?,
            families: top
                .opt_array("family")
                .map_err(|e| LevelsError::new("family", e.to_string()))?
                .map(|rows| rows.into_iter().map(|row| family(row.value)).collect())
                .transpose()
                .map_err(|e| top.fail(e))?,
        };
        top.finish().map_err(malformed)?;
        Ok(entry)
    }
}

fn optional(fields: &mut Fields, key: &str) -> Result<Option<String>, LevelsError> {
    fields
        .opt_str(key)
        .map_err(|e| LevelsError::new(key, e.to_string()))
}

fn required(fields: &mut Fields, key: &str) -> Result<String, LevelsError> {
    optional(fields, key)?.ok_or_else(|| fields.fail(LevelsError::new(key, "is missing")))
}

fn family(row: Value) -> Result<(String, String), LevelsError> {
    let Value::Table(table) = row else {
        return Err(LevelsError::new("family", "must be a list of tables"));
    };
    let mut row = Fields::new(table, "family");
    let pair = (
        required(&mut row, "name")?,
        required(&mut row, "violation_budget")?,
    );
    row.finish()
        .map_err(|e| LevelsError::new("family", e.to_string()))?;
    Ok(pair)
}

/// `violation_budget = "1/1000"`, or one `[[family]]` table per task family with a default row.
fn budgets(
    single: Option<String>,
    families: Option<Vec<(String, String)>>,
) -> Result<BTreeMap<String, Level>, LevelsError> {
    let field = "violation_budget";
    let rows = match (single, families) {
        (Some(budget), None) => vec![(EVERY_FAMILY.to_owned(), budget)],
        (None, Some(rows)) => rows,
        (None, None) => return Err(LevelsError::new(field, "is missing")),
        (Some(_), Some(_)) => {
            return Err(LevelsError::new(
                field,
                "is stated once for every family and again per family",
            ));
        }
    };
    let mut out = BTreeMap::new();
    for (name, budget) in rows {
        let budget = Level::parse(field, &budget)?;
        if name.is_empty() || out.contains_key(&name) {
            return Err(LevelsError::new(
                "family",
                format!("`{name}` is empty or stated twice"),
            ));
        }
        out.insert(name, budget);
    }
    if !out.contains_key(EVERY_FAMILY) {
        return Err(LevelsError::new(
            "family",
            format!("has no row `{EVERY_FAMILY}`, so an unlisted family has no budget"),
        ));
    }
    Ok(out)
}

fn question(root: &Path) -> Result<OpenQuestionRow, LevelsError> {
    let register = open::load_register(root)
        .map_err(|e| LevelsError::new("source", format!("cannot be checked: {e}")))?;
    register.resolve(QUESTION).cloned().ok_or_else(|| {
        LevelsError::new(
            "source",
            format!("cannot be checked: {} has no {QUESTION}", open::OPEN_PATH),
        )
    })
}

/// One of the numbers, written out under one of their names outside the entry.
#[derive(Debug, Clone, PartialEq)]
pub struct SecondDefinition {
    /// Relative to the root.
    pub file: PathBuf,
    pub line: usize,
    pub name: String,
    pub value: f64,
}

impl fmt::Display for SecondDefinition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: `{}` is set to {}; read it from {PATH} instead",
            self.file.display(),
            self.line,
            self.name,
            self.value
        )
    }
}

const SOURCE_DIRS: &[&str] = &[
    "apps", "bindings", "crates", "derive", "scripts", "spark", "surface", "worker",
];

/// Finds the numbers written out a second time in the Rust sources and scripts under `root`.
pub fn second_definitions(root: &Path, levels: &ShieldLevels) -> io::Result<Vec<SecondDefinition>> {
    let mut files = Vec::new();
    for dir in SOURCE_DIRS {
        let dir = root.join(dir);
        if dir.is_dir() {
            source_files(&dir, &mut files)?;
        }
    }
    files.sort();
    let values = levels.values();
    let mut out = Vec::new();
    for path in files {
        let text = String::from_utf8_lossy(&fs::read(&path)?).into_owned();
        let found: Vec<(String, f64, usize)> = if path.extension().is_some_and(|e| e == "rs") {
            number_bindings(&text)
                .into_iter()
                .map(|b| (b.name, b.value, b.line))
                .collect()
        } else {
            script_bindings(&text)
        };
        for (name, value, line) in found {
            if is_level_name(&name) && values.iter().any(|v| v.to_bits() == value.to_bits()) {
                out.push(SecondDefinition {
                    file: path.strip_prefix(root).unwrap_or(&path).to_owned(),
                    line,
                    name,
                    value,
                });
            }
        }
    }
    Ok(out)
}

fn is_level_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.strip_prefix("shield_").unwrap_or(&name);
    matches!(name, "alpha" | "violation_budget")
}

fn source_files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let (kind, name) = (entry.file_type()?, entry.file_name());
        let name = name.to_string_lossy();
        if kind.is_dir() {
            if !name.starts_with('.') && !matches!(&*name, "target" | "node_modules") {
                source_files(&entry.path(), out)?;
            }
        } else if kind.is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|e| e == "rs" || e == "py" || e == "sh")
        {
            out.push(entry.path());
        }
    }
    Ok(())
}

/// `name = 0.001`, `"name": 1e-3`, `name: float = 1/1000`, `name=0.001` and `--name 0.001` in a Python
/// or shell script, outside comments. An option's hyphens count as underscores.
fn script_bindings(text: &str) -> Vec<(String, f64, usize)> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = without_comment(line);
        let mut rest = line;
        while let Some(start) = rest.find(|c: char| c.is_ascii_alphabetic() || c == '_') {
            let is_option = rest[..start].ends_with("--");
            let end = rest[start..]
                .find(|c: char| !(word(c) || is_option && c == '-'))
                .map_or(rest.len(), |n| start + n);
            let (before, name, after) = (&rest[..start], &rest[start..end], &rest[end..]);
            // The digits of `1e` in `x1e` or `0x1f` are not the start of a name.
            if !before.ends_with(word)
                && let Some(value) = script_value(after, is_option)
            {
                out.push((name.replace('-', "_"), value, index + 1));
            }
            rest = after;
        }
    }
    out
}

fn without_comment(line: &str) -> &str {
    let (mut quote, mut previous) = (None, ' ');
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (None, '#') if previous.is_whitespace() => return &line[..at],
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            _ => {}
        }
        previous = c;
    }
    line
}

fn script_value(after: &str, is_option: bool) -> Option<f64> {
    let closed = after.trim_start_matches(['"', '\'', ']']);
    let spaced = closed.trim_start();
    let value = if let Some(value) = spaced.strip_prefix('=') {
        value
    } else if let Some(value) = spaced.strip_prefix(':') {
        // An annotated Python name: skip the type.
        match value.split_once('=') {
            Some((kind, value)) if !kind.contains(|c: char| c.is_ascii_digit() || c == ',') => {
                value
            }
            _ => value,
        }
    } else if is_option && spaced.len() < closed.len() {
        spaced
    } else {
        return None;
    };
    let value = value.trim_start().trim_start_matches(['"', '\'']);
    let (first, rest) = leading_number(value)?;
    match rest.trim_start().strip_prefix('/') {
        Some(rest) => leading_number(rest.trim_start()).map(|(second, _)| first / second),
        None => Some(first),
    }
}

/// The longest number at the start of `text`, and what follows it.
fn leading_number(text: &str) -> Option<(f64, &str)> {
    let end = text
        .char_indices()
        .find(|&(at, c)| {
            let exponent_sign =
                matches!(c, '+' | '-') && at > 0 && text[..at].ends_with(['e', 'E']);
            !(c.is_ascii_digit() || matches!(c, '.' | '_' | 'e' | 'E') || exponent_sign)
        })
        .map_or(text.len(), |(at, _)| at);
    let number = text[..end].replace('_', "").parse().ok()?;
    Some((number, &text[end..]))
}

struct Report<'a> {
    root: &'a Path,
    levels: &'a ShieldLevels,
    question: &'a OpenQuestionRow,
}

impl Canonical for Report<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        let levels = self.levels;
        w.object(|o| {
            o.str("alpha", &levels.alpha.to_string())?;
            o.member("arithmetic", |v| {
                v.object(|o| {
                    o.int53(
                        "calibration_episodes_min",
                        count(levels.alpha.min_calibration_size()),
                    )?;
                    o.int53(
                        "exceedances_allowed_of_10000",
                        count(levels.alpha.exceedances_allowed(10_000)),
                    )?;
                    o.f64_shortest(
                        "smallest_stated_bound_at_15000",
                        levels.smallest_stated_bound(15_000),
                    )?;
                    o.f64_shortest(
                        "zero_violations_upper_at_5000",
                        levels.violation_upper_bound(0, 5_000),
                    )
                })
            })?;
            o.str("confidence", &levels.confidence.to_string())?;
            o.member("question", |v| {
                v.object(|o| {
                    o.str("adr", &self.question.adr)?;
                    o.str("id", QUESTION)?;
                    o.str("status", self.question.status.as_str())
                })
            })?;
            o.str("root", &self.root.to_string_lossy())?;
            o.str("source", &levels.source.to_string())?;
            o.member("violation_budget", |v| {
                v.object(|o| {
                    for (family, budget) in &levels.budgets {
                        o.str(family, &budget.to_string())?;
                    }
                    Ok(())
                })
            })
        })
    }
}

fn count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

const USAGE: &str =
    "usage: shield_levels [--json] [--root <dir>] [--lint] [--first-episode <YYYY-MM-DD>]";

/// The `shield_levels` example: prints the entry, and on request looks for second definitions and
/// checks that the numbers are older than the first gate episode. Exit 0, 2 for wrong arguments or a
/// failed write, 3 for a refusal.
pub fn run_cli(args: &[String], out: &mut dyn Write, err: &mut dyn Write) -> Result<(), u8> {
    let (mut root, mut json, mut lint, mut first_episode) = (None, false, false, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--lint" => lint = true,
            "--root" | "--first-episode" => {
                let Some(value) = args.next() else {
                    return refuse(err, 2, USAGE);
                };
                if arg == "--root" {
                    root = Some(PathBuf::from(value));
                } else {
                    first_episode = Some(value);
                }
            }
            _ => return refuse(err, 2, USAGE),
        }
    }
    let root = root.unwrap_or_else(open::workspace_root);
    let levels = ShieldLevels::load(&root).or_else(|e| refuse(err, 3, e))?;
    if let Some(day) = first_episode {
        levels
            .require_fixed_before(day)
            .or_else(|e| refuse(err, 3, e))?;
    }
    if lint {
        let found = second_definitions(&root, &levels).or_else(|e| refuse(err, 2, e))?;
        if !found.is_empty() {
            let lines: Vec<String> = found.iter().map(ToString::to_string).collect();
            return refuse(err, 3, lines.join("\n"));
        }
    }
    let text = if json {
        let question = question(&root).or_else(|e| refuse(err, 3, e))?;
        let report = Report {
            root: &root,
            levels: &levels,
            question: &question,
        };
        let bytes = to_canonical(&report).or_else(|e| refuse(err, 2, e))?;
        bytes.as_str().to_owned()
    } else {
        levels.to_string()
    };
    writeln!(out, "{text}").or_else(|e| refuse(err, 2, e))
}

fn refuse<T>(err: &mut dyn Write, code: u8, message: impl fmt::Display) -> Result<T, u8> {
    // The exit code already carries the refusal if stderr is closed.
    let _ = writeln!(err, "{message}");
    Err(code)
}
