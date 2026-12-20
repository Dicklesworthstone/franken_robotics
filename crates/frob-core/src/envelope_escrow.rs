//! Coordination-free Escrow Bounded-Counter CRDT (§8.12 / §13.3 CALM) and
//! keyed-`fs-blake3` Attenuated Macaroon Envelope Tokens (§11.8) for distributed
//! E0/E1/E2/E3 compute-envelope accounting (`RCB-16`, Lever M15).
//!
//! Enforces `AGENTS.md` Rules 4–5 and `KNOWN_DRIFTS.md` Convention 14:
//! - Strict refusal precedence: `FROB-REF-704` (campaign without approved envelope) ->
//!   `FROB-REF-761` (demand above class/scope limit, launcher-vs-`--envelope-scope`
//!   contradiction, expired/widened/forged Macaroon, or depleted local escrow shard) ->
//!   `FROB-REF-701` (session budget exceeded).
//! - Exact escrow conservation invariant across hosts:
//!   `sum_i(remaining_i) + sum_i(consumed_i) == B_approved`, with `remaining_i >= 0`.
//! - Monotone Macaroon attenuation via chained `fs_blake3::hash_keyed` tags (zero new
//!   third-party crates per `L-5.third-party`): delegates can only tighten bounds, never widen.
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe` code; zero `serde`.

// Functions return frob-core's public `Refusal` envelope (248 bytes) unboxed, matching frob-core's other modules.
#![allow(clippy::result_large_err)]

use std::collections::BTreeMap;
use std::fmt;

use crate::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
use crate::registry::toml::{self, Table, Value as TomlValue};

/// Expected schema header of `registries/compute_envelope.toml`.
pub const COMPUTE_ENVELOPE_SCHEMA: &str = "frob.compute_envelope/1";

/// Envelope operating mode for fallback observability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EscrowMode {
    /// Coordination-free local shards with explicit peer transfer.
    DistributedEscrow,
    /// Conservative single-host lock-file meter fallback.
    SingleHostFallback,
}

impl EscrowMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DistributedEscrow => "distributed-escrow",
            Self::SingleHostFallback => "single-host-fallback",
        }
    }
}

/// Ordered compute envelope classes (`E0 < E1 < E2 < E3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EnvelopeClass {
    E0 = 0,
    E1 = 1,
    E2 = 2,
    E3 = 3,
}

impl EnvelopeClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::E0 => "E0",
            Self::E1 => "E1",
            Self::E2 => "E2",
            Self::E3 => "E3",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "E0" => Some(Self::E0),
            "E1" => Some(Self::E1),
            "E2" => Some(Self::E2),
            "E3" => Some(Self::E3),
            _ => None,
        }
    }
}

impl fmt::Display for EnvelopeClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Resource ceiling vector in exact integer units (milli-device-hours = 0.001 dev-h).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EnvelopeLimits {
    pub mem_gib: u64,
    pub cores: u32,
    pub wall_s_per_run: u64,
    pub devices: u32,
    /// Cumulative device-hour cap in milli-device-hours (1_000 = 1.000 device-hour).
    pub device_hours_milli: u64,
}

impl EnvelopeLimits {
    /// Fail-closed default E0 limits (`AGENTS.md` Rule 4): 16 GiB, 8 cores, 1 hour, 1 device.
    #[must_use]
    pub const fn e0_default() -> Self {
        Self {
            mem_gib: 16,
            cores: 8,
            wall_s_per_run: 3600,
            devices: 1,
            device_hours_milli: 1_000,
        }
    }

    /// Returns `true` iff every component of `self` is `<=` the corresponding bound in `ceiling`.
    #[must_use]
    pub const fn fits_within(&self, ceiling: &Self) -> bool {
        self.mem_gib <= ceiling.mem_gib
            && self.cores <= ceiling.cores
            && self.wall_s_per_run <= ceiling.wall_s_per_run
            && self.devices <= ceiling.devices
            && self.device_hours_milli <= ceiling.device_hours_milli
    }

    /// Returns the first crossed resource field name, observed value, ceiling, and unit.
    #[must_use]
    pub fn first_violation(
        &self,
        ceiling: &Self,
    ) -> Option<(&'static str, u64, u64, &'static str)> {
        if self.mem_gib > ceiling.mem_gib {
            return Some(("mem_gib", self.mem_gib, ceiling.mem_gib, "GiB"));
        }
        if self.cores > ceiling.cores {
            return Some((
                "cores",
                u64::from(self.cores),
                u64::from(ceiling.cores),
                "cores",
            ));
        }
        if self.devices > ceiling.devices {
            return Some((
                "devices",
                u64::from(self.devices),
                u64::from(ceiling.devices),
                "devices",
            ));
        }
        if self.wall_s_per_run > ceiling.wall_s_per_run {
            return Some((
                "wall_s_per_run",
                self.wall_s_per_run,
                ceiling.wall_s_per_run,
                "s",
            ));
        }
        if self.device_hours_milli > ceiling.device_hours_milli {
            return Some((
                "device_hours_milli",
                self.device_hours_milli,
                ceiling.device_hours_milli,
                "milli-device-hours",
            ));
        }
        None
    }
}

/// Errors produced when loading `registries/compute_envelope.toml` or verifying invariants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EscrowError {
    TomlParse(String),
    InvalidSchema {
        observed: String,
    },
    InvalidField {
        field: String,
        reason: String,
    },
    UnknownHost {
        host: String,
    },
    InsufficientEscrow {
        host: String,
        requested: u64,
        available: u64,
    },
    ConservationViolation {
        expected: u64,
        observed: u64,
    },
}

impl fmt::Display for EscrowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TomlParse(msg) => write!(f, "compute_envelope TOML parse error: {msg}"),
            Self::InvalidSchema { observed } => write!(
                f,
                "unexpected compute_envelope schema `{observed}`, expected `{COMPUTE_ENVELOPE_SCHEMA}`"
            ),
            Self::InvalidField { field, reason } => {
                write!(f, "invalid compute_envelope field `{field}`: {reason}")
            }
            Self::UnknownHost { host } => write!(f, "unknown escrow host `{host}`"),
            Self::InsufficientEscrow {
                host,
                requested,
                available,
            } => write!(
                f,
                "host `{host}` escrow depleted: requested {requested} > available {available}"
            ),
            Self::ConservationViolation { expected, observed } => write!(
                f,
                "escrow conservation violated: sum(remaining)+sum(consumed)={observed} != {expected}"
            ),
        }
    }
}

impl std::error::Error for EscrowError {}

/// One parsed `[class.<E*>]` entry from `registries/compute_envelope.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassPolicyRow {
    pub class: EnvelopeClass,
    pub limits: EnvelopeLimits,
    pub approved: bool,
    pub reference: String,
}

/// One parsed `[[request]]` entry from `registries/compute_envelope.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestApprovalRow {
    pub id: String,
    pub class: EnvelopeClass,
    pub admits: Vec<String>,
    pub limits: EnvelopeLimits,
    pub approved: bool,
    pub approved_by: String,
    pub not_approved_fallback: String,
    pub date: String,
    pub expires: String,
    pub ceiling: String,
    pub kill_rule: String,
    /// Narrow ratification of a named pilot. Never an unmetered approval.
    pub metered_pilot: Option<String>,
}

/// Parsed `registries/compute_envelope.toml` policy (`frob.compute_envelope/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputeEnvelopePolicy {
    pub in_force: EnvelopeClass,
    pub classes: BTreeMap<EnvelopeClass, ClassPolicyRow>,
    pub requests: Vec<RequestApprovalRow>,
}

impl ComputeEnvelopePolicy {
    /// Parse `registries/compute_envelope.toml` strictly via `frob-core`'s TOML-subset reader.
    pub fn parse_toml(input: &str) -> Result<Self, EscrowError> {
        let root =
            toml::parse(input.as_bytes()).map_err(|e| EscrowError::TomlParse(e.to_string()))?;
        let schema = table_req_str(&root, "schema")?;
        if schema != COMPUTE_ENVELOPE_SCHEMA {
            return Err(EscrowError::InvalidSchema {
                observed: schema.to_owned(),
            });
        }
        let in_force_s = table_req_str(&root, "in_force")?;
        let in_force =
            EnvelopeClass::parse(in_force_s).ok_or_else(|| EscrowError::InvalidField {
                field: "in_force".into(),
                reason: format!("unknown class `{in_force_s}`"),
            })?;

        let mut classes = BTreeMap::new();
        if let Some(TomlValue::Table(cls_tbl)) = root.get("class") {
            for (k, spanned) in cls_tbl.iter() {
                let cls = EnvelopeClass::parse(k).ok_or_else(|| EscrowError::InvalidField {
                    field: format!("class.{k}"),
                    reason: "unknown envelope class".into(),
                })?;
                let row_tbl =
                    spanned
                        .value
                        .as_table()
                        .ok_or_else(|| EscrowError::InvalidField {
                            field: format!("class.{k}"),
                            reason: "must be a table".into(),
                        })?;
                let lim_tbl = row_tbl
                    .get("limits")
                    .and_then(TomlValue::as_table)
                    .ok_or_else(|| EscrowError::InvalidField {
                        field: format!("class.{k}.limits"),
                        reason: "missing inline limits table".into(),
                    })?;
                let limits = parse_limits_table(lim_tbl, &format!("class.{k}.limits"))?;
                let state = table_req_str(row_tbl, "state")?;
                let reference = row_tbl
                    .get("reference")
                    .and_then(TomlValue::as_str)
                    .unwrap_or("")
                    .to_owned();
                classes.insert(
                    cls,
                    ClassPolicyRow {
                        class: cls,
                        limits,
                        approved: matches!(state, "approved" | "amended"),
                        reference,
                    },
                );
            }
        }

        let mut requests = Vec::new();
        if let Some(TomlValue::Array(req_arr)) = root.get("request") {
            for (idx, item) in req_arr.iter().enumerate() {
                let row_tbl = item
                    .value
                    .as_table()
                    .ok_or_else(|| EscrowError::InvalidField {
                        field: format!("request[{idx}]"),
                        reason: "must be a table".into(),
                    })?;
                let id = table_req_str(row_tbl, "id")?.to_owned();
                let cls_s = table_req_str(row_tbl, "class")?;
                let cls = EnvelopeClass::parse(cls_s).ok_or_else(|| EscrowError::InvalidField {
                    field: format!("request[{idx}].class"),
                    reason: format!("unknown class `{cls_s}`"),
                })?;
                let lim_tbl = row_tbl
                    .get("limits")
                    .and_then(TomlValue::as_table)
                    .ok_or_else(|| EscrowError::InvalidField {
                        field: format!("request[{idx}].limits"),
                        reason: "missing inline limits table".into(),
                    })?;
                let limits = parse_limits_table(lim_tbl, &format!("request[{idx}].limits"))?;
                let status = table_req_str(row_tbl, "status")?;
                let approved_by = row_tbl
                    .get("approved_by")
                    .and_then(TomlValue::as_str)
                    .unwrap_or("")
                    .to_owned();
                let fallback = row_tbl
                    .get("not_approved_fallback")
                    .and_then(TomlValue::as_str)
                    .unwrap_or("")
                    .to_owned();
                let mut admits = Vec::new();
                if let Some(TomlValue::Array(adm_arr)) = row_tbl.get("admits") {
                    for a in adm_arr {
                        if let Some(s) = a.value.as_str() {
                            admits.push(s.to_owned());
                        }
                    }
                }
                let class_approved = classes.get(&cls).is_some_and(|c| c.approved);
                let get = |key| {
                    row_tbl
                        .get(key)
                        .and_then(TomlValue::as_str)
                        .unwrap_or("")
                        .to_owned()
                };
                let pilot = get("metered_pilot");
                let metered_pilot =
                    (!pilot.is_empty() && status == "amended" && !approved_by.trim().is_empty())
                        .then_some(pilot);
                let approved = matches!(status, "approved" | "amended")
                    && !approved_by.trim().is_empty()
                    && class_approved
                    && metered_pilot.is_none();
                requests.push(RequestApprovalRow {
                    id,
                    class: cls,
                    admits,
                    limits,
                    approved,
                    approved_by,
                    not_approved_fallback: fallback,
                    date: get("date"),
                    expires: get("expires"),
                    ceiling: get("ceiling"),
                    kill_rule: get("kill_rule"),
                    metered_pilot,
                });
            }
        }

        Ok(Self {
            in_force,
            classes,
            requests,
        })
    }

    /// Lookup an approved `[[request]]` row admitting `scope`.
    #[must_use]
    pub fn approved_row_for_scope(&self, scope: &str) -> Option<&RequestApprovalRow> {
        self.requests
            .iter()
            .find(|r| r.approved && r.admits.iter().any(|a| a == scope))
    }

    /// Return the effective class and limits in force for `scope` (fail-closed E0).
    #[must_use]
    pub fn effective_envelope_for_scope(
        &self,
        scope: &str,
    ) -> (EnvelopeClass, EnvelopeLimits, bool) {
        if let Some(row) = self.approved_row_for_scope(scope) {
            return (row.class, row.limits, true);
        }
        let e0_limits = self
            .classes
            .get(&EnvelopeClass::E0)
            .map_or_else(EnvelopeLimits::e0_default, |c| c.limits);
        (EnvelopeClass::E0, e0_limits, false)
    }
}

fn table_req_str<'a>(tbl: &'a Table, key: &str) -> Result<&'a str, EscrowError> {
    tbl.get(key)
        .and_then(TomlValue::as_str)
        .ok_or_else(|| EscrowError::InvalidField {
            field: key.to_owned(),
            reason: "missing string field".into(),
        })
}

fn parse_limits_table(tbl: &Table, prefix: &str) -> Result<EnvelopeLimits, EscrowError> {
    let mem_gib = req_nonneg_u64(tbl, "mem_gib", prefix)?;
    let cores = u32::try_from(req_nonneg_u64(tbl, "cores", prefix)?).map_err(|_| {
        EscrowError::InvalidField {
            field: format!("{prefix}.cores"),
            reason: "exceeds u32".into(),
        }
    })?;
    let wall_s_per_run = req_nonneg_u64(tbl, "wall_s_per_run", prefix)?;
    let devices = u32::try_from(req_nonneg_u64(tbl, "devices", prefix)?).map_err(|_| {
        EscrowError::InvalidField {
            field: format!("{prefix}.devices"),
            reason: "exceeds u32".into(),
        }
    })?;
    let device_hours_milli = match tbl.get("device_hours").and_then(TomlValue::as_int) {
        Some(dh) if dh >= 0 => u64::try_from(dh).unwrap_or(0).saturating_mul(1_000),
        Some(_) => {
            return Err(EscrowError::InvalidField {
                field: format!("{prefix}.device_hours"),
                reason: "must be non-negative".into(),
            });
        }
        None => {
            // Derive exact milli-device-hours ceiling from wall_s_per_run * devices when omitted (e.g. E0).
            wall_s_per_run
                .saturating_mul(u64::from(devices))
                .saturating_mul(1_000)
                / 3600
        }
    };
    Ok(EnvelopeLimits {
        mem_gib,
        cores,
        wall_s_per_run,
        devices,
        device_hours_milli,
    })
}

fn req_nonneg_u64(tbl: &Table, key: &str, prefix: &str) -> Result<u64, EscrowError> {
    let raw =
        tbl.get(key)
            .and_then(TomlValue::as_int)
            .ok_or_else(|| EscrowError::InvalidField {
                field: format!("{prefix}.{key}"),
                reason: "missing integer field".into(),
            })?;
    u64::try_from(raw).map_err(|_| EscrowError::InvalidField {
        field: format!("{prefix}.{key}"),
        reason: "must be non-negative".into(),
    })
}

// ---------------------------------------------------------------------------
// Coordination-Free Escrow Bounded-Counter CRDT (§8.12 / §13.3 CALM)
// ---------------------------------------------------------------------------

/// Per-host shard of a Bounded-Counter Escrow CRDT.
///
/// Local consumption is coordination-free (`CALM` monotone) whenever `demand <= local_remaining()`.
/// Transfers between shards are tracked as monotonically non-decreasing `sent` and `received`
/// counters so CRDT lattice merges are associative, commutative, and idempotent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscrowShard {
    pub host_id: String,
    pub initial_allocation: u64,
    pub consumed: u64,
    pub sent: BTreeMap<String, u64>,
    pub received: BTreeMap<String, u64>,
}

impl EscrowShard {
    #[must_use]
    pub fn new(host_id: impl Into<String>, initial_allocation: u64) -> Self {
        Self {
            host_id: host_id.into(),
            initial_allocation,
            consumed: 0,
            sent: BTreeMap::new(),
            received: BTreeMap::new(),
        }
    }

    /// Exact local spendable rights: `initial + sum(received) - sum(sent) - consumed`.
    #[must_use]
    pub fn local_remaining(&self) -> u64 {
        let total_in: u64 = self.received.values().copied().sum();
        let total_out: u64 = self.sent.values().copied().sum();
        self.initial_allocation
            .saturating_add(total_in)
            .saturating_sub(total_out)
            .saturating_sub(self.consumed)
    }

    /// Coordination-free local admission check + debit (`CALM`).
    ///
    /// Returns `Ok(remaining_after)` on success or a structured `FROB-REF-761` refusal if
    /// local shard rights are exhausted (never allowing local overspend).
    pub fn consume_or_refuse_761(
        &mut self,
        scope: &str,
        demand_milli: u64,
    ) -> Result<u64, Refusal> {
        let avail = self.local_remaining();
        if demand_milli > avail {
            return Err(refusal_761(
                "/budget/device_hours",
                format!("{demand_milli} (host {} shard)", self.host_id),
                format!("{avail} remaining on shard for scope `{scope}`"),
                "milli-device-hours",
                "request an escrow transfer from a peer host shard or reduce job horizon",
            ));
        }
        self.consumed = self.consumed.saturating_add(demand_milli);
        Ok(self.local_remaining())
    }

    /// Monotone CRDT lattice join (point-wise max over `consumed`, `sent`, `received`).
    /// Associative, commutative, and idempotent.
    pub fn merge_replica(&mut self, other: &Self) {
        if other.host_id != self.host_id {
            return;
        }
        if other.consumed > self.consumed {
            self.consumed = other.consumed;
        }
        for (peer, &amt) in &other.sent {
            let entry = self.sent.entry(peer.clone()).or_insert(0);
            if amt > *entry {
                *entry = amt;
            }
        }
        for (peer, &amt) in &other.received {
            let entry = self.received.entry(peer.clone()).or_insert(0);
            if amt > *entry {
                *entry = amt;
            }
        }
    }
}

/// Multi-host Escrow CRDT cluster maintaining `sum(remaining) + sum(consumed) == total_approved`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscrowFleet {
    pub scope: String,
    pub total_approved_milli: u64,
    pub mode: EscrowMode,
    pub shards: BTreeMap<String, EscrowShard>,
}

impl EscrowFleet {
    /// Partition `total_approved_milli` across `hosts` deterministically with zero remainder loss.
    pub fn new_uniform(
        scope: impl Into<String>,
        total_approved_milli: u64,
        hosts: &[&str],
    ) -> Result<Self, EscrowError> {
        if hosts.is_empty() {
            return Err(EscrowError::InvalidField {
                field: "hosts".into(),
                reason: "at least one host shard is required".into(),
            });
        }
        let mut sorted_hosts: Vec<&str> = hosts.to_vec();
        sorted_hosts.sort_unstable();
        sorted_hosts.dedup();
        let n = u64::try_from(sorted_hosts.len()).unwrap_or(1);
        let base = total_approved_milli / n;
        let rem = total_approved_milli % n;

        let mut shards = BTreeMap::new();
        for (idx, h) in sorted_hosts.into_iter().enumerate() {
            let extra = u64::from(u64::try_from(idx).unwrap_or(u64::MAX) < rem);
            shards.insert(h.to_owned(), EscrowShard::new(h, base + extra));
        }
        let fleet = Self {
            scope: scope.into(),
            total_approved_milli,
            mode: if shards.len() == 1 {
                EscrowMode::SingleHostFallback
            } else {
                EscrowMode::DistributedEscrow
            },
            shards,
        };
        fleet.verify_conservation()?;
        Ok(fleet)
    }

    /// Transfer `delta_milli` escrow rights from `donor` to `recipient`, preserving global conservation.
    pub fn transfer(
        &mut self,
        donor: &str,
        recipient: &str,
        delta_milli: u64,
    ) -> Result<(), EscrowError> {
        if !self.shards.contains_key(donor) {
            return Err(EscrowError::UnknownHost {
                host: donor.to_owned(),
            });
        }
        if !self.shards.contains_key(recipient) {
            return Err(EscrowError::UnknownHost {
                host: recipient.to_owned(),
            });
        }
        if donor == recipient || delta_milli == 0 {
            return Ok(());
        }
        let avail = match self.shards.get(donor) {
            Some(shard) => shard.local_remaining(),
            None => {
                return Err(EscrowError::UnknownHost {
                    host: donor.to_owned(),
                });
            }
        };
        if delta_milli > avail {
            return Err(EscrowError::InsufficientEscrow {
                host: donor.to_owned(),
                requested: delta_milli,
                available: avail,
            });
        }
        if let Some(d_shard) = self.shards.get_mut(donor) {
            *d_shard.sent.entry(recipient.to_owned()).or_insert(0) += delta_milli;
        }
        if let Some(r_shard) = self.shards.get_mut(recipient) {
            *r_shard.received.entry(donor.to_owned()).or_insert(0) += delta_milli;
        }
        self.verify_conservation()
    }

    /// Consume `demand_milli` locally on `host` (zero coordination) or refuse `FROB-REF-761`.
    pub fn consume_local_or_refuse_761(
        &mut self,
        host: &str,
        demand_milli: u64,
    ) -> Result<u64, Refusal> {
        let scope = self.scope.clone();
        let Some(shard) = self.shards.get_mut(host) else {
            return Err(refusal_761(
                "/envelope_scope",
                format!("unknown host `{host}`"),
                "registered escrow host shard",
                "host",
                "submit on a host registered in the escrow shard map",
            ));
        };
        shard.consume_or_refuse_761(&scope, demand_milli)
    }

    #[must_use]
    pub fn total_consumed(&self) -> u64 {
        self.shards.values().map(|s| s.consumed).sum()
    }

    #[must_use]
    pub fn total_remaining(&self) -> u64 {
        self.shards.values().map(EscrowShard::local_remaining).sum()
    }

    /// Verify exact global conservation: `sum(remaining) + sum(consumed) == total_approved_milli`.
    pub fn verify_conservation(&self) -> Result<(), EscrowError> {
        let observed = self.total_remaining().saturating_add(self.total_consumed());
        if observed != self.total_approved_milli {
            return Err(EscrowError::ConservationViolation {
                expected: self.total_approved_milli,
                observed,
            });
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Keyed-fs-blake3 Attenuated Macaroon Envelope Tokens (§11.8)
// ---------------------------------------------------------------------------

/// A single monotone narrowing caveat appended to a [`MacaroonScopeToken`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacaroonCaveat {
    MaxClass(EnvelopeClass),
    MaxMemGib(u64),
    MaxCores(u32),
    MaxWallS(u64),
    MaxDevices(u32),
    MaxDeviceHoursMilli(u64),
    ExpiresAtUnixS(u64),
    RestrictScopePrefix(String),
}

impl MacaroonCaveat {
    fn encode_canonical(&self) -> String {
        match self {
            Self::MaxClass(c) => format!("caveat:max_class={}", c.as_str()),
            Self::MaxMemGib(v) => format!("caveat:max_mem_gib={v}"),
            Self::MaxCores(v) => format!("caveat:max_cores={v}"),
            Self::MaxWallS(v) => format!("caveat:max_wall_s={v}"),
            Self::MaxDevices(v) => format!("caveat:max_devices={v}"),
            Self::MaxDeviceHoursMilli(v) => format!("caveat:max_device_hours_milli={v}"),
            Self::ExpiresAtUnixS(v) => format!("caveat:expires_unix_s={v}"),
            Self::RestrictScopePrefix(p) => format!("caveat:scope_prefix={p}"),
        }
    }
}

/// Effective narrowed bounds derived by folding a Macaroon's root grant and caveats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveMacaroonBounds {
    pub scope: String,
    pub scope_prefix: String,
    pub class: EnvelopeClass,
    pub limits: EnvelopeLimits,
    pub expires_unix_s: u64,
}

/// Keyed-`fs-blake3` chained Attenuated Macaroon binding an approved envelope scope.
///
/// Holders can call [`Self::attenuate`] without knowing the authority's root key to derive
/// strictly narrower child tokens. Any attempt to widen class, limits, expiry, or scope
/// prefix is refused with `FROB-REF-761` at both attenuation and verification time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacaroonScopeToken {
    pub token_id: String,
    pub scope: String,
    pub class: EnvelopeClass,
    pub limits: EnvelopeLimits,
    pub expires_unix_s: u64,
    pub caveats: Vec<MacaroonCaveat>,
    pub tag: [u8; 32],
}

impl MacaroonScopeToken {
    /// Mint a root Macaroon token under the authority's 32-byte keyed-BLAKE3 root secret.
    #[must_use]
    pub fn mint(
        root_key: &fs_blake3::Key,
        token_id: impl Into<String>,
        scope: impl Into<String>,
        class: EnvelopeClass,
        limits: EnvelopeLimits,
        expires_unix_s: u64,
    ) -> Self {
        let token_id = token_id.into();
        let scope = scope.into();
        let payload = canonical_root_payload(&token_id, &scope, class, limits, expires_unix_s);
        let tag = *fs_blake3::hash_keyed(root_key, payload.as_bytes()).as_bytes();
        Self {
            token_id,
            scope,
            class,
            limits,
            expires_unix_s,
            caveats: Vec::new(),
            tag,
        }
    }

    /// Derive a strictly narrower child Macaroon without possessing `root_key`.
    ///
    /// Refuses with `FROB-REF-761` if `caveat` attempts to widen ANY current effective bound.
    pub fn attenuate(&self, caveat: MacaroonCaveat) -> Result<Self, Refusal> {
        let current = self.fold_bounds_checked()?;
        apply_caveat_monotone(&current, &caveat)?;
        let prev_key = fs_blake3::Key::from_bytes(self.tag);
        let encoded = caveat.encode_canonical();
        let next_tag = *fs_blake3::hash_keyed(&prev_key, encoded.as_bytes()).as_bytes();
        let mut next_caveats = self.caveats.clone();
        next_caveats.push(caveat);
        Ok(Self {
            token_id: self.token_id.clone(),
            scope: self.scope.clone(),
            class: self.class,
            limits: self.limits,
            expires_unix_s: self.expires_unix_s,
            caveats: next_caveats,
            tag: next_tag,
        })
    }

    /// Verify cryptographic keyed-BLAKE3 chain, strict monotonicity of all caveats,
    /// expiry timestamp (`now_unix_s <= effective_expires`), and scope binding.
    pub fn verify(
        &self,
        root_key: &fs_blake3::Key,
        expected_scope: &str,
        now_unix_s: u64,
    ) -> Result<EffectiveMacaroonBounds, Refusal> {
        // 1. Recompute full keyed-BLAKE3 chain from root_key.
        let payload = canonical_root_payload(
            &self.token_id,
            &self.scope,
            self.class,
            self.limits,
            self.expires_unix_s,
        );
        let mut acc_tag = *fs_blake3::hash_keyed(root_key, payload.as_bytes()).as_bytes();
        for cav in &self.caveats {
            let k = fs_blake3::Key::from_bytes(acc_tag);
            acc_tag = *fs_blake3::hash_keyed(&k, cav.encode_canonical().as_bytes()).as_bytes();
        }
        if !ct_eq_32(&acc_tag, &self.tag) {
            return Err(refusal_761(
                "/envelope_scope",
                "forged or tampered macaroon tag",
                "valid keyed-blake3 macaroon chain",
                "macaroon",
                "obtain an untampered envelope macaroon minted by the authority",
            ));
        }

        // 2. Fold caveats checking strict monotonicity (rejects any widened caveat).
        let eff = self.fold_bounds_checked()?;

        // 3. Enforce expiry.
        if now_unix_s > eff.expires_unix_s {
            return Err(refusal_761(
                "/envelope_scope",
                format!("now_unix_s={now_unix_s}"),
                format!("<= expires_unix_s={}", eff.expires_unix_s),
                "unix_s",
                "request a freshly minted envelope macaroon or run under E0",
            ));
        }

        // 4. Enforce scope match and narrowed prefix.
        if eff.scope != expected_scope || !expected_scope.starts_with(&eff.scope_prefix) {
            return Err(refusal_761(
                "/envelope_scope",
                expected_scope.to_owned(),
                format!("scope `{}` with prefix `{}`", eff.scope, eff.scope_prefix),
                "scope",
                "cite the exact scope bound in the macaroon token",
            ));
        }

        Ok(eff)
    }

    fn fold_bounds_checked(&self) -> Result<EffectiveMacaroonBounds, Refusal> {
        let mut eff = EffectiveMacaroonBounds {
            scope: self.scope.clone(),
            scope_prefix: self.scope.clone(),
            class: self.class,
            limits: self.limits,
            expires_unix_s: self.expires_unix_s,
        };
        for cav in &self.caveats {
            eff = apply_caveat_monotone(&eff, cav)?;
        }
        Ok(eff)
    }
}

fn canonical_root_payload(
    token_id: &str,
    scope: &str,
    class: EnvelopeClass,
    limits: EnvelopeLimits,
    expires_unix_s: u64,
) -> String {
    format!(
        "frob.macaroon/1|id_len={}|id={token_id}|scope_len={}|scope={scope}|class={}|mem={}|cores={}|wall={}|dev={}|dhm={}|exp={expires_unix_s}",
        token_id.len(),
        scope.len(),
        class.as_str(),
        limits.mem_gib,
        limits.cores,
        limits.wall_s_per_run,
        limits.devices,
        limits.device_hours_milli,
    )
}

fn apply_caveat_monotone(
    cur: &EffectiveMacaroonBounds,
    cav: &MacaroonCaveat,
) -> Result<EffectiveMacaroonBounds, Refusal> {
    let mut next = cur.clone();
    match cav {
        MacaroonCaveat::MaxClass(c) => {
            if *c > cur.class {
                return Err(refusal_761(
                    "/envelope_scope",
                    format!("caveat widening class {} -> {}", cur.class, c),
                    format!("class <= {}", cur.class),
                    "class",
                    "macaroon caveats may only narrow envelope class, never widen",
                ));
            }
            next.class = *c;
        }
        MacaroonCaveat::MaxMemGib(v) => {
            if *v > cur.limits.mem_gib {
                return Err(refusal_761(
                    "/envelope_scope",
                    format!("caveat widening mem_gib {} -> {v}", cur.limits.mem_gib),
                    format!("<= {}", cur.limits.mem_gib),
                    "GiB",
                    "macaroon caveats may only narrow memory ceiling",
                ));
            }
            next.limits.mem_gib = *v;
        }
        MacaroonCaveat::MaxCores(v) => {
            if *v > cur.limits.cores {
                return Err(refusal_761(
                    "/envelope_scope",
                    format!("caveat widening cores {} -> {v}", cur.limits.cores),
                    format!("<= {}", cur.limits.cores),
                    "cores",
                    "macaroon caveats may only narrow core ceiling",
                ));
            }
            next.limits.cores = *v;
        }
        MacaroonCaveat::MaxWallS(v) => {
            if *v > cur.limits.wall_s_per_run {
                return Err(refusal_761(
                    "/envelope_scope",
                    format!(
                        "caveat widening wall_s {} -> {v}",
                        cur.limits.wall_s_per_run
                    ),
                    format!("<= {}", cur.limits.wall_s_per_run),
                    "s",
                    "macaroon caveats may only narrow wall-time ceiling",
                ));
            }
            next.limits.wall_s_per_run = *v;
        }
        MacaroonCaveat::MaxDevices(v) => {
            if *v > cur.limits.devices {
                return Err(refusal_761(
                    "/envelope_scope",
                    format!("caveat widening devices {} -> {v}", cur.limits.devices),
                    format!("<= {}", cur.limits.devices),
                    "devices",
                    "macaroon caveats may only narrow device ceiling",
                ));
            }
            next.limits.devices = *v;
        }
        MacaroonCaveat::MaxDeviceHoursMilli(v) => {
            if *v > cur.limits.device_hours_milli {
                return Err(refusal_761(
                    "/envelope_scope",
                    format!(
                        "caveat widening device_hours_milli {} -> {v}",
                        cur.limits.device_hours_milli
                    ),
                    format!("<= {}", cur.limits.device_hours_milli),
                    "milli-device-hours",
                    "macaroon caveats may only narrow cumulative device-hour budget",
                ));
            }
            next.limits.device_hours_milli = *v;
        }
        MacaroonCaveat::ExpiresAtUnixS(v) => {
            if *v > cur.expires_unix_s {
                return Err(refusal_761(
                    "/envelope_scope",
                    format!("caveat extending expiry {} -> {v}", cur.expires_unix_s),
                    format!("<= {}", cur.expires_unix_s),
                    "unix_s",
                    "macaroon caveats may only shorten token lifetime",
                ));
            }
            next.expires_unix_s = *v;
        }
        MacaroonCaveat::RestrictScopePrefix(pfx) => {
            if !pfx.starts_with(&cur.scope_prefix) || !cur.scope.starts_with(pfx.as_str()) {
                return Err(refusal_761(
                    "/envelope_scope",
                    format!("caveat widening/incompatible scope prefix `{pfx}`"),
                    format!(
                        "sub-prefix of `{}` matching `{}`",
                        cur.scope_prefix, cur.scope
                    ),
                    "scope",
                    "macaroon scope caveat must strictly match or narrow existing scope",
                ));
            }
            next.scope_prefix.clone_from(pfx);
        }
    }
    Ok(next)
}

#[inline]
fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

// ---------------------------------------------------------------------------
// Convention 14 Admission Pipeline: Strict Order 704 -> 761 -> 701
// ---------------------------------------------------------------------------

/// Scope inputs in Convention 14 resolution precedence order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeResolutionInputs {
    pub launcher_token_scope: Option<String>,
    pub cited_envelope_scope: Option<String>,
    pub verb_derived_scope: Option<String>,
}

/// Complete admission demand evaluated under Convention 14.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvelopeDemand {
    pub host_id: String,
    pub is_campaign: bool,
    pub scope_inputs: ScopeResolutionInputs,
    pub demand_limits: EnvelopeLimits,
    pub session_budget_remaining_milli: u64,
    pub now_unix_s: u64,
}

/// Successful admission receipt returned by [`admit_envelope_demand`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmissionReceipt {
    pub resolved_scope: String,
    pub effective_class: EnvelopeClass,
    pub debited_milli: u64,
    pub shard_remaining_milli: u64,
    pub escrow_mode: EscrowMode,
}

/// Resolve scope per Convention 14: launcher token -> cited `--envelope-scope` -> verb-derived -> `adhoc`.
/// Refuses with `FROB-REF-761` (`pointer = "/envelope_scope"`) when cited scope contradicts launcher token.
pub fn resolve_scope_c14(inputs: &ScopeResolutionInputs) -> Result<String, Refusal> {
    if let Some(tok) = &inputs.launcher_token_scope {
        if let Some(cited) = &inputs.cited_envelope_scope
            && cited != tok
        {
            let mut refusal = refusal_761(
                "/envelope_scope",
                cited.clone(),
                tok.clone(),
                "scope",
                "Drop the --envelope-scope citation so the launcher token applies",
            );
            refusal
                .repairs
                .push(Repair::new("Run under a launcher for the cited scope"));
            return Err(refusal);
        }
        return Ok(tok.clone());
    }
    if let Some(cited) = &inputs.cited_envelope_scope {
        return Ok(cited.clone());
    }
    if let Some(derived) = &inputs.verb_derived_scope {
        return Ok(derived.clone());
    }
    Ok("adhoc".to_owned())
}

/// Evaluate a job demand strictly enforcing Convention 14 refusal precedence:
/// `FROB-REF-704` (campaign without approved envelope) ->
/// `FROB-REF-761` (scope contradiction, Macaroon failure, limit violation, or escrow exhaustion) ->
/// `FROB-REF-701` (session budget exceeded, leaving escrow shard untouched on 701 refusal).
pub fn admit_envelope_demand(
    policy: &ComputeEnvelopePolicy,
    fleet: &mut EscrowFleet,
    demand: &EnvelopeDemand,
    macaroon: Option<(&MacaroonScopeToken, &fs_blake3::Key)>,
) -> Result<AdmissionReceipt, Refusal> {
    // Preliminary scope string for Step 1 (`704`) before contradiction check if needed;
    // note that a launcher-vs-cited contradiction with no approved campaign still honors 704 -> 761:
    // if launcher token is present, use launcher scope to test campaign approval first.
    let candidate_scope = demand
        .scope_inputs
        .launcher_token_scope
        .as_deref()
        .or(demand.scope_inputs.cited_envelope_scope.as_deref())
        .or(demand.scope_inputs.verb_derived_scope.as_deref())
        .unwrap_or("adhoc");

    let (mut eff_class, mut eff_limits, has_approved_row) =
        policy.effective_envelope_for_scope(candidate_scope);

    // Step 1 (Convention 14): FROB-REF-704 BEFORE 761 and 701.
    if demand.is_campaign && !has_approved_row {
        return Err(Refusal::new(
            RefusalCode::FrobRef704,
            format!(
                "campaign-class job for scope `{candidate_scope}` has no approved compute envelope"
            ),
            "/envelope_scope",
            candidate_scope.to_owned(),
            "approved [[request]] row in registries/compute_envelope.toml",
            "scope",
            RetryPolicy::AfterChange,
            vec![
                Repair::new("resubmit citing an approved --envelope-scope"),
                Repair::new(
                    "request owner approval in registries/compute_envelope.toml or run E0 fallback",
                ),
            ],
        ));
    }

    // Step 2a: Resolve scope & catch launcher-vs-cited contradiction (`FROB-REF-761`).
    let resolved_scope = resolve_scope_c14(&demand.scope_inputs)?;

    // Step 2b: Verify optional Attenuated Macaroon (`FROB-REF-761`) and intersect limits.
    if let Some((tok, root_key)) = macaroon {
        let mac_bounds = tok.verify(root_key, &resolved_scope, demand.now_unix_s)?;
        if mac_bounds.class < eff_class {
            eff_class = mac_bounds.class;
        }
        eff_limits = EnvelopeLimits {
            mem_gib: eff_limits.mem_gib.min(mac_bounds.limits.mem_gib),
            cores: eff_limits.cores.min(mac_bounds.limits.cores),
            wall_s_per_run: eff_limits
                .wall_s_per_run
                .min(mac_bounds.limits.wall_s_per_run),
            devices: eff_limits.devices.min(mac_bounds.limits.devices),
            device_hours_milli: eff_limits
                .device_hours_milli
                .min(mac_bounds.limits.device_hours_milli),
        };
    }

    // Step 2c: Enforce per-run & cumulative resource vector against effective limits (`FROB-REF-761`).
    if let Some((field, obs, req, unit)) = demand.demand_limits.first_violation(&eff_limits) {
        return Err(refusal_761(
            format!("/envelope/{field}"),
            obs.to_string(),
            format!("<= {req} (class {eff_class})"),
            unit,
            "reduce resource demand to fit the class in force or cite an approved higher envelope",
        ));
    }

    // Step 2d: Check escrow fleet scope binding and local shard capacity (`FROB-REF-761`)
    // WITHOUT debiting until Step 3 passes.
    if fleet.scope != resolved_scope {
        return Err(refusal_761(
            "/envelope_scope",
            resolved_scope,
            format!("escrow fleet bound to scope `{}`", fleet.scope),
            "scope",
            "debit the escrow fleet bound to the resolved envelope scope",
        ));
    }
    let demand_milli = demand.demand_limits.device_hours_milli;
    let Some(shard) = fleet.shards.get(&demand.host_id) else {
        return Err(refusal_761(
            "/envelope_scope",
            format!("unknown host `{}`", demand.host_id),
            "registered escrow host shard",
            "host",
            "run on a host registered in the escrow shard map",
        ));
    };
    let shard_avail = shard.local_remaining();
    if demand_milli > shard_avail {
        return Err(refusal_761(
            "/budget/device_hours",
            format!("{demand_milli} (host {} shard)", demand.host_id),
            format!("{shard_avail} remaining on shard for scope `{resolved_scope}`"),
            "milli-device-hours",
            "transfer escrow rights from a peer host shard or reduce job horizon",
        ));
    }

    // Step 3 (Convention 14): FROB-REF-701 session budget check AFTER 704 and 761.
    if demand_milli > demand.session_budget_remaining_milli {
        return Err(Refusal::new(
            RefusalCode::FrobRef701,
            "estimated demand exceeds remaining session budget",
            "/budget/device_hours",
            demand_milli.to_string(),
            demand.session_budget_remaining_milli.to_string(),
            "milli-device-hours",
            RetryPolicy::AfterChange,
            vec![Repair::new("raise session budget or reduce job size")],
        ));
    }

    // All three gates passed: commit coordination-free local debit on shard.
    let remaining_after = fleet.consume_local_or_refuse_761(&demand.host_id, demand_milli)?;
    Ok(AdmissionReceipt {
        resolved_scope,
        effective_class: eff_class,
        debited_milli: demand_milli,
        shard_remaining_milli: remaining_after,
        escrow_mode: fleet.mode,
    })
}

fn refusal_761(
    pointer: impl Into<String>,
    observed: impl Into<String>,
    required: impl Into<String>,
    unit: impl Into<String>,
    repair: impl Into<String>,
) -> Refusal {
    Refusal::new(
        RefusalCode::FrobRef761,
        "job exceeds compute envelope in force or failed envelope token verification",
        pointer,
        observed,
        required,
        unit,
        RetryPolicy::AfterChange,
        vec![Repair::new(repair)],
    )
}
