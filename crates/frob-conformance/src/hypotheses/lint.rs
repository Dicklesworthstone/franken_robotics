//! Wording lint and pure-std linear-time Thompson NFA pattern matcher (`N00-10` step 3).
//!
//! Enforces three rules across documents, contracts, help text, and report templates:
//! - `hyp.banned-wording`: match against a `banned` pattern of a `REFUTED`, `NARROWED`,
//!   or `ACTIVE` row (shared single pattern list with `NAB-32`).
//! - `hyp.deferred-as-lever`: match against a `banned` pattern of a `DEFERRED` row (never
//!   double-reported as `hyp.banned-wording`).
//! - `hyp.unlabelled-number`: a quantitative claim number attached to an `ACTIVE` or
//!   `NARROWED` row's claim without `HYPOTHESIS`, `TARGET`, or `FACT` label.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::hypotheses::schema::{HypothesisRegister, VerdictState};

pub const RULE_BANNED_WORDING: &str = "hyp.banned-wording";
pub const RULE_DEFERRED_AS_LEVER: &str = "hyp.deferred-as-lever";
pub const RULE_UNLABELLED_NUMBER: &str = "hyp.unlabelled-number";

/// Paths exempt from `hyp.banned-wording` / `hyp.deferred-as-lever` (killed-idea register
/// and the hypothesis register itself, per `N00-10` step 3), and the generated printout of
/// the gate register (`N40-02`): it prints `registries/gates.toml`, which is not an input of
/// this lint, and a row's threshold states the test that settles a hypothesis (GATE-CORTEX-17
/// for H-24), not a claim of it. Gate thresholds are the killed-idea lint's inputs.
/// The generated printout of the counterexample register is exempt for the same reason: its
/// shortcut column states the shortcut each row refutes (CX-176 states the one H-15 bans), and its
/// source, `counterexamples.toml`, is not an input of this lint.
/// So is the generated non-goal page (`N00-23`): it names the claims that are out of scope in order
/// to exclude them (NONGOAL-10 excludes the one H-02 bans, NONGOAL-13 the one H-04 bans).
pub const EXEMPT_PATHS: &[&str] = &[
    "registries/killed_ideas.toml",
    "docs/decisions/killed-ideas.md",
    "crates/frob-conformance/registry/hypotheses.toml",
    "docs/registers/HYPOTHESES.md",
    "docs/delivery/register/REGISTER.md",
    "docs/registers/COUNTEREXAMPLES.md",
    "docs/SCOPE.md",
];

/// One wording-lint finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordingFinding {
    pub rule: &'static str,
    pub row_id: String,
    pub pattern_index: Option<usize>,
    pub file: String,
    pub line: usize,
    pub excerpt: String,
}

impl fmt::Display for WordingFinding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.pattern_index {
            Some(idx) => write!(
                f,
                "{} [{}:pattern {}] {}:{}: {}",
                self.rule, self.row_id, idx, self.file, self.line, self.excerpt
            ),
            None => write!(
                f,
                "{} [{}] {}:{}: {}",
                self.rule, self.row_id, self.file, self.line, self.excerpt
            ),
        }
    }
}

/// Returns `true` when `rel_path` (normalized with `/`) is exempt from wording-lint rules.
#[must_use]
pub fn is_exempt_path(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    let trimmed = norm.strip_prefix("./").unwrap_or(&norm);
    EXEMPT_PATHS
        .iter()
        .any(|ex| trimmed == *ex || trimmed.ends_with(&format!("/{ex}")))
}

struct CompiledRow<'a> {
    row_id: &'a str,
    state: VerdictState,
    statement: &'a str,
    pats: Vec<(usize, Pattern)>,
}

struct CompiledRegister<'a> {
    rows: Vec<CompiledRow<'a>>,
    active_or_narrowed: Vec<&'a str>,
}

impl<'a> CompiledRegister<'a> {
    fn compile(register: &'a HypothesisRegister) -> Self {
        let mut rows = Vec::with_capacity(register.hypotheses.len());
        for row in &register.hypotheses {
            let mut pats = Vec::new();
            for (idx, p) in row.banned.iter().enumerate() {
                if let Ok(c) = Pattern::compile(p) {
                    pats.push((idx, c));
                }
            }
            rows.push(CompiledRow {
                row_id: row.id.as_str(),
                state: row.state,
                statement: row.statement.as_str(),
                pats,
            });
        }
        let active_or_narrowed = register
            .hypotheses
            .iter()
            .filter(|h| matches!(h.state, VerdictState::Active | VerdictState::Narrowed))
            .map(|h| h.id.as_str())
            .collect();
        Self {
            rows,
            active_or_narrowed,
        }
    }

    fn lint_text(&self, rel_path: &str, content: &str) -> Vec<WordingFinding> {
        if is_exempt_path(rel_path) {
            return Vec::new();
        }

        let mut findings = Vec::new();
        let mut prev_para_line: Option<&str> = None;

        for (line_idx, raw_line) in content.lines().enumerate() {
            let line_no = line_idx + 1;
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                prev_para_line = None;
                continue;
            }
            let starts_new_block = trimmed.starts_with('#')
                || trimmed.starts_with("---")
                || trimmed.starts_with("```")
                || trimmed.starts_with('|');
            let continuation_prev = if starts_new_block {
                None
            } else {
                prev_para_line
            };

            // For Markdown table rows, evaluate each pipe-delimited cell independently so
            // `.*` patterns cannot spuriously bridge unrelated columns (e.g., a term name in
            // column 1 and a validity note in column 4), while still catching any banned
            // claim written inside a single table cell.
            let segments: Vec<&str> = if trimmed.starts_with('|') {
                raw_line.split('|').collect()
            } else {
                vec![raw_line]
            };

            // 1. Banned patterns (REFUTED/NARROWED/ACTIVE -> hyp.banned-wording;
            //    DEFERRED -> hyp.deferred-as-lever, never double-reported).
            for row in &self.rows {
                // Exempt lines that are verbatim the row's own statement header.
                if trimmed.eq_ignore_ascii_case(row.statement) {
                    continue;
                }
                'patterns: for (pidx, pat) in &row.pats {
                    for seg in &segments {
                        if pat.is_match(seg) {
                            if let Some(mstart) = pat.find_match_byte_start(seg)
                                && is_negated_or_refuted_context(continuation_prev, seg, mstart)
                            {
                                continue;
                            }
                            let rule = if row.state == VerdictState::Deferred {
                                RULE_DEFERRED_AS_LEVER
                            } else {
                                RULE_BANNED_WORDING
                            };
                            findings.push(WordingFinding {
                                rule,
                                row_id: row.row_id.to_owned(),
                                pattern_index: Some(*pidx),
                                file: rel_path.to_owned(),
                                line: line_no,
                                excerpt: trimmed.to_owned(),
                            });
                            break 'patterns;
                        }
                    }
                }
            }

            // 2. Unlabelled numbers attached to an ACTIVE or NARROWED row's claim.
            if !has_epistemic_label(raw_line) && has_claim_quantity(raw_line) {
                for &row_id in &self.active_or_narrowed {
                    if contains_token_boundary(raw_line, row_id) {
                        findings.push(WordingFinding {
                            rule: RULE_UNLABELLED_NUMBER,
                            row_id: row_id.to_owned(),
                            pattern_index: None,
                            file: rel_path.to_owned(),
                            line: line_no,
                            excerpt: trimmed.to_owned(),
                        });
                    }
                }
            }

            prev_para_line = if starts_new_block {
                None
            } else {
                Some(trimmed)
            };
        }

        findings
    }
}

/// Returns `true` when the matched span starting at byte offset `match_start` in `raw_line`
/// is explicitly denied (`no ...`, `not ...`, `never ...`, `without ...`, `neither ...`,
/// `nor ...`) or listed inside a `refuted (...)` parenthetical catalogue (including across
/// a single Markdown paragraph wrap from `prev_para_line`).
fn is_negated_or_refuted_context(
    prev_para_line: Option<&str>,
    raw_line: &str,
    match_start: usize,
) -> bool {
    let prefix_here = &raw_line[..match_start.min(raw_line.len())];
    let combined: String = match prev_para_line {
        Some(prev) => {
            let mut s = String::with_capacity(prev.len() + 1 + prefix_here.len());
            s.push_str(prev);
            s.push(' ');
            s.push_str(prefix_here);
            s
        }
        None => prefix_here.to_owned(),
    };

    // 1. Immediate negation before the matched phrase (optionally skipping a single article
    //    `a`/`an`/`the` right before the match, never crossing sentence/clause punctuation).
    let trimmed_end = combined.trim_end();
    let ends_at_clause_break = trimmed_end
        .chars()
        .next_back()
        .is_some_and(|c| matches!(c, '.' | ';' | ':' | '!' | '?'));
    if !ends_at_clause_break {
        let mut words = trimmed_end.split_whitespace().rev();
        if let Some(mut w) = words.next() {
            let clean = |tok: &str| {
                tok.trim_matches(|c: char| !c.is_ascii_alphanumeric())
                    .to_ascii_lowercase()
            };
            let mut lw = clean(w);
            if matches!(lw.as_str(), "a" | "an" | "the")
                && let Some(prev_w) = words.next()
            {
                w = prev_w;
                lw = clean(w);
            }
            if matches!(
                lw.as_str(),
                "no" | "not" | "never" | "without" | "neither" | "nor"
            ) {
                return true;
            }
        }
    }

    // 2. Inside an unclosed parenthetical immediately preceded by the word `refuted`,
    //    e.g. `4 refuted (..., living multiphysics in every world)`.
    let mut depth = 0i32;
    let mut open_idx: Option<usize> = None;
    for (idx, ch) in combined.char_indices() {
        match ch {
            '(' => {
                if depth == 0 {
                    open_idx = Some(idx);
                }
                depth += 1;
            }
            ')' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    open_idx = None;
                }
            }
            _ => {}
        }
    }
    if depth > 0
        && let Some(oi) = open_idx
    {
        let before_paren = combined[..oi].trim_end();
        if let Some(last_word) = before_paren.split_whitespace().next_back() {
            let lw = last_word
                .trim_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_ascii_lowercase();
            if lw == "refuted" {
                return true;
            }
        }
    }

    false
}

/// Lint a single document's text under `rel_path` against `register`.
#[must_use]
pub fn lint_text(
    register: &HypothesisRegister,
    rel_path: &str,
    content: &str,
) -> Vec<WordingFinding> {
    if is_exempt_path(rel_path) {
        return Vec::new();
    }
    CompiledRegister::compile(register).lint_text(rel_path, content)
}

/// Lint a single file on disk using `display_path` for reporting and exempt-path checks.
pub fn lint_file(
    register: &HypothesisRegister,
    path: &Path,
    display_path: &str,
) -> Result<Vec<WordingFinding>, String> {
    if is_exempt_path(display_path) {
        return Ok(Vec::new());
    }
    let content =
        fs::read_to_string(path).map_err(|e| format!("failed reading {}: {e}", path.display()))?;
    Ok(lint_text(register, display_path, &content))
}

/// Recursively lint documents, contracts, help text, and report templates under `root`.
///
/// Scans `docs/` (`.md`, `.txt`), `crates/*/CONTRACT.md`, and any top-level `.md` files
/// inside `root` (excluding the owner's `COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS*.md`
/// provenance plan editions, `AGENTS.md`, `CLAUDE.md`, `CHANGELOG.md`, and `EXEMPT_PATHS`).
/// Skips dot directories, `target/`, and `std::env::temp_dir()` when it resolves to a
/// proper subdirectory of `root`.
pub fn lint_tree(
    register: &HypothesisRegister,
    root: &Path,
) -> Result<Vec<WordingFinding>, String> {
    let temp_dir = std::env::temp_dir();
    let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let skip_tmp = {
        let canon_td = fs::canonicalize(&temp_dir).unwrap_or_else(|_| temp_dir.clone());
        if canon_td.starts_with(&canon_root) && canon_td != canon_root {
            Some(canon_td)
        } else {
            None
        }
    };
    let mut files = Vec::new();
    collect_lint_targets(root, root, skip_tmp.as_deref(), &mut files)?;
    files.sort();

    let compiled = CompiledRegister::compile(register);
    let mut all = Vec::new();
    for abs in files {
        let rel = abs
            .strip_prefix(root)
            .unwrap_or(&abs)
            .to_string_lossy()
            .replace('\\', "/");
        if is_exempt_path(&rel) {
            continue;
        }
        let content = fs::read_to_string(&abs)
            .map_err(|e| format!("failed reading {}: {e}", abs.display()))?;
        let mut found = compiled.lint_text(&rel, &content);
        all.append(&mut found);
    }
    Ok(all)
}

fn collect_lint_targets(
    root: &Path,
    dir: &Path,
    skip_tmp: Option<&Path>,
    out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("failed reading dir {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    entries.sort();

    for path in entries {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.starts_with('.') || matches!(name, "target" | "planning" | "node_modules") {
                continue;
            }
            if let Some(skip) = skip_tmp
                && (path == skip || fs::canonicalize(&path).map(|c| c == skip).unwrap_or(false))
            {
                continue;
            }
            if rel == "docs"
                || rel.starts_with("docs/")
                || rel == "crates"
                || (rel.starts_with("crates/") && rel.matches('/').count() == 1)
                || rel == "templates"
                || rel.starts_with("templates/")
            {
                collect_lint_targets(root, &path, skip_tmp, out)?;
            }
        } else if path.is_file() {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            let is_doc = (rel.starts_with("docs/") || rel.starts_with("templates/"))
                && (name.ends_with(".md") || name.ends_with(".txt"));
            let is_contract = rel.starts_with("crates/") && name == "CONTRACT.md";
            let is_scratch_doc = !rel.contains('/')
                && name.ends_with(".md")
                && !name.starts_with("COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS")
                && name != "AGENTS.md"
                && name != "CLAUDE.md"
                && name != "CHANGELOG.md";
            if is_doc || is_contract || is_scratch_doc {
                out.push(path);
            }
        }
    }
    Ok(())
}

fn has_epistemic_label(line: &str) -> bool {
    contains_word(line, "HYPOTHESIS")
        || contains_word(line, "TARGET")
        || contains_word(line, "FACT")
        || contains_word_ascii_ci(line, "unmeasured")
}

fn contains_word_ascii_ci(haystack: &str, word_lower: &str) -> bool {
    let bytes = haystack.as_bytes();
    let wb = word_lower.as_bytes();
    if wb.is_empty() || bytes.len() < wb.len() {
        return false;
    }
    for i in 0..=bytes.len() - wb.len() {
        if bytes[i..i + wb.len()]
            .iter()
            .zip(wb.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
        {
            let left_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let right_ok =
                i + wb.len() == bytes.len() || !bytes[i + wb.len()].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let wb = word.as_bytes();
    if wb.is_empty() || bytes.len() < wb.len() {
        return false;
    }
    for i in 0..=bytes.len() - wb.len() {
        if &bytes[i..i + wb.len()] == wb {
            let left_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let right_ok =
                i + wb.len() == bytes.len() || !bytes[i + wb.len()].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

fn contains_token_boundary(haystack: &str, token: &str) -> bool {
    let hb = haystack.as_bytes();
    let tb = token.as_bytes();
    if tb.is_empty() || hb.len() < tb.len() {
        return false;
    }
    for i in 0..=hb.len() - tb.len() {
        if &hb[i..i + tb.len()] == tb {
            let left_ok = i == 0 || !(hb[i - 1].is_ascii_alphanumeric() || hb[i - 1] == b'-');
            let right_ok = i + tb.len() == hb.len()
                || !(hb[i + tb.len()].is_ascii_alphanumeric() || hb[i + tb.len()] == b'-');
            if left_ok && right_ok {
                return true;
            }
        }
    }
    false
}

/// True when `line` contains a quantitative claim figure (multiplier `2.6x`/`2.6×`,
/// percentage `62%`, or decimal ratio/measurement like `1.96`, `2.0 GPU-seconds`, `3-4x`),
/// ignoring hypothesis IDs (`H-22b`), ISO dates (`2026-11-21`), and section numbers (`§0.8`).
fn has_claim_quantity(line: &str) -> bool {
    for raw_tok in line.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(c, '(' | ')' | ',' | '.' | ';' | ':' | '"' | '\'' | '`')
        });
        if tok.is_empty()
            || tok.starts_with("H-")
            || tok.starts_with("BET-")
            || tok.starts_with("GATE-")
            || tok.starts_with("KILL-")
            || tok.starts_with("KI-")
            || tok.starts_with("KA-")
            || tok.starts_with("CX-")
            || tok.starts_with("OD-")
            || tok.starts_with('§')
        {
            continue;
        }
        // Skip YYYY-MM-DD dates.
        if tok.len() == 10
            && tok.as_bytes()[4] == b'-'
            && tok.as_bytes()[7] == b'-'
            && tok.bytes().filter(u8::is_ascii_digit).count() == 8
        {
            continue;
        }
        let has_digit = tok.bytes().any(|b| b.is_ascii_digit());
        if !has_digit {
            continue;
        }
        if tok.ends_with('%')
            || tok.ends_with('x')
            || tok.ends_with('X')
            || tok.ends_with('×')
            || tok.contains('%')
            || (tok.contains('.') && tok.bytes().next().is_some_and(|b| b.is_ascii_digit()))
        {
            return true;
        }
    }
    false
}

// ============================================================================
// Pure-std Thompson NFA regex engine (case-insensitive ASCII, polynomial O(n*m))
// Supports: literals, '.', character classes [a-z -], \s/\w/\d/\b/escaped chars,
// grouping (...), alternation a|b, quantifiers *, +, ?.
// ============================================================================

#[derive(Debug, Clone)]
enum Matcher {
    Any,
    Char(char),
    Class {
        negated: bool,
        chars: Vec<char>,
        ranges: Vec<(char, char)>,
    },
    Space,
    Word,
    Digit,
}

impl Matcher {
    fn matches(&self, c: char) -> bool {
        let cl = c.to_ascii_lowercase();
        match self {
            Self::Any => c != '\n',
            Self::Char(t) => cl == *t,
            Self::Space => c.is_ascii_whitespace(),
            Self::Word => c.is_ascii_alphanumeric() || c == '_',
            Self::Digit => c.is_ascii_digit(),
            Self::Class {
                negated,
                chars,
                ranges,
            } => {
                let hit =
                    chars.contains(&cl) || ranges.iter().any(|&(lo, hi)| cl >= lo && cl <= hi);
                if *negated { !hit } else { hit }
            }
        }
    }
}

#[derive(Debug, Clone)]
enum State {
    Match,
    Atom(Matcher, usize),
    Split(usize, usize),
    WordBoundary(usize),
}

/// Compiled case-insensitive Thompson NFA pattern.
#[derive(Debug, Clone)]
pub struct Pattern {
    states: Vec<State>,
    start: usize,
}

impl Pattern {
    /// Compile a pattern string into a linear-time Thompson NFA.
    pub fn compile(src: &str) -> Result<Self, String> {
        let chars: Vec<char> = src.chars().collect();
        let mut p = Parser {
            chars: &chars,
            pos: 0,
            states: Vec::new(),
        };
        let (start, outs) = p.parse_alt()?;
        if p.pos != chars.len() {
            return Err(format!(
                "unexpected trailing `{}` at char {}",
                chars[p.pos], p.pos
            ));
        }
        let match_id = p.push(State::Match);
        p.patch(&outs, match_id);
        Ok(Self {
            states: p.states,
            start,
        })
    }

    /// Return `true` iff any substring of `haystack` matches this pattern (true O(n * |S|)
    /// single-pass unanchored Thompson NFA scan).
    #[must_use]
    pub fn is_match(&self, haystack: &str) -> bool {
        let chars: Vec<char> = haystack.chars().collect();
        let n = self.states.len();
        let mut cur = vec![false; n];
        let mut next = vec![false; n];

        for pos in 0..=chars.len() {
            self.add_state(&mut cur, self.start, &chars, pos);
            if self.has_match(&cur) {
                return true;
            }
            if pos == chars.len() {
                break;
            }
            next.fill(false);
            let ch = chars[pos];
            for (sid, &active) in cur.iter().enumerate() {
                if !active {
                    continue;
                }
                if let State::Atom(ref m, target) = self.states[sid]
                    && m.matches(ch)
                {
                    self.add_state(&mut next, target, &chars, pos + 1);
                }
            }
            std::mem::swap(&mut cur, &mut next);
        }
        false
    }

    /// Return the byte offset in `haystack` of the earliest substring start that matches
    /// this pattern (called only on lines where `is_match` already returned `true`).
    #[must_use]
    fn find_match_byte_start(&self, haystack: &str) -> Option<usize> {
        let char_offsets: Vec<(usize, char)> = haystack.char_indices().collect();
        let chars: Vec<char> = char_offsets.iter().map(|&(_, c)| c).collect();
        let n = self.states.len();
        let mut cur = vec![false; n];
        let mut next = vec![false; n];

        for start_idx in 0..=chars.len() {
            cur.fill(false);
            self.add_state(&mut cur, self.start, &chars, start_idx);
            if self.has_match(&cur) {
                let byte_off = char_offsets
                    .get(start_idx)
                    .map_or(haystack.len(), |&(b, _)| b);
                return Some(byte_off);
            }
            for pos in start_idx..chars.len() {
                next.fill(false);
                let ch = chars[pos];
                for (sid, &active) in cur.iter().enumerate() {
                    if !active {
                        continue;
                    }
                    if let State::Atom(ref m, target) = self.states[sid]
                        && m.matches(ch)
                    {
                        self.add_state(&mut next, target, &chars, pos + 1);
                    }
                }
                std::mem::swap(&mut cur, &mut next);
                if self.has_match(&cur) {
                    let byte_off = char_offsets
                        .get(start_idx)
                        .map_or(haystack.len(), |&(b, _)| b);
                    return Some(byte_off);
                }
                if !cur.iter().any(|&a| a) {
                    break;
                }
            }
        }
        None
    }

    fn has_match(&self, active: &[bool]) -> bool {
        active
            .iter()
            .enumerate()
            .any(|(i, &a)| a && matches!(self.states[i], State::Match))
    }

    fn add_state(&self, set: &mut [bool], sid: usize, chars: &[char], pos: usize) {
        if set[sid] {
            return;
        }
        match self.states[sid] {
            State::Split(a, b) => {
                set[sid] = true;
                self.add_state(set, a, chars, pos);
                self.add_state(set, b, chars, pos);
            }
            State::WordBoundary(target) => {
                set[sid] = true;
                let prev_w = pos > 0 && is_word(chars[pos - 1]);
                let next_w = pos < chars.len() && is_word(chars[pos]);
                if prev_w != next_w {
                    self.add_state(set, target, chars, pos);
                }
            }
            State::Match | State::Atom(_, _) => {
                set[sid] = true;
            }
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
    states: Vec<State>,
}

const UNPATCHED: usize = usize::MAX;

impl Parser<'_> {
    fn push(&mut self, s: State) -> usize {
        let id = self.states.len();
        self.states.push(s);
        id
    }

    fn patch(&mut self, outs: &[(usize, bool)], target: usize) {
        for &(sid, second) in outs {
            match &mut self.states[sid] {
                State::Atom(_, t) | State::WordBoundary(t) => *t = target,
                State::Split(a, b) => {
                    if second {
                        *b = target;
                    } else {
                        *a = target;
                    }
                }
                State::Match => {}
            }
        }
    }

    fn parse_alt(&mut self) -> Result<(usize, Vec<(usize, bool)>), String> {
        let (mut start, mut outs) = self.parse_concat()?;
        while self.peek() == Some('|') {
            self.pos += 1;
            let (rhs_start, rhs_outs) = self.parse_concat()?;
            let sp = self.push(State::Split(start, rhs_start));
            start = sp;
            outs.extend(rhs_outs);
        }
        Ok((start, outs))
    }

    fn parse_concat(&mut self) -> Result<(usize, Vec<(usize, bool)>), String> {
        let mut frags: Vec<(usize, Vec<(usize, bool)>)> = Vec::new();
        while let Some(c) = self.peek() {
            if c == ')' || c == '|' {
                break;
            }
            frags.push(self.parse_quantified()?);
        }
        if frags.is_empty() {
            let e = self.push(State::Split(UNPATCHED, UNPATCHED));
            return Ok((e, vec![(e, false)]));
        }
        let mut it = frags.into_iter();
        let (start, mut outs) = it.next().expect("non-empty frags");
        for (ns, nouts) in it {
            self.patch(&outs, ns);
            outs = nouts;
        }
        Ok((start, outs))
    }

    fn parse_quantified(&mut self) -> Result<(usize, Vec<(usize, bool)>), String> {
        let (mut start, mut outs) = self.parse_atom()?;
        while let Some(q) = self.peek() {
            match q {
                '*' => {
                    self.pos += 1;
                    let sp = self.push(State::Split(start, UNPATCHED));
                    self.patch(&outs, sp);
                    start = sp;
                    outs = vec![(sp, true)];
                }
                '+' => {
                    self.pos += 1;
                    let sp = self.push(State::Split(start, UNPATCHED));
                    self.patch(&outs, sp);
                    outs = vec![(sp, true)];
                }
                '?' => {
                    self.pos += 1;
                    let sp = self.push(State::Split(start, UNPATCHED));
                    start = sp;
                    outs.push((sp, true));
                }
                _ => break,
            }
        }
        Ok((start, outs))
    }

    fn parse_atom(&mut self) -> Result<(usize, Vec<(usize, bool)>), String> {
        let Some(c) = self.peek() else {
            return Err("unexpected end of pattern".to_owned());
        };
        match c {
            '(' => {
                self.pos += 1;
                let frag = self.parse_alt()?;
                if self.peek() != Some(')') {
                    return Err("unclosed `(` in pattern".to_owned());
                }
                self.pos += 1;
                Ok(frag)
            }
            '[' => self.parse_class(),
            '.' => {
                self.pos += 1;
                let id = self.push(State::Atom(Matcher::Any, UNPATCHED));
                Ok((id, vec![(id, false)]))
            }
            '\\' => {
                self.pos += 1;
                let Some(esc) = self.peek() else {
                    return Err("dangling `\\` at end of pattern".to_owned());
                };
                self.pos += 1;
                match esc {
                    'b' => {
                        let id = self.push(State::WordBoundary(UNPATCHED));
                        Ok((id, vec![(id, false)]))
                    }
                    's' => {
                        let id = self.push(State::Atom(Matcher::Space, UNPATCHED));
                        Ok((id, vec![(id, false)]))
                    }
                    'w' => {
                        let id = self.push(State::Atom(Matcher::Word, UNPATCHED));
                        Ok((id, vec![(id, false)]))
                    }
                    'd' => {
                        let id = self.push(State::Atom(Matcher::Digit, UNPATCHED));
                        Ok((id, vec![(id, false)]))
                    }
                    lit => {
                        let id = self.push(State::Atom(
                            Matcher::Char(lit.to_ascii_lowercase()),
                            UNPATCHED,
                        ));
                        Ok((id, vec![(id, false)]))
                    }
                }
            }
            '*' | '+' | '?' => Err(format!("dangling quantifier `{c}` at char {}", self.pos)),
            lit => {
                self.pos += 1;
                let id = self.push(State::Atom(
                    Matcher::Char(lit.to_ascii_lowercase()),
                    UNPATCHED,
                ));
                Ok((id, vec![(id, false)]))
            }
        }
    }

    fn parse_class(&mut self) -> Result<(usize, Vec<(usize, bool)>), String> {
        self.pos += 1; // consume '['
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut chars = Vec::new();
        let mut ranges = Vec::new();
        let mut first = true;
        while let Some(c) = self.peek() {
            if c == ']' && !first {
                self.pos += 1;
                let id = self.push(State::Atom(
                    Matcher::Class {
                        negated,
                        chars,
                        ranges,
                    },
                    UNPATCHED,
                ));
                return Ok((id, vec![(id, false)]));
            }
            first = false;
            self.pos += 1;
            let ch = if c == '\\' {
                let Some(e) = self.peek() else {
                    return Err("unclosed `[` after `\\`".to_owned());
                };
                self.pos += 1;
                e.to_ascii_lowercase()
            } else {
                c.to_ascii_lowercase()
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1).copied() != Some(']') {
                self.pos += 1; // consume '-'
                let Some(hi_raw) = self.peek() else {
                    return Err("unclosed character class range".to_owned());
                };
                self.pos += 1;
                let hi = hi_raw.to_ascii_lowercase();
                if ch > hi {
                    return Err(format!("inverted character range `{ch}-{hi}`"));
                }
                ranges.push((ch, hi));
            } else {
                chars.push(ch);
            }
        }
        Err("unclosed `[` in pattern".to_owned())
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
}
