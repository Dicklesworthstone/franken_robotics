//! The measurement projection shared by recording, milestone exit, CLI and README.
//! This file is also compiled by xtask, which cannot depend on the tier runner.
//! Only the recorder admits a new Gauntlet receipt. Readers recheck the cited
//! bytes and their binding to this gate before using any entry in a receipt set.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use frob_core::id::{Blake3, hash_blob};
use frob_core::json::{self, Json, Limits, Spanned};

use super::{
    BETS_REGISTRY_PATH, BetRegister, ClassObservation, ExactNum, GatePartRecord, GateSnapshot,
    GateStatus, ScheduleReading, StratumId, TenfoldStratumVerdict,
};

const TABLE: &str = "frob.bet-observations/1";

/// Standalone scratch registers may omit the repo tree. Use the same registry
/// embedded at compile time in that case, never in place of a malformed file.
pub fn registry(root: &Path) -> Result<BetRegister, String> {
    let path = root.join(BETS_REGISTRY_PATH);
    match fs::read(&path) {
        Ok(bytes) => BetRegister::from_bytes(&bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            BetRegister::from_bytes(include_bytes!("../../registry/bets.toml"))
        }
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    }
    .map_err(|e| e.to_string())
}

fn field<'a>(obj: &'a Json<'_>, key: &str) -> Result<&'a str, String> {
    obj.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("expected string {key}"))
}

fn array<'a, 'b>(obj: &'a Json<'b>, key: &str) -> Result<&'a [Spanned<'b>], String> {
    obj.get(key)
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("expected array {key}"))
}

fn canonical(
    bytes: &[u8],
    read: impl FnOnce(&Json<'_>) -> Result<(), String>,
) -> Result<(), String> {
    let doc = json::admit(bytes, &Limits::default()).map_err(|e| e.to_string())?;
    read(doc.value())?;
    if doc.into_canonical().map_err(|e| e.to_string())?.as_bytes() != bytes {
        return Err("non-canonical JSON".to_owned());
    }
    Ok(())
}

fn verified(root: &Path, hex: &str, kind: &str) -> Result<Vec<u8>, String> {
    let digest = Blake3::from_hex(hex).map_err(|e| format!("{kind}: {e}"))?;
    let path = root.join("receipts/gates").join(format!("{hex}.json"));
    let info = fs::symlink_metadata(&path).map_err(|e| format!("missing {kind} {hex}: {e}"))?;
    if !info.is_file() || info.len() > json::DEFAULT_MAX_BYTES as u64 {
        return Err(format!("invalid {kind} file {hex}"));
    }
    let bytes = fs::read(path).map_err(|e| format!("cannot read {kind} {hex}: {e}"))?;
    if hash_blob(&bytes) != digest {
        return Err(format!("{kind} digest mismatch for {hex}"));
    }
    Ok(bytes)
}

fn report_hash(token: &str) -> Result<&str, String> {
    let hex = token
        .strip_prefix("blake3:")
        .ok_or("expected report digest blake3:<64 hex>")?;
    Blake3::from_hex(hex).map_err(|e| format!("report digest: {e}"))?;
    Ok(hex)
}

fn report_token(measured: &str) -> Result<&str, String> {
    let mut tokens = measured
        .split(|c: char| c.is_ascii_whitespace() || c == ';')
        .filter_map(|s| s.strip_prefix("report="));
    let token = tokens.next().ok_or("missing report=blake3:<64 hex>")?;
    if tokens.next().is_some() {
        return Err("duplicate report= reference".to_owned());
    }
    report_hash(token)
}

fn tournament(gate: &str) -> bool {
    matches!(
        gate,
        "GATE-TENFOLD-06" | "GATE-TENFOLD-07" | "GATE-TENFOLD-13"
    )
}

#[derive(Default)]
struct Readings {
    aggregate: BTreeMap<String, String>,
    classes: BTreeMap<String, ClassObservation>,
    schedule: Option<ScheduleReading>,
    tiers: BTreeSet<String>,
    caught: BTreeSet<String>,
    missed: BTreeSet<String>,
    commit: Option<String>,
    failed: bool,
}

impl Readings {
    fn member(&mut self, doc: &Json<'_>, gate: &str, bets: &BetRegister) -> Result<(), String> {
        if field(doc, "schema")? != "frob.gauntlet.receipt/1"
            || doc.get("dirty").and_then(|v| v.as_bool()) != Some(false)
            || doc.get("stack_dev").and_then(|v| v.as_bool()) != Some(false)
            || doc.get("planted").is_some()
        {
            return Err("not a clean Gauntlet receipt of record".to_owned());
        }
        let commit = field(doc, "commit")?;
        if !self.tiers.insert(field(doc, "tier")?.to_owned())
            || self
                .commit
                .get_or_insert_with(|| commit.to_owned())
                .as_str()
                != commit
        {
            return Err("receipt set repeats a tier or mixes commits".to_owned());
        }
        let mut lines = array(doc, "gates")?
            .iter()
            .filter(|g| field(g, "id") == Ok(gate));
        let line = lines.next().ok_or("receipt lacks the cited gate")?;
        if lines.next().is_some() {
            return Err("receipt repeats the cited gate".to_owned());
        }
        match field(line, "line")? {
            "pass" => {}
            "fail" => self.failed = true,
            _ => return Err("gate has no result in receipt".to_owned()),
        }
        for control in array(doc, "controls")? {
            if field(control, "gate")? == gate {
                let id = field(control, "id")?.to_owned();
                match field(control, "outcome")? {
                    "caught" => {
                        self.caught.insert(id);
                    }
                    "not-yet-due" => {}
                    _ => {
                        self.missed.insert(id);
                    }
                }
            }
        }
        for entry in array(doc, "entries")? {
            if !matches!(field(entry, "outcome")?, "pass" | "fail") {
                continue;
            }
            if let Some(m) = entry.get("measured") {
                field(m, "threshold")?;
                let class = m.get("class").map(|_| field(m, "class")).transpose()?;
                self.quantity(bets, gate, class, m, false)?;
            }
        }
        Ok(())
    }

    fn quantity(
        &mut self,
        bets: &BetRegister,
        gate: &str,
        class: Option<&str>,
        m: &Json<'_>,
        table: bool,
    ) -> Result<(), String> {
        let name = field(m, "name")?;
        let value = field(m, "value")?;
        let unit = field(m, "unit")?;
        // The sealed table repeats the pilot's ratio for comparison. Keep
        // that reading under -07, so it can never satisfy the -06 clause.
        let mut relevant = table && gate == "GATE-TENFOLD-07" && name == "tenfold_ratio";
        if relevant && unit != "ratio" {
            return Err(format!(
                "BET-13 {name} unit mismatch at {gate}: expected ratio"
            ));
        }
        for bet in &bets.bets {
            for cl in &bet.falsifier {
                if cl.source != gate || cl.quantity != name || cl.whole_bet_due.is_some() {
                    continue;
                }
                if bet.per_class != class.is_some()
                    || class.is_some_and(|c| !bet.classes.iter().any(|n| n == c))
                {
                    return Err(format!(
                        "{} needs {name} at {gate} with its registered class scope",
                        bet.id
                    ));
                }
                if tournament(gate) && bet.per_class && !table {
                    return Err(format!("{} needs {name} in the tournament report", bet.id));
                }
                if unit != cl.unit {
                    return Err(format!(
                        "{} {name} unit mismatch at {gate}: expected {}, got {unit}",
                        bet.id, cl.unit
                    ));
                }
                relevant = true;
            }
        }
        if gate == "GATE-PROG-SCHEDULE"
            && class.is_none()
            && matches!(
                name,
                "elapsed_weeks" | "qualifying_blocked_weeks" | "non_qualifying_blocked_weeks"
            )
        {
            if unit != "weeks" {
                return Err(format!("BET-12 {name} unit mismatch: expected weeks"));
            }
            relevant = true;
        }
        if !relevant {
            return if table {
                Err(format!("unregistered report quantity {name} at {gate}"))
            } else {
                Ok(())
            };
        }
        ExactNum::parse(value).map_err(|_| format!("invalid exact value for {name} at {gate}"))?;
        let values = match class {
            Some(c) => {
                &mut self
                    .classes
                    .entry(c.to_owned())
                    .or_default()
                    .measured_values
            }
            None => &mut self.aggregate,
        };
        if let Some(old) = values.insert(name.to_owned(), value.to_owned())
            && (old != value || table)
        {
            return Err(format!("ambiguous {name} at {gate}"));
        }
        Ok(())
    }

    fn report(
        &mut self,
        doc: &Json<'_>,
        gate: &str,
        milestone: &str,
        bets: &BetRegister,
    ) -> Result<(), String> {
        if field(doc, "schema")? != TABLE
            || field(doc, "gate")? != gate
            || field(doc, "milestone")? != milestone
        {
            return Err("report does not match schema, gate and milestone".to_owned());
        }
        report_hash(field(doc, "report_digest")?)?;
        let rows = array(doc, "classes")?;
        if rows.len() != StratumId::ALL.len() {
            return Err("report must list all eleven strata, including those not run".to_owned());
        }
        for (row, id) in rows.iter().zip(StratumId::ALL) {
            let class = field(row, "class")?;
            if class != id.as_str() {
                return Err(format!(
                    "missing or out-of-order class {} in report",
                    id.as_str()
                ));
            }
            let status = match field(row, "status")? {
                "not-run" => GateStatus::NotRun,
                "pass" => GateStatus::Pass,
                "fail" => GateStatus::Fail,
                _ => return Err(format!("invalid status for {class}")),
            };
            let mut obs = ClassObservation {
                status: Some(status),
                ..Default::default()
            };
            if let Some(v) = row.get("advantage_not_established") {
                obs.advantage_not_established = v.as_bool().ok_or("invalid advantage flag")?;
            }
            if row.get("tenfold_verdict").is_some() {
                let token = field(row, "tenfold_verdict")?;
                obs.tenfold_verdict = Some(
                    TenfoldStratumVerdict::parse(token)
                        .filter(|v| v.as_str() == token)
                        .ok_or_else(|| format!("invalid ten-fold verdict for {class}"))?,
                );
            }
            for kill in array(row, "fired_kill_gates")? {
                let key = kill.as_str().ok_or("invalid kill gate")?;
                if !bets.bets.iter().any(|b| {
                    b.per_class
                        && b.deciding_gates.iter().any(|g| g == gate)
                        && b.kill_gates.iter().any(|k| k == key)
                }) || obs.fired_kill_gates.iter().any(|k| k == key)
                {
                    return Err(format!("unknown or duplicate kill gate {key} for {class}"));
                }
                obs.fired_kill_gates.push(key.to_owned());
            }
            let quantities = array(row, "quantities")?;
            if status == GateStatus::NotRun {
                if !quantities.is_empty()
                    || obs.tenfold_verdict.is_some()
                    || !obs.fired_kill_gates.is_empty()
                    || obs.advantage_not_established
                {
                    return Err(format!("not-run stratum {class} carries a result"));
                }
            } else if gate != "GATE-TENFOLD-13" && obs.tenfold_verdict.is_none() {
                return Err(format!("missing ten-fold verdict for {class}"));
            }
            self.classes.insert(class.to_owned(), obs);
            for quantity in quantities {
                self.quantity(bets, gate, Some(class), quantity, true)?;
            }
        }
        Ok(())
    }

    fn finish(
        &mut self,
        root: &Path,
        gate: &str,
        part: &GatePartRecord,
        bets: &BetRegister,
    ) -> Result<(), String> {
        if self.failed != (part.status == GateStatus::Fail) {
            return Err("gate status disagrees with receipt".to_owned());
        }
        if tournament(gate) {
            let bytes = verified(root, report_token(&part.measured)?, "report")?;
            canonical(&bytes, |doc| self.report(doc, gate, &part.milestone, bets))?;
        }
        if gate == "GATE-PROG-SCHEDULE"
            && self
                .aggregate
                .contains_key("qualifying_schedule_overrun_weeks")
            && let (Some(t), Some(bq)) = (
                self.aggregate.get("elapsed_weeks"),
                self.aggregate.get("qualifying_blocked_weeks"),
            )
        {
            self.schedule = Some(ScheduleReading {
                elapsed_weeks: t.clone(),
                qualifying_blocked_weeks: bq.clone(),
                non_qualifying_blocked_weeks: self
                    .aggregate
                    .get("non_qualifying_blocked_weeks")
                    .cloned()
                    .unwrap_or_default(),
                slip_causes: String::new(),
            });
        }
        Ok(())
    }

    // Readers retain every valid reading so a fired clause still wins. The
    // writer, in contrast, must refuse an incomplete set before its first write.
    fn require_complete(&self, gate: &str, bets: &BetRegister) -> Result<(), String> {
        for bet in &bets.bets {
            for cl in &bet.falsifier {
                if cl.source != gate || cl.whole_bet_due.is_some() {
                    continue;
                }
                let missing = || format!("{} needs {} at {gate}", bet.id, cl.quantity);
                if bet.per_class {
                    if self.classes.is_empty() {
                        return Err(format!("{} per class", missing()));
                    }
                    for (name, obs) in &self.classes {
                        if obs.status != Some(GateStatus::NotRun)
                            && !obs.measured_values.contains_key(&cl.quantity)
                        {
                            return Err(format!("{} for {name}", missing()));
                        }
                    }
                } else if !self.aggregate.contains_key(&cl.quantity) {
                    return Err(missing());
                }
            }
        }
        Ok(())
    }
}

/// Check the recorder's already authenticated member bytes before committing a part.
pub fn check_recording<'a>(
    root: &Path,
    gate: &str,
    part: &GatePartRecord,
    members: impl Iterator<Item = &'a [u8]>,
) -> Result<(), String> {
    let bets = registry(root)?;
    if !bets
        .bets
        .iter()
        .any(|bet| bet.falsifier.iter().any(|cl| cl.source == gate))
    {
        return Ok(());
    }
    let mut readings = Readings::default();
    for bytes in members {
        canonical(bytes, |doc| readings.member(doc, gate, &bets))?;
    }
    readings.finish(root, gate, part, &bets)?;
    readings.require_complete(gate, &bets)
}

fn load(
    root: &Path,
    gate: &str,
    part: &GatePartRecord,
    bets: &BetRegister,
) -> Result<Readings, String> {
    let hex = part.receipt.strip_prefix("b3:").unwrap_or(&part.receipt);
    let bytes = verified(root, hex, "receipt")?;
    let mut readings = Readings::default();
    canonical(&bytes, |doc| {
        if field(doc, "schema")? != "frob.gauntlet.receipt-set/1" {
            return readings.member(doc, gate, bets);
        }
        let members = array(doc, "members")?;
        if field(doc, "gate")? != gate || field(doc, "part")? != part.milestone || members.len() < 2
        {
            return Err("invalid receipt set for gate and milestone".to_owned());
        }
        for member in members {
            let bytes = verified(
                root,
                member.as_str().ok_or("invalid receipt set member")?,
                "receipt",
            )?;
            canonical(&bytes, |m| readings.member(m, gate, bets))?;
        }
        Ok(())
    })?;
    readings.finish(root, gate, part, bets)?;
    Ok(readings)
}

impl GatePartRecord {
    pub(super) fn clear_readings(&mut self, error: String) {
        self.measured_values.clear();
        self.class_observations.clear();
        self.tenfold_verdict = None;
        self.advantage_not_established = false;
        self.schedule = None;
        self.evidence_error = Some(error);
    }
}

impl GateSnapshot {
    /// Resolve cited on-disk observations atomically per part, even on a reread
    /// after tampering. No failed member can leave an earlier reading in place.
    pub fn resolve_receipts(&mut self, root: &Path, bets: &BetRegister) {
        for (gate, row) in &mut self.gates {
            if !bets.bets.iter().any(|b| {
                b.deciding_gates.contains(gate)
                    || b.falsifier
                        .iter()
                        .any(|cl| cl.validity_gate.as_ref() == Some(gate))
            }) {
                continue;
            }
            for part in &mut row.parts {
                if !matches!(part.status, GateStatus::Pass | GateStatus::Fail) {
                    continue;
                }
                if part.receipt.is_empty() {
                    part.clear_readings(format!("{gate}: missing receipt"));
                    continue;
                }
                match load(root, gate, part, bets) {
                    Ok(values) => {
                        // The recorder checks every due control. A reader must
                        // still see a catch for this gate in this receipt set.
                        if gate != "GATE-PROG-SCHEDULE" {
                            part.controls_caught = Some(
                                row.controls.iter().any(|id| values.caught.contains(id))
                                    && !row.controls.iter().any(|id| values.missed.contains(id)),
                            );
                        }
                        part.measured_values = values.aggregate;
                        part.class_observations = values.classes;
                        part.schedule = values.schedule;
                        part.evidence_error = None;
                    }
                    Err(e) => part.clear_readings(format!("{gate}: {e}")),
                }
            }
        }
    }
}
