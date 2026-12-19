//! Conformance & negative-control suite for `frob-tui` (§32, `BD-300`, `GATE-SAFE-02`).

use frob_tui::{DashboardModel, GateRow, RenderError, render_dashboard, sanitize_terminal_text};

fn sample_model() -> DashboardModel {
    DashboardModel {
        title: "WP-84 Reality-Check Bridge".to_owned(),
        envelope_class: "E0".to_owned(),
        reality_scope: "no-claim".to_owned(),
        explain_level: 2,
        galaxy_brain_summary: "All 39 core CRATE_MAP crates present; 0/577 gates claimed."
            .to_owned(),
        gates: vec![
            GateRow {
                id: "GATE-SAFE-02".to_owned(),
                status: "tested".to_owned(),
                note: "untrusted escape stripping active".to_owned(),
            },
            GateRow {
                id: "GATE-SPARK-00".to_owned(),
                status: "pending-gpu".to_owned(),
                note: "K-cay-step CPU reference clean".to_owned(),
            },
        ],
    }
}

#[test]
fn render_dashboard_is_d0_deterministic_and_shows_no_auth_banner() {
    let model = sample_model();
    let f1 = render_dashboard(&model, 80).expect("render 1");
    let f2 = render_dashboard(&model, 80).expect("render 2");

    assert_eq!(f1.digest, f2.digest);
    assert_eq!(f1.text, f2.text);
    assert_eq!(f1.stripped_escape_sequences, 0);
    assert!(!f1.no_auth.execution_authorized.as_bool());
    assert!(!f1.no_auth.hardware_safety_signoff.as_bool());
    assert!(f1.text.contains("execution_authorized=false"));
    assert!(f1.text.contains("hardware_safety_signoff=false"));
    for line in f1.text.lines() {
        assert_eq!(line.chars().count(), 80);
    }
}

#[test]
fn negative_control_hostile_ansi_csi_and_osc_escapes_are_stripped() {
    let hostile = "\x1b[31mFAKE_PASS\x1b[0m \x1b]52;c;Y2F0IC9ldGMvcGFzc3dk\x07\x1b[2J";
    let (clean, count) = sanitize_terminal_text(hostile);
    assert!(count >= 4, "expected all escape sequences counted: {count}");
    assert!(!clean.contains('\x1b'));
    assert!(!clean.contains('\x07'));
    assert!(clean.contains("FAKE_PASS"));

    let mut model = sample_model();
    model.gates[0].note = hostile.to_owned();
    let frame = render_dashboard(&model, 80).expect("sanitized render");
    assert!(frame.stripped_escape_sequences >= 4);
    assert!(!frame.text.contains('\x1b'));
    assert!(!frame.text.contains('\x07'));
}

#[test]
fn rejects_out_of_range_viewport_and_explain_level() {
    let mut model = sample_model();
    assert_eq!(
        render_dashboard(&model, 20),
        Err(RenderError::ViewportTooNarrow { width: 20, min: 40 })
    );
    assert_eq!(
        render_dashboard(&model, 300),
        Err(RenderError::ViewportTooWide {
            width: 300,
            max: 240
        })
    );
    model.explain_level = 4;
    assert_eq!(
        render_dashboard(&model, 80),
        Err(RenderError::InvalidExplainLevel { level: 4 })
    );
}

#[test]
fn sanitize_handles_escape_before_multibyte_utf8_without_panicking() {
    for hostile in ["\x1bé", "\x1b🦀safe", "\x1b[éOK", "\x1b]0;café\x07ok"] {
        let (clean, count) = sanitize_terminal_text(hostile);
        assert!(count >= 1, "expected escape stripped for {hostile:?}");
        assert!(!clean.contains('\x1b'));
        assert!(!clean.contains('\x07'));
    }
    let (clean, _) = sanitize_terminal_text("\x1b🦀safe");
    assert_eq!(clean, "safe");
}

#[test]
fn sanitize_strips_dcs_apc_pm_sos_c1_sequences_and_bidi_overrides() {
    let hostile = concat!(
        "\x1bP+q544e\x1b\\",
        "\x1b_Ga=T,f=100;AAAA\x1b\\",
        "\x1b^pm-hidden\x1b\\",
        "\x1bXsos-hidden\x1b\\",
        "\u{009b}31m",
        "OK",
        "\u{009b}0m",
        "\u{009d}0;spoofed-title\u{009c}",
        "\u{0090}c1-dcs\u{009c}",
        "\u{202e}SAFE"
    );
    let (clean, count) = sanitize_terminal_text(hostile);
    assert_eq!(clean, "OKSAFE");
    assert_eq!(count, 9);
    assert!(!clean.contains("544e"));
    assert!(!clean.contains("pm-hidden"));
    assert!(!clean.contains("spoofed-title"));
    assert!(!clean.contains('\u{202e}'));
}
