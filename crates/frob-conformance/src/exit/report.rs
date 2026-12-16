#![deny(unsafe_code)]

//! Deterministic Markdown and JSON (`frob.exitreport/1`) renderers, schema validator,
//! and hash-named receipt writer for milestone exit reports (`N40-04` step 7).
//!
//! Determinism class D0: a pure function of [`ExitReport`]; the same commit and register
//! give byte-identical Markdown, JSON, and receipt outputs across debug/release and OSes.
//! Prints nothing (rule L-7); zero `unsafe`.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::id::hash_blob;
use frob_core::json::{self, Limits};

use crate::exit::query::{EXIT_REPORT_SCHEMA, ExitQueryError, ExitReport, ExitVerdict, LoadTable};
use crate::register::row::Claim;

/// Schema identifier of the hash-named exit-report receipt.
pub const EXIT_REPORT_RECEIPT_SCHEMA: &str = "frob.exitreport-receipt/1";

/// Output paths and digests produced by [`write_exit_report`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenExitReport {
    pub markdown_path: PathBuf,
    pub json_path: PathBuf,
    pub receipt_path: PathBuf,
    pub markdown_blake3: String,
    pub json_blake3: String,
    pub receipt_blake3: String,
}

/// Render [`ExitReport`] to canonical D0 Markdown (`docs/delivery/exits/<Mn>/gate-report.md`).
#[must_use]
pub fn render_markdown(report: &ExitReport) -> String {
    let mut out = String::new();
    let ms = report.milestone.as_str();

    let _ = writeln!(
        out,
        "# Milestone Exit Report: {ms} — {}",
        report.milestone_name
    );
    out.push('\n');
    let _ = writeln!(out, "- **Schema:** `{}`", report.schema);
    let _ = writeln!(out, "- **Milestone:** `{ms}`");
    let _ = writeln!(out, "- **Commit:** `{}`", report.commit);
    let _ = writeln!(out, "- **Register digest:** `{}`", report.register_digest);
    let _ = writeln!(out, "- **Verdict:** `{}`", report.verdict.as_str());
    let _ = writeln!(out, "- **Due measured parts:** {}", report.due.len());
    let _ = writeln!(out, "- **Due kill decisions:** {}", report.kills.len());
    let _ = writeln!(out, "- **Blocking items:** {}", report.blocking.len());
    let _ = writeln!(out, "- **Passed parts:** {}", report.passed_count());
    let _ = writeln!(
        out,
        "- **Never-failed controls:** {}",
        report.never_failed_controls_count
    );
    let _ = writeln!(
        out,
        "- **Shared bead close reasons:** {}",
        report.shared_close_reasons_count
    );
    out.push('\n');

    // Exit observable & demonstration status (Step 5).
    out.push_str("## Exit Observable\n\n");
    if report.exit_observable.is_empty() {
        out.push_str("_No milestone registry row supplied._\n\n");
    } else {
        let _ = writeln!(out, "- **Observable:** {}", report.exit_observable);
        if !report.stop_rule.is_empty() {
            let _ = writeln!(out, "- **Stop rule:** {}", report.stop_rule);
        }
        let _ = writeln!(
            out,
            "- **Demonstration receipts present:** {}",
            if report.demonstrations_present {
                "yes"
            } else {
                "no"
            }
        );
        if !report.demonstrations.is_empty() {
            let _ = writeln!(
                out,
                "- **Demonstrations:** {}",
                report.demonstrations.join("; ")
            );
        }
        out.push('\n');
    }

    // Conspicuous variant-excluded section (Step 4 & Considerations).
    if !report.variants_excluded.is_empty() {
        out.push_str("## Variant-Excluded Gates (Not Demonstrated Here)\n\n");
        out.push_str("| Gate | Variant | ADR | Printed status | Reason |\n");
        out.push_str("|---|---|---|---|---|\n");
        for v in &report.variants_excluded {
            let _ = writeln!(
                out,
                "| `{}` | {} | `{}` | `{}` | {} |",
                md_cell(&v.gate_id),
                md_cell(&v.variant_name),
                md_cell(&v.adr),
                md_cell(&v.printed_status),
                md_cell(&v.reason),
            );
        }
        out.push('\n');
    }

    // Capabilities removed / fallback limits section (`N40-32` step 2.4 & step 3).
    if !report.capabilities_removed.is_empty() {
        out.push_str("## Capabilities Removed\n\n");
        out.push_str("| Source | Fallback adopted | Lost capability / printed limit |\n");
        out.push_str("|---|---|---|\n");
        for c in &report.capabilities_removed {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} |",
                md_cell(&c.source),
                md_cell(&c.fallback),
                md_cell(&c.lost),
            );
        }
        out.push('\n');
    }

    // Blocking list (Step 5).
    out.push_str("## Blocking List\n\n");
    if report.blocking.is_empty() {
        out.push_str("_None — all due parts and kill decisions are non-blocking._\n\n");
    } else {
        out.push_str("| Gate | Scope | Reason | Detail |\n");
        out.push_str("|---|---|---|---|\n");
        for b in &report.blocking {
            let _ = writeln!(
                out,
                "| `{}` | {} | `{}` | {} |",
                md_cell(&b.gate_id),
                md_cell(&b.scope),
                md_cell(&b.reason),
                md_cell(&b.detail),
            );
        }
        out.push('\n');
    }

    // Due measured parts table (Step 3: every required column!).
    out.push_str("## Due Measured Gate Parts\n\n");
    if report.due.is_empty() {
        out.push_str("_No measured gate parts due at this exit._\n\n");
    } else {
        out.push_str("| Gate | Kind | Claim | Scope | Threshold | Status | Measured | Receipt | Commit | Controls (caught/reg) | Session | Implementer | Evidence | Blocks | Disposition |\n");
        out.push_str("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n");
        for d in &report.due {
            let claim_s = d.claim.map_or("—", Claim::as_str);
            let scope_s = d.scope.as_deref().unwrap_or("—");
            let ctrl_s = format!(
                "{}/{}",
                d.controls_caught.len(),
                d.controls_registered.len()
            );
            let ev_s = if d.evidence_resolves { "ok" } else { "missing" };
            let blk_s = if d.blocks {
                d.blocking_reason.as_deref().unwrap_or("yes")
            } else {
                "no"
            };
            let disp_s = d.disposition_slot.as_deref().unwrap_or("— (pilot)");
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | {} | {} | `{}` | {} | `{}` | `{}` | {} | {} | {} | {} | {} | {} |",
                md_cell(&d.gate_id),
                d.kind.as_str(),
                claim_s,
                md_cell(scope_s),
                md_cell(&d.threshold_brief),
                md_cell(&d.printed_status),
                md_cell(&d.measured),
                md_cell(&d.receipt_hash),
                md_cell(&d.receipt_commit),
                ctrl_s,
                md_cell(&d.recording_session),
                md_cell(&d.implementing_session),
                ev_s,
                md_cell(blk_s),
                md_cell(disp_s),
            );
        }
        out.push('\n');
    }

    // Due kill decisions table (Step 2.3).
    out.push_str("## Due Kill-Gate Decisions\n\n");
    if report.kills.is_empty() {
        out.push_str("_No kill decisions due at this exit._\n\n");
    } else {
        out.push_str(
            "| Kill gate | Mode | Category | Status | ADRs | Receipts | Blocks | Disposition |\n",
        );
        out.push_str("|---|---|---|---|---|---|---|---|\n");
        for k in &report.kills {
            let adrs_s = if k.adrs.is_empty() {
                "—".to_owned()
            } else {
                k.adrs.join(", ")
            };
            let rec_s = if k.receipts.is_empty() {
                "—".to_owned()
            } else {
                k.receipts.join(", ")
            };
            let blk_s = if k.blocks {
                k.blocking_reason.as_deref().unwrap_or("yes")
            } else {
                "no"
            };
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | `{}` | {} | {} | {} | {} |",
                md_cell(&k.gate_id),
                k.mode.as_str(),
                k.due_category.as_str(),
                md_cell(&k.printed_status),
                md_cell(&adrs_s),
                md_cell(&rec_s),
                md_cell(blk_s),
                md_cell(&k.disposition_slot),
            );
        }
        out.push('\n');
    }

    // Unscheduled gates (Step 2.5: GATE-GROUND-10 from M5 onward, never blocks).
    if !report.unscheduled.is_empty() {
        out.push_str("## Unscheduled Gates (Non-Blocking)\n\n");
        out.push_str("| Gate | Claim | Threshold | Status |\n");
        out.push_str("|---|---|---|---|\n");
        for u in &report.unscheduled {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | `{}` |",
                md_cell(&u.gate_id),
                u.claim.map_or("—", Claim::as_str),
                md_cell(&u.threshold_brief),
                md_cell(&u.printed_status),
            );
        }
        out.push('\n');
    }

    // Bets section (`N40-31` §4: due bets, verdicts, exit states, and computed reverse index).
    if let Some(ref bets) = report.bets {
        out.push_str("## Bets\n\n");
        let _ = writeln!(
            out,
            "- **Bet register digest:** `{}`",
            bets.bet_register_digest
        );
        let _ = writeln!(
            out,
            "- **Due counts (M0..M8):** {}, {}, {}, {}, {}, {}, {}, {}, {}",
            bets.due_counts[0],
            bets.due_counts[1],
            bets.due_counts[2],
            bets.due_counts[3],
            bets.due_counts[4],
            bets.due_counts[5],
            bets.due_counts[6],
            bets.due_counts[7],
            bets.due_counts[8],
        );
        out.push('\n');
        if bets.due_bets.is_empty() {
            out.push_str("_No bets due at this exit._\n\n");
        } else {
            out.push_str("| Bet | Deciding gates | Kill gates | Verdict | Exit state | Blocks |\n");
            out.push_str("|---|---|---|---|---|---|\n");
            for b in &bets.due_bets {
                let decs = b.deciding_gates.join(", ");
                let kills = if b.kill_gates.is_empty() {
                    "—".to_owned()
                } else {
                    b.kill_gates.join(", ")
                };
                let blk = if b.blocks {
                    b.blocking_reason.as_deref().unwrap_or("yes")
                } else {
                    "no"
                };
                let _ = writeln!(
                    out,
                    "| `{}` | {} | {} | {} | {} | {} |",
                    md_cell(&b.bet_id),
                    md_cell(&decs),
                    md_cell(&kills),
                    md_cell(&b.verdict_display),
                    md_cell(&b.exit_state_display),
                    md_cell(blk),
                );
            }
            out.push('\n');
        }

        out.push_str("### Gate-to-Bet Reverse Index\n\n");
        out.push_str("| Gate / Kill gate | Bets |\n");
        out.push_str("|---|---|\n");
        for (gate_id, bet_ids) in &bets.reverse_index {
            let _ = writeln!(
                out,
                "| `{}` | {} |",
                md_cell(gate_id),
                md_cell(&bet_ids.join(", "))
            );
        }
        out.push('\n');
    }

    // Diagnostics: never-failed controls & shared close reasons (Step 5).
    out.push_str("## Exit Diagnostics\n\n");
    let _ = writeln!(
        out,
        "- **Never-failed controls ({}):** {}",
        report.never_failed_controls_count,
        if report.never_failed_control_ids.is_empty() {
            "none".to_owned()
        } else {
            report.never_failed_control_ids.join(", ")
        }
    );
    let _ = writeln!(
        out,
        "- **Shared bead close reasons ({}):** {}",
        report.shared_close_reasons_count,
        if report.shared_close_reasons.is_empty() {
            "none".to_owned()
        } else {
            report
                .shared_close_reasons
                .iter()
                .map(|(r, bs)| format!("`{r}` ({})", bs.join(", ")))
                .collect::<Vec<_>>()
                .join("; ")
        }
    );
    out.push('\n');

    // Load Table (Step 6: compiled, late, re-read, introduced side by side).
    out.push_str("## Load Table\n\n");
    render_load_table_md(&mut out, &report.load_table);

    out
}

fn render_load_table_md(out: &mut String, lt: &LoadTable) {
    out.push_str("| Row | M0 | M1 | M2 | M3 | M4 | M5 | M6 | M7 | M8 | Sum |\n");
    out.push_str("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n");
    push_load_row(out, "Admission gates (compiled)", &lt.admission);
    push_load_row(out, "Convergence gates (compiled)", &lt.convergence);
    push_load_row(
        out,
        "Convergence gates (printed table)",
        &lt.convergence_printed_table,
    );
    push_load_row(out, "Kill decisions (plan)", &lt.kill_plan);
    push_load_row(out, "Kill re-read entries (exit)", &lt.kill_exit_reread);
    push_load_row(out, "Kill re-read entries (all)", &lt.kill_all_reread);
    push_load_row(out, "Kill introduced rows", &lt.kill_introduced);
    push_load_row(out, "Late convergence (N40-10)", &lt.late_convergence);
    push_load_row(out, "Late kill decisions (N40-10)", &lt.late_kill);
    push_load_row(out, "Nexar convergence", &lt.nexar_convergence);
    push_load_row(out, "Nexar kill decisions", &lt.nexar_kill);
    push_load_row(out, "Program gates", &lt.program);
    push_load_row(out, "Recurring gates due", &lt.recurring_due);
}

fn push_load_row(out: &mut String, label: &str, vals: &[usize; 9]) {
    let sum: usize = vals.iter().sum();
    let _ = writeln!(
        out,
        "| {label} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {sum} |",
        vals[0], vals[1], vals[2], vals[3], vals[4], vals[5], vals[6], vals[7], vals[8]
    );
}

fn md_cell(s: &str) -> String {
    s.replace('\n', " ").replace('|', "\\|")
}

/// Render [`ExitReport`] to canonical D0 JSON (`schema = "frob.exitreport/1"`).
#[must_use]
pub fn render_json(report: &ExitReport) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    push_json_str(&mut out, 2, "schema", &report.schema, true);
    push_json_str(&mut out, 2, "milestone", report.milestone.as_str(), true);
    push_json_str(&mut out, 2, "milestone_name", &report.milestone_name, true);
    push_json_str(&mut out, 2, "commit", &report.commit, true);
    push_json_str(
        &mut out,
        2,
        "register_digest",
        &report.register_digest,
        true,
    );
    push_json_str(&mut out, 2, "verdict", report.verdict.as_str(), true);
    push_json_str(
        &mut out,
        2,
        "exit_observable",
        &report.exit_observable,
        true,
    );
    push_json_str(&mut out, 2, "stop_rule", &report.stop_rule, true);
    push_json_bool(
        &mut out,
        2,
        "demonstrations_present",
        report.demonstrations_present,
        true,
    );
    push_json_str_array(&mut out, 2, "demonstrations", &report.demonstrations, true);
    push_json_usize(&mut out, 2, "passed_count", report.passed_count(), true);
    push_json_usize(
        &mut out,
        2,
        "never_failed_controls_count",
        report.never_failed_controls_count,
        true,
    );
    push_json_str_array(
        &mut out,
        2,
        "never_failed_control_ids",
        &report.never_failed_control_ids,
        true,
    );
    push_json_usize(
        &mut out,
        2,
        "shared_close_reasons_count",
        report.shared_close_reasons_count,
        true,
    );

    // `due`
    out.push_str("  \"due\": [");
    if !report.due.is_empty() {
        out.push('\n');
        for (i, d) in report.due.iter().enumerate() {
            out.push_str("    {\n");
            push_json_str(&mut out, 6, "gate_id", &d.gate_id, true);
            push_json_str(&mut out, 6, "kind", d.kind.as_str(), true);
            push_json_opt_str(&mut out, 6, "claim", d.claim.map(Claim::as_str), true);
            push_json_str(&mut out, 6, "milestone", &d.milestone, true);
            push_json_opt_str(&mut out, 6, "scope", d.scope.as_deref(), true);
            push_json_str(&mut out, 6, "threshold_brief", &d.threshold_brief, true);
            push_json_str(&mut out, 6, "raw_status", d.raw_status.as_str(), true);
            push_json_str(&mut out, 6, "printed_status", &d.printed_status, true);
            push_json_str(&mut out, 6, "measured", &d.measured, true);
            push_json_str(&mut out, 6, "receipt_hash", &d.receipt_hash, true);
            push_json_str(&mut out, 6, "receipt_commit", &d.receipt_commit, true);
            push_json_str_array(
                &mut out,
                6,
                "controls_registered",
                &d.controls_registered,
                true,
            );
            push_json_str_array(&mut out, 6, "controls_caught", &d.controls_caught, true);
            push_json_str(&mut out, 6, "recording_session", &d.recording_session, true);
            push_json_str(
                &mut out,
                6,
                "implementing_session",
                &d.implementing_session,
                true,
            );
            push_json_bool(&mut out, 6, "evidence_resolves", d.evidence_resolves, true);
            push_json_bool(&mut out, 6, "blocks", d.blocks, true);
            push_json_opt_str(
                &mut out,
                6,
                "blocking_reason",
                d.blocking_reason.as_deref(),
                true,
            );
            push_json_opt_str(
                &mut out,
                6,
                "blocking_detail",
                d.blocking_detail.as_deref(),
                true,
            );
            push_json_bool(&mut out, 6, "is_recurring", d.is_recurring, true);
            push_json_bool(
                &mut out,
                6,
                "is_sibling_non_blocking",
                d.is_sibling_non_blocking,
                true,
            );
            push_json_bool(&mut out, 6, "is_pilot_part", d.is_pilot_part, true);
            push_json_opt_str(
                &mut out,
                6,
                "variant_reason",
                d.variant_reason.as_deref(),
                true,
            );
            push_json_opt_str(
                &mut out,
                6,
                "disposition_slot",
                d.disposition_slot.as_deref(),
                false,
            );
            out.push_str("    }");
            if i + 1 < report.due.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  ");
    }
    out.push_str("],\n");

    // `kills`
    out.push_str("  \"kills\": [");
    if !report.kills.is_empty() {
        out.push('\n');
        for (i, k) in report.kills.iter().enumerate() {
            out.push_str("    {\n");
            push_json_str(&mut out, 6, "gate_id", &k.gate_id, true);
            push_json_str(&mut out, 6, "mode", k.mode.as_str(), true);
            push_json_str(&mut out, 6, "effective_decided", &k.effective_decided, true);
            push_json_str(&mut out, 6, "due_category", k.due_category.as_str(), true);
            push_json_str(&mut out, 6, "printed_status", &k.printed_status, true);
            let outcome_strs: Vec<String> =
                k.outcomes.iter().map(|o| o.as_str().to_owned()).collect();
            push_json_str_array(&mut out, 6, "outcomes", &outcome_strs, true);
            push_json_str_array(&mut out, 6, "adrs", &k.adrs, true);
            push_json_str_array(&mut out, 6, "receipts", &k.receipts, true);
            push_json_str(&mut out, 6, "fallback_text", &k.fallback_text, true);
            push_json_bool(&mut out, 6, "blocks", k.blocks, true);
            push_json_opt_str(
                &mut out,
                6,
                "blocking_reason",
                k.blocking_reason.as_deref(),
                true,
            );
            push_json_opt_str(
                &mut out,
                6,
                "blocking_detail",
                k.blocking_detail.as_deref(),
                true,
            );
            push_json_str(&mut out, 6, "disposition_slot", &k.disposition_slot, false);
            out.push_str("    }");
            if i + 1 < report.kills.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  ");
    }
    out.push_str("],\n");

    // `variants_excluded`
    out.push_str("  \"variants_excluded\": [");
    if !report.variants_excluded.is_empty() {
        out.push('\n');
        for (i, v) in report.variants_excluded.iter().enumerate() {
            out.push_str("    {\n");
            push_json_str(&mut out, 6, "gate_id", &v.gate_id, true);
            push_json_str(&mut out, 6, "variant_name", &v.variant_name, true);
            push_json_str(&mut out, 6, "adr", &v.adr, true);
            push_json_str(&mut out, 6, "reason", &v.reason, true);
            push_json_str(&mut out, 6, "printed_status", &v.printed_status, false);
            out.push_str("    }");
            if i + 1 < report.variants_excluded.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  ");
    }
    out.push_str("],\n");

    // `capabilities_removed`
    out.push_str("  \"capabilities_removed\": [");
    if !report.capabilities_removed.is_empty() {
        out.push('\n');
        for (i, c) in report.capabilities_removed.iter().enumerate() {
            out.push_str("    {\n");
            push_json_str(&mut out, 6, "source", &c.source, true);
            push_json_str(&mut out, 6, "fallback", &c.fallback, true);
            push_json_str(&mut out, 6, "lost", &c.lost, false);
            out.push_str("    }");
            if i + 1 < report.capabilities_removed.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  ");
    }
    out.push_str("],\n");

    // `unscheduled`
    out.push_str("  \"unscheduled\": [");
    if !report.unscheduled.is_empty() {
        out.push('\n');
        for (i, u) in report.unscheduled.iter().enumerate() {
            out.push_str("    {\n");
            push_json_str(&mut out, 6, "gate_id", &u.gate_id, true);
            push_json_opt_str(&mut out, 6, "claim", u.claim.map(Claim::as_str), true);
            push_json_str(&mut out, 6, "threshold_brief", &u.threshold_brief, true);
            push_json_str(&mut out, 6, "printed_status", &u.printed_status, false);
            out.push_str("    }");
            if i + 1 < report.unscheduled.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  ");
    }
    out.push_str("],\n");

    // `blocking`
    out.push_str("  \"blocking\": [");
    if !report.blocking.is_empty() {
        out.push('\n');
        for (i, b) in report.blocking.iter().enumerate() {
            out.push_str("    {\n");
            push_json_str(&mut out, 6, "gate_id", &b.gate_id, true);
            push_json_str(&mut out, 6, "scope", &b.scope, true);
            push_json_str(&mut out, 6, "reason", &b.reason, true);
            push_json_str(&mut out, 6, "detail", &b.detail, false);
            out.push_str("    }");
            if i + 1 < report.blocking.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str("  ");
    }
    out.push_str("],\n");

    // `bets` (`N40-31` §4)
    if let Some(ref bets) = report.bets {
        out.push_str("  \"bets\": {\n");
        push_json_str(&mut out, 4, "milestone", &bets.milestone, true);
        push_json_str(
            &mut out,
            4,
            "bet_register_digest",
            &bets.bet_register_digest,
            true,
        );
        push_json_usize9(&mut out, 4, "due_counts", &bets.due_counts, true);
        out.push_str("    \"due_bets\": [");
        if !bets.due_bets.is_empty() {
            out.push('\n');
            for (i, b) in bets.due_bets.iter().enumerate() {
                out.push_str("      {\n");
                push_json_str(&mut out, 8, "bet_id", &b.bet_id, true);
                push_json_str(&mut out, 8, "bet_name", &b.bet_name, true);
                push_json_str_array(&mut out, 8, "deciding_gates", &b.deciding_gates, true);
                push_json_str_array(&mut out, 8, "kill_gates", &b.kill_gates, true);
                push_json_str(&mut out, 8, "verdict_kind", &b.verdict_kind, true);
                push_json_str(&mut out, 8, "verdict_display", &b.verdict_display, true);
                push_json_str(&mut out, 8, "exit_state", b.exit_state.kind_str(), true);
                push_json_str(
                    &mut out,
                    8,
                    "exit_state_display",
                    &b.exit_state_display,
                    true,
                );
                push_json_bool(&mut out, 8, "blocks", b.blocks, true);
                push_json_opt_str(
                    &mut out,
                    8,
                    "blocking_reason",
                    b.blocking_reason.as_deref(),
                    false,
                );
                out.push_str("      }");
                if i + 1 < bets.due_bets.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str("    ");
        }
        out.push_str("],\n");
        out.push_str("    \"reverse_index\": {");
        if !bets.reverse_index.is_empty() {
            out.push('\n');
            let total = bets.reverse_index.len();
            for (i, (gid, bids)) in bets.reverse_index.iter().enumerate() {
                push_json_str_array(&mut out, 6, gid, bids, i + 1 < total);
            }
            out.push_str("    ");
        }
        out.push_str("},\n");
        out.push_str("    \"findings\": [");
        if !bets.findings.is_empty() {
            out.push('\n');
            for (i, f) in bets.findings.iter().enumerate() {
                out.push_str("      {\n");
                push_json_str(&mut out, 8, "bet_id", &f.bet_id, true);
                push_json_opt_str(&mut out, 8, "gate_id", f.gate_id.as_deref(), true);
                push_json_str(&mut out, 8, "reason", &f.reason, true);
                push_json_str(&mut out, 8, "detail", &f.detail, false);
                out.push_str("      }");
                if i + 1 < bets.findings.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str("    ");
        }
        out.push_str("]\n");
        out.push_str("  },\n");
    }

    // `load_table`
    let lt = &report.load_table;
    out.push_str("  \"load_table\": {\n");
    push_json_usize9(&mut out, 4, "admission", &lt.admission, true);
    push_json_usize9(&mut out, 4, "convergence", &lt.convergence, true);
    push_json_usize9(
        &mut out,
        4,
        "convergence_printed_table",
        &lt.convergence_printed_table,
        true,
    );
    push_json_usize9(&mut out, 4, "kill_plan", &lt.kill_plan, true);
    push_json_usize9(&mut out, 4, "kill_exit_reread", &lt.kill_exit_reread, true);
    push_json_usize9(&mut out, 4, "kill_all_reread", &lt.kill_all_reread, true);
    push_json_usize9(&mut out, 4, "kill_introduced", &lt.kill_introduced, true);
    push_json_usize9(&mut out, 4, "late_convergence", &lt.late_convergence, true);
    push_json_usize9(&mut out, 4, "late_kill", &lt.late_kill, true);
    push_json_usize9(
        &mut out,
        4,
        "nexar_convergence",
        &lt.nexar_convergence,
        true,
    );
    push_json_usize9(&mut out, 4, "nexar_kill", &lt.nexar_kill, true);
    push_json_usize9(&mut out, 4, "program", &lt.program, true);
    push_json_usize9(&mut out, 4, "recurring_due", &lt.recurring_due, false);
    out.push_str("  }\n");
    out.push_str("}\n");
    out
}

/// Validate a rendered `gate-report.json` against schema `frob.exitreport/1`.
pub fn validate_exit_report_json(raw: &str) -> Result<(), String> {
    let doc = json::admit(raw.as_bytes(), &Limits::default())
        .map_err(|e| format!("invalid JSON: {e}"))?;
    let root = doc.value();
    if root.as_object().is_none() {
        return Err("top-level JSON must be an object".to_owned());
    }
    let schema = root
        .get("schema")
        .and_then(|s| s.value.as_str())
        .ok_or_else(|| "missing string `schema`".to_owned())?;
    if schema != EXIT_REPORT_SCHEMA {
        return Err(format!(
            "expected schema `{EXIT_REPORT_SCHEMA}`, found `{schema}`"
        ));
    }
    let verdict = root
        .get("verdict")
        .and_then(|s| s.value.as_str())
        .ok_or_else(|| "missing string `verdict`".to_owned())?;
    if verdict != ExitVerdict::ExitReady.as_str() && verdict != ExitVerdict::NotReady.as_str() {
        return Err(format!("invalid verdict `{verdict}`"));
    }
    for req_str in ["milestone", "commit", "register_digest"] {
        if root
            .get(req_str)
            .and_then(|s| s.value.as_str())
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err(format!("missing non-empty string `{req_str}`"));
        }
    }
    for req_arr in [
        "due",
        "kills",
        "variants_excluded",
        "unscheduled",
        "blocking",
    ] {
        if root.get(req_arr).and_then(|s| s.value.as_array()).is_none() {
            return Err(format!("missing array `{req_arr}`"));
        }
    }
    let Some(lt) = root
        .get("load_table")
        .filter(|s| s.value.as_object().is_some())
    else {
        return Err("missing object `load_table`".to_owned());
    };
    for row_key in [
        "admission",
        "convergence",
        "convergence_printed_table",
        "kill_plan",
        "kill_exit_reread",
        "kill_all_reread",
        "kill_introduced",
    ] {
        match lt.value.get(row_key).and_then(|s| s.value.as_array()) {
            Some(arr) if arr.len() == 9 => {}
            _ => {
                return Err(format!(
                    "`load_table.{row_key}` must be a 9-element array (M0..=M8)"
                ));
            }
        }
    }
    // Check verdict consistency with blocking list.
    if let Some(blk) = root.get("blocking").and_then(|s| s.value.as_array()) {
        let should_be = if blk.is_empty() {
            ExitVerdict::ExitReady.as_str()
        } else {
            ExitVerdict::NotReady.as_str()
        };
        if verdict != should_be {
            return Err(format!(
                "verdict `{verdict}` disagrees with blocking count {}",
                blk.len()
            ));
        }
    }
    Ok(())
}

/// Write `docs/delivery/exits/<Mn>/gate-report.md`, `gate-report.json`, and a hash-named
/// receipt under `docs/delivery/exits/<Mn>/receipts/<blake3>.json` (`N40-04` step 7).
pub fn write_exit_report(
    root: &Path,
    report: &ExitReport,
) -> Result<WrittenExitReport, ExitQueryError> {
    let ms = report.milestone.as_str();
    let out_dir = root.join("docs/delivery/exits").join(ms);
    let receipts_dir = out_dir.join("receipts");
    fs::create_dir_all(&receipts_dir).map_err(|e| {
        ExitQueryError::Io(format!("create_dir_all `{}`: {e}", receipts_dir.display()))
    })?;

    let md = render_markdown(report);
    let json_text = render_json(report);
    validate_exit_report_json(&json_text).map_err(ExitQueryError::Parse)?;

    let md_hash = hash_blob(md.as_bytes()).to_hex();
    let json_hash = hash_blob(json_text.as_bytes()).to_hex();

    let md_path = out_dir.join("gate-report.md");
    let json_path = out_dir.join("gate-report.json");
    fs::write(&md_path, md.as_bytes())
        .map_err(|e| ExitQueryError::Io(format!("write `{}`: {e}", md_path.display())))?;
    fs::write(&json_path, json_text.as_bytes())
        .map_err(|e| ExitQueryError::Io(format!("write `{}`: {e}", json_path.display())))?;

    let mut receipt = String::new();
    receipt.push_str("{\n");
    push_json_str(&mut receipt, 2, "schema", EXIT_REPORT_RECEIPT_SCHEMA, true);
    push_json_str(&mut receipt, 2, "milestone", ms, true);
    push_json_str(&mut receipt, 2, "commit", &report.commit, true);
    push_json_str(
        &mut receipt,
        2,
        "register_digest",
        &report.register_digest,
        true,
    );
    push_json_str(&mut receipt, 2, "verdict", report.verdict.as_str(), true);
    push_json_str(
        &mut receipt,
        2,
        "markdown_blake3",
        &format!("blake3:{md_hash}"),
        true,
    );
    push_json_str(
        &mut receipt,
        2,
        "json_blake3",
        &format!("blake3:{json_hash}"),
        true,
    );
    push_json_usize(
        &mut receipt,
        2,
        "blocking_count",
        report.blocking.len(),
        false,
    );
    receipt.push_str("}\n");

    // N38b-49: attach the canonical obligations burn-down report (`obligations.json`) BEFORE
    // sealing the exit receipt when the coverage registries exist in `root`, and propagate any
    // failure so an exit never silently loses its burn-down report.
    if crate::known_answers::coverage::has_obligations_inputs(root) {
        let obligations_path = out_dir.join("obligations.json");
        crate::known_answers::coverage::write_obligations_report_to_path(
            root,
            ms,
            &obligations_path,
        )
        .map_err(|e| {
            ExitQueryError::Io(format!(
                "write obligations report `{}`: {e}",
                obligations_path.display()
            ))
        })?;
    }

    let receipt_hash = hash_blob(receipt.as_bytes()).to_hex();
    let receipt_path = receipts_dir.join(format!("{receipt_hash}.json"));
    fs::write(&receipt_path, receipt.as_bytes())
        .map_err(|e| ExitQueryError::Io(format!("write `{}`: {e}", receipt_path.display())))?;

    Ok(WrittenExitReport {
        markdown_path: md_path,
        json_path,
        receipt_path,
        markdown_blake3: format!("blake3:{md_hash}"),
        json_blake3: format!("blake3:{json_hash}"),
        receipt_blake3: format!("blake3:{receipt_hash}"),
    })
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push(' ');
    }
}

fn push_json_escaped(out: &mut String, val: &str) {
    out.push('"');
    for ch in val.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_json_str(out: &mut String, indent: usize, key: &str, val: &str, comma: bool) {
    push_indent(out, indent);
    push_json_escaped(out, key);
    out.push_str(": ");
    push_json_escaped(out, val);
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_opt_str(out: &mut String, indent: usize, key: &str, val: Option<&str>, comma: bool) {
    push_indent(out, indent);
    push_json_escaped(out, key);
    out.push_str(": ");
    match val {
        Some(v) => push_json_escaped(out, v),
        None => out.push_str("null"),
    }
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_bool(out: &mut String, indent: usize, key: &str, val: bool, comma: bool) {
    push_indent(out, indent);
    push_json_escaped(out, key);
    out.push_str(if val { ": true" } else { ": false" });
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_usize(out: &mut String, indent: usize, key: &str, val: usize, comma: bool) {
    push_indent(out, indent);
    push_json_escaped(out, key);
    let _ = write!(out, ": {val}");
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_str_array(out: &mut String, indent: usize, key: &str, vals: &[String], comma: bool) {
    push_indent(out, indent);
    push_json_escaped(out, key);
    out.push_str(": [");
    for (i, v) in vals.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        push_json_escaped(out, v);
    }
    out.push(']');
    if comma {
        out.push(',');
    }
    out.push('\n');
}

fn push_json_usize9(out: &mut String, indent: usize, key: &str, vals: &[usize; 9], comma: bool) {
    push_indent(out, indent);
    push_json_escaped(out, key);
    let _ = write!(
        out,
        ": [{}, {}, {}, {}, {}, {}, {}, {}, {}]",
        vals[0], vals[1], vals[2], vals[3], vals[4], vals[5], vals[6], vals[7], vals[8]
    );
    if comma {
        out.push(',');
    }
    out.push('\n');
}
