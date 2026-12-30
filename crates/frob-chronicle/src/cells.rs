//! The ledger as the store of evaluation cells (RC2-11).
//!
//! A cell has its address and one record, both written once. Beside them stand the inputs that addresses name by digest,
//! so that a cell can be run again after the file it came from was edited or moved.

use crate::m0::{self, FsqliteLedger, LedgerRefusal, TableId, Txn};
use frob_arena::cells::{Cell, CellError, CellId, CellStore, Done, Record};
use std::{fmt, path::Path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Ledger(LedgerRefusal),
    /// A row that is there does not hold what this program writes.
    Row(CellError),
    /// An input could not be kept.
    Input(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ledger(e) => e.fmt(f),
            Self::Row(e) => e.fmt(f),
            Self::Input(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<LedgerRefusal> for StoreError {
    fn from(e: LedgerRefusal) -> Self {
        Self::Ledger(e)
    }
}

impl From<CellError> for StoreError {
    fn from(e: CellError) -> Self {
        Self::Row(e)
    }
}

type Result<T> = std::result::Result<T, StoreError>;

fn address_key(id: &CellId) -> String {
    format!("{id}/address")
}

/// Result number `n` of a cell. There is a second one only if the same address did not give the same result.
fn result_key(id: &CellId, n: usize) -> String {
    if n == 1 {
        id.to_string()
    } else {
        format!("{id}/{n}")
    }
}

fn input_key(name: &str) -> String {
    format!("cell.input/1/{name}")
}

pub struct ChronicleCells(FsqliteLedger);

impl ChronicleCells {
    /// Opens the ledger at `path`, and makes it if there is none.
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self(m0::open(path)?))
    }

    /// For readers: a ledger that does not exist is an error.
    pub fn open_existing(path: &Path) -> Result<Self> {
        Ok(Self(m0::open_existing(path)?))
    }

    #[must_use]
    pub const fn ledger(&self) -> &FsqliteLedger {
        &self.0
    }

    /// The address of a stored cell.
    pub fn cell(&self, id: &CellId) -> Result<Option<Cell>> {
        let row = self
            .0
            .get_committed(TableId::Cell, address_key(id).as_bytes())?;
        let Some(row) = row else { return Ok(None) };
        let cell = Cell::from_bytes(&row)?;
        if cell.id()? != *id {
            let error = LedgerRefusal::integrity("cell", format!("{id} names another cell"), None);
            return Err(error.into());
        }
        Ok(Some(cell))
    }

    /// Every result of a cell: one, unless its address gave different ones.
    pub fn results(&self, id: &CellId) -> Result<Vec<Record>> {
        let mut all = Vec::new();
        while let Some(row) = self
            .0
            .get_committed(TableId::Cell, result_key(id, all.len() + 1).as_bytes())?
        {
            all.push(Record::from_bytes(&row)?);
        }
        Ok(all)
    }

    /// For what a verb writes beside its cells.
    pub fn begin(&mut self) -> Result<Txn<'_>> {
        Ok(self.0.begin()?)
    }

    /// Keeps the inputs of a plan in one transaction, before its cells run.
    pub fn keep(
        &mut self,
        inputs: impl FnOnce(&mut Inputs<'_, '_>) -> std::result::Result<(), String>,
    ) -> Result<()> {
        let mut txn = self.0.begin()?;
        inputs(&mut Inputs(&mut txn)).map_err(StoreError::Input)?;
        txn.commit()?;
        Ok(())
    }

    /// An input that was kept under this name.
    pub fn input(&self, name: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .0
            .get_committed(TableId::Meta, input_key(name).as_bytes())?)
    }
}

/// An open transaction that takes inputs.
pub struct Inputs<'t, 'l>(&'t mut Txn<'l>);

impl Inputs<'_, '_> {
    /// `name` is what addresses say, for example the id of a design. One name has one content.
    pub fn put(&mut self, name: &str, bytes: &[u8]) -> std::result::Result<(), String> {
        let key = input_key(name);
        let stored = self
            .0
            .get(TableId::Meta, key.as_bytes())
            .map_err(|e| e.to_string())?;
        match stored {
            Some(stored) if stored == bytes => Ok(()),
            Some(_) => Err(format!("{name} is stored with another content")),
            None => self
                .0
                .put(TableId::Meta, key.as_bytes(), bytes)
                .map_err(|e| e.to_string()),
        }
    }

    /// A robot with its meshes, as a run keeps it.
    pub fn robot(
        &mut self,
        name: &str,
        source: &crate::replay::SceneSource<'_>,
    ) -> std::result::Result<(), String> {
        source.store(self.0, name)
    }
}

impl CellStore for ChronicleCells {
    type Error = StoreError;

    fn record(&self, id: &CellId) -> Result<Option<Record>> {
        self.0
            .get_committed(TableId::Cell, result_key(id, 1).as_bytes())?
            .map(|row| Record::from_bytes(&row).map_err(StoreError::Row))
            .transpose()
    }

    fn contested(&self, id: &CellId) -> Result<bool> {
        let second = result_key(id, 2);
        let second = self.0.get_committed(TableId::Cell, second.as_bytes())?;
        Ok(second.is_some())
    }

    fn insert(&mut self, done: &[Done]) -> Result<Vec<usize>> {
        let mut others = Vec::new();
        let mut txn = self.0.begin()?;
        for (i, Done { id, cell, record }) in done.iter().enumerate() {
            let new = record.canonical_bytes()?;
            let mut n = 1;
            loop {
                let key = result_key(id, n);
                match txn.get(TableId::Cell, key.as_bytes())? {
                    Some(stored) if stored == new.as_bytes() => break,
                    Some(_) => n += 1,
                    None => {
                        txn.put(TableId::Cell, key.as_bytes(), new.as_bytes())?;
                        if n == 1 {
                            let address = cell.canonical_bytes()?;
                            let key = address_key(id);
                            txn.put(TableId::Cell, key.as_bytes(), address.as_bytes())?;
                        }
                        break;
                    }
                }
            }
            if n > 1 {
                others.push(i);
            }
        }
        txn.commit()?;
        Ok(others)
    }
}
