//! Machine-readable `[[gate]]` declaration blocks in `crates/<crate>/contract.toml`
//! (`N34x-02`, §34.5, §34.12, §40.1, §40.4, §40.6, §40.7).
//!
//! This module is the single shared parser and typed record for `[[gate]]` blocks
//! across `xtask check-contracts` and `frob-conformance` (`N40-09`, `N40-30`).
//! It reads exclusively through [`crate::registry::toml`], so unknown keys and
//! duplicate keys fail with 1-based line and Unicode-scalar column spans.
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`; zero bare `f64` (rule L-6).

pub mod gate_decl {
    use std::collections::BTreeSet;
    use std::fmt;
    use std::fs;
    use std::path::Path;

    use crate::registry::toml::{self, Fields, Spanned, Table, TomlError, Value};

    /// Valid milestone tags (`M0` through `M8`).
    pub const MILESTONES: [&str; 9] = ["M0", "M1", "M2", "M3", "M4", "M5", "M6", "M7", "M8"];

    /// Closed set of eleven decision scope kinds (`N40-03`, `N40-KA` R-32, `N34x-02`).
    pub const SCOPE_KINDS: [&str; 11] = [
        "cell",
        "algorithm",
        "half",
        "clause",
        "backend",
        "item",
        "resolution",
        "kind",
        "family",
        "mechanism",
        "proofkind",
    ];

    /// Error category returned by [`read_gate_decls`] and [`read_gate_decls_str_all`].
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum GateDeclErrorKind {
        /// I/O error reading the file from disk.
        Io,
        /// TOML syntax, duplicate key, or subset error.
        Syntax,
        /// Schema shape violation (unknown key, missing required field, invalid enum,
        /// cross-field decision/reread/scope rule). Maps to `contract.gate-decl-schema`.
        Schema,
        /// Non-exact numeric string in `threshold_numbers` or `criteria[].value`.
        /// Maps to `contract.gate-decl-number`.
        InvalidNumber,
        /// `threshold_numbers` differs from `criteria[].value` in order.
        /// Maps to `contract.gate-decl-number`.
        CriteriaMismatch,
    }

    /// Structured diagnostic produced when parsing or validating a `[[gate]]` block.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct GateDeclError {
        pub kind: GateDeclErrorKind,
        pub line: u32,
        pub column: u32,
        pub gate_id: Option<String>,
        pub message: String,
    }

    impl GateDeclError {
        #[must_use]
        fn new(
            kind: GateDeclErrorKind,
            line: u32,
            column: u32,
            gate_id: Option<String>,
            message: impl Into<String>,
        ) -> Self {
            Self {
                kind,
                line,
                column,
                gate_id,
                message: message.into(),
            }
        }

        fn from_toml(err: TomlError, kind: GateDeclErrorKind, gate_id: Option<String>) -> Self {
            Self {
                kind,
                line: err.line,
                column: err.column,
                gate_id,
                message: err.to_string(),
            }
        }
    }

    impl fmt::Display for GateDeclError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match &self.gate_id {
                Some(id) => write!(
                    f,
                    "{}:{}: [{}] {}",
                    self.line, self.column, id, self.message
                ),
                None => write!(f, "{}:{}: {}", self.line, self.column, self.message),
            }
        }
    }

    impl std::error::Error for GateDeclError {}

    /// Role of a crate in a `[[gate]]` declaration block.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum GateRole {
        Owner,
        Consumer,
    }

    impl GateRole {
        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Owner => "owner",
                Self::Consumer => "consumer",
            }
        }

        #[must_use]
        pub fn parse(s: &str) -> Option<Self> {
            match s {
                "owner" => Some(Self::Owner),
                "consumer" => Some(Self::Consumer),
                _ => None,
            }
        }
    }

    /// The seven gate claim kinds (`N40-01`, `N34x-02`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum ClaimKind {
        Proof,
        KnownAnswer,
        Parity,
        Fidelity,
        DesignComparison,
        Reality,
        Performance,
    }

    impl ClaimKind {
        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Proof => "proof",
                Self::KnownAnswer => "known-answer",
                Self::Parity => "parity",
                Self::Fidelity => "fidelity",
                Self::DesignComparison => "design-comparison",
                Self::Reality => "reality",
                Self::Performance => "performance",
            }
        }

        #[must_use]
        pub fn parse(s: &str) -> Option<Self> {
            match s {
                "proof" => Some(Self::Proof),
                "known-answer" => Some(Self::KnownAnswer),
                "parity" => Some(Self::Parity),
                "fidelity" => Some(Self::Fidelity),
                "design-comparison" => Some(Self::DesignComparison),
                "reality" => Some(Self::Reality),
                "performance" => Some(Self::Performance),
                _ => None,
            }
        }
    }

    /// The four kill-gate evaluation modes (`N40-03`, `N34x-02`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum KillMode {
        Exit,
        PilotBeforeFunding,
        Standing,
        Rolling,
    }

    impl KillMode {
        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Exit => "exit",
                Self::PilotBeforeFunding => "pilot-before-funding",
                Self::Standing => "standing",
                Self::Rolling => "rolling",
            }
        }

        #[must_use]
        pub fn parse(s: &str) -> Option<Self> {
            match s {
                "exit" => Some(Self::Exit),
                "pilot-before-funding" => Some(Self::PilotBeforeFunding),
                "standing" => Some(Self::Standing),
                "rolling" => Some(Self::Rolling),
                _ => None,
            }
        }
    }

    /// The four kill-gate decision outcomes (`N40-03`, `N34x-02`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum KillOutcome {
        Fired,
        NotFired,
        NotReached,
        Deferred,
    }

    impl KillOutcome {
        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Fired => "fired",
                Self::NotFired => "not-fired",
                Self::NotReached => "not-reached",
                Self::Deferred => "deferred",
            }
        }

        #[must_use]
        pub fn parse(s: &str) -> Option<Self> {
            match s {
                "fired" => Some(Self::Fired),
                "not-fired" => Some(Self::NotFired),
                "not-reached" => Some(Self::NotReached),
                "deferred" => Some(Self::Deferred),
                _ => None,
            }
        }
    }

    /// Two-stage or reopened reading tag on a second decision entry for one `(exit, scope)`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum DecisionReading {
        Final,
        Reopened,
    }

    impl DecisionReading {
        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Final => "final",
                Self::Reopened => "reopened",
            }
        }

        #[must_use]
        pub fn parse(s: &str) -> Option<Self> {
            match s {
                "final" => Some(Self::Final),
                "reopened" => Some(Self::Reopened),
                _ => None,
            }
        }
    }

    /// Closed eleven-kind scope taxonomy for per-scope kill decisions (`N40-03`, `N40-KA` R-32).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum ScopeKind {
        Cell,
        Algorithm,
        Half,
        Clause,
        Backend,
        Item,
        Resolution,
        Kind,
        Family,
        Mechanism,
        Proofkind,
    }

    impl ScopeKind {
        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Cell => "cell",
                Self::Algorithm => "algorithm",
                Self::Half => "half",
                Self::Clause => "clause",
                Self::Backend => "backend",
                Self::Item => "item",
                Self::Resolution => "resolution",
                Self::Kind => "kind",
                Self::Family => "family",
                Self::Mechanism => "mechanism",
                Self::Proofkind => "proofkind",
            }
        }

        #[must_use]
        pub fn parse(s: &str) -> Option<Self> {
            match s {
                "cell" => Some(Self::Cell),
                "algorithm" => Some(Self::Algorithm),
                "half" => Some(Self::Half),
                "clause" => Some(Self::Clause),
                "backend" => Some(Self::Backend),
                "item" => Some(Self::Item),
                "resolution" => Some(Self::Resolution),
                "kind" => Some(Self::Kind),
                "family" => Some(Self::Family),
                "mechanism" => Some(Self::Mechanism),
                "proofkind" => Some(Self::Proofkind),
                _ => None,
            }
        }
    }

    /// Parsed `<kind>:<value>` decision scope (`N40-03`, `N34x-02`).
    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct DecisionScope {
        pub kind: ScopeKind,
        pub value: String,
    }

    impl DecisionScope {
        /// Parse `<kind>:<value>` requiring one of the eleven closed kinds and a non-empty value.
        pub fn parse(raw: &str) -> Result<Self, String> {
            let Some((kind_str, val_str)) = raw.split_once(':') else {
                return Err(format!(
                    "scope `{raw}` must have form `<kind>:<value>` from the eleven closed scope kinds"
                ));
            };
            let Some(kind) = ScopeKind::parse(kind_str) else {
                return Err(format!(
                    "unknown scope kind `{kind_str}` in `{raw}`; expected one of {}",
                    SCOPE_KINDS.join(", ")
                ));
            };
            if val_str.trim().is_empty() {
                return Err(format!("scope `{raw}` has an empty value after `:`"));
            }
            Ok(Self {
                kind,
                value: val_str.to_owned(),
            })
        }

        /// Canonical `<kind>:<value>` string form.
        #[must_use]
        pub fn to_wire(&self) -> String {
            format!("{}:{}", self.kind.as_str(), self.value)
        }
    }

    /// Comparison operator in a `criteria` clause (`N34x-02` §1b).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum CriterionOp {
        Lt,
        Le,
        Eq,
        Ge,
        Gt,
    }

    impl CriterionOp {
        #[must_use]
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::Lt => "<",
                Self::Le => "<=",
                Self::Eq => "=",
                Self::Ge => ">=",
                Self::Gt => ">",
            }
        }

        #[must_use]
        pub fn parse(s: &str) -> Option<Self> {
            match s {
                "<" => Some(Self::Lt),
                "<=" => Some(Self::Le),
                "=" => Some(Self::Eq),
                ">=" => Some(Self::Ge),
                ">" => Some(Self::Gt),
                _ => None,
            }
        }
    }

    /// One measured quantity recorded beside a kill-gate decision (`N34x-02`).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct MeasuredValue {
        pub name: String,
        pub value: String,
        pub unit: String,
        pub receipt: String,
    }

    /// One kill-gate decision entry mirroring the fallback ledger (`N40-03`, `N34x-02`).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct KillDecision {
        pub outcome: KillOutcome,
        pub adr: String,
        pub date: Option<String>,
        pub session: Option<String>,
        pub receipts: Vec<String>,
        pub measured: Vec<MeasuredValue>,
        pub deferred_to: Option<String>,
        pub reason: Option<String>,
        pub exit: String,
        pub scope: Option<DecisionScope>,
        pub reading: Option<DecisionReading>,
        pub line: u32,
    }

    /// One structured criterion clause in chapter-side `criteria` (`N34x-02` §1b).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CriterionClause {
        pub quantity: String,
        pub unit: String,
        pub op: CriterionOp,
        pub value: String,
        pub site: Option<String>,
        pub line: u32,
    }

    /// Optional chapter-side metadata fields admitted on any `[[gate]]` block (`N34x-02` §1b).
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct ChapterFields {
        pub criterion: Option<String>,
        pub criteria: Vec<CriterionClause>,
        pub measured_by: Vec<String>,
        pub measured_by_lines: Vec<u32>,
        pub fixture: Option<String>,
        pub script: Option<String>,
        pub kill: Option<String>,
        pub kill_line: Option<u32>,
        pub notes: Option<String>,
        pub form_hash: Option<String>,
        pub strata_fixture: Option<String>,
        pub bet: Option<String>,
    }

    /// One typed `[[gate]]` declaration read from `crates/<crate>/contract.toml`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct GateDecl {
        pub id: String,
        pub role: GateRole,
        pub is_kill: bool,
        pub claim: Option<ClaimKind>,
        pub milestone_parts: Vec<String>,
        pub threshold_numbers: Vec<String>,
        pub threshold_numbers_present: bool,
        pub trigger: Option<String>,
        pub fallback: Option<String>,
        pub decided: Option<String>,
        pub mode: Option<KillMode>,
        pub reads: Vec<String>,
        pub reread: Vec<String>,
        pub decision: Vec<KillDecision>,
        pub chapter: ChapterFields,
        pub line: u32,
        pub column: u32,
    }

    impl GateDecl {
        /// True when this block declares the crate as `owner` of the gate.
        #[must_use]
        pub const fn is_owner(&self) -> bool {
            matches!(self.role, GateRole::Owner)
        }

        /// True when this block declares a `KILL-` gate.
        #[must_use]
        pub const fn is_kill_block(&self) -> bool {
            self.is_kill
        }
    }

    /// Return the ordinal `0..=8` of a milestone tag `"M0"`..`"M8"`, or `None`.
    #[must_use]
    pub fn milestone_ordinal(m: &str) -> Option<u8> {
        let bytes = m.as_bytes();
        if bytes.len() == 2 && bytes[0] == b'M' && (b'0'..=b'8').contains(&bytes[1]) {
            Some(bytes[1] - b'0')
        } else {
            None
        }
    }

    /// True iff `raw` is a canonical exact decimal (`-?(0|[1-9][0-9]*)(.[0-9]+)?`) or
    /// exact rational (`-?(0|[1-9][0-9]*)/[1-9][0-9]*`) string with no floating-point
    /// notation, whitespace, or units (`N34x-02` rule 5).
    ///
    /// Notice `"1/2"` and `"0.5"` are both valid and stay distinct exact strings.
    #[must_use]
    pub fn is_exact_decimal_or_rational(raw: &str) -> bool {
        if raw.is_empty() {
            return false;
        }
        let body = raw.strip_prefix('-').unwrap_or(raw);
        if body.is_empty() {
            return false;
        }
        if let Some((num, den)) = body.split_once('/') {
            // Exact rational: integer numerator / strictly positive integer denominator.
            if den.contains('/') || num.contains('.') || den.contains('.') {
                return false;
            }
            is_canonical_uint(num) && is_positive_canonical_uint(den)
        } else if let Some((int_part, frac_part)) = body.split_once('.') {
            if frac_part.contains('.') || frac_part.is_empty() {
                return false;
            }
            is_canonical_uint(int_part) && frac_part.bytes().all(|b| b.is_ascii_digit())
        } else {
            is_canonical_uint(body)
        }
    }

    fn is_canonical_uint(s: &str) -> bool {
        if s == "0" {
            return true;
        }
        let bytes = s.as_bytes();
        !bytes.is_empty()
            && (b'1'..=b'9').contains(&bytes[0])
            && bytes.iter().all(|b| b.is_ascii_digit())
    }

    fn is_positive_canonical_uint(s: &str) -> bool {
        s != "0" && is_canonical_uint(s)
    }

    /// Canonical expected ADR path for a kill decision entry (`N40-03`, `N34x-02`).
    #[must_use]
    pub fn expected_decision_adr_path(
        gate_id: &str,
        exit: &str,
        reading: Option<DecisionReading>,
    ) -> String {
        let suffix = match reading {
            None => "",
            Some(DecisionReading::Final) => "-final",
            Some(DecisionReading::Reopened) => "-reopened",
        };
        format!("docs/adr/ADR-{gate_id}-{exit}{suffix}.md")
    }

    fn validate_milestone_part(entry: &str) -> bool {
        let Some((ms, part)) = entry.split_once(':') else {
            return false;
        };
        milestone_ordinal(ms.trim()).is_some() && !part.trim().is_empty()
    }

    /// Read all `[[gate]]` blocks from a `contract.toml` (or legacy `gate_declarations.toml`)
    /// file on disk using the strict TOML-subset reader.
    pub fn read_gate_decls(path: &Path) -> Result<Vec<GateDecl>, GateDeclError> {
        let src = fs::read_to_string(path).map_err(|e| {
            GateDeclError::new(
                GateDeclErrorKind::Io,
                1,
                1,
                None,
                format!("failed reading {}: {e}", path.display()),
            )
        })?;
        read_gate_decls_str(&src, &path.display().to_string())
    }

    /// Parse and validate all `[[gate]]` blocks from TOML text, returning the first error if any.
    pub fn read_gate_decls_str(src: &str, context: &str) -> Result<Vec<GateDecl>, GateDeclError> {
        let (decls, errs) = read_gate_decls_str_all(src, context);
        if let Some(first) = errs.into_iter().next() {
            return Err(first);
        }
        Ok(decls)
    }

    /// Parse and validate all `[[gate]]` blocks from TOML text, accumulating every diagnostic
    /// across all blocks so `xtask check-contracts` reports every finding in one pass.
    #[must_use]
    pub fn read_gate_decls_str_all(
        src: &str,
        context: &str,
    ) -> (Vec<GateDecl>, Vec<GateDeclError>) {
        let root = match toml::parse(src.as_bytes()) {
            Ok(tbl) => tbl,
            Err(err) => {
                return (
                    Vec::new(),
                    vec![GateDeclError::from_toml(
                        err,
                        GateDeclErrorKind::Syntax,
                        None,
                    )],
                );
            }
        };
        parse_gate_decls_from_root(root, context)
    }

    fn parse_gate_decls_from_root(
        root: Table,
        _context: &str,
    ) -> (Vec<GateDecl>, Vec<GateDeclError>) {
        // Only inspect the optional top-level `gate` array (`[[gate]]`); sibling top-level
        // tables (`[crate]`, `[budgets]`, `[safe_mode]`, `[features]`, `[api]`) belong to the
        // rest of `contract.toml` and are validated by `xtask check-contracts`.
        let mut top_map = root.into_inner();
        let Some(sp) = top_map.remove("gate") else {
            return (Vec::new(), Vec::new());
        };
        let mut decls = Vec::new();
        let mut errs = Vec::new();
        let Value::Array(items) = sp.value else {
            errs.push(GateDeclError::new(
                GateDeclErrorKind::Schema,
                sp.line,
                sp.column,
                None,
                format!(
                    "`gate` must be an array of `[[gate]]` tables, found {}",
                    sp.value.type_name()
                ),
            ));
            return (decls, errs);
        };

        for (idx, item) in items.into_iter().enumerate() {
            let item_line = item.line;
            let item_col = item.column;
            let Value::Table(tbl) = item.value else {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    item_line,
                    item_col,
                    None,
                    format!(
                        "`gate[{idx}]` must be a table, found {}",
                        item.value.type_name()
                    ),
                ));
                continue;
            };
            parse_one_gate_block(tbl, item_line, item_col, idx, &mut decls, &mut errs);
        }

        (decls, errs)
    }

    fn take_opt_str(
        fields: &mut Fields,
        key: &str,
        gate_id: Option<&str>,
        errs: &mut Vec<GateDeclError>,
    ) -> Option<(String, u32, u32)> {
        let sp = fields.take(key)?;
        match sp.value {
            Value::Str(s) => Some((s, sp.line, sp.column)),
            other => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    sp.line,
                    sp.column,
                    gate_id.map(str::to_owned),
                    format!("`{key}` expected string, found {}", other.type_name()),
                ));
                None
            }
        }
    }

    type SpannedStrArray = (Vec<(String, u32, u32)>, u32, u32);

    fn take_opt_str_array(
        fields: &mut Fields,
        key: &str,
        gate_id: Option<&str>,
        errs: &mut Vec<GateDeclError>,
    ) -> Option<SpannedStrArray> {
        let sp = fields.take(key)?;
        let line = sp.line;
        let col = sp.column;
        match sp.value {
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (i, item) in items.into_iter().enumerate() {
                    match item.value {
                        Value::Str(s) => out.push((s, item.line, item.column)),
                        other => errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            item.line,
                            item.column,
                            gate_id.map(str::to_owned),
                            format!("`{key}[{i}]` expected string, found {}", other.type_name()),
                        )),
                    }
                }
                Some((out, line, col))
            }
            other => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    line,
                    col,
                    gate_id.map(str::to_owned),
                    format!("`{key}` expected array, found {}", other.type_name()),
                ));
                None
            }
        }
    }

    fn parse_one_gate_block(
        tbl: Table,
        block_line: u32,
        block_col: u32,
        idx: usize,
        decls: &mut Vec<GateDecl>,
        errs: &mut Vec<GateDeclError>,
    ) {
        let ctx = format!("gate[{idx}]");
        let mut gf = Fields::new(tbl, &ctx);
        let start_err_len = errs.len();

        let id_opt = take_opt_str(&mut gf, "id", None, errs);
        let id = match id_opt {
            Some((s, line, col)) if s.trim().is_empty() => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    line,
                    col,
                    None,
                    "`id` must not be empty",
                ));
                String::new()
            }
            Some((s, _, _)) => s,
            None => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    block_line,
                    block_col,
                    None,
                    "missing required string key `id` in `[[gate]]` block",
                ));
                String::new()
            }
        };
        let gid_opt = if id.is_empty() {
            None
        } else {
            Some(id.as_str())
        };

        let role = match take_opt_str(&mut gf, "role", gid_opt, errs) {
            Some((s, line, col)) => match GateRole::parse(&s) {
                Some(r) => Some(r),
                None => {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        line,
                        col,
                        gid_opt.map(str::to_owned),
                        format!("`role` `{s}` must be `owner` or `consumer`"),
                    ));
                    None
                }
            },
            None => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    block_line,
                    block_col,
                    gid_opt.map(str::to_owned),
                    "missing required string key `role` in `[[gate]]` block",
                ));
                None
            }
        };

        let is_kill = id.starts_with("KILL-");

        // Convergence-shape fields.
        let mut claim = None;
        let mut milestone_parts = Vec::new();
        let mut threshold_numbers = Vec::new();
        let mut threshold_numbers_present = false;

        // Kill-shape fields.
        let mut trigger = None;
        let mut fallback = None;
        let mut decided = None;
        let mut mode = None;
        let mut reads = Vec::new();
        let mut reread = Vec::new();
        let mut decision = Vec::new();

        if is_kill {
            if let Some((s, line, col)) = take_opt_str(&mut gf, "trigger", gid_opt, errs) {
                if s.trim().is_empty() {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        line,
                        col,
                        gid_opt.map(str::to_owned),
                        "`trigger` must not be empty",
                    ));
                } else {
                    trigger = Some(s);
                }
            }
            if let Some((s, line, col)) = take_opt_str(&mut gf, "fallback", gid_opt, errs) {
                if s.trim().is_empty() {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        line,
                        col,
                        gid_opt.map(str::to_owned),
                        "`fallback` must not be empty",
                    ));
                } else {
                    fallback = Some(s);
                }
            }
            let decided_ord = match take_opt_str(&mut gf, "decided", gid_opt, errs) {
                Some((s, line, col)) => match milestone_ordinal(&s) {
                    Some(ord) => {
                        decided = Some(s);
                        Some(ord)
                    }
                    None => {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            line,
                            col,
                            gid_opt.map(str::to_owned),
                            format!("`decided` `{s}` must be one of M0..M8"),
                        ));
                        None
                    }
                },
                None => None,
            };
            if let Some((s, line, col)) = take_opt_str(&mut gf, "mode", gid_opt, errs) {
                match KillMode::parse(&s) {
                    Some(m) => mode = Some(m),
                    None => errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        line,
                        col,
                        gid_opt.map(str::to_owned),
                        format!(
                            "`mode` `{s}` must be one of exit, pilot-before-funding, standing, rolling"
                        ),
                    )),
                }
            }
            if let Some((items, _, _)) = take_opt_str_array(&mut gf, "reads", gid_opt, errs) {
                for (r, line, col) in items {
                    if r.trim().is_empty() {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            line,
                            col,
                            gid_opt.map(str::to_owned),
                            "`reads` entries must not be empty",
                        ));
                    } else {
                        reads.push(r);
                    }
                }
            }
            if let Some((items, _, _)) = take_opt_str_array(&mut gf, "reread", gid_opt, errs) {
                for (m, line, col) in items {
                    match milestone_ordinal(&m) {
                        Some(ord) => {
                            if let Some(d_ord) = decided_ord
                                && ord <= d_ord
                            {
                                errs.push(GateDeclError::new(
                                    GateDeclErrorKind::Schema,
                                    line,
                                    col,
                                    gid_opt.map(str::to_owned),
                                    format!(
                                        "`reread` milestone `{m}` must be strictly later than `decided` `{}`",
                                        decided.as_deref().unwrap_or("")
                                    ),
                                ));
                            } else {
                                reread.push(m);
                            }
                        }
                        None => errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            line,
                            col,
                            gid_opt.map(str::to_owned),
                            format!("`reread` entry `{m}` must be one of M0..M8"),
                        )),
                    }
                }
            }
            if let Some(dec_sp) = gf.take("decision") {
                decision = parse_decision_field(dec_sp, &id, decided.as_deref(), errs);
            }

            if role == Some(GateRole::Owner) {
                if trigger.is_none() {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        block_line,
                        block_col,
                        gid_opt.map(str::to_owned),
                        "kill owner block missing required `trigger`",
                    ));
                }
                if fallback.is_none() {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        block_line,
                        block_col,
                        gid_opt.map(str::to_owned),
                        "kill owner block missing required `fallback`",
                    ));
                }
                if decided.is_none() {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        block_line,
                        block_col,
                        gid_opt.map(str::to_owned),
                        "kill owner block missing required `decided`",
                    ));
                }
                if mode.is_none() {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        block_line,
                        block_col,
                        gid_opt.map(str::to_owned),
                        "kill owner block missing required `mode`",
                    ));
                }
            }
        } else {
            if let Some((s, line, col)) = take_opt_str(&mut gf, "claim", gid_opt, errs) {
                match ClaimKind::parse(&s) {
                    Some(c) => claim = Some(c),
                    None => errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        line,
                        col,
                        gid_opt.map(str::to_owned),
                        format!(
                            "`claim` `{s}` must be one of proof, known-answer, parity, fidelity, design-comparison, reality, performance"
                        ),
                    )),
                }
            }
            let mut mp_present = false;
            if let Some((items, mp_line, mp_col)) =
                take_opt_str_array(&mut gf, "milestone_parts", gid_opt, errs)
            {
                mp_present = true;
                if items.is_empty() {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        mp_line,
                        mp_col,
                        gid_opt.map(str::to_owned),
                        "`milestone_parts` must not be empty",
                    ));
                }
                for (mp, line, col) in items {
                    if !validate_milestone_part(&mp) {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            line,
                            col,
                            gid_opt.map(str::to_owned),
                            format!(
                                "`milestone_parts` entry `{mp}` must have form `<M0..M8>: <part>`"
                            ),
                        ));
                    } else {
                        milestone_parts.push(mp);
                    }
                }
            }
            if let Some((items, _, _)) =
                take_opt_str_array(&mut gf, "threshold_numbers", gid_opt, errs)
            {
                threshold_numbers_present = true;
                for (num_str, line, col) in items {
                    if !is_exact_decimal_or_rational(&num_str) {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::InvalidNumber,
                            line,
                            col,
                            gid_opt.map(str::to_owned),
                            format!(
                                "`threshold_numbers` entry `{num_str}` is not an exact decimal or rational string"
                            ),
                        ));
                    }
                    threshold_numbers.push(num_str);
                }
            }

            if role == Some(GateRole::Owner) {
                if claim.is_none() {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        block_line,
                        block_col,
                        gid_opt.map(str::to_owned),
                        "owner `[[gate]]` block missing required `claim`",
                    ));
                }
                if !mp_present {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        block_line,
                        block_col,
                        gid_opt.map(str::to_owned),
                        "owner `[[gate]]` block missing required `milestone_parts`",
                    ));
                }
                if !threshold_numbers_present {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        block_line,
                        block_col,
                        gid_opt.map(str::to_owned),
                        "owner `[[gate]]` block missing required `threshold_numbers`",
                    ));
                }
            }
        }

        // Chapter-side optional fields (§1b, valid on both convergence and kill blocks).
        let chapter = parse_chapter_fields(&mut gf, gid_opt, errs);

        // Enforce strict closed schema (`additionalProperties: false`).
        if let Err(err) = gf.finish() {
            errs.push(GateDeclError::from_toml(
                err,
                GateDeclErrorKind::Schema,
                gid_opt.map(str::to_owned),
            ));
        }

        // Cross-check `criteria` values against `threshold_numbers` when both are present.
        if !chapter.criteria.is_empty() && threshold_numbers_present {
            let crit_vals: Vec<&str> = chapter.criteria.iter().map(|c| c.value.as_str()).collect();
            let thresh_vals: Vec<&str> = threshold_numbers.iter().map(String::as_str).collect();
            if crit_vals != thresh_vals {
                let first_line = chapter.criteria[0].line;
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::CriteriaMismatch,
                    first_line,
                    1,
                    gid_opt.map(str::to_owned),
                    format!(
                        "`threshold_numbers` {thresh_vals:?} disagrees with `criteria` values {crit_vals:?}"
                    ),
                ));
            }
        }

        if let Some(role) = role
            && !id.is_empty()
            && errs.len() == start_err_len
        {
            decls.push(GateDecl {
                id,
                role,
                is_kill,
                claim,
                milestone_parts,
                threshold_numbers,
                threshold_numbers_present,
                trigger,
                fallback,
                decided,
                mode,
                reads,
                reread,
                decision,
                chapter,
                line: block_line,
                column: block_col,
            });
        }
    }

    fn parse_decision_field(
        sp: Spanned<Value>,
        gate_id: &str,
        default_exit: Option<&str>,
        errs: &mut Vec<GateDeclError>,
    ) -> Vec<KillDecision> {
        let gid = if gate_id.is_empty() {
            None
        } else {
            Some(gate_id)
        };
        let raw_entries: Vec<(Table, u32, u32)> = match sp.value {
            Value::Table(t) => vec![(t, sp.line, sp.column)],
            Value::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (i, item) in items.into_iter().enumerate() {
                    let il = item.line;
                    let ic = item.column;
                    match item.value {
                        Value::Table(t) => out.push((t, il, ic)),
                        other => errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            il,
                            ic,
                            gid.map(str::to_owned),
                            format!(
                                "`decision[{i}]` must be a table, found {}",
                                other.type_name()
                            ),
                        )),
                    }
                }
                out
            }
            other => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    sp.line,
                    sp.column,
                    gid.map(str::to_owned),
                    format!(
                        "`decision` must be a table or array of tables, found {}",
                        other.type_name()
                    ),
                ));
                return Vec::new();
            }
        };

        let mut decisions = Vec::with_capacity(raw_entries.len());
        let mut seen_keys: BTreeSet<(String, Option<String>, Option<DecisionReading>)> =
            BTreeSet::new();

        for (idx, (tbl, eline, ecol)) in raw_entries.into_iter().enumerate() {
            let ctx = format!("decision[{idx}]");
            let mut df = Fields::new(tbl, &ctx);

            let outcome = match take_opt_str(&mut df, "outcome", gid, errs) {
                Some((s, l, c)) => match KillOutcome::parse(&s) {
                    Some(o) => Some(o),
                    None => {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            l,
                            c,
                            gid.map(str::to_owned),
                            format!(
                                "`decision[{idx}].outcome` `{s}` must be one of fired, not-fired, not-reached, deferred"
                            ),
                        ));
                        None
                    }
                },
                None => {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        eline,
                        ecol,
                        gid.map(str::to_owned),
                        format!("`decision[{idx}]` missing required `outcome`"),
                    ));
                    None
                }
            };

            let adr = match take_opt_str(&mut df, "adr", gid, errs) {
                Some((s, l, c)) if s.trim().is_empty() => {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        l,
                        c,
                        gid.map(str::to_owned),
                        format!("`decision[{idx}].adr` must not be empty"),
                    ));
                    None
                }
                Some((s, l, c)) => Some((s, l, c)),
                None => {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        eline,
                        ecol,
                        gid.map(str::to_owned),
                        format!("`decision[{idx}]` missing required `adr`"),
                    ));
                    None
                }
            };

            let date = take_opt_str(&mut df, "date", gid, errs).map(|(s, _, _)| s);
            let session = take_opt_str(&mut df, "session", gid, errs).map(|(s, _, _)| s);

            let mut receipts = Vec::new();
            if let Some((items, _, _)) = take_opt_str_array(&mut df, "receipts", gid, errs) {
                for (r, l, c) in items {
                    if r.trim().is_empty() {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            l,
                            c,
                            gid.map(str::to_owned),
                            format!("`decision[{idx}].receipts` entries must not be empty"),
                        ));
                    } else {
                        receipts.push(r);
                    }
                }
            }

            let mut measured = Vec::new();
            if let Some(msp) = df.take("measured") {
                match msp.value {
                    Value::Array(items) => {
                        for (mi, item) in items.into_iter().enumerate() {
                            let ml = item.line;
                            let mc = item.column;
                            match item.value {
                                Value::Table(mtbl) => {
                                    if let Some(mv) =
                                        parse_measured_value(mtbl, ml, mc, idx, mi, gid, errs)
                                    {
                                        measured.push(mv);
                                    }
                                }
                                other => errs.push(GateDeclError::new(
                                    GateDeclErrorKind::Schema,
                                    ml,
                                    mc,
                                    gid.map(str::to_owned),
                                    format!(
                                        "`decision[{idx}].measured[{mi}]` must be a table, found {}",
                                        other.type_name()
                                    ),
                                )),
                            }
                        }
                    }
                    other => errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        msp.line,
                        msp.column,
                        gid.map(str::to_owned),
                        format!(
                            "`decision[{idx}].measured` must be an array, found {}",
                            other.type_name()
                        ),
                    )),
                }
            }

            let exit = match take_opt_str(&mut df, "exit", gid, errs) {
                Some((s, l, c)) => {
                    if milestone_ordinal(&s).is_none() {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            l,
                            c,
                            gid.map(str::to_owned),
                            format!("`decision[{idx}].exit` `{s}` must be one of M0..M8"),
                        ));
                        None
                    } else {
                        Some(s)
                    }
                }
                None => match default_exit {
                    Some(ex) => Some(ex.to_owned()),
                    None => {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            eline,
                            ecol,
                            gid.map(str::to_owned),
                            format!(
                                "`decision[{idx}]` requires `exit` (M0..M8) when block-level `decided` is absent"
                            ),
                        ));
                        None
                    }
                },
            };

            let scope = match take_opt_str(&mut df, "scope", gid, errs) {
                Some((s, l, c)) => match DecisionScope::parse(&s) {
                    Ok(sc) => Some(sc),
                    Err(msg) => {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            l,
                            c,
                            gid.map(str::to_owned),
                            msg,
                        ));
                        None
                    }
                },
                None => None,
            };

            let reading = match take_opt_str(&mut df, "reading", gid, errs) {
                Some((s, l, c)) => match DecisionReading::parse(&s) {
                    Some(r) => Some(r),
                    None => {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            l,
                            c,
                            gid.map(str::to_owned),
                            format!(
                                "`decision[{idx}].reading` `{s}` must be `final` or `reopened`"
                            ),
                        ));
                        None
                    }
                },
                None => None,
            };

            let deferred_to = take_opt_str(&mut df, "deferred_to", gid, errs);
            let reason = take_opt_str(&mut df, "reason", gid, errs);

            if let Err(err) = df.finish() {
                errs.push(GateDeclError::from_toml(
                    err,
                    GateDeclErrorKind::Schema,
                    gid.map(str::to_owned),
                ));
            }

            // Validate `deferred_to` & `reason` rules.
            if let Some(out_kind) = outcome {
                match out_kind {
                    KillOutcome::Deferred => {
                        match (&deferred_to, &exit) {
                            (Some((dt, dl, dc)), Some(ex)) => {
                                match (milestone_ordinal(dt), milestone_ordinal(ex)) {
                                    (Some(d_ord), Some(e_ord)) if d_ord > e_ord => {}
                                    (Some(_), Some(_)) => errs.push(GateDeclError::new(
                                        GateDeclErrorKind::Schema,
                                        *dl,
                                        *dc,
                                        gid.map(str::to_owned),
                                        format!(
                                            "`deferred_to` `{dt}` must be strictly later than entry exit `{ex}`"
                                        ),
                                    )),
                                    _ => errs.push(GateDeclError::new(
                                        GateDeclErrorKind::Schema,
                                        *dl,
                                        *dc,
                                        gid.map(str::to_owned),
                                        format!("`deferred_to` `{dt}` must be one of M0..M8"),
                                    )),
                                }
                            }
                            (Some((dt, dl, dc)), None) => {
                                if milestone_ordinal(dt).is_none() {
                                    errs.push(GateDeclError::new(
                                        GateDeclErrorKind::Schema,
                                        *dl,
                                        *dc,
                                        gid.map(str::to_owned),
                                        format!("`deferred_to` `{dt}` must be one of M0..M8"),
                                    ));
                                }
                            }
                            (None, _) => errs.push(GateDeclError::new(
                                GateDeclErrorKind::Schema,
                                eline,
                                ecol,
                                gid.map(str::to_owned),
                                "`outcome = \"deferred\"` requires `deferred_to`",
                            )),
                        }
                        match &reason {
                            Some((r, rl, rc)) if r.trim().is_empty() => {
                                errs.push(GateDeclError::new(
                                    GateDeclErrorKind::Schema,
                                    *rl,
                                    *rc,
                                    gid.map(str::to_owned),
                                    "`outcome = \"deferred\"` requires a non-empty `reason`",
                                ));
                            }
                            Some(_) => {}
                            None => errs.push(GateDeclError::new(
                                GateDeclErrorKind::Schema,
                                eline,
                                ecol,
                                gid.map(str::to_owned),
                                "`outcome = \"deferred\"` requires `reason`",
                            )),
                        }
                    }
                    _ => {
                        if let Some((_, dl, dc)) = &deferred_to {
                            errs.push(GateDeclError::new(
                                GateDeclErrorKind::Schema,
                                *dl,
                                *dc,
                                gid.map(str::to_owned),
                                format!(
                                    "`deferred_to` is forbidden when `outcome = \"{}\"`",
                                    out_kind.as_str()
                                ),
                            ));
                        }
                        if let Some((_, rl, rc)) = &reason {
                            errs.push(GateDeclError::new(
                                GateDeclErrorKind::Schema,
                                *rl,
                                *rc,
                                gid.map(str::to_owned),
                                format!(
                                    "`reason` is forbidden when `outcome = \"{}\"`",
                                    out_kind.as_str()
                                ),
                            ));
                        }
                    }
                }

                // A `not-fired` entry requires at least one receipt (in `receipts` or `measured`).
                if out_kind == KillOutcome::NotFired {
                    let has_receipt = !receipts.is_empty()
                        || measured.iter().any(|m| !m.receipt.trim().is_empty());
                    if !has_receipt {
                        errs.push(GateDeclError::new(
                            GateDeclErrorKind::Schema,
                            eline,
                            ecol,
                            gid.map(str::to_owned),
                            "`outcome = \"not-fired\"` requires at least one receipt in `receipts` or `measured`",
                        ));
                    }
                }
            }

            // Validate ADR path form `docs/adr/ADR-<gate>-<exit>[-final|-reopened].md`.
            if let (Some((adr_path, al, ac)), Some(ex)) = (&adr, &exit)
                && !gate_id.is_empty()
            {
                let expected = expected_decision_adr_path(gate_id, ex, reading);
                if adr_path != &expected {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        *al,
                        *ac,
                        gid.map(str::to_owned),
                        format!(
                            "`decision[{idx}].adr` `{adr_path}` must match canonical path `{expected}`"
                        ),
                    ));
                }
            }

            // Enforce uniqueness of `(exit, scope, reading)` across decision entries.
            if let Some(ex) = &exit {
                let scope_key = scope.as_ref().map(DecisionScope::to_wire);
                if !seen_keys.insert((ex.clone(), scope_key.clone(), reading)) {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        eline,
                        ecol,
                        gid.map(str::to_owned),
                        format!(
                            "duplicate `decision` entry for exit `{ex}` scope {:?} reading {:?}; second entry requires `reading = \"final\"` or `\"reopened\"`",
                            scope_key,
                            reading.map(DecisionReading::as_str)
                        ),
                    ));
                }
            }

            if let (Some(outcome), Some((adr_path, _, _)), Some(exit)) = (outcome, adr, exit) {
                decisions.push(KillDecision {
                    outcome,
                    adr: adr_path,
                    date,
                    session,
                    receipts,
                    measured,
                    deferred_to: deferred_to.map(|(s, _, _)| s),
                    reason: reason.map(|(s, _, _)| s),
                    exit,
                    scope,
                    reading,
                    line: eline,
                });
            }
        }

        decisions
    }

    fn parse_measured_value(
        tbl: Table,
        line: u32,
        col: u32,
        dec_idx: usize,
        meas_idx: usize,
        gid: Option<&str>,
        errs: &mut Vec<GateDeclError>,
    ) -> Option<MeasuredValue> {
        let ctx = format!("decision[{dec_idx}].measured[{meas_idx}]");
        let mut mf = Fields::new(tbl, &ctx);
        let name = take_opt_str(&mut mf, "name", gid, errs);
        let value = take_opt_str(&mut mf, "value", gid, errs);
        let unit = take_opt_str(&mut mf, "unit", gid, errs);
        let receipt = take_opt_str(&mut mf, "receipt", gid, errs);
        if let Err(err) = mf.finish() {
            errs.push(GateDeclError::from_toml(
                err,
                GateDeclErrorKind::Schema,
                gid.map(str::to_owned),
            ));
        }

        let mut ok = true;
        for (field_name, field_opt) in [
            ("name", &name),
            ("value", &value),
            ("unit", &unit),
            ("receipt", &receipt),
        ] {
            match field_opt {
                Some((s, l, c)) if s.trim().is_empty() => {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        *l,
                        *c,
                        gid.map(str::to_owned),
                        format!("`{ctx}.{field_name}` must not be empty"),
                    ));
                    ok = false;
                }
                Some(_) => {}
                None => {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        line,
                        col,
                        gid.map(str::to_owned),
                        format!("`{ctx}` missing required string `{field_name}`"),
                    ));
                    ok = false;
                }
            }
        }
        if ok {
            Some(MeasuredValue {
                name: name.unwrap().0,
                value: value.unwrap().0,
                unit: unit.unwrap().0,
                receipt: receipt.unwrap().0,
            })
        } else {
            None
        }
    }

    fn parse_chapter_fields(
        gf: &mut Fields,
        gid: Option<&str>,
        errs: &mut Vec<GateDeclError>,
    ) -> ChapterFields {
        let criterion = take_opt_str(gf, "criterion", gid, errs).map(|(s, _, _)| s);
        let fixture = take_opt_str(gf, "fixture", gid, errs).map(|(s, _, _)| s);
        let script = take_opt_str(gf, "script", gid, errs).map(|(s, _, _)| s);
        let (kill, kill_line) = match take_opt_str(gf, "kill", gid, errs) {
            Some((k, l, _)) => (Some(k), Some(l)),
            None => (None, None),
        };
        let notes = take_opt_str(gf, "notes", gid, errs).map(|(s, _, _)| s);
        let form_hash = take_opt_str(gf, "form_hash", gid, errs).map(|(s, _, _)| s);
        let strata_fixture = take_opt_str(gf, "strata_fixture", gid, errs).map(|(s, _, _)| s);
        let bet = take_opt_str(gf, "bet", gid, errs).map(|(s, _, _)| s);
        let mut out = ChapterFields {
            criterion,
            criteria: Vec::new(),
            measured_by: Vec::new(),
            measured_by_lines: Vec::new(),
            fixture,
            script,
            kill,
            kill_line,
            notes,
            form_hash,
            strata_fixture,
            bet,
        };

        if let Some((items, _, _)) = take_opt_str_array(gf, "measured_by", gid, errs) {
            for (entry, l, c) in items {
                if entry.trim().is_empty() {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        l,
                        c,
                        gid.map(str::to_owned),
                        "`measured_by` entries must not be empty",
                    ));
                } else {
                    out.measured_by.push(entry);
                    out.measured_by_lines.push(l);
                }
            }
        }

        if let Some(csp) = gf.take("criteria") {
            match csp.value {
                Value::Array(items) => {
                    for (ci, item) in items.into_iter().enumerate() {
                        let cl = item.line;
                        let cc = item.column;
                        match item.value {
                            Value::Table(ctbl) => {
                                if let Some(clause) =
                                    parse_criterion_clause(ctbl, cl, cc, ci, gid, errs)
                                {
                                    out.criteria.push(clause);
                                }
                            }
                            other => errs.push(GateDeclError::new(
                                GateDeclErrorKind::Schema,
                                cl,
                                cc,
                                gid.map(str::to_owned),
                                format!(
                                    "`criteria[{ci}]` must be a table, found {}",
                                    other.type_name()
                                ),
                            )),
                        }
                    }
                }
                other => errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    csp.line,
                    csp.column,
                    gid.map(str::to_owned),
                    format!("`criteria` must be an array, found {}", other.type_name()),
                )),
            }
        }

        out
    }

    fn parse_criterion_clause(
        tbl: Table,
        line: u32,
        col: u32,
        idx: usize,
        gid: Option<&str>,
        errs: &mut Vec<GateDeclError>,
    ) -> Option<CriterionClause> {
        let ctx = format!("criteria[{idx}]");
        let mut cf = Fields::new(tbl, &ctx);
        let quantity = take_opt_str(&mut cf, "quantity", gid, errs);
        let unit = take_opt_str(&mut cf, "unit", gid, errs);
        let op_raw = take_opt_str(&mut cf, "op", gid, errs);
        let value = take_opt_str(&mut cf, "value", gid, errs);
        let site = take_opt_str(&mut cf, "site", gid, errs).map(|(s, _, _)| s);
        if let Err(err) = cf.finish() {
            errs.push(GateDeclError::from_toml(
                err,
                GateDeclErrorKind::Schema,
                gid.map(str::to_owned),
            ));
        }

        let op = match op_raw {
            Some((s, l, c)) => match CriterionOp::parse(&s) {
                Some(op) => Some(op),
                None => {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::Schema,
                        l,
                        c,
                        gid.map(str::to_owned),
                        format!("`{ctx}.op` `{s}` must be one of <, <=, =, >=, >"),
                    ));
                    None
                }
            },
            None => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    line,
                    col,
                    gid.map(str::to_owned),
                    format!("`{ctx}` missing required string `op`"),
                ));
                None
            }
        };

        let quantity_val = match quantity {
            Some((s, l, c)) if s.trim().is_empty() => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    l,
                    c,
                    gid.map(str::to_owned),
                    format!("`{ctx}.quantity` must not be empty"),
                ));
                None
            }
            Some((s, _, _)) => Some(s),
            None => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    line,
                    col,
                    gid.map(str::to_owned),
                    format!("`{ctx}` missing required string `quantity`"),
                ));
                None
            }
        };

        let unit_val = match unit {
            Some((s, l, c)) if s.trim().is_empty() => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    l,
                    c,
                    gid.map(str::to_owned),
                    format!("`{ctx}.unit` must not be empty"),
                ));
                None
            }
            Some((s, _, _)) => Some(s),
            None => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    line,
                    col,
                    gid.map(str::to_owned),
                    format!("`{ctx}` missing required string `unit`"),
                ));
                None
            }
        };

        let val_str = match value {
            Some((s, l, c)) => {
                if !is_exact_decimal_or_rational(&s) {
                    errs.push(GateDeclError::new(
                        GateDeclErrorKind::InvalidNumber,
                        l,
                        c,
                        gid.map(str::to_owned),
                        format!("`{ctx}.value` `{s}` is not an exact decimal or rational string"),
                    ));
                }
                Some(s)
            }
            None => {
                errs.push(GateDeclError::new(
                    GateDeclErrorKind::Schema,
                    line,
                    col,
                    gid.map(str::to_owned),
                    format!("`{ctx}` missing required string `value`"),
                ));
                None
            }
        };

        Some(CriterionClause {
            quantity: quantity_val?,
            unit: unit_val?,
            op: op?,
            value: val_str?,
            site,
            line,
        })
    }

    fn escape_toml_str(s: &str) -> String {
        use std::fmt::Write as _;
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for ch in s.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 || c == '\x7f' => {
                    let _ = write!(out, "\\u{:04x}", c as u32);
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    fn render_str_array(items: &[String]) -> String {
        let rendered: Vec<String> = items.iter().map(|s| escape_toml_str(s)).collect();
        format!("[{}]", rendered.join(", "))
    }

    /// Deterministically render one [`GateDecl`] back into a `[[gate]]` TOML block
    /// (used for migrating legacy `gate_declarations.toml` rows into crate `contract.toml`).
    #[must_use]
    pub fn render_gate_decl_toml(decl: &GateDecl) -> String {
        use std::fmt::Write as _;

        let mut out = String::new();
        let _ = writeln!(out, "[[gate]]");
        let _ = writeln!(out, "id = {}", escape_toml_str(&decl.id));
        let _ = writeln!(out, "role = {}", escape_toml_str(decl.role.as_str()));

        if decl.is_kill {
            if let Some(t) = &decl.trigger {
                let _ = writeln!(out, "trigger = {}", escape_toml_str(t));
            }
            if let Some(fb) = &decl.fallback {
                let _ = writeln!(out, "fallback = {}", escape_toml_str(fb));
            }
            if let Some(d) = &decl.decided {
                let _ = writeln!(out, "decided = {}", escape_toml_str(d));
            }
            if let Some(m) = decl.mode {
                let _ = writeln!(out, "mode = {}", escape_toml_str(m.as_str()));
            }
            if !decl.reads.is_empty() {
                let _ = writeln!(out, "reads = {}", render_str_array(&decl.reads));
            }
            if !decl.reread.is_empty() {
                let _ = writeln!(out, "reread = {}", render_str_array(&decl.reread));
            }
            if !decl.decision.is_empty() {
                let entries: Vec<String> =
                    decl.decision.iter().map(render_decision_inline).collect();
                let _ = writeln!(out, "decision = [{}]", entries.join(", "));
            }
        } else {
            if let Some(c) = decl.claim {
                let _ = writeln!(out, "claim = {}", escape_toml_str(c.as_str()));
            }
            if !decl.milestone_parts.is_empty() {
                let _ = writeln!(
                    out,
                    "milestone_parts = {}",
                    render_str_array(&decl.milestone_parts)
                );
            }
            if decl.threshold_numbers_present || !decl.threshold_numbers.is_empty() {
                let _ = writeln!(
                    out,
                    "threshold_numbers = {}",
                    render_str_array(&decl.threshold_numbers)
                );
            }
        }

        let ch = &decl.chapter;
        if let Some(c) = &ch.criterion {
            let _ = writeln!(out, "criterion = {}", escape_toml_str(c));
        }
        if !ch.criteria.is_empty() {
            let items: Vec<String> = ch
                .criteria
                .iter()
                .map(|c| {
                    let mut parts = vec![
                        format!("quantity = {}", escape_toml_str(&c.quantity)),
                        format!("unit = {}", escape_toml_str(&c.unit)),
                        format!("op = {}", escape_toml_str(c.op.as_str())),
                        format!("value = {}", escape_toml_str(&c.value)),
                    ];
                    if let Some(site) = &c.site {
                        parts.push(format!("site = {}", escape_toml_str(site)));
                    }
                    format!("{{ {} }}", parts.join(", "))
                })
                .collect();
            let _ = writeln!(out, "criteria = [{}]", items.join(", "));
        }
        if !ch.measured_by.is_empty() {
            let _ = writeln!(out, "measured_by = {}", render_str_array(&ch.measured_by));
        }
        if let Some(f) = &ch.fixture {
            let _ = writeln!(out, "fixture = {}", escape_toml_str(f));
        }
        if let Some(s) = &ch.script {
            let _ = writeln!(out, "script = {}", escape_toml_str(s));
        }
        if let Some(k) = &ch.kill {
            let _ = writeln!(out, "kill = {}", escape_toml_str(k));
        }
        if let Some(n) = &ch.notes {
            let _ = writeln!(out, "notes = {}", escape_toml_str(n));
        }
        if let Some(fh) = &ch.form_hash {
            let _ = writeln!(out, "form_hash = {}", escape_toml_str(fh));
        }
        if let Some(sf) = &ch.strata_fixture {
            let _ = writeln!(out, "strata_fixture = {}", escape_toml_str(sf));
        }
        if let Some(b) = &ch.bet {
            let _ = writeln!(out, "bet = {}", escape_toml_str(b));
        }
        out
    }

    fn render_decision_inline(d: &KillDecision) -> String {
        let mut parts = Vec::new();
        if !d.exit.is_empty() {
            parts.push(format!("exit = {}", escape_toml_str(&d.exit)));
        }
        if let Some(sc) = &d.scope {
            parts.push(format!("scope = {}", escape_toml_str(&sc.to_wire())));
        }
        if let Some(r) = d.reading {
            parts.push(format!("reading = {}", escape_toml_str(r.as_str())));
        }
        parts.push(format!("outcome = {}", escape_toml_str(d.outcome.as_str())));
        parts.push(format!("adr = {}", escape_toml_str(&d.adr)));
        if let Some(date) = &d.date {
            parts.push(format!("date = {}", escape_toml_str(date)));
        }
        if let Some(sess) = &d.session {
            parts.push(format!("session = {}", escape_toml_str(sess)));
        }
        if !d.receipts.is_empty() {
            parts.push(format!("receipts = {}", render_str_array(&d.receipts)));
        }
        if !d.measured.is_empty() {
            let ms: Vec<String> = d
                .measured
                .iter()
                .map(|m| {
                    format!(
                        "{{ name = {}, value = {}, unit = {}, receipt = {} }}",
                        escape_toml_str(&m.name),
                        escape_toml_str(&m.value),
                        escape_toml_str(&m.unit),
                        escape_toml_str(&m.receipt)
                    )
                })
                .collect();
            parts.push(format!("measured = [{}]", ms.join(", ")));
        }
        if let Some(dt) = &d.deferred_to {
            parts.push(format!("deferred_to = {}", escape_toml_str(dt)));
        }
        if let Some(reason) = &d.reason {
            parts.push(format!("reason = {}", escape_toml_str(reason)));
        }
        format!("{{ {} }}", parts.join(", "))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_owner_gate_block() {
            let src = r#"
[[gate]]
id = "GATE-TRAC-01"
role = "owner"
claim = "known-answer"
milestone_parts = ["M1: CPU rows", "M2: device rows"]
threshold_numbers = ["0.7", "200"]
"#;
            let decls = read_gate_decls_str(src, "test.toml").expect("owner block parses");
            assert_eq!(decls.len(), 1);
            let g = &decls[0];
            assert_eq!(g.id, "GATE-TRAC-01");
            assert_eq!(g.role, GateRole::Owner);
            assert!(!g.is_kill);
            assert_eq!(g.claim, Some(ClaimKind::KnownAnswer));
            assert_eq!(g.milestone_parts, vec!["M1: CPU rows", "M2: device rows"]);
            assert_eq!(g.threshold_numbers, vec!["0.7", "200"]);
        }

        #[test]
        fn reads_kill_block_with_decision() {
            let src = r#"
[[gate]]
id = "KILL-EXAMPLE"
role = "owner"
trigger = "throughput below floor"
fallback = "stay on CPU path"
decided = "M2"
mode = "exit"
reads = ["GATE-TRAC-01"]
decision = { outcome = "not-fired", adr = "docs/adr/ADR-KILL-EXAMPLE-M2.md", date = "2027-02-01", session = "s1", receipts = ["b3:aaaa"], measured = [{ name = "speedup", value = "2.5", unit = "x", receipt = "b3:aaaa" }] }
"#;
            let decls = read_gate_decls_str(src, "test.toml").expect("kill block parses");
            assert_eq!(decls.len(), 1);
            let k = &decls[0];
            assert!(k.is_kill);
            assert_eq!(k.mode, Some(KillMode::Exit));
            assert_eq!(k.decided.as_deref(), Some("M2"));
            assert_eq!(k.reads, vec!["GATE-TRAC-01"]);
            assert_eq!(k.decision.len(), 1);
            assert_eq!(k.decision[0].outcome, KillOutcome::NotFired);
            assert_eq!(k.decision[0].exit, "M2");
            assert_eq!(k.decision[0].measured.len(), 1);
        }

        #[test]
        fn consumer_needs_only_id_and_role() {
            let src = r#"
[[gate]]
id = "GATE-TRAC-01"
role = "consumer"

[[gate]]
id = "KILL-EXAMPLE"
role = "consumer"
"#;
            let decls = read_gate_decls_str(src, "test.toml").expect("consumers parse");
            assert_eq!(decls.len(), 2);
            assert_eq!(decls[0].role, GateRole::Consumer);
            assert!(!decls[0].is_kill);
            assert_eq!(decls[1].role, GateRole::Consumer);
            assert!(decls[1].is_kill);
        }

        #[test]
        fn kill_enumerations_match_ledger() {
            for mode in ["exit", "pilot-before-funding", "standing", "rolling"] {
                let src = format!(
                    "[[gate]]\nid = \"KILL-ENUM\"\nrole = \"owner\"\ntrigger = \"t\"\n\
                     fallback = \"f\"\ndecided = \"M2\"\nmode = \"{mode}\"\n"
                );
                read_gate_decls_str(&src, "m.toml")
                    .unwrap_or_else(|e| panic!("mode {mode} must parse: {e}"));
            }
            let bad_mode = "[[gate]]\nid = \"KILL-ENUM\"\nrole = \"owner\"\ntrigger = \"t\"\n\
                            fallback = \"f\"\ndecided = \"M2\"\nmode = \"at-exit\"\n";
            assert_eq!(
                read_gate_decls_str(bad_mode, "m.toml")
                    .expect_err("at-exit must fail")
                    .kind,
                GateDeclErrorKind::Schema
            );

            for (outcome, extra) in [
                ("fired", ""),
                ("not-fired", ", receipts = [\"b3:1111\"]"),
                ("not-reached", ""),
                (
                    "deferred",
                    ", deferred_to = \"M3\", reason = \"awaiting pilot\"",
                ),
            ] {
                let src = format!(
                    "[[gate]]\nid = \"KILL-ENUM\"\nrole = \"owner\"\ntrigger = \"t\"\n\
                     fallback = \"f\"\ndecided = \"M2\"\nmode = \"exit\"\n\
                     decision = {{ outcome = \"{outcome}\", adr = \"docs/adr/ADR-KILL-ENUM-M2.md\"{extra} }}\n"
                );
                read_gate_decls_str(&src, "o.toml")
                    .unwrap_or_else(|e| panic!("outcome {outcome} must parse: {e}"));
            }
            let bad_outcome = "[[gate]]\nid = \"KILL-ENUM\"\nrole = \"owner\"\ntrigger = \"t\"\n\
                               fallback = \"f\"\ndecided = \"M2\"\nmode = \"exit\"\n\
                               decision = { outcome = \"pending\", adr = \"docs/adr/ADR-KILL-ENUM-M2.md\" }\n";
            assert_eq!(
                read_gate_decls_str(bad_outcome, "o.toml")
                    .expect_err("outcome pending must fail")
                    .kind,
                GateDeclErrorKind::Schema
            );
        }

        #[test]
        fn single_decision_is_one_entry_array() {
            let src = r#"
[[gate]]
id = "KILL-ONE"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M2"
mode = "exit"
decision = { outcome = "fired", adr = "docs/adr/ADR-KILL-ONE-M2.md" }
"#;
            let decls = read_gate_decls_str(src, "single.toml").expect("single table parses");
            assert_eq!(decls[0].decision.len(), 1);
            assert_eq!(decls[0].decision[0].outcome, KillOutcome::Fired);
            assert_eq!(decls[0].decision[0].exit, "M2");
        }

        #[test]
        fn decision_array_with_exit_and_scope() {
            let src = r#"
[[gate]]
id = "KILL-ARR"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M3"
mode = "exit"
decision = [
  { exit = "M3", scope = "cell:wheeled", outcome = "fired", adr = "docs/adr/ADR-KILL-ARR-M3.md" },
  { exit = "M3", scope = "cell:tracked", outcome = "not-fired", adr = "docs/adr/ADR-KILL-ARR-M3.md", receipts = ["b3:2222"] }
]
"#;
            let decls = read_gate_decls_str(src, "arr.toml").expect("decision array parses");
            assert_eq!(decls[0].decision.len(), 2);
            assert_eq!(
                decls[0].decision[0]
                    .scope
                    .as_ref()
                    .map(DecisionScope::to_wire)
                    .as_deref(),
                Some("cell:wheeled")
            );
            assert_eq!(decls[0].decision[0].outcome, KillOutcome::Fired);
            assert_eq!(
                decls[0].decision[1]
                    .scope
                    .as_ref()
                    .map(DecisionScope::to_wire)
                    .as_deref(),
                Some("cell:tracked")
            );
            assert_eq!(decls[0].decision[1].outcome, KillOutcome::NotFired);
        }

        #[test]
        fn reread_after_decided_only() {
            let bad = r#"
[[gate]]
id = "KILL-RR"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M1"
mode = "rolling"
reread = ["M1"]
"#;
            assert_eq!(
                read_gate_decls_str(bad, "rr.toml")
                    .expect_err("reread at decided must fail")
                    .kind,
                GateDeclErrorKind::Schema
            );

            let ok = bad.replace("reread = [\"M1\"]", "reread = [\"M2\"]");
            let decls = read_gate_decls_str(&ok, "rr.toml").expect("reread after decided parses");
            assert_eq!(decls[0].reread, vec!["M2"]);
        }

        #[test]
        fn scope_form_checked() {
            let valid_scopes = [
                "cell:wheeled",
                "algorithm:lcp",
                "half:upper",
                "clause:finite",
                "backend:gpu-metal",
                "item:actors",
                "resolution:2x2",
                "kind:rigid",
                "family:adjoint",
                "mechanism:chain-cord",
                "proofkind:lp-farkas",
            ];
            assert_eq!(valid_scopes.len(), SCOPE_KINDS.len());
            for sc in valid_scopes {
                let src = format!(
                    "[[gate]]\nid = \"KILL-SC\"\nrole = \"owner\"\ntrigger = \"t\"\n\
                     fallback = \"f\"\ndecided = \"M3\"\nmode = \"exit\"\n\
                     decision = [{{ exit = \"M3\", scope = \"{sc}\", outcome = \"fired\", adr = \"docs/adr/ADR-KILL-SC-M3.md\" }}]\n"
                );
                let decls = read_gate_decls_str(&src, "sc.toml")
                    .unwrap_or_else(|e| panic!("scope `{sc}` must parse: {e}"));
                assert_eq!(
                    decls[0].decision[0]
                        .scope
                        .as_ref()
                        .map(DecisionScope::to_wire)
                        .as_deref(),
                    Some(sc)
                );
            }

            for bad in ["region:x", "cell:", "cell:   ", "noslash"] {
                let src = format!(
                    "[[gate]]\nid = \"KILL-SC\"\nrole = \"owner\"\ntrigger = \"t\"\n\
                     fallback = \"f\"\ndecided = \"M3\"\nmode = \"exit\"\n\
                     decision = [{{ exit = \"M3\", scope = \"{bad}\", outcome = \"fired\", adr = \"docs/adr/ADR-KILL-SC-M3.md\" }}]\n"
                );
                assert_eq!(
                    read_gate_decls_str(&src, "sc.toml")
                        .expect_err(&format!("bad scope `{bad}` must fail"))
                        .kind,
                    GateDeclErrorKind::Schema
                );
            }
        }

        #[test]
        fn decision_entry_mirrors_ledger() {
            let src = r#"
[[gate]]
id = "KILL-MIRROR"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M3"
mode = "exit"
decision = [
  { exit = "M3", scope = "backend:gpu-cuda", outcome = "not-fired", adr = "docs/adr/ADR-KILL-MIRROR-M3.md", date = "2027-03-15", session = "sess-42", receipts = ["b3:deadbeef"], measured = [{ name = "ratio", value = "1.25", unit = "1", receipt = "b3:deadbeef" }] }
]
"#;
            let decls = read_gate_decls_str(src, "mirror.toml").expect("mirror entry parses");
            let d = &decls[0].decision[0];
            assert_eq!(d.date.as_deref(), Some("2027-03-15"));
            assert_eq!(d.session.as_deref(), Some("sess-42"));
            assert_eq!(d.receipts, vec!["b3:deadbeef"]);
            assert_eq!(d.exit, "M3");
            assert_eq!(
                d.scope.as_ref().map(DecisionScope::to_wire).as_deref(),
                Some("backend:gpu-cuda")
            );
            assert_eq!(d.measured.len(), 1);
            assert_eq!(d.measured[0].name, "ratio");
            assert_eq!(d.measured[0].value, "1.25");
            assert_eq!(d.measured[0].unit, "1");
            assert_eq!(d.measured[0].receipt, "b3:deadbeef");
        }

        #[test]
        fn deferred_needs_exit_and_reason() {
            let bare = r#"
[[gate]]
id = "KILL-DEF"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M2"
mode = "exit"
decision = { outcome = "deferred", adr = "docs/adr/ADR-KILL-DEF-M2.md" }
"#;
            assert!(read_gate_decls_str(bare, "def.toml").is_err());

            let same_exit = r#"
[[gate]]
id = "KILL-DEF"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M2"
mode = "exit"
decision = { exit = "M2", outcome = "deferred", adr = "docs/adr/ADR-KILL-DEF-M2.md", deferred_to = "M2", reason = "waiting" }
"#;
            assert!(read_gate_decls_str(same_exit, "def.toml").is_err());

            let reason_on_fired = r#"
[[gate]]
id = "KILL-DEF"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M2"
mode = "exit"
decision = { exit = "M2", outcome = "fired", adr = "docs/adr/ADR-KILL-DEF-M2.md", reason = "not allowed" }
"#;
            assert!(read_gate_decls_str(reason_on_fired, "def.toml").is_err());

            let ok = r#"
[[gate]]
id = "KILL-DEF"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M2"
mode = "exit"
decision = { exit = "M2", outcome = "deferred", adr = "docs/adr/ADR-KILL-DEF-M2.md", deferred_to = "M3", reason = "pilot data pending" }
"#;
            let decls = read_gate_decls_str(ok, "def.toml").expect("valid deferred parses");
            assert_eq!(decls[0].decision[0].deferred_to.as_deref(), Some("M3"));
            assert_eq!(
                decls[0].decision[0].reason.as_deref(),
                Some("pilot data pending")
            );
        }

        #[test]
        fn not_fired_needs_a_receipt() {
            let no_receipt = r#"
[[gate]]
id = "KILL-NF"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M2"
mode = "exit"
decision = { outcome = "not-fired", adr = "docs/adr/ADR-KILL-NF-M2.md" }
"#;
            assert!(read_gate_decls_str(no_receipt, "nf.toml").is_err());

            let via_receipts = r#"
[[gate]]
id = "KILL-NF"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M2"
mode = "exit"
decision = { outcome = "not-fired", adr = "docs/adr/ADR-KILL-NF-M2.md", receipts = ["b3:1234"] }
"#;
            read_gate_decls_str(via_receipts, "nf.toml").expect("receipts list suffices");

            let via_measured = r#"
[[gate]]
id = "KILL-NF"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M2"
mode = "exit"
decision = { outcome = "not-fired", adr = "docs/adr/ADR-KILL-NF-M2.md", measured = [{ name = "m", value = "1", unit = "1", receipt = "b3:5678" }] }
"#;
            read_gate_decls_str(via_measured, "nf.toml").expect("measured receipt suffices");
        }

        #[test]
        fn second_reading_at_one_exit() {
            let ok = r#"
[[gate]]
id = "KILL-TWO"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M3"
mode = "exit"
decision = [
  { exit = "M3", scope = "cell:tracked", outcome = "not-fired", adr = "docs/adr/ADR-KILL-TWO-M3.md", receipts = ["b3:11"] },
  { exit = "M3", scope = "cell:tracked", reading = "final", outcome = "fired", adr = "docs/adr/ADR-KILL-TWO-M3-final.md" }
]
"#;
            let decls = read_gate_decls_str(ok, "two.toml").expect("second reading parses");
            assert_eq!(decls[0].decision.len(), 2);
            assert_eq!(decls[0].decision[0].reading, None);
            assert_eq!(decls[0].decision[1].reading, Some(DecisionReading::Final));

            let dup = r#"
[[gate]]
id = "KILL-TWO"
role = "owner"
trigger = "t"
fallback = "f"
decided = "M3"
mode = "exit"
decision = [
  { exit = "M3", scope = "cell:tracked", outcome = "not-fired", adr = "docs/adr/ADR-KILL-TWO-M3.md", receipts = ["b3:11"] },
  { exit = "M3", scope = "cell:tracked", outcome = "fired", adr = "docs/adr/ADR-KILL-TWO-M3.md" }
]
"#;
            assert!(read_gate_decls_str(dup, "two.toml").is_err());

            let bad_reading = ok.replace("reading = \"final\"", "reading = \"second\"");
            assert!(read_gate_decls_str(&bad_reading, "two.toml").is_err());
        }

        #[test]
        fn unknown_key_is_error_with_line_and_column() {
            let src = "\
[[gate]]
id = \"GATE-UNK-01\"
role = \"consumer\"
bogus_key = \"oops\"
";
            let err = read_gate_decls_str(src, "unk.toml").expect_err("unknown key must fail");
            assert_eq!(err.kind, GateDeclErrorKind::Schema);
            assert_eq!(err.line, 4);
            assert!(err.column >= 1);
            assert!(err.message.contains("bogus_key"));
        }

        #[test]
        fn duplicate_key_is_error() {
            let src = "\
[[gate]]
id = \"GATE-DUP-01\"
role = \"consumer\"
role = \"owner\"
";
            let err = read_gate_decls_str(src, "dup.toml").expect_err("duplicate key must fail");
            assert_eq!(err.kind, GateDeclErrorKind::Syntax);
            assert_eq!(err.line, 4);
        }

        #[test]
        fn numbers_stay_strings() {
            let src = r#"
[[gate]]
id = "GATE-NUM-01"
role = "owner"
claim = "known-answer"
milestone_parts = ["M1: whole"]
threshold_numbers = ["1/2", "0.5"]
"#;
            let decls = read_gate_decls_str(src, "num.toml").expect("exact strings parse");
            assert_eq!(decls[0].threshold_numbers, vec!["1/2", "0.5"]);
            assert_ne!(decls[0].threshold_numbers[0], decls[0].threshold_numbers[1]);
        }

        #[test]
        fn reads_chapter_side_fields() {
            let src = r#"
[[gate]]
id = "GATE-CHAP-01"
role = "owner"
claim = "design-comparison"
milestone_parts = ["M1: whole"]
threshold_numbers = ["0.7", "1/4"]
criterion = "full prose criterion from subsection"
criteria = [
  { quantity = "success_rate", unit = "1", op = ">=", value = "0.7", site = "table-1" },
  { quantity = "error_bound", unit = "m", op = "<=", value = "1/4" }
]
measured_by = ["N25d-07", "scripts/e2e/contract_gate_decls.sh"]
fixture = "tests/fixtures/chap"
script = "scripts/e2e/contract_gate_decls.sh"
kill = "KILL-EXAMPLE"
notes = "reconciled at M1"
form_hash = "b3:0123456789abcdef"
strata_fixture = "strata-v1"
bet = "BET-01"
"#;
            let decls = read_gate_decls_str(src, "chap.toml").expect("all 10 chapter fields parse");
            let ch = &decls[0].chapter;
            assert_eq!(
                ch.criterion.as_deref(),
                Some("full prose criterion from subsection")
            );
            assert_eq!(ch.criteria.len(), 2);
            assert_eq!(ch.criteria[0].quantity, "success_rate");
            assert_eq!(ch.criteria[0].op, CriterionOp::Ge);
            assert_eq!(ch.criteria[0].value, "0.7");
            assert_eq!(ch.criteria[0].site.as_deref(), Some("table-1"));
            assert_eq!(ch.criteria[1].quantity, "error_bound");
            assert_eq!(ch.criteria[1].op, CriterionOp::Le);
            assert_eq!(ch.criteria[1].value, "1/4");
            assert_eq!(ch.criteria[1].site, None);
            assert_eq!(
                ch.measured_by,
                vec!["N25d-07", "scripts/e2e/contract_gate_decls.sh"]
            );
            assert_eq!(ch.fixture.as_deref(), Some("tests/fixtures/chap"));
            assert_eq!(
                ch.script.as_deref(),
                Some("scripts/e2e/contract_gate_decls.sh")
            );
            assert_eq!(ch.kill.as_deref(), Some("KILL-EXAMPLE"));
            assert_eq!(ch.notes.as_deref(), Some("reconciled at M1"));
            assert_eq!(ch.form_hash.as_deref(), Some("b3:0123456789abcdef"));
            assert_eq!(ch.strata_fixture.as_deref(), Some("strata-v1"));
            assert_eq!(ch.bet.as_deref(), Some("BET-01"));
        }

        #[test]
        fn decision_requires_exit_without_decided_and_escapes_control_chars() {
            let consumer_missing_exit = r#"
[[gate]]
id = "KILL-NOEXIT"
role = "consumer"
decision = { outcome = "fired", adr = "docs/adr/totally-wrong-path.md" }
"#;
            let err = read_gate_decls_str(consumer_missing_exit, "noexit.toml")
                .expect_err("decision without exit or decided must fail");
            assert_eq!(err.kind, GateDeclErrorKind::Schema);
            assert!(err.message.contains("exit"), "got {}", err.message);

            let decl = GateDecl {
                id: "KILL-ESC".to_owned(),
                role: GateRole::Owner,
                is_kill: true,
                claim: None,
                milestone_parts: Vec::new(),
                threshold_numbers: Vec::new(),
                threshold_numbers_present: false,
                trigger: Some("ctrl:\x08\x0c\x01\x7f".to_owned()),
                fallback: Some("fb".to_owned()),
                decided: Some("M2".to_owned()),
                mode: Some(KillMode::Exit),
                reads: Vec::new(),
                reread: Vec::new(),
                decision: Vec::new(),
                chapter: ChapterFields::default(),
                line: 1,
                column: 1,
            };
            let rendered = render_gate_decl_toml(&decl);
            let parsed = read_gate_decls_str(&rendered, "esc.toml")
                .expect("rendered control characters must be valid TOML");
            assert_eq!(parsed[0].trigger.as_deref(), Some("ctrl:\x08\x0c\x01\x7f"));
        }
    }
}

pub use gate_decl::{
    ChapterFields, ClaimKind, CriterionClause, CriterionOp, DecisionReading, DecisionScope,
    GateDecl, GateDeclError, GateDeclErrorKind, GateRole, KillDecision, KillMode, KillOutcome,
    MILESTONES, MeasuredValue, SCOPE_KINDS, ScopeKind, expected_decision_adr_path,
    is_exact_decimal_or_rational, milestone_ordinal, read_gate_decls, read_gate_decls_str,
    read_gate_decls_str_all, render_gate_decl_toml,
};
