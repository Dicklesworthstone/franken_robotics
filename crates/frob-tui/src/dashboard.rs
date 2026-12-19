//! Pure-string deterministic TUI frame renderer with ANSI escape sanitization (`§32`, `BD-300`).

use std::fmt::{self, Write as _};

use frob_core::auth::NoAuthorization;
use frob_core::id::{Blake3, hash_blob};

/// Minimum permitted viewport width in columns.
pub const MIN_VIEWPORT_WIDTH: usize = 40;
/// Maximum permitted viewport width in columns.
pub const MAX_VIEWPORT_WIDTH: usize = 240;

/// Error returned when a dashboard viewport specification is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderError {
    ViewportTooNarrow { width: usize, min: usize },
    ViewportTooWide { width: usize, max: usize },
    InvalidExplainLevel { level: u8 },
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ViewportTooNarrow { width, min } => {
                write!(f, "viewport width {width} is below minimum {min}")
            }
            Self::ViewportTooWide { width, max } => {
                write!(f, "viewport width {width} exceeds maximum {max}")
            }
            Self::InvalidExplainLevel { level } => {
                write!(f, "explain level {level} must be in 0..=3")
            }
        }
    }
}

impl std::error::Error for RenderError {}

/// Single gate/status row rendered in the dashboard table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateRow {
    pub id: String,
    pub status: String,
    pub note: String,
}

/// Complete typed input state for rendering one deterministic dashboard frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardModel {
    pub title: String,
    pub envelope_class: String,
    pub reality_scope: String,
    pub explain_level: u8,
    pub galaxy_brain_summary: String,
    pub gates: Vec<GateRow>,
}

/// Deterministic rendered dashboard frame + content-addressed digest + `NoAuthorization`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedFrame {
    pub width: usize,
    pub text: String,
    pub digest: Blake3,
    pub stripped_escape_sequences: usize,
    pub no_auth: NoAuthorization,
}

/// Returns `true` for Unicode bidirectional override/isolate/mark characters
/// that can visually spoof rendered terminal status lines (Trojan Source).
const fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

/// Skip the remainder of an ECMA-48 CSI sequence (`0x40..=0x7e` final byte).
fn skip_csi_body(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
        i += 1;
    }
    if i < bytes.len() {
        i += 1;
    }
    i
}

/// Skip an ECMA-48 string-terminated sequence (OSC, DCS, SOS, PM, APC) until
/// BEL (`0x07`, when `allow_bel`), 7-bit ST (`ESC \`), or 8-bit C1 ST (`\u{009c}`).
fn skip_st_terminated_body(bytes: &[u8], mut i: usize, allow_bel: bool) -> usize {
    while i < bytes.len() {
        if allow_bel && bytes[i] == 0x07 {
            return i + 1;
        }
        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
            return i + 2;
        }
        // UTF-8 encoding of U+009C (C1 ST) is 0xC2 0x9C.
        if bytes[i] == 0xc2 && i + 1 < bytes.len() && bytes[i + 1] == 0x9c {
            return i + 2;
        }
        i += 1;
    }
    i
}

/// Strip ANSI CSI (`ESC [` ... final byte), OSC (`ESC ]` ... BEL/ST), ECMA-48 string
/// sequences (DCS/SOS/PM/APC `ESC P/X/^/_` ... ST), 8-bit C1 equivalents (`\u{0090}`,
/// `\u{0098}`, `\u{009b}`, `\u{009d}`, `\u{009e}`, `\u{009f}`), Unicode bidi overrides,
/// and raw C0/C1 control bytes from untrusted telemetry strings before terminal rendering
/// (`GATE-SAFE-02`).
///
/// Returns `(sanitized_text, stripped_escape_count)`.
#[must_use]
pub fn sanitize_terminal_text(input: &str) -> (String, usize) {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut stripped = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == 0x1b {
            stripped += 1;
            i += 1;
            if i < bytes.len() {
                match bytes[i] {
                    b'[' => i = skip_csi_body(bytes, i + 1),
                    b']' => i = skip_st_terminated_body(bytes, i + 1, true),
                    b'P' | b'X' | b'^' | b'_' => i = skip_st_terminated_body(bytes, i + 1, false),
                    _ => {
                        // Skip one complete UTF-8 scalar after ESC rather than slicing mid-character.
                        if let Some(ch) = input[i..].chars().next() {
                            i += ch.len_utf8();
                        } else {
                            i = bytes.len();
                        }
                    }
                }
            }
            while i < bytes.len() && !input.is_char_boundary(i) {
                i += 1;
            }
            continue;
        }

        // Safe UTF-8 character decoding from slice starting at `i`.
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        let len = ch.len_utf8();
        match ch {
            '\u{009b}' => {
                stripped += 1;
                i = skip_csi_body(bytes, i + len);
                while i < bytes.len() && !input.is_char_boundary(i) {
                    i += 1;
                }
            }
            '\u{009d}' => {
                stripped += 1;
                i = skip_st_terminated_body(bytes, i + len, true);
                while i < bytes.len() && !input.is_char_boundary(i) {
                    i += 1;
                }
            }
            '\u{0090}' | '\u{0098}' | '\u{009e}' | '\u{009f}' => {
                stripped += 1;
                i = skip_st_terminated_body(bytes, i + len, false);
                while i < bytes.len() && !input.is_char_boundary(i) {
                    i += 1;
                }
            }
            c if c.is_control() => {
                stripped += 1;
                if c == '\t' || c == '\n' || c == '\r' {
                    out.push(' ');
                }
                i += len;
            }
            c if is_bidi_control(c) => {
                stripped += 1;
                i += len;
            }
            c => {
                out.push(c);
                i += len;
            }
        }
    }

    (out, stripped)
}

fn clip_to_width(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_owned()
    } else if max_chars <= 3 {
        s.chars().take(max_chars).collect()
    } else {
        let mut out: String = s.chars().take(max_chars - 3).collect();
        out.push_str("...");
        out
    }
}

/// Render a bounded-width, ANSI-sanitized deterministic dashboard frame (`D0`).
pub fn render_dashboard(
    model: &DashboardModel,
    width: usize,
) -> Result<RenderedFrame, RenderError> {
    if width < MIN_VIEWPORT_WIDTH {
        return Err(RenderError::ViewportTooNarrow {
            width,
            min: MIN_VIEWPORT_WIDTH,
        });
    }
    if width > MAX_VIEWPORT_WIDTH {
        return Err(RenderError::ViewportTooWide {
            width,
            max: MAX_VIEWPORT_WIDTH,
        });
    }
    if model.explain_level > 3 {
        return Err(RenderError::InvalidExplainLevel {
            level: model.explain_level,
        });
    }

    let inner = width - 4;
    let border = format!("+{}+", "-".repeat(width - 2));
    let mut stripped_total = 0usize;

    let mut clean = |raw: &str| -> String {
        let (s, n) = sanitize_terminal_text(raw);
        stripped_total += n;
        s
    };

    let title = clean(&model.title);
    let env_cls = clean(&model.envelope_class);
    let reality = clean(&model.reality_scope);
    let gb = clean(&model.galaxy_brain_summary);

    let mut buf = String::new();
    let _ = writeln!(buf, "{border}");
    let header = clip_to_width(
        &format!("FROB-TUI | {title} | env={env_cls} | reality={reality}"),
        inner,
    );
    let _ = writeln!(buf, "| {header:<inner$} |");

    let auth_line = clip_to_width(
        "NO-AUTH: execution_authorized=false hardware_safety_signoff=false",
        inner,
    );
    let _ = writeln!(buf, "| {auth_line:<inner$} |");
    let _ = writeln!(buf, "{border}");

    let gb_line = clip_to_width(
        &format!("GalaxyBrain[L{}]: {gb}", model.explain_level),
        inner,
    );
    let _ = writeln!(buf, "| {gb_line:<inner$} |");
    let _ = writeln!(buf, "{border}");

    if model.gates.is_empty() {
        let empty = clip_to_width("(no gate rows loaded)", inner);
        let _ = writeln!(buf, "| {empty:<inner$} |");
    } else {
        for row in &model.gates {
            let id = clean(&row.id);
            let status = clean(&row.status);
            let note = clean(&row.note);
            let line = clip_to_width(&format!("{id} [{status}] {note}"), inner);
            let _ = writeln!(buf, "| {line:<inner$} |");
        }
    }
    let _ = writeln!(buf, "{border}");

    let digest = hash_blob(buf.as_bytes());
    Ok(RenderedFrame {
        width,
        text: buf,
        digest,
        stripped_escape_sequences: stripped_total,
        no_auth: NoAuthorization::VALUE,
    })
}
