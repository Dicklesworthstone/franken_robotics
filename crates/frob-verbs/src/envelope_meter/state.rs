//! The mutable Meta index, append-only receipts, and pending declarations are
//! changed by the same Ledger transaction. Corrupt entries are errors, never
//! treated as permission to start over at zero.
use super::*;
use frob_core::envelope_escrow::EnvelopeClass;
use frob_core::registries::RootKind;
use std::collections::BTreeMap;

const INDEX: &[u8] = b"envelope_meter/1/index";
const WORLDS: &[u8] = b"envelope_meter/1/worlds_stepped";

pub(super) fn text(value: impl ToString) -> Tree {
    Tree::Str(value.to_string())
}
pub(super) fn num(value: impl ToString) -> Tree {
    Tree::Num(value.to_string())
}
pub(super) fn obj<const N: usize>(pairs: [(&str, Tree); N]) -> Tree {
    Tree::Obj(
        pairs
            .into_iter()
            .map(|(name, value)| (name.into(), value))
            .collect(),
    )
}
fn seconds(us: u64) -> Tree {
    if us.is_multiple_of(US_PER_SECOND) {
        return num(us / US_PER_SECOND);
    }
    let value = format!("{}.{:06}", us / US_PER_SECOND, us % US_PER_SECOND);
    num(value.trim_end_matches('0'))
}

fn missing(name: &str) -> Error {
    Error::State(format!("invalid envelope meter field {name}"))
}
fn field<'a>(t: &'a Tree, key: &str) -> Result<&'a Tree, Error> {
    t.get(key).ok_or_else(|| missing(key))
}
fn string(t: &Tree, key: &str) -> Result<String, Error> {
    field(t, key)?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| missing(key))
}
fn optional(t: &Tree, key: &str) -> Result<Option<String>, Error> {
    if field(t, key)? == &Tree::Null {
        Ok(None)
    } else {
        string(t, key).map(Some)
    }
}
fn integer(t: &Tree, key: &str) -> Result<u64, Error> {
    field(t, key)?
        .as_int53()
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(|| missing(key))
}

pub(super) fn demand(d: &Demand) -> Tree {
    obj([
        ("scope", text(&d.scope)),
        ("machine", text(&d.machine)),
        ("cores", num(d.cores)),
        ("memory_bytes", num(d.memory_bytes)),
        ("wall_s_upper", num(d.wall_s_upper)),
        ("device_s_upper", num(d.device_s_upper())),
        ("devices", Tree::Arr(d.devices.iter().map(num).collect())),
    ])
}

pub(super) fn permit(p: &Permit) -> Tree {
    obj([
        ("token", text(&p.id)),
        ("job", text(&p.job)),
        ("started", text(utc(p.started_us))),
        ("started_us", num(p.started_us)),
        ("scope", text(&p.demand.scope)),
        ("machine", text(&p.demand.machine)),
        (
            "devices",
            Tree::Arr(p.demand.devices.iter().map(num).collect()),
        ),
        ("demand", demand(&p.demand)),
        ("class", text(p.class)),
        ("needed_class", text(p.needed)),
        ("class_of_record", text(p.class_of_record)),
        ("class_wall_s", num(p.class_wall_s)),
        ("request", p.request.as_ref().map_or(Tree::Null, text)),
        (
            "metered_pilot",
            p.metered_pilot.as_ref().map_or(Tree::Null, text),
        ),
        ("registry_root", text(p.root.as_str())),
        ("registry_digest", text(&p.digest)),
    ])
}

fn parse_permit(t: &Tree) -> Result<Permit, Error> {
    let d = field(t, "demand")?;
    let class = |key| EnvelopeClass::parse(&string(t, key)?).ok_or_else(|| missing(key));
    let p = Permit {
        id: string(t, "token")?,
        job: string(t, "job")?,
        started_us: integer(t, "started_us")?,
        class: class("class")?,
        class_of_record: class("class_of_record")?,
        needed: class("needed_class")?,
        class_wall_s: integer(t, "class_wall_s")?,
        request: optional(t, "request")?,
        metered_pilot: optional(t, "metered_pilot")?,
        root: match string(t, "registry_root")?.as_str() {
            "override" => RootKind::Override,
            "embedded" => RootKind::Embedded,
            _ => return Err(missing("registry_root")),
        },
        digest: string(t, "registry_digest")?,
        demand: Demand {
            scope: string(d, "scope")?,
            machine: string(d, "machine")?,
            memory_bytes: integer(d, "memory_bytes")?,
            cores: u32::try_from(integer(d, "cores")?).map_err(|_| missing("cores"))?,
            devices: field(d, "devices")?
                .as_array()
                .ok_or_else(|| missing("devices"))?
                .iter()
                .map(|n| {
                    n.as_int53()
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or_else(|| missing("devices"))
                })
                .collect::<Result<_, _>>()?,
            wall_s_upper: integer(d, "wall_s_upper")?,
        },
    };
    if !p.demand.valid() || p.started_us == 0 || p.class_wall_s == 0 || !t.same_value(&permit(&p)) {
        return Err(missing("declaration"));
    }
    Ok(p)
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Total {
    pub rows: u64,
    pub device_us: u64,
}

#[derive(Default, Debug)]
pub(super) struct State {
    pub pending: Vec<Permit>,
    pub spent: BTreeMap<String, Total>,
}

impl State {
    pub(super) fn read(txn: &Txn<'_>) -> Result<Self, Error> {
        let Some(bytes) = txn.get(TableId::Meta, INDEX)? else {
            return Ok(Self::default());
        };
        let t = Tree::parse(&bytes).map_err(|_| missing("index"))?;
        let pending = field(&t, "pending")?
            .as_array()
            .ok_or_else(|| missing("pending"))?
            .iter()
            .map(parse_permit)
            .collect::<Result<Vec<_>, _>>()?;
        let mut spent = BTreeMap::new();
        for (k, entry) in field(&t, "spent")?
            .as_object()
            .ok_or_else(|| missing("spent"))?
        {
            spent.insert(
                k.clone(),
                Total {
                    rows: integer(entry, "rows")?,
                    device_us: integer(entry, "device_us")?,
                },
            );
        }
        Ok(Self { pending, spent })
    }

    pub(super) fn write(&self, txn: &mut Txn<'_>) -> Result<(), Error> {
        let pending = Tree::Arr(self.pending.iter().map(permit).collect());
        let t = obj([("pending", pending), ("spent", self.totals())]);
        txn.put(
            TableId::Meta,
            INDEX,
            t.to_canonical().map_err(Error::state)?.as_bytes(),
        )?;
        Ok(())
    }

    pub(super) fn totals(&self) -> Tree {
        Tree::Obj(
            self.spent
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        obj([
                            ("rows", num(v.rows)),
                            ("device_us", num(v.device_us)),
                            ("device_seconds", seconds(v.device_us)),
                        ]),
                    )
                })
                .collect(),
        )
    }

    pub(super) fn reserved(&self, scope: &str) -> u64 {
        self.pending
            .iter()
            .filter(|p| p.demand.scope == scope)
            .fold(
                self.spent.get(scope).copied().unwrap_or_default().device_us,
                |sum, p| sum.saturating_add(p.demand.device_us_upper()),
            )
    }

    pub(super) fn append(&mut self, txn: &mut Txn<'_>, s: &Settlement) -> Result<Tree, Error> {
        let p = &s.permit;
        let index = self
            .pending
            .iter()
            .position(|old| old == p)
            .ok_or_else(|| missing("pending token"))?;
        if p.started_us == 0 {
            return Err(missing("started"));
        }
        let before = self.spent.entry(p.demand.scope.clone()).or_default();
        let after = before
            .device_us
            .checked_add(s.device_us())
            .ok_or_else(|| missing("total overflows"))?;
        let Tree::Obj(mut row) = permit(p) else {
            unreachable!()
        };
        let usage = s.usage;
        row.extend([
            ("schema".into(), text("frob.envelope_meter/1")),
            ("outcome".into(), text(usage.outcome.as_str())),
            (
                "finished".into(),
                text(utc(p.started_us.saturating_add(usage.wall_us))),
            ),
            ("wall_us".into(), num(usage.wall_us)),
            ("device_us".into(), num(s.device_us())),
            ("device_seconds".into(), seconds(s.device_us())),
            ("core_us".into(), num(usage.core_us)),
            ("core_seconds".into(), seconds(usage.core_us)),
            ("peak_memory_bytes".into(), num(usage.peak_memory_bytes)),
            ("before_device_us".into(), num(before.device_us)),
            ("after_device_us".into(), num(after)),
        ]);
        let row = Tree::Obj(row);
        txn.put(
            TableId::EnvelopeMeter,
            p.id.as_bytes(),
            row.to_canonical().map_err(Error::state)?.as_bytes(),
        )?;
        before.device_us = after;
        before.rows = before
            .rows
            .checked_add(1)
            .ok_or_else(|| missing("row count overflow"))?;
        self.pending.swap_remove(index);
        Ok(row)
    }

    pub(super) fn sweep(&mut self, txn: &mut Txn<'_>, now: u64) -> Result<Vec<String>, Error> {
        let abandoned: Vec<_> = self
            .pending
            .iter()
            .filter_map(|p| p.abandoned(now))
            .collect();
        let mut ids = Vec::with_capacity(abandoned.len());
        for row in &abandoned {
            self.append(txn, row)?;
            ids.push(row.permit.id.clone());
        }
        Ok(ids)
    }
}

pub(super) fn worlds(txn: &Txn<'_>) -> Result<u64, Error> {
    let Some(b) = txn.get(TableId::Meta, WORLDS)? else {
        return Ok(0);
    };
    std::str::from_utf8(&b)
        .map_err(Error::state)?
        .parse()
        .map_err(Error::state)
}

#[cfg(feature = "referee")]
pub(crate) fn stepped(txn: &mut Txn<'_>, steps: u64) -> Result<(), Error> {
    let count = worlds(txn)?
        .checked_add(steps)
        .ok_or_else(|| missing("worlds_stepped"))?;
    txn.put(TableId::Meta, WORLDS, count.to_string().as_bytes())?;
    Ok(())
}
