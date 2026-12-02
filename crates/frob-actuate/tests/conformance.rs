#![forbid(unsafe_code)]

//! Conformance suite for `frob-actuate` (`N15a-01`, §15.1, §15.2, ADR-SINEW-01..08,
//! INV-SINEW-01..06, CX-142, L-1, L-6, L-7).

use std::cmp::Reverse;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_actuate::port::{
    Component, ELEC_PORT_INDEX, ElecPort, PortBalance, PortInputs, PortKind, PortSet, PowerPort,
    RationalSeconds, SHAFT_PORT_INDEX, ShaftPort, SignalPort, StepError, THERMAL_PORT_INDEX,
    ThermalPort,
};
use frob_core::qty::{AngularVelocity, Current, Energy, Power, Temperature, Time, Torque, Voltage};
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn make_scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let n = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-AzureCarp").join(format!(
        "actuate-cf-{label}-{ts}-{}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create compile-fail scratch dir");
    dir
}

// ============================================================================
// 1. Port power sign convention & energy-balance identity (INV-SINEW-02, CX-142)
// ============================================================================

#[test]
fn port_power_sign() {
    // Electrical: v = 10 V, i = +2 A into component -> +20 W; i = -2 A -> -20 W.
    let elec_in = ElecPort::new(Voltage::new(10.0), Current::new(2.0));
    assert_eq!(elec_in.power_in(), Power::new(20.0));

    let elec_out = ElecPort::new(Voltage::new(10.0), Current::new(-2.0));
    assert_eq!(elec_out.power_in(), Power::new(-20.0));

    let elec_q3 = ElecPort::new(Voltage::new(-10.0), Current::new(-2.0));
    assert_eq!(elec_q3.power_in(), Power::new(20.0));

    // Shaft: torque = 3 N*m, omega = +4 rad/s -> +12 W; omega = -4 rad/s -> -12 W.
    let shaft_in = ShaftPort::new(Torque::new(3.0), AngularVelocity::new(4.0));
    assert_eq!(shaft_in.power_in(), Power::new(12.0));

    let shaft_out = ShaftPort::new(Torque::new(3.0), AngularVelocity::new(-4.0));
    assert_eq!(shaft_out.power_in(), Power::new(-12.0));

    // Thermal: q_dot = +5 W into component -> +5 W; -5 W out -> -5 W.
    let thermal_in = ThermalPort::new(Temperature::new(310.0), Power::new(5.0));
    assert_eq!(thermal_in.power_in(), Power::new(5.0));

    let thermal_out = ThermalPort::new(Temperature::new(310.0), Power::new(-5.0));
    assert_eq!(thermal_out.power_in(), Power::new(-5.0));

    // Combined PortInputs sum respects the same sign convention.
    let inputs = PortInputs::new(Some(elec_in), Some(shaft_out), Some(thermal_in));
    assert_eq!(inputs.total_power_in(), Power::new(20.0 - 12.0 + 5.0));

    // Signal ports carry typed payloads and no physical power.
    let sig = SignalPort::new("enable");
    assert_eq!(*sig.payload(), "enable");
    assert_eq!(sig.into_payload(), "enable");
    assert!(PortKind::Electrical.carries_power());
    assert!(PortKind::Shaft.carries_power());
    assert!(PortKind::Thermal.carries_power());
    assert!(!PortKind::Signal.carries_power());
    assert_eq!(PortKind::Electrical.as_str(), "electrical");
    assert_eq!(PortKind::Shaft.as_str(), "shaft");
    assert_eq!(PortKind::Thermal.as_str(), "thermal");
    assert_eq!(PortKind::Signal.as_str(), "signal");
}

#[test]
fn port_balance_identity_shape() {
    // Winding element: work_in = (20, -12, 0) J, d_stored = 3 J, dissipated = 5 J,
    // heat_to_ambient = 0 J -> residual = 0 J.
    let winding = PortBalance::close(
        [Energy::new(20.0), Energy::new(-12.0), Energy::new(0.0)],
        Energy::new(3.0),
        Energy::new(5.0),
        Energy::new(0.0),
    );
    assert_eq!(winding.net_work_in(), Energy::new(8.0));
    assert_eq!(winding.residual, Energy::new(0.0));

    // Thermal node receiving the winding's 5 J loss: work_in = (0, 0, 5) J,
    // d_stored = 3.5 J, dissipated = 0 J, heat_to_ambient = 1.5 J -> residual = 0 J.
    let thermal_node = PortBalance::close(
        [Energy::new(0.0), Energy::new(0.0), Energy::new(5.0)],
        Energy::new(3.5),
        Energy::new(0.0),
        Energy::new(1.5),
    );
    assert_eq!(thermal_node.net_work_in(), Energy::new(5.0));
    assert_eq!(thermal_node.residual, Energy::new(0.0));

    // Composite of the two closes to 0 J with 8 J net port work in (20 J electrical,
    // -12 J shaft, 0 J external thermal), 6.5 J stored (3 + 3.5 J), 0 J uncancelled
    // internal dissipation, and 1.5 J heat to ambient.
    let composite = PortBalance::compose(&[winding, thermal_node]);
    assert_eq!(composite.work_in[ELEC_PORT_INDEX], Energy::new(20.0));
    assert_eq!(composite.work_in[SHAFT_PORT_INDEX], Energy::new(-12.0));
    assert_eq!(composite.work_in[THERMAL_PORT_INDEX], Energy::new(0.0));
    assert_eq!(composite.net_work_in(), Energy::new(8.0));
    assert_eq!(composite.d_stored, Energy::new(6.5));
    assert_eq!(composite.dissipated, Energy::new(0.0));
    assert_eq!(composite.heat_to_ambient, Energy::new(1.5));
    assert_eq!(composite.residual, Energy::new(0.0));
}

#[test]
fn port_balance_double_count_detected() {
    // Negative control (CX-142): winding also booking its 5 J loss as
    // work_in[thermal] = -5 J yields a -5 J residual (the false defect of double counting).
    let double_counted_winding = PortBalance::close(
        [Energy::new(20.0), Energy::new(-12.0), Energy::new(-5.0)],
        Energy::new(3.0),
        Energy::new(5.0),
        Energy::new(0.0),
    );
    assert_eq!(double_counted_winding.residual, Energy::new(-5.0));

    let thermal_node = PortBalance::close(
        [Energy::new(0.0), Energy::new(0.0), Energy::new(5.0)],
        Energy::new(3.5),
        Energy::new(0.0),
        Energy::new(1.5),
    );
    let composite = PortBalance::compose(&[double_counted_winding, thermal_node]);
    assert_eq!(composite.residual, Energy::new(-5.0));
}

#[test]
fn component_trait_and_rational_step() {
    struct IdealStorage;

    impl Component for IdealStorage {
        type State = Energy;

        fn ports(&self) -> PortSet {
            PortSet::new(1, 1, 1, 0)
        }

        fn stored_energy(&self, x: &Self::State) -> Energy {
            *x
        }

        fn step(&self, x: &mut Self::State, u: &PortInputs, h: RationalSeconds) -> PortBalance {
            let dt = h.as_time();
            let zero_p = Power::new(0.0);
            let e_work = u.electrical.map_or(zero_p, |p| p.power_in()) * dt;
            let s_work = u.shaft.map_or(zero_p, |p| p.power_in()) * dt;
            let t_work = u.thermal.map_or(zero_p, |p| p.power_in()) * dt;
            let d_stored = e_work + s_work + t_work;
            *x = *x + d_stored;
            PortBalance::close(
                [e_work, s_work, t_work],
                d_stored,
                Energy::new(0.0),
                Energy::new(0.0),
            )
        }
    }

    assert_eq!(
        RationalSeconds::new(0, 1000),
        Err(StepError::NonPositiveStep { num: 0, den: 1000 })
    );
    assert_eq!(
        RationalSeconds::new(1, 0),
        Err(StepError::NonPositiveStep { num: 1, den: 0 })
    );
    let h = RationalSeconds::new(2, 1000).expect("positive rational step");
    assert_eq!(h.num(), 1);
    assert_eq!(h.den(), 500);
    assert_eq!(h.as_time(), Time::new(0.002));
    assert_eq!(h.to_string(), "1/500 s");

    let comp = IdealStorage;
    assert_eq!(comp.ports().powered_count(), 3);
    assert_eq!(comp.ports().total_count(), 3);
    let mut state = Energy::new(10.0);
    let inputs = PortInputs::new(
        Some(ElecPort::new(Voltage::new(50.0), Current::new(2.0))),
        Some(ShaftPort::new(Torque::new(4.0), AngularVelocity::new(-5.0))),
        None,
    );
    let bal = comp.step(&mut state, &inputs, h);
    // Elec: 100 W * 0.002 s = 0.2 J; Shaft: -20 W * 0.002 s = -0.04 J; net = +0.16 J.
    assert!((bal.residual.value()).abs() < 1e-15);
    assert!((comp.stored_energy(&state).value() - 10.16).abs() < 1e-12);
}

// ============================================================================
// 2. ADR-SINEW-01: no actuator physical constants in src/
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Ident(String),
    Number { text: String, is_float: bool },
    Punct(char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SpannedTok {
    tok: Tok,
    line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConstantViolation {
    file: String,
    line: usize,
    literal: String,
    reason: &'static str,
}

fn lex_rust_code(src: &str) -> Vec<SpannedTok> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    let mut line = 1usize;
    let mut out = Vec::new();

    while i < n {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Line comment.
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Nested block comment.
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < n && depth > 0 {
                if bytes[i] == b'\n' {
                    line += 1;
                    i += 1;
                } else if bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }

        // Raw string literal: r"...", r#"..."#, br#"..."#, cr#"..."#.
        if let Some(after_raw) = skip_raw_string(bytes, i, &mut line) {
            i = after_raw;
            continue;
        }

        // Byte or standard string literal.
        if b == b'"' || ((b == b'b' || b == b'c') && i + 1 < n && bytes[i + 1] == b'"') {
            i += if b == b'"' { 1 } else { 2 };
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'\n' {
                    line += 1;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }

        // Char or byte-char literal (careful not to eat Rust lifetimes like `'a`).
        if b == b'\'' || (b == b'b' && i + 1 < n && bytes[i + 1] == b'\'') {
            let start = if b == b'b' { i + 1 } else { i };
            if let Some(after_char) = try_skip_char_literal(bytes, start) {
                i = after_char;
                continue;
            }
        }

        // Identifier.
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let text = String::from_utf8_lossy(&bytes[start..i]).into_owned();
            out.push(SpannedTok {
                tok: Tok::Ident(text),
                line,
            });
            continue;
        }

        // Numeric literal (int or float, with optional base prefix, exponent, and type suffix).
        if b.is_ascii_digit() {
            let start = i;
            let mut is_float = false;
            if b == b'0'
                && i + 1 < n
                && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
            {
                i += 2;
                while i < n && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
                    i += 1;
                }
            } else {
                while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                }
                // Decimal fraction: `.` followed by digit (not `..` range and not `.method()`).
                if i + 1 < n && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                    is_float = true;
                    i += 1;
                    while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                    }
                }
                // Scientific exponent: `e`/`E` followed by optional sign and digits.
                if i < n && matches!(bytes[i], b'e' | b'E') {
                    let mut j = i + 1;
                    if j < n && matches!(bytes[j], b'+' | b'-') {
                        j += 1;
                    }
                    if j < n && bytes[j].is_ascii_digit() {
                        is_float = true;
                        i = j;
                        while i < n && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                            i += 1;
                        }
                    }
                }
            }
            // Optional Rust numeric suffix (`f64`, `f32`, `u64`, `usize`, etc.).
            let suffix_start = i;
            while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let suffix = &bytes[suffix_start..i];
            if suffix == b"f32" || suffix == b"f64" || suffix == b"_f32" || suffix == b"_f64" {
                is_float = true;
            }
            let text = String::from_utf8_lossy(&bytes[start..i]).into_owned();
            out.push(SpannedTok {
                tok: Tok::Number { text, is_float },
                line,
            });
            continue;
        }

        out.push(SpannedTok {
            tok: Tok::Punct(b as char),
            line,
        });
        i += 1;
    }

    out
}

fn skip_raw_string(bytes: &[u8], start: usize, line: &mut usize) -> Option<usize> {
    let n = bytes.len();
    let mut i = start;
    if i < n && matches!(bytes[i], b'b' | b'c') {
        i += 1;
    }
    if i >= n || bytes[i] != b'r' {
        return None;
    }
    i += 1;
    let mut hashes = 0usize;
    while i < n && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    if i >= n || bytes[i] != b'"' {
        return None;
    }
    i += 1;
    while i < n {
        if bytes[i] == b'\n' {
            *line += 1;
        }
        if bytes[i] == b'"' {
            let mut matched = 0usize;
            while matched < hashes && i + 1 + matched < n && bytes[i + 1 + matched] == b'#' {
                matched += 1;
            }
            if matched == hashes {
                return Some(i + 1 + hashes);
            }
        }
        i += 1;
    }
    Some(n)
}

fn try_skip_char_literal(bytes: &[u8], quote_pos: usize) -> Option<usize> {
    let n = bytes.len();
    if quote_pos + 2 >= n || bytes[quote_pos] != b'\'' {
        return None;
    }
    if bytes[quote_pos + 1] == b'\\' {
        let mut j = quote_pos + 2;
        while j < n && j < quote_pos + 12 {
            if bytes[j] == b'\'' {
                return Some(j + 1);
            }
            j += 1;
        }
        None
    } else if bytes[quote_pos + 2] == b'\'' {
        Some(quote_pos + 3)
    } else {
        None
    }
}

fn strip_numeric_suffix(raw: &str) -> String {
    let clean = raw.replace('_', "");
    for suf in [
        "f64", "f32", "u128", "i128", "usize", "isize", "u64", "i64", "u32", "i32", "u16", "i16",
        "u8", "i8",
    ] {
        if let Some(stem) = clean.strip_suffix(suf) {
            return stem.to_owned();
        }
    }
    clean
}

/// Mathematical constants allowed by ADR-SINEW-01: 0, 1, 2, 1/2, sqrt(2), sqrt(3).
fn is_allowed_math_float(raw: &str, tokens: &[SpannedTok], idx: usize) -> bool {
    let stem = strip_numeric_suffix(raw);
    let Ok(val) = stem.parse::<f64>() else {
        return false;
    };
    const ALLOWED: [f64; 6] = [
        0.0,
        1.0,
        2.0,
        0.5,
        std::f64::consts::SQRT_2,
        1.732_050_807_568_877_2, // sqrt(3)
    ];
    if ALLOWED.iter().any(|&a| (val - a).abs() <= 1e-15) {
        return true;
    }
    // Also admit `3.0_f64.sqrt()` (explicit construction of sqrt(3)).
    if (val - 3.0).abs() <= 1e-15
        && matches!(tokens.get(idx + 1).map(|t| &t.tok), Some(Tok::Punct('.')))
        && matches!(tokens.get(idx + 2).map(|t| &t.tok), Some(Tok::Ident(id)) if id == "sqrt")
    {
        return true;
    }
    false
}

fn is_allowed_math_int(raw: &str) -> bool {
    let stem = strip_numeric_suffix(raw);
    matches!(stem.as_str(), "0" | "1" | "2")
}

/// True when `tokens[idx]` is the compile-time length `N` of an array type `[T; N]`.
fn is_array_length_token(tokens: &[SpannedTok], idx: usize) -> bool {
    matches!(
        idx.checked_sub(1)
            .and_then(|j| tokens.get(j))
            .map(|t| &t.tok),
        Some(Tok::Punct(';'))
    ) && matches!(tokens.get(idx + 1).map(|t| &t.tok), Some(Tok::Punct(']')))
}

/// True when `tokens[idx]` sits directly inside `::new(...)` or `::from_si(...)`.
fn is_inside_qty_constructor(tokens: &[SpannedTok], idx: usize) -> bool {
    let Some(open_paren) = idx.checked_sub(1).and_then(|j| {
        if matches!(tokens.get(j).map(|t| &t.tok), Some(Tok::Punct('('))) {
            Some(j)
        } else if matches!(tokens.get(j).map(|t| &t.tok), Some(Tok::Punct('-')))
            && j > 0
            && matches!(tokens.get(j - 1).map(|t| &t.tok), Some(Tok::Punct('(')))
        {
            Some(j - 1)
        } else {
            None
        }
    }) else {
        return false;
    };
    let Some(method_idx) = open_paren.checked_sub(1) else {
        return false;
    };
    let is_ctor_method = matches!(
        tokens.get(method_idx).map(|t| &t.tok),
        Some(Tok::Ident(m)) if m == "new" || m == "from_si"
    );
    let preceded_by_colon_colon = method_idx >= 2
        && matches!(tokens[method_idx - 1].tok, Tok::Punct(':'))
        && matches!(tokens[method_idx - 2].tok, Tok::Punct(':'));
    is_ctor_method && preceded_by_colon_colon
}

fn scan_source_for_physical_constants(file_label: &str, src: &str) -> Vec<ConstantViolation> {
    let tokens = lex_rust_code(src);
    let mut violations = Vec::new();
    let mut i = 0usize;

    while i < tokens.len() {
        // Skip `#[cfg(test)]` items if a file ever adds inline unit tests.
        if matches!(tokens[i].tok, Tok::Punct('#'))
            && i + 5 < tokens.len()
            && matches!(tokens[i + 1].tok, Tok::Punct('['))
            && matches!(&tokens[i + 2].tok, Tok::Ident(w) if w == "cfg")
            && matches!(tokens[i + 3].tok, Tok::Punct('('))
            && matches!(&tokens[i + 4].tok, Tok::Ident(w) if w == "test")
        {
            // Advance past the annotated item block.
            while i < tokens.len() && !matches!(tokens[i].tok, Tok::Punct('{')) {
                i += 1;
            }
            if i < tokens.len() {
                let mut depth = 0usize;
                while i < tokens.len() {
                    match tokens[i].tok {
                        Tok::Punct('{') => depth += 1,
                        Tok::Punct('}') => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                i += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
            }
            continue;
        }

        if let Tok::Number { ref text, is_float } = tokens[i].tok {
            if is_float {
                if !is_allowed_math_float(text, &tokens, i) {
                    violations.push(ConstantViolation {
                        file: file_label.to_owned(),
                        line: tokens[i].line,
                        literal: text.clone(),
                        reason: "non-whitelisted floating-point literal outside card/reference vectors (ADR-SINEW-01)",
                    });
                }
            } else if !is_allowed_math_int(text)
                && !is_array_length_token(&tokens, i)
                && is_inside_qty_constructor(&tokens, i)
            {
                violations.push(ConstantViolation {
                    file: file_label.to_owned(),
                    line: tokens[i].line,
                    literal: text.clone(),
                    reason: "non-whitelisted numeric literal inside physical quantity constructor (ADR-SINEW-01)",
                });
            }
        }
        i += 1;
    }

    violations
}

fn collect_src_rs_files(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            // ADR-SINEW-01 exempts `src/reference/` test vectors.
            if path == root.join("reference") {
                continue;
            }
            collect_src_rs_files(&path, root, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn no_constants_in_code() {
    let src_root = crate_dir().join("src");
    let mut files = Vec::new();
    collect_src_rs_files(&src_root, &src_root, &mut files);
    assert!(
        !files.is_empty(),
        "frob-actuate/src must contain Rust source files"
    );

    let mut violations = Vec::new();
    for file in &files {
        let rel = file
            .strip_prefix(crate_dir())
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        let content = fs::read_to_string(file).expect("read src file");
        violations.extend(scan_source_for_physical_constants(&rel, &content));
    }
    assert!(
        violations.is_empty(),
        "ADR-SINEW-01 violated in crates/frob-actuate/src/: {violations:#?}"
    );

    // Negative control 1 (required verbatim by N15a-01): planted winding resistance.
    let planted_winding = "const R_WINDING: f64 = 0.2;\n";
    let caught_winding = scan_source_for_physical_constants("planted/winding.rs", planted_winding);
    assert_eq!(
        caught_winding.len(),
        1,
        "planted `const R_WINDING: f64 = 0.2;` must be caught, got {caught_winding:?}"
    );
    assert_eq!(caught_winding[0].literal, "0.2");
    assert_eq!(caught_winding[0].line, 1);

    // Negative control 2: planted typed SI quantity constant.
    let planted_kt = "const K_T: TorqueConstant = TorqueConstant::new(0.14);\n";
    let caught_kt = scan_source_for_physical_constants("planted/kt.rs", planted_kt);
    assert_eq!(caught_kt.len(), 1);
    assert_eq!(caught_kt[0].literal, "0.14");

    // Negative control 3: planted integer inside physical quantity constructor.
    let planted_int_qty = "pub fn bad() -> Resistance { Resistance::new(5) }\n";
    let caught_int_qty = scan_source_for_physical_constants("planted/int_qty.rs", planted_int_qty);
    assert_eq!(caught_int_qty.len(), 1);
    assert_eq!(caught_int_qty[0].literal, "5");

    // Positive control: mathematical constants 0, 1, 2, 1/2, sqrt(2), sqrt(3) and array length.
    let allowed_snippet = r#"
        pub const PORTS: usize = 2;
        pub fn math_only(x: [Energy; 3]) -> f64 {
            let a = 0.0 + 1.0 + 2.0 + 0.5;
            let b = 2.0_f64.sqrt() + 3.0_f64.sqrt();
            let _ = x[0];
            a + b
        }
    "#;
    let allowed_violations =
        scan_source_for_physical_constants("positive/math.rs", allowed_snippet);
    assert!(
        allowed_violations.is_empty(),
        "whitelisted mathematical constants must pass, got {allowed_violations:?}"
    );
}

// ============================================================================
// 3. Rule L-6 (no bare f64 in public API) + real-rustc compile-fail fixtures
// ============================================================================

fn collect_artifact_dep_dirs(exe_dir: &Path) -> (PathBuf, Vec<PathBuf>) {
    // Locate `<target>/<profile>` from either `.../deps/<exe>` (classic Cargo layout)
    // or `.../build/<crate>/<unit>/out/<exe>` (nightly Cargo build-dir layout).
    let mut profile_dir = exe_dir.to_path_buf();
    for anc in exe_dir.ancestors() {
        let name = anc.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name == "deps" || name == "build" {
            if let Some(parent) = anc.parent() {
                profile_dir = parent.to_path_buf();
            }
            break;
        }
    }

    let mut dep_dirs: Vec<PathBuf> = Vec::new();
    let mut push_if_has_artifacts = |dir: PathBuf| {
        if let Ok(rd) = fs::read_dir(&dir) {
            let has_lib = rd.flatten().any(|e| {
                let p = e.path();
                matches!(
                    p.extension().and_then(|s| s.to_str()),
                    Some("rlib" | "rmeta" | "so" | "dylib")
                )
            });
            if has_lib {
                dep_dirs.push(dir);
            }
        }
    };

    push_if_has_artifacts(exe_dir.to_path_buf());
    push_if_has_artifacts(profile_dir.clone());
    push_if_has_artifacts(profile_dir.join("deps"));

    let build_root = profile_dir.join("build");
    if build_root.is_dir()
        && let Ok(entries) = fs::read_dir(&build_root)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let direct_out = path.join("out");
            if direct_out.is_dir() {
                push_if_has_artifacts(direct_out);
            }
            if let Ok(units) = fs::read_dir(&path) {
                for unit in units.flatten() {
                    let unit_path = unit.path();
                    if !unit_path.is_dir() {
                        continue;
                    }
                    let out_dir = unit_path.join("out");
                    if out_dir.is_dir() {
                        push_if_has_artifacts(out_dir);
                    }
                    push_if_has_artifacts(unit_path);
                }
            }
        }
    }

    dep_dirs.sort();
    dep_dirs.dedup();
    (profile_dir, dep_dirs)
}

fn collect_crate_candidates(dep_dirs: &[PathBuf], crate_ident: &str) -> Vec<PathBuf> {
    let prefix = format!("lib{crate_ident}-");
    let exact_rmeta = format!("lib{crate_ident}.rmeta");
    let exact_rlib = format!("lib{crate_ident}.rlib");
    let mut rmeta_candidates: Vec<PathBuf> = Vec::new();
    let mut rlib_candidates: Vec<PathBuf> = Vec::new();

    for dir in dep_dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if (fname.starts_with(&prefix) || fname == exact_rmeta) && fname.ends_with(".rmeta")
                {
                    rmeta_candidates.push(p);
                } else if (fname.starts_with(&prefix) || fname == exact_rlib)
                    && fname.ends_with(".rlib")
                {
                    rlib_candidates.push(p);
                }
            }
        }
    }

    let sort_newest_first = |list: &mut Vec<PathBuf>| {
        list.sort_by(|a, b| {
            let ma = fs::metadata(a).and_then(|m| m.modified()).ok();
            let mb = fs::metadata(b).and_then(|m| m.modified()).ok();
            Reverse(ma.unwrap_or(SystemTime::UNIX_EPOCH))
                .cmp(&Reverse(mb.unwrap_or(SystemTime::UNIX_EPOCH)))
                .then_with(|| a.cmp(b))
        });
        list.dedup();
    };
    sort_newest_first(&mut rmeta_candidates);
    sort_newest_first(&mut rlib_candidates);
    let mut out = rmeta_candidates;
    out.extend(rlib_candidates);
    out
}

struct CompileFailEnv {
    rustc: String,
    dep_dirs: Vec<PathBuf>,
    frob_actuate_lib: PathBuf,
    frob_core_lib: PathBuf,
    out_dir: PathBuf,
}

impl CompileFailEnv {
    fn probe(label: &str) -> Self {
        let exe = env::current_exe().expect("current_exe");
        let exe_dir = exe.parent().expect("exe parent dir");
        let (profile_dir, dep_dirs) = collect_artifact_dep_dirs(exe_dir);
        let actuate_cands = collect_crate_candidates(&dep_dirs, "frob_actuate");
        let core_cands = collect_crate_candidates(&dep_dirs, "frob_core");
        let out_dir = make_scratch_dir(label);
        let rustc = env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());

        let pos_src = out_dir.join("positive_control.rs");
        fs::write(
            &pos_src,
            "\
use frob_actuate::port::{ElecPort, PowerPort};
use frob_core::qty::{Current, Power, Voltage};

fn main() {
    let port = ElecPort::new(Voltage::new(10.0), Current::new(2.0));
    let p: Power = port.power_in();
    let _ = p;
}
",
        )
        .expect("write positive control");

        let mut probe_diags = Vec::new();
        for (ai, actuate_lib) in actuate_cands.iter().enumerate() {
            for (ci, core_lib) in core_cands.iter().enumerate() {
                let mut cmd = Command::new(&rustc);
                cmd.current_dir(crate_dir())
                    .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
                    .arg(format!("--extern=frob_actuate={}", actuate_lib.display()))
                    .arg(format!("--extern=frob_core={}", core_lib.display()));
                for d in &dep_dirs {
                    cmd.arg(format!("-Ldependency={}", d.display()));
                }
                let out = cmd
                    .arg("-o")
                    .arg(out_dir.join(format!("positive_{ai}_{ci}.rmeta")))
                    .arg(&pos_src)
                    .output()
                    .expect("run rustc positive control");
                if out.status.success() {
                    return Self {
                        rustc,
                        dep_dirs,
                        frob_actuate_lib: actuate_lib.clone(),
                        frob_core_lib: core_lib.clone(),
                        out_dir,
                    };
                }
                probe_diags.push(format!(
                    "({}, {}): {}",
                    actuate_lib.display(),
                    core_lib.display(),
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
        }

        panic!(
            "failed to locate ABI-compatible libfrob_actuate + libfrob_core under {} \
             (actuate={}, core={}): {probe_diags:?}",
            profile_dir.display(),
            actuate_cands.len(),
            core_cands.len()
        );
    }

    fn assert_compile_fail(&self, fixture_name: &str, expected_codes: &[&str]) {
        let src = crate_dir().join("tests/compile_fail").join(fixture_name);
        let mut cmd = Command::new(&self.rustc);
        cmd.current_dir(crate_dir())
            .args(["--edition=2024", "--crate-type=bin", "--emit=metadata"])
            .arg(format!(
                "--extern=frob_actuate={}",
                self.frob_actuate_lib.display()
            ))
            .arg(format!(
                "--extern=frob_core={}",
                self.frob_core_lib.display()
            ));
        for d in &self.dep_dirs {
            cmd.arg(format!("-Ldependency={}", d.display()));
        }
        let out = cmd
            .arg("-o")
            .arg(self.out_dir.join(format!("{fixture_name}.rmeta")))
            .arg(&src)
            .output()
            .expect("run rustc on compile-fail fixture");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "compile-fail fixture `{fixture_name}` unexpectedly compiled cleanly"
        );
        assert!(
            expected_codes.iter().any(|code| stderr.contains(code)),
            "compile-fail fixture `{fixture_name}` failed without any of {expected_codes:?}:\n{stderr}"
        );
    }
}

#[test]
fn no_bare_f64_in_public_api() {
    let dir = crate_dir();
    let sigs = public_signatures(&dir);
    assert!(
        !sigs.is_empty(),
        "frob-actuate must expose typed public signatures"
    );

    let contract_toml =
        fs::read_to_string(dir.join("contract.toml")).expect("read frob-actuate/contract.toml");
    assert!(
        !contract_toml.contains("[api.float_ok]"),
        "frob-actuate scaffold must need zero [api.float_ok] exemptions"
    );
    assert_no_bare_float(&sigs, &contract_toml);

    // Spot-check real-compiler rejections of bare f64 inputs/outputs and SignalPort as PowerPort.
    let env = CompileFailEnv::probe("l6");
    env.assert_compile_fail("bare_f64_port_inputs.rs", &["E0308"]);
    env.assert_compile_fail("bare_f64_return_assignment.rs", &["E0308"]);
    env.assert_compile_fail("signal_port_not_power_port.rs", &["E0277"]);
}

#[test]
fn layer_violation_fixture() {
    // Manifest must register layer = 2, rank = 1 and never depend on frob-design or frob-model.
    let manifest =
        fs::read_to_string(crate_dir().join("Cargo.toml")).expect("read frob-actuate/Cargo.toml");
    assert!(manifest.contains("[package.metadata.frob]"));
    assert!(manifest.contains("layer = 2"));
    assert!(manifest.contains("rank = 1"));
    assert!(
        !manifest.contains("frob-model"),
        "frob-actuate (layer 2, rank 1) must not depend on frob-model (layer 2, rank 3)"
    );
    assert!(
        !manifest.contains("frob-design"),
        "frob-actuate (layer 2, rank 1) must not depend on frob-design (layer 2, rank 2)"
    );

    // Real-compiler check: a module naming `frob_model` fails to compile.
    let env = CompileFailEnv::probe("layer-violation");
    env.assert_compile_fail("layer_violation_frob_model.rs", &["E0432", "E0433"]);
}

// ============================================================================
// 4. CONTRACT.md ten sections, ADR-SINEW-01..08, INV-SINEW-01..06, FROB-REF-130..136
// ============================================================================

#[test]
fn contract_has_ten_sections_decisions_invariants_and_refusals() {
    let md = fs::read_to_string(crate_dir().join("CONTRACT.md")).expect("read CONTRACT.md");

    let h2_headings: Vec<&str> = md
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .map(str::trim)
        .collect();
    assert_eq!(
        h2_headings,
        vec![
            "Purpose",
            "Inputs",
            "Outputs",
            "Invariants",
            "Refusals",
            "Determinism class",
            "Evidence class of outputs",
            "Validity domain",
            "Oracles",
            "Known gaps",
        ],
        "CONTRACT.md must have exactly the ten required ## sections in order"
    );

    // All eight Sinew ADRs live inside ## Purpose (not an eleventh section).
    let purpose_section = md
        .split("## Purpose")
        .nth(1)
        .and_then(|rest| rest.split("## Inputs").next())
        .expect("extract ## Purpose section");
    for (adr, bead) in [
        ("ADR-SINEW-01", "BD-069"),
        ("ADR-SINEW-02", "N15a-08"),
        ("ADR-SINEW-03", "N15a-09"),
        ("ADR-SINEW-04", "N15a-14"),
        ("ADR-SINEW-05", "N15a-02"),
        ("ADR-SINEW-06", "N15a-17"),
        ("ADR-SINEW-07", "N15a-07"),
        ("ADR-SINEW-08", "N15a-15"),
    ] {
        assert!(
            purpose_section.contains(adr) && purpose_section.contains(bead),
            "## Purpose decision table must map {adr} -> {bead}"
        );
    }

    // INV-SINEW-01 to -06 quoted verbatim from §15.13.
    for inv in [
        "INV-SINEW-01",
        "Every element is passive: its dissipation is nonnegative in all four quadrants of every port.",
        "INV-SINEW-02",
        "The port energy balance of every element closes each step to a recorded residual.",
        "INV-SINEW-03",
        "Entropy production of every thermal node is nonnegative each step.",
        "INV-SINEW-04",
        "State of charge stays in its bounds; exhaustion is an event and is never clipped.",
        "INV-SINEW-05",
        "Row bounds are constant within a solve, and every row potential is convex.",
        "INV-SINEW-06",
        "A card's content hash covers every field, its provenance and its uncertainty; an override creates a new hash.",
    ] {
        assert!(md.contains(inv), "CONTRACT.md must quote `{inv}` verbatim");
    }

    // FROB-REF-130 to -136 appear verbatim in CONTRACT.md.
    for code in [
        "FROB-REF-130",
        "FROB-REF-131",
        "FROB-REF-132",
        "FROB-REF-133",
        "FROB-REF-134",
        "FROB-REF-135",
        "FROB-REF-136",
    ] {
        assert!(md.contains(code), "CONTRACT.md must name `{code}` verbatim");
    }
}
