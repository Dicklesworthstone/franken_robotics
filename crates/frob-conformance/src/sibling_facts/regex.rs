#![deny(unsafe_code)]

//! Bounded pure-Rust regular expression engine (`std`-only, D0, zero `unsafe`).
//!
//! Supports the full pattern syntax needed by `sibling_facts` probes (`constant`,
//! `attribute`, `text-present`, `text-absent`, `symbol-exists`):
//! literals, `.`, `^`, `$`, `\b`, `\d`/`\D`, `\w`/`\W`, `\s`/`\S`, escaped chars,
//! character classes `[a-z0-9_-]` / `[^...]`, alternation `|`, grouping `(...)`
//! and `(?:...)`, quantifiers `*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}` (greedy and lazy).

const MAX_STEPS: usize = 250_000;

type CaptureSlots = Vec<Option<(usize, usize)>>;
type MatchEnd = (usize, CaptureSlots);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegexError(pub String);

impl std::fmt::Display for RegexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RegexError {}

#[derive(Debug, Clone)]
pub struct Regex {
    expr: Expr,
    groups: usize,
}

#[derive(Debug, Clone)]
enum Expr {
    Alt(Vec<Expr>),
    Seq(Vec<Expr>),
    Repeat {
        inner: Box<Expr>,
        min: usize,
        max: Option<usize>,
        lazy: bool,
    },
    Group {
        index: Option<usize>,
        inner: Box<Expr>,
    },
    Atom(Atom),
}

#[derive(Debug, Clone)]
enum Atom {
    Literal(char),
    Any,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
    StartAnchor,
    EndAnchor,
    WordBoundary,
}

#[derive(Debug, Clone)]
enum ClassItem {
    Single(char),
    Range(char, char),
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match<'a> {
    pub full: &'a str,
    pub captures: Vec<Option<&'a str>>,
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Self, RegexError> {
        let chars: Vec<char> = pattern.chars().collect();
        let mut p = Parser {
            chars: &chars,
            pos: 0,
            groups: 0,
        };
        let expr = p.parse_alt()?;
        if p.pos != p.chars.len() {
            return Err(RegexError(format!(
                "unexpected trailing character `{}` at offset {}",
                p.chars[p.pos], p.pos
            )));
        }
        Ok(Self {
            expr,
            groups: p.groups,
        })
    }

    /// Find the first match in `haystack` (leftmost match, line-oriented `^`/`$`).
    #[must_use]
    pub fn find<'a>(&self, haystack: &'a str) -> Option<Match<'a>> {
        let chars: Vec<(usize, char)> = haystack.char_indices().collect();
        let n = chars.len();
        for start in 0..=n {
            let mut caps = vec![None; self.groups];
            let mut steps = 0usize;
            if let Some(end) = self.eval(&self.expr, &chars, start, &mut caps, &mut steps) {
                let start_b = char_byte_offset(&chars, haystack.len(), start);
                let end_b = char_byte_offset(&chars, haystack.len(), end);
                let captures = caps
                    .into_iter()
                    .map(|span| {
                        span.map(|(s, e)| {
                            let sb = char_byte_offset(&chars, haystack.len(), s);
                            let eb = char_byte_offset(&chars, haystack.len(), e);
                            &haystack[sb..eb]
                        })
                    })
                    .collect();
                return Some(Match {
                    full: &haystack[start_b..end_b],
                    captures,
                });
            }
        }
        None
    }

    #[must_use]
    pub fn is_match(&self, haystack: &str) -> bool {
        self.find(haystack).is_some()
    }

    fn eval(
        &self,
        expr: &Expr,
        chars: &[(usize, char)],
        pos: usize,
        caps: &mut Vec<Option<(usize, usize)>>,
        steps: &mut usize,
    ) -> Option<usize> {
        self.eval_cont(expr, &[], chars, pos, caps, steps)
    }

    fn eval_cont<'e>(
        &self,
        expr: &'e Expr,
        rest: &[&'e Expr],
        chars: &[(usize, char)],
        pos: usize,
        caps: &mut Vec<Option<(usize, usize)>>,
        steps: &mut usize,
    ) -> Option<usize> {
        *steps += 1;
        if *steps > MAX_STEPS {
            return None;
        }
        match expr {
            Expr::Alt(branches) => {
                for branch in branches {
                    let saved = caps.clone();
                    if let Some(end) = self.eval_cont(branch, rest, chars, pos, caps, steps) {
                        return Some(end);
                    }
                    *caps = saved;
                }
                None
            }
            Expr::Seq(items) => {
                if items.is_empty() {
                    return self.eval_slice(rest, chars, pos, caps, steps);
                }
                let mut combined = Vec::with_capacity(items.len() - 1 + rest.len());
                for item in &items[1..] {
                    combined.push(item);
                }
                combined.extend_from_slice(rest);
                self.eval_cont(&items[0], &combined, chars, pos, caps, steps)
            }
            Expr::Group { index, inner } => {
                let Some(idx) = *index else {
                    return self.eval_cont(inner, rest, chars, pos, caps, steps);
                };
                // Collect candidate end positions of inner, then bind group and test `rest`.
                let mut ends = Vec::new();
                self.collect_ends(inner, chars, pos, caps, steps, &mut ends);
                for (end_pos, inner_caps) in ends {
                    let saved = caps.clone();
                    *caps = inner_caps;
                    caps[idx] = Some((pos, end_pos));
                    if let Some(final_end) = self.eval_slice(rest, chars, end_pos, caps, steps) {
                        return Some(final_end);
                    }
                    *caps = saved;
                }
                None
            }
            Expr::Repeat {
                inner,
                min,
                max,
                lazy,
            } => self.eval_repeat(inner, *min, *max, *lazy, 0, rest, chars, pos, caps, steps),
            Expr::Atom(atom) => {
                let next = match_atom(atom, chars, pos)?;
                self.eval_slice(rest, chars, next, caps, steps)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_repeat<'e>(
        &self,
        inner: &'e Expr,
        min: usize,
        max: Option<usize>,
        lazy: bool,
        count: usize,
        rest: &[&'e Expr],
        chars: &[(usize, char)],
        pos: usize,
        caps: &mut Vec<Option<(usize, usize)>>,
        steps: &mut usize,
    ) -> Option<usize> {
        *steps += 1;
        if *steps > MAX_STEPS {
            return None;
        }
        let can_stop = count >= min;
        let can_more = max.is_none_or(|m| count < m);

        if lazy && can_stop {
            let saved = caps.clone();
            if let Some(end) = self.eval_slice(rest, chars, pos, caps, steps) {
                return Some(end);
            }
            *caps = saved;
        }

        if can_more {
            let mut ends = Vec::new();
            self.collect_ends(inner, chars, pos, caps, steps, &mut ends);
            for (next_pos, next_caps) in ends {
                // Guard against empty-match infinite loops once min is satisfied.
                if next_pos == pos && count >= min {
                    continue;
                }
                let saved = caps.clone();
                *caps = next_caps;
                if let Some(end) = self.eval_repeat(
                    inner,
                    min,
                    max,
                    lazy,
                    count + 1,
                    rest,
                    chars,
                    next_pos,
                    caps,
                    steps,
                ) {
                    return Some(end);
                }
                *caps = saved;
            }
        }

        if !lazy && can_stop {
            let saved = caps.clone();
            if let Some(end) = self.eval_slice(rest, chars, pos, caps, steps) {
                return Some(end);
            }
            *caps = saved;
        }
        None
    }

    fn eval_slice(
        &self,
        slice: &[&Expr],
        chars: &[(usize, char)],
        pos: usize,
        caps: &mut Vec<Option<(usize, usize)>>,
        steps: &mut usize,
    ) -> Option<usize> {
        let Some((first, tail)) = slice.split_first() else {
            return Some(pos);
        };
        self.eval_cont(first, tail, chars, pos, caps, steps)
    }

    fn collect_ends(
        &self,
        expr: &Expr,
        chars: &[(usize, char)],
        pos: usize,
        caps: &[Option<(usize, usize)>],
        steps: &mut usize,
        out: &mut Vec<MatchEnd>,
    ) {
        *steps += 1;
        if *steps > MAX_STEPS || out.len() > 256 {
            return;
        }
        match expr {
            Expr::Atom(atom) => {
                if let Some(next) = match_atom(atom, chars, pos) {
                    out.push((next, caps.to_vec()));
                }
            }
            Expr::Alt(branches) => {
                for b in branches {
                    self.collect_ends(b, chars, pos, caps, steps, out);
                }
            }
            Expr::Seq(items) => {
                let mut cur = vec![(pos, caps.to_vec())];
                for item in items {
                    let mut next = Vec::new();
                    for (p, c) in cur {
                        self.collect_ends(item, chars, p, &c, steps, &mut next);
                    }
                    cur = next;
                    if cur.is_empty() {
                        break;
                    }
                }
                out.extend(cur);
            }
            Expr::Group { index, inner } => {
                let mut inner_ends = Vec::new();
                self.collect_ends(inner, chars, pos, caps, steps, &mut inner_ends);
                for (end_pos, mut c) in inner_ends {
                    if let Some(idx) = *index {
                        c[idx] = Some((pos, end_pos));
                    }
                    out.push((end_pos, c));
                }
            }
            Expr::Repeat {
                inner,
                min,
                max,
                lazy,
            } => {
                // Collect all reachable repeat counts in preference order.
                let mut levels: Vec<Vec<MatchEnd>> = vec![vec![(pos, caps.to_vec())]];
                let limit = max.unwrap_or(chars.len().saturating_sub(pos).min(256));
                for c_idx in 0..limit {
                    let mut next = Vec::new();
                    for (p, c) in &levels[c_idx] {
                        let mut step_ends = Vec::new();
                        self.collect_ends(inner, chars, *p, c, steps, &mut step_ends);
                        for (np, nc) in step_ends {
                            if np == *p && c_idx >= *min {
                                continue;
                            }
                            if !next.iter().any(|(ep, _)| *ep == np) {
                                next.push((np, nc));
                            }
                        }
                    }
                    if next.is_empty() {
                        break;
                    }
                    levels.push(next);
                }
                if *lazy {
                    for (idx, lvl) in levels.into_iter().enumerate() {
                        if idx >= *min {
                            out.extend(lvl);
                        }
                    }
                } else {
                    for (idx, lvl) in levels.into_iter().enumerate().rev() {
                        if idx >= *min {
                            out.extend(lvl);
                        }
                    }
                }
            }
        }
    }
}

fn char_byte_offset(chars: &[(usize, char)], total_len: usize, idx: usize) -> usize {
    if idx < chars.len() {
        chars[idx].0
    } else {
        total_len
    }
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn match_atom(atom: &Atom, chars: &[(usize, char)], pos: usize) -> Option<usize> {
    match atom {
        Atom::Literal(expected) => {
            let (_, ch) = *chars.get(pos)?;
            (ch == *expected).then_some(pos + 1)
        }
        Atom::Any => {
            let (_, ch) = *chars.get(pos)?;
            (ch != '\n').then_some(pos + 1)
        }
        Atom::Class { negated, items } => {
            let (_, ch) = *chars.get(pos)?;
            let matched = items.iter().any(|it| match it {
                ClassItem::Single(c) => ch == *c,
                ClassItem::Range(lo, hi) => ch >= *lo && ch <= *hi,
                ClassItem::Digit => ch.is_ascii_digit(),
                ClassItem::NonDigit => !ch.is_ascii_digit(),
                ClassItem::Word => is_word_char(ch),
                ClassItem::NonWord => !is_word_char(ch),
                ClassItem::Space => ch.is_ascii_whitespace(),
                ClassItem::NonSpace => !ch.is_ascii_whitespace(),
            });
            let ok = if *negated { !matched } else { matched };
            ok.then_some(pos + 1)
        }
        Atom::StartAnchor => {
            let at_start = pos == 0 || chars[pos - 1].1 == '\n';
            at_start.then_some(pos)
        }
        Atom::EndAnchor => {
            let at_end = pos == chars.len() || chars[pos].1 == '\n';
            at_end.then_some(pos)
        }
        Atom::WordBoundary => {
            let left = pos > 0 && is_word_char(chars[pos - 1].1);
            let right = pos < chars.len() && is_word_char(chars[pos].1);
            (left != right).then_some(pos)
        }
    }
}

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
    groups: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn parse_alt(&mut self) -> Result<Expr, RegexError> {
        let mut branches = vec![self.parse_seq()?];
        while self.peek() == Some('|') {
            self.next();
            branches.push(self.parse_seq()?);
        }
        if branches.len() == 1
            && let Some(only) = branches.pop()
        {
            Ok(only)
        } else {
            Ok(Expr::Alt(branches))
        }
    }

    fn parse_seq(&mut self) -> Result<Expr, RegexError> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            items.push(self.parse_quantified()?);
        }
        if items.len() == 1
            && let Some(only) = items.pop()
        {
            Ok(only)
        } else {
            Ok(Expr::Seq(items))
        }
    }

    fn parse_quantified(&mut self) -> Result<Expr, RegexError> {
        let mut expr = self.parse_primary()?;
        while let Some(c) = self.peek() {
            let (min, max) = match c {
                '*' => {
                    self.next();
                    (0, None)
                }
                '+' => {
                    self.next();
                    (1, None)
                }
                '?' => {
                    self.next();
                    (0, Some(1))
                }
                '{' => {
                    let saved = self.pos;
                    if let Some(bounds) = self.try_parse_braces() {
                        bounds
                    } else {
                        self.pos = saved;
                        break;
                    }
                }
                _ => break,
            };
            let lazy = if self.peek() == Some('?') {
                self.next();
                true
            } else {
                false
            };
            expr = Expr::Repeat {
                inner: Box::new(expr),
                min,
                max,
                lazy,
            };
        }
        Ok(expr)
    }

    fn try_parse_braces(&mut self) -> Option<(usize, Option<usize>)> {
        if self.next()? != '{' {
            return None;
        }
        let min = self.read_uint()?;
        match self.peek()? {
            '}' => {
                self.next();
                Some((min, Some(min)))
            }
            ',' => {
                self.next();
                if self.peek() == Some('}') {
                    self.next();
                    Some((min, None))
                } else {
                    let max = self.read_uint()?;
                    if self.next()? != '}' || max < min {
                        return None;
                    }
                    Some((min, Some(max)))
                }
            }
            _ => None,
        }
    }

    fn read_uint(&mut self) -> Option<usize> {
        let start = self.pos;
        let mut val = 0usize;
        while let Some(c) = self.peek() {
            if let Some(d) = c.to_digit(10) {
                val = val.checked_mul(10)?.checked_add(d as usize)?;
                self.next();
            } else {
                break;
            }
        }
        (self.pos > start).then_some(val)
    }

    fn parse_primary(&mut self) -> Result<Expr, RegexError> {
        let c = self
            .next()
            .ok_or_else(|| RegexError("unexpected end of regex".into()))?;
        match c {
            '(' => {
                let non_capturing = self.chars.get(self.pos) == Some(&'?')
                    && self.chars.get(self.pos + 1) == Some(&':');
                let index = if non_capturing {
                    self.pos += 2;
                    None
                } else {
                    let idx = self.groups;
                    self.groups += 1;
                    Some(idx)
                };
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err(RegexError("unclosed `(` in regex".into()));
                }
                Ok(Expr::Group {
                    index,
                    inner: Box::new(inner),
                })
            }
            '[' => self.parse_class(),
            '.' => Ok(Expr::Atom(Atom::Any)),
            '^' => Ok(Expr::Atom(Atom::StartAnchor)),
            '$' => Ok(Expr::Atom(Atom::EndAnchor)),
            '\\' => self.parse_escape(),
            '*' | '+' | '?' => Err(RegexError(format!("dangling quantifier `{c}`"))),
            other => Ok(Expr::Atom(Atom::Literal(other))),
        }
    }

    fn parse_escape(&mut self) -> Result<Expr, RegexError> {
        let c = self
            .next()
            .ok_or_else(|| RegexError("trailing `\\` in regex".into()))?;
        let atom = match c {
            'd' => Atom::Class {
                negated: false,
                items: vec![ClassItem::Digit],
            },
            'D' => Atom::Class {
                negated: false,
                items: vec![ClassItem::NonDigit],
            },
            'w' => Atom::Class {
                negated: false,
                items: vec![ClassItem::Word],
            },
            'W' => Atom::Class {
                negated: false,
                items: vec![ClassItem::NonWord],
            },
            's' => Atom::Class {
                negated: false,
                items: vec![ClassItem::Space],
            },
            'S' => Atom::Class {
                negated: false,
                items: vec![ClassItem::NonSpace],
            },
            'b' => Atom::WordBoundary,
            'n' => Atom::Literal('\n'),
            'r' => Atom::Literal('\r'),
            't' => Atom::Literal('\t'),
            other => Atom::Literal(other),
        };
        Ok(Expr::Atom(atom))
    }

    fn parse_class(&mut self) -> Result<Expr, RegexError> {
        let negated = if self.peek() == Some('^') {
            self.next();
            true
        } else {
            false
        };
        let mut items = Vec::new();
        let mut first = true;
        while let Some(c) = self.peek() {
            if c == ']' && !first {
                self.next();
                return Ok(Expr::Atom(Atom::Class { negated, items }));
            }
            first = false;
            let item = self.parse_class_atom()?;
            if let ClassItem::Single(lo) = item
                && self.peek() == Some('-')
                && self.chars.get(self.pos + 1).is_some_and(|&nc| nc != ']')
            {
                self.next(); // consume '-'
                let hi_item = self.parse_class_atom()?;
                if let ClassItem::Single(hi) = hi_item {
                    if hi < lo {
                        return Err(RegexError(format!("inverted char class range `{lo}-{hi}`")));
                    }
                    items.push(ClassItem::Range(lo, hi));
                    continue;
                }
                items.push(ClassItem::Single(lo));
                items.push(ClassItem::Single('-'));
                items.push(hi_item);
                continue;
            }
            items.push(item);
        }
        Err(RegexError("unclosed `[` in regex".into()))
    }

    fn parse_class_atom(&mut self) -> Result<ClassItem, RegexError> {
        let c = self
            .next()
            .ok_or_else(|| RegexError("unclosed `[` in regex".into()))?;
        if c != '\\' {
            return Ok(ClassItem::Single(c));
        }
        let esc = self
            .next()
            .ok_or_else(|| RegexError("trailing `\\` in char class".into()))?;
        Ok(match esc {
            'd' => ClassItem::Digit,
            'D' => ClassItem::NonDigit,
            'w' => ClassItem::Word,
            'W' => ClassItem::NonWord,
            's' => ClassItem::Space,
            'S' => ClassItem::NonSpace,
            'n' => ClassItem::Single('\n'),
            'r' => ClassItem::Single('\r'),
            't' => ClassItem::Single('\t'),
            other => ClassItem::Single(other),
        })
    }
}
