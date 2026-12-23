//! N38a-13. A milestone starts from the registry, including rows with no
//! compiled carrier. A row earns credit only when every required site passes.
use std::collections::{BTreeMap, BTreeSet};
use std::env;

use frob_core::canon::{CanonError, Canonical, Value};
use frob_core::testkit::registry::{Control, Controls, KaStatus, Observed, Row, assert_ka};
use frob_core::testkit::{GateOutcome, GateReport, Threshold};

use super::runner::{RunData, canonical_gate_line_str};
use super::{
    ControlRunOutcome, Ctx, GauntletReceipt, Milestone, Outcome, ReceiptControl, ReceiptCounts,
    ReceiptEntry, ReceiptError, ReceiptGate, ReceiptMeasured, RunError, RunOptions, Site, Tier,
    TierTable,
};
use crate::control_runner::{
    ControlRunnerConfig, mutation::MUTATION_CHILD, run_control_lines_default,
};
use crate::known_answers::{
    Eligibility, RowReport, ValidationOptions, chapter_for_row, load_and_validate, row_key,
};

pub const GATE: &str = "GATE-GAUNT-02";

// Use the same keys for the canonical wire object, its reader and the CLI.
macro_rules! account {
    ($($field:ident),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct Account { $(pub $field: u64),+ }

        impl Account {
            pub fn metrics(self) -> impl Iterator<Item = (&'static str, u64)> {
                [ $((stringify!($field), self.$field)),+ ].into_iter()
            }

            pub(super) fn read_metrics(&mut self, read: impl Fn(&str) -> Result<u64, ReceiptError>) -> Result<(), ReceiptError> {
                $(self.$field = read(stringify!($field))?;)+
                Ok(())
            }
        }
    };
}

account!(
    conditional,
    controls_caught,
    controls_missed,
    controls_run,
    due,
    eligible,
    failed,
    obligation_control,
    obligation_derivation,
    obligation_rerun,
    obligation_tolerance,
    obligations,
    obligations_due_by_m3,
    passed,
    skipped_sites,
    unbound,
    unreconciled,
);

impl Canonical for Account {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            for (key, count) in self.metrics() {
                o.int53(key, super::receipt::u64_to_int53(count)?)?;
            }
            Ok(())
        })
    }
}

impl Account {
    pub(super) fn validate(&self, receipt: &GauntletReceipt) -> Result<(), ReceiptError> {
        let invalid = || ReceiptError::InvalidField {
            field: "counts.known_answers".into(),
            detail: "row, site or control totals disagree with G1 entries".into(),
        };
        if receipt.tier != Tier::G1KnownAnswers
            || self.due == 0
            || self.due != self.eligible + self.obligations + self.conditional
            || self.eligible != self.passed + self.failed + self.unbound
            || self.obligations_due_by_m3 > self.obligations
            || self.controls_run != self.controls_caught + self.controls_missed
            || self.controls_run != receipt.controls.len() as u64
            || self.controls_caught
                != receipt
                    .controls
                    .iter()
                    .filter(|c| c.outcome == ControlRunOutcome::Caught)
                    .count() as u64
            || self.skipped_sites != receipt.counts.skipped
            || [
                self.obligation_control,
                self.obligation_derivation,
                self.obligation_rerun,
                self.obligation_tolerance,
                self.unreconciled,
            ]
            .into_iter()
            .any(|n| n > self.obligations)
        {
            return Err(invalid());
        }
        let [gate] = receipt.gates.as_slice() else {
            return Err(invalid());
        };
        let overdue = receipt
            .filter
            .strip_prefix("due:")
            .and_then(Milestone::parse)
            .is_some_and(|m| m >= Milestone::M3 && self.obligations_due_by_m3 != 0);
        if gate.id != GATE
            || (gate.line == "pass"
                && (self.failed != 0
                    || self.unbound != 0
                    || self.controls_missed != 0
                    || self.controls_caught == 0
                    || self.skipped_sites != 0
                    || overdue))
        {
            return Err(invalid());
        }
        let mut seen = BTreeSet::new();
        let mut rows = BTreeMap::new();
        let mut counts = ReceiptCounts::default();
        for entry in &receipt.entries {
            let (key, site) = entry
                .id
                .strip_prefix("ka:")
                .and_then(|s| s.split_once('@'))
                .ok_or_else(invalid)?;
            if key.is_empty() || site != entry.site.as_str() || !seen.insert(&entry.id) {
                return Err(invalid());
            }
            if matches!(entry.outcome.as_str(), "pass" | "control-missed")
                && entry
                    .measured
                    .as_ref()
                    .is_none_or(|m| m.value.trim().is_empty() || m.threshold.trim().is_empty())
            {
                return Err(invalid());
            }
            let rank = match entry.outcome.as_str() {
                "pass" => {
                    counts.pass += 1;
                    0
                }
                "skipped" => {
                    counts.skipped += 1;
                    1
                }
                "fail" | "control-missed" => {
                    counts.fail += 1;
                    1
                }
                "unbound" => {
                    counts.fail += 1;
                    2
                }
                "obligation" => {
                    counts.obligations += 1;
                    3
                }
                "conditional"
                    if entry.measured.is_none()
                        && entry
                            .first_diff
                            .as_deref()
                            .is_some_and(|why| why.starts_with("not-run: conditional (")) =>
                {
                    4
                }
                _ => return Err(invalid()),
            };
            let old = rows.entry(key).or_insert(rank);
            if (*old >= 3 || rank >= 3) && *old != rank {
                return Err(invalid());
            }
            *old = rank.max(*old);
        }
        counts.known_answers = Some(*self);
        if counts != receipt.counts || rows.len() as u64 != self.due {
            return Err(invalid());
        }
        let mut by_state = [0_u64; 5];
        for state in rows.values() {
            by_state[*state] += 1;
        }
        if by_state
            != [
                self.passed,
                self.failed,
                self.unbound,
                self.obligations,
                self.conditional,
            ]
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn pending(&mut self, report: &RowReport, due: Milestone) {
        self.obligations += 1;
        self.obligations_due_by_m3 += u64::from(due <= Milestone::M3);
        for state in &report.states {
            match state {
                Eligibility::ObligationTolerance => self.obligation_tolerance += 1,
                Eligibility::ObligationControl => self.obligation_control += 1,
                Eligibility::ObligationDerivation => self.obligation_derivation += 1,
                Eligibility::ObligationRerun => self.obligation_rerun += 1,
                Eligibility::FlaggedUnreconciled => self.unreconciled += 1,
                _ => {}
            }
        }
    }
}

pub(super) fn is_registry_filter(opts: &RunOptions) -> bool {
    opts.filter.as_deref().is_some_and(|s| {
        s == GATE
            || s.starts_with("due:")
            || s.starts_with("ch:")
            || s.starts_with("site:")
            || s.starts_with("gate:")
            || (s.starts_with("ka:") && !s.contains('@'))
    })
}

fn matches_row(
    row: &Row,
    filter: &str,
    table: Option<&TierTable>,
    controls: Option<&Controls>,
) -> bool {
    if let Some(key) = filter.strip_prefix("ka:") {
        return key == row_key(row) || (!row.slug.is_empty() && key == row.slug);
    }
    if let Some(chapter) = filter.strip_prefix("ch:") {
        let title = chapter_for_row(row).1;
        let chapter_number = title
            .strip_prefix('§')
            .and_then(|s| s.split_whitespace().next())
            .or_else(|| title.starts_with("Part 0.").then_some("0"));
        return chapter_number == Some(chapter);
    }
    if let Some(site) = filter.strip_prefix("site:") {
        return row.sites.iter().any(|s| s == site);
    }
    if let Some(gate) = filter.strip_prefix("gate:") {
        return gate == GATE
            || row.owner == gate
            || row.control.nc.iter().any(|id| {
                controls
                    .and_then(|c| c.get(id))
                    .is_some_and(|c| c.gate.iter().any(|g| g == gate))
            })
            || row.sites.iter().any(|site| {
                table
                    .and_then(|t| t.get(&format!("ka:{}@{site}", row_key(row))))
                    .is_some_and(|e| e.gates.contains(&gate))
            });
    }
    true
}

// Scalar measurements are compared by the test kit. Prose truths describe
// several quantities or a proof, so the owning carrier evaluates that predicate
// and supplies its measured witness and threshold, never a bare success bit.
fn compare(row: &Row, site: Site, measured: &ReceiptMeasured) -> Result<(), String> {
    let value = measured.value.trim();
    if value.is_empty() || measured.threshold.trim().is_empty() {
        return Err("missing observation or threshold".into());
    }
    if let Some(result) = super::adopted::compare(row, site, measured) {
        return result;
    }
    let observed = match row.truth.kind.as_str() {
        "digest" | "verdict" => {
            return if row.truth.value.as_str() == Some(value) {
                Ok(())
            } else {
                Err(format!("observed={value}, expected={:?}", row.truth.value))
            };
        }
        "text" => {
            let expected = row
                .truth
                .value
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("missing text truth")?;
            // A numeric literal can also occur in a text cell. Keep its
            // comparison exact, including fractions and decimals.
            if expected.parse::<f64>().is_ok()
                || expected
                    .split_once('/')
                    .is_some_and(|(n, d)| n.parse::<i128>().is_ok() && d.parse::<i128>().is_ok())
            {
                Observed::Exact(value.to_owned())
            } else {
                return Ok(());
            }
        }
        "counts" if measured.name == "docking_grid_561" => {
            let mut values = value.split('/');
            let mut counts = BTreeMap::new();
            for name in ["admitted", "excluded", "boundary"] {
                let n = values
                    .next()
                    .ok_or("missing docking count")?
                    .parse::<i64>()
                    .map_err(|_| "invalid docking count")?;
                counts.insert(name.to_string(), n);
            }
            if values.next().is_some() {
                return Err("unexpected fourth docking count".into());
            }
            Observed::Counts(counts)
        }
        "counts" => {
            let mut counts = BTreeMap::new();
            for item in value.split(',') {
                let (name, number) = item
                    .trim()
                    .split_once('=')
                    .ok_or("expected name=value counts")?;
                let number = number.parse::<i64>().map_err(|_| "invalid integer count")?;
                if counts.insert(name.to_string(), number).is_some() {
                    return Err(format!("duplicate count {name}"));
                }
            }
            Observed::Counts(counts)
        }
        "bool" | "boolean" => Observed::Bool(value.parse().map_err(|_| "invalid Boolean")?),
        _ => Observed::Exact(value.to_owned()),
    };
    let result = assert_ka(row, site.as_str(), observed);
    if result.status != KaStatus::Pass {
        return Err(format!(
            "{} observed={value}, expected={:?}",
            result.detail, row.truth.value
        ));
    }
    Ok(())
}

fn observe(
    row: &Row,
    report: &RowReport,
    table: Option<&TierTable>,
    mut ctx: Ctx,
    devices: &super::DeviceAvailability,
) -> ReceiptEntry {
    let site = ctx.site;
    let id = format!("ka:{}@{}", row_key(row), site.as_str());
    let mut result = ReceiptEntry {
        id,
        site,
        outcome: "unbound".into(),
        measured: None,
        first_diff: None,
        determinism: None,
        synthetic: false,
        reduced: None,
    };
    if let Some(decision) = &report.conditional_decision {
        result.outcome = "conditional".into();
        result.first_diff = Some(format!("not-run: conditional ({decision})"));
        return result;
    }
    let withheld = report.has_state(&Eligibility::ObligationRerun)
        || (row.label.starts_with("FACT") && report.has_state(&Eligibility::ObligationDerivation));
    let binding = table.and_then(|t| t.get(&result.id));
    if !withheld && let Some(entry) = binding {
        ctx.target_count = entry.target_count;
        let outcome = match site.check_available(devices) {
            Ok(()) => (entry.run)(&mut ctx),
            Err(why) => Outcome::Skipped { why },
        };
        let failure = match &outcome {
            Outcome::Fail { first_diff, .. } => Some(first_diff.clone()),
            Outcome::Pass {
                measured: Some(m), ..
            } if !m.met => Some(format!("{}={} outside {}", m.name, m.value, m.threshold)),
            _ => None,
        };
        let (state, detail) = match outcome {
            Outcome::Pass {
                measured,
                determinism,
                synthetic,
            }
            | Outcome::Fail {
                measured,
                determinism,
                synthetic,
                ..
            } => {
                result.synthetic = synthetic;
                result.determinism = determinism;
                result.measured = measured.map(|m| ReceiptMeasured {
                    class: m.class,
                    parity: m.parity,
                    name: m.name,
                    value: m.value,
                    unit: m.unit,
                    threshold: m.threshold,
                });
                match failure {
                    Some(diff) => ("fail", Some(diff)),
                    None => match result.measured.as_ref() {
                        None => ("fail", Some("missing observation".into())),
                        Some(m) if report.is_eligible() => match compare(row, site, m) {
                            Ok(()) => ("pass", None),
                            Err(why) => ("fail", Some(why)),
                        },
                        Some(_) => ("obligation", None),
                    },
                }
            }
            Outcome::Skipped { why } => ("skipped", Some(why)),
            Outcome::Refused { code, detail } => ("fail", Some(format!("{code}: {detail}"))),
            Outcome::NoClaim { reason } => ("fail", Some(format!("no-claim: {reason}"))),
            Outcome::Obligation { reason } => ("unbound", Some(reason)),
        };
        result.outcome = state.into();
        result.first_diff = detail;
    }
    if !report.is_eligible() {
        let mut why = report
            .states
            .iter()
            .map(Eligibility::label)
            .collect::<Vec<_>>()
            .join(", ");
        if withheld {
            why.push_str(" (FACT source not reproduced or reread)");
        }
        if let Some(detail) = result.first_diff.take() {
            why.push_str(&format!(" ({detail})"));
        }
        result.first_diff = Some(why);
        result.outcome = "obligation".into();
    }
    result
}

fn run_callback_control(id: &str, table: Option<&TierTable>, ctx: &mut Ctx) -> ReceiptControl {
    let mut receipt = ReceiptControl {
        id: id.to_owned(),
        gate: GATE.to_owned(),
        outcome: ControlRunOutcome::Stale,
    };
    if let Some(callback) = table.and_then(|t| t.controls().iter().find(|c| c.id == id)) {
        receipt.gate = callback.gate.into();
        receipt.outcome = (callback.run)(ctx);
    }
    receipt
}

pub(super) fn execute(
    table: &TierTable,
    peers: &[TierTable],
    opts: &RunOptions,
    controls: Option<&Controls>,
) -> Result<RunData, RunError> {
    let filter = opts.filter.as_deref().unwrap_or(GATE);
    if !opts.extra_args.is_empty() || opts.count_override.is_some() {
        return Err(RunError::Registry(format!(
            "unexpected arguments for {filter}"
        )));
    }
    let milestone = match filter.strip_prefix("due:") {
        Some(m) => Milestone::parse(m)
            .ok_or_else(|| RunError::Registry(format!("unknown milestone {m}")))?,
        None => opts.milestone,
    };
    let root = &opts.workspace_root;
    let mut validation = ValidationOptions::for_root(root);
    validation.controls = controls;
    let (known, report) =
        load_and_validate(root, &validation).map_err(|e| RunError::Registry(e.to_string()))?;
    let mut account = Account::default();
    let mut entries = Vec::new();
    let mut counts = ReceiptCounts::default();
    let mut checks = BTreeMap::new();
    let mut config = ControlRunnerConfig::new(root.clone(), milestone);
    let mut ctx = Ctx {
        seed: opts.seed,
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        milestone,
        workspace_root: root.clone(),
        requested_count: None,
        target_count: None,
    };
    struct EligibleRow<'a> {
        start: usize,
        end: usize,
        tier: Tier,
        last_site: Site,
        controls: &'a [String],
    }

    let mut selected = known.all().iter().collect::<Vec<_>>();
    selected.sort_by_key(|row| row_key(row));
    let mutation_child =
        cfg!(feature = "gauntlet-mutations") && env::var_os(MUTATION_CHILD).is_some();
    let mut eligible_rows: Vec<EligibleRow<'_>> = Vec::new();
    for row in selected {
        let key = row_key(row);
        let due = Milestone::parse(&row.due)
            .ok_or_else(|| RunError::Registry(format!("{key}: invalid due {}", row.due)))?;
        if due > milestone {
            continue;
        }
        let tier = Tier::parse(&row.tier)
            .ok_or_else(|| RunError::Registry(format!("{key}: invalid tier")))?;
        let carrier = std::iter::once(table)
            .chain(peers)
            .find(|t| t.tier() == tier);
        if !matches_row(row, filter, carrier, controls) {
            continue;
        }
        let row_report = report
            .row(key)
            .ok_or_else(|| RunError::Registry(format!("{key}: missing eligibility")))?;
        account.due += 1;
        let mut sites = row
            .sites
            .iter()
            .map(|s| {
                Site::parse(s).ok_or_else(|| RunError::Registry(format!("{key}: invalid site {s}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        sites.sort_by_key(|site| site.rank());
        if sites.is_empty() || sites.windows(2).any(|s| s[0] == s[1]) {
            return Err(RunError::Registry(format!(
                "{key}: empty or duplicate site"
            )));
        }
        let start = entries.len();
        ctx.tier = tier;
        for site in sites {
            if filter
                .strip_prefix("site:")
                .is_some_and(|s| s != site.as_str())
            {
                continue;
            }
            ctx.site = site;
            entries.push(observe(
                row,
                row_report,
                carrier,
                ctx.clone(),
                &opts.devices,
            ));
        }
        let end = entries.len();
        if row_report.is_conditional() {
            account.conditional += 1;
            continue;
        }
        if !row_report.is_eligible() {
            account.pending(row_report, due);
            counts.obligations += (end - start) as u64;
            continue;
        }
        account.eligible += 1;
        eligible_rows.push(EligibleRow {
            start,
            end,
            tier,
            last_site: ctx.site,
            controls: row.control.nc.as_slice(),
        });
    }
    if account.due == 0 {
        return Err(RunError::Selection(super::SelectError::EmptySelection {
            filter: filter.into(),
        }));
    }
    // Batch every due control for the selected eligible rows and GATE-GAUNT-02's own plants
    // through `run_control_lines_default`, so runtime-planted controls build each test binary
    // once and execute concurrently (up to `planted_jobs()`, RC2-43). Never recursively launch
    // another mutation from inside a mutation build.
    if !mutation_child {
        if let Some(reg) = controls {
            let mut requested: BTreeMap<String, String> = BTreeMap::new();
            for er in &eligible_rows {
                for id in er.controls {
                    requested
                        .entry(id.clone())
                        .or_insert_with(|| er.tier.target_name().to_owned());
                }
            }
            let default_tier = table.tier().target_name().to_owned();
            for c in reg.for_gate(GATE) {
                if c.seed == GATE && !crate::control_runner::is_not_yet_due(c, milestone) {
                    requested
                        .entry(c.id.clone())
                        .or_insert_with(|| default_tier.clone());
                }
            }
            let mut batches: BTreeMap<(String, String), Vec<&Control>> = BTreeMap::new();
            for (id, tier_target) in requested {
                let Some(control) = reg.get(&id) else {
                    checks.insert(
                        id.clone(),
                        ReceiptControl {
                            id,
                            gate: GATE.to_owned(),
                            outcome: ControlRunOutcome::Stale,
                        },
                    );
                    continue;
                };
                let Some(gate) = control.gate.first() else {
                    checks.insert(
                        id.clone(),
                        ReceiptControl {
                            id,
                            gate: GATE.to_owned(),
                            outcome: ControlRunOutcome::Stale,
                        },
                    );
                    continue;
                };
                batches
                    .entry((gate.clone(), tier_target))
                    .or_default()
                    .push(control);
            }
            for ((gate, tier_target), batch) in batches {
                config.tier_target = tier_target;
                for line in run_control_lines_default(&gate, batch, &config) {
                    checks.insert(line.id.clone(), line.to_receipt_control());
                }
            }
        } else {
            for er in &eligible_rows {
                let carrier = std::iter::once(table)
                    .chain(peers)
                    .find(|t| t.tier() == er.tier);
                ctx.tier = er.tier;
                ctx.site = er.last_site;
                for id in er.controls {
                    checks
                        .entry(id.clone())
                        .or_insert_with(|| run_callback_control(id, carrier, &mut ctx));
                }
            }
        }
    }
    for er in eligible_rows {
        let mut missed = Vec::new();
        if !mutation_child {
            for id in er.controls {
                if checks
                    .get(id)
                    .is_none_or(|c| c.outcome != ControlRunOutcome::Caught)
                {
                    missed.push(id.as_str());
                }
            }
        }
        let current = &mut entries[er.start..er.end];
        for result in current.iter_mut() {
            if !missed.is_empty() && result.outcome == "pass" {
                result.outcome = "control-missed".into();
                result.first_diff = Some(missed.join(", "));
            }
            match result.outcome.as_str() {
                "pass" => counts.pass += 1,
                "skipped" => counts.skipped += 1,
                _ => counts.fail += 1,
            }
        }
        if current.iter().any(|r| r.outcome == "unbound") {
            account.unbound += 1;
        } else if current.iter().all(|r| r.outcome == "pass") {
            account.passed += 1;
        } else {
            account.failed += 1;
        }
    }
    account.skipped_sites = counts.skipped;
    let mut gate = GateReport::new(GATE);
    for c in checks.values() {
        account.controls_run += 1;
        if c.outcome == ControlRunOutcome::Caught {
            account.controls_caught += 1;
        } else {
            account.controls_missed += 1;
        }
        if let Some(outcome) = c.outcome.to_gate_report_outcome() {
            gate = if controls.is_some() {
                gate.recorded_control(&c.id, outcome)
            } else {
                gate.control(&c.id, outcome)
            };
        }
    }
    for (name, n) in [
        ("failed", account.failed),
        ("unbound", account.unbound),
        ("control_missed", account.controls_missed),
        ("skipped_sites", account.skipped_sites),
        (
            "overdue_obligations",
            if milestone >= Milestone::M3 {
                account.obligations_due_by_m3
            } else {
                0
            },
        ),
    ] {
        gate = gate.measured(name, n.to_string(), "count", Threshold::eq("0"));
    }
    let verdict = gate.finish();
    counts.known_answers = Some(account);
    let complete = filter.starts_with("due:") || filter == GATE;
    Ok(RunData {
        filter: filter.into(),
        entries,
        counts,
        controls: checks.into_values().collect(),
        gates: vec![ReceiptGate {
            id: GATE.into(),
            line: canonical_gate_line_str(verdict.outcome()),
            reduced: (!complete).then_some(true),
        }],
        has_failure: matches!(verdict.outcome(), GateOutcome::Fail),
    })
}

/// NC-0544/45 submit an otherwise eligible, registered row with a broken
/// prerequisite. Re-evaluate the actual registry in memory, keeping its
/// derivations, aliases and pilot links intact.
pub(crate) fn plant(
    root: &std::path::Path,
    id: &str,
    text: &str,
) -> crate::control_runner::ControlEval {
    use crate::control_runner::ControlEval;
    use crate::known_answers::validate_rows;
    use frob_core::registry::toml::{self, Value as Field};
    use frob_core::testkit::registry::Tolerance;
    let attempt = || -> Result<ControlEval, String> {
        let fixture = toml::parse(text.as_bytes()).map_err(|e| e.to_string())?;
        let Some(Field::Table(cases)) = fixture.get("cases") else {
            return Err("missing cases".into());
        };
        let Some(Field::Table(case)) = cases.get(id) else {
            return Err(format!("missing case {id}"));
        };
        let options = ValidationOptions::for_root(root);
        let (known, before) = load_and_validate(root, &options).map_err(|e| e.to_string())?;
        let mut rows = known.all().to_vec();
        let row = rows
            .iter_mut()
            .find(|row| {
                row.tier == "G1"
                    && row.same_as.is_empty()
                    && before.row(row_key(row)).is_some_and(RowReport::is_eligible)
            })
            .ok_or("no eligible G1 row for the control")?;
        let key = row_key(row).to_owned();
        let (state, message) = match id {
            "NC-0544" if case.get("tolerance").and_then(Field::as_str) == Some("to set") => {
                row.tolerance = Tolerance::ToSet;
                (
                    Eligibility::ObligationTolerance,
                    "not-eligible: row with tolerance `to set` fails GATE-GAUNT-02 accounting",
                )
            }
            "NC-0545" => {
                let path = case
                    .get("derivation_path")
                    .and_then(Field::as_str)
                    .ok_or("missing derivation_path")?;
                if path != "docs/derivations/missing_synthetic.md" || root.join(path).exists() {
                    return Err("missing derivation plant unavailable".into());
                }
                row.derivation = path.into();
                (
                    Eligibility::ObligationDerivation,
                    "missing: row without derivation file fails GATE-GAUNT-02",
                )
            }
            _ => return Err(format!("unrecognized plant {id}")),
        };
        let after = validate_rows(&rows, &options).map_err(|e| e.to_string())?;
        let status = after.row(&key).ok_or("planted row disappeared")?;
        if status.is_eligible() || !status.has_state(&state) {
            return Ok(ControlEval::DidNotFail {
                detail: format!("{key}: {}", status.eligibility),
            });
        }
        Ok(ControlEval::Failed {
            observed: format!("{message} ({key}: {})", status.eligibility),
        })
    };
    attempt().unwrap_or_else(|detail| ControlEval::Stale { detail })
}
