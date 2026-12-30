//! One episode is a cell (RC2-11). Its address names everything that changes its bits, so no cell is ever run twice, any
//! one can be run again alone, and a comparison, a ranking or a search is a choice of cells and a few lines of statistics.
//!
//! This module names, plans, counts and ranks cells. The engine that runs one and the ledger that keeps it belong to
//! other crates: the first comes in as a function, the second as a [`CellStore`].

mod address;
mod rank;
mod record;

pub use address::{
    Cell, CellId, Edit, IDEAL, NONE, RUNNER_VERSION, SCHEMA, cross, is_name, neighbour,
};
pub use rank::{Answer, Duel, Ranking, rank};
pub use record::{Counts, Margin, Record, Status};

use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Instant,
};

/// Something about a cell or a record cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellError {
    pub field: String,
    pub observed: String,
    pub required: String,
}

impl CellError {
    fn new(
        field: impl Into<String>,
        observed: impl Into<String>,
        required: impl Into<String>,
    ) -> Self {
        Self {
            field: field.into(),
            observed: observed.into(),
            required: required.into(),
        }
    }
}

impl fmt::Display for CellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (field, observed, required) = (&self.field, &self.observed, &self.required);
        write!(f, "{field}: {observed}, needs {required}")
    }
}

impl std::error::Error for CellError {}

/// A cell that has been run to its end.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub id: CellId,
    pub cell: Cell,
    pub record: Record,
}

/// Where records are kept, once for each cell.
pub trait CellStore {
    type Error;

    fn record(&self, id: &CellId) -> Result<Option<Record>, Self::Error>;

    /// Whether another result of this cell stands beside its record.
    fn contested(&self, id: &CellId) -> Result<bool, Self::Error>;

    /// Keeps all of these, or none if it fails. A cell that has a record already keeps it. If the new one differs, the
    /// same address gave two results: the store keeps the second as well, beside the first, and returns its position.
    fn insert(&mut self, done: &[Done]) -> Result<Vec<usize>, Self::Error>;
}

/// How much of a plan to run now.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub workers: usize,
    /// At most so many cells.
    pub cells: Option<usize>,
    /// Start no cell after this.
    pub until: Option<Instant>,
}

/// Why a plan was given up. Every cell that had ended by then is in the store, except after `Store`.
#[derive(Debug)]
pub enum Fault<S, E> {
    Address(CellError),
    Store(S),
    /// The cell at this position of the plan could not be set up.
    Run(usize, E),
    /// This cell gave another result than before, now or in an earlier run. The store holds both.
    TwoResults(CellId),
    Worker(String),
}

/// What is known about a plan after a run.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    /// One for each cell, in the order of the plan.
    pub ids: Vec<CellId>,
    /// Likewise; `None` where a limit or a stop came first.
    pub records: Vec<Option<Record>>,
    /// Cells that were in the store before, each counted once however often the plan names it.
    pub found: usize,
    /// Cells that ran now.
    pub ran: usize,
}

impl Progress {
    #[must_use]
    pub fn complete(&self) -> bool {
        self.records.iter().all(Option::is_some)
    }

    /// Each cell once, by the place where the plan first names it.
    pub fn distinct(&self) -> impl Iterator<Item = usize> + '_ {
        let mut seen = HashSet::with_capacity(self.ids.len());
        let ids = self.ids.iter().enumerate();
        ids.filter_map(move |(i, id)| seen.insert(*id).then_some(i))
    }
}

/// Which cells of a plan the store does not have: their ids, the records it has, and the positions that are missing, each
/// cell once.
type Missing = (Vec<CellId>, Vec<Option<Record>>, Vec<usize>);

/// Looks a plan up, without running anything. A cell that once gave two results has none to go by.
pub fn look_up<S: CellStore, E>(cells: &[Cell], store: &S) -> Result<Missing, Fault<S::Error, E>> {
    let ids: Vec<_> = cells
        .iter()
        .map(Cell::id)
        .collect::<Result<_, _>>()
        .map_err(Fault::Address)?;
    let mut seen: HashMap<CellId, usize> = HashMap::with_capacity(ids.len());
    let mut records: Vec<Option<Record>> = Vec::with_capacity(ids.len());
    let mut missing = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        if let Some(&first) = seen.get(id) {
            records.push(records[first].clone());
            continue;
        }
        seen.insert(*id, i);
        let record = store.record(id).map_err(Fault::Store)?;
        if record.is_none() {
            missing.push(i);
        } else if store.contested(id).map_err(Fault::Store)? {
            return Err(Fault::TwoResults(*id));
        }
        records.push(record);
    }
    Ok((ids, records, missing))
}

/// Runs the cells of a plan that the store does not have, and stores each as soon as it has ended. A run that is killed
/// therefore goes on where it was: only the cells in flight at that moment run twice.
///
/// `execute` gets the position of a cell and a function that says whether to stop. It returns `None` if it stopped before
/// the end of the episode: half an episode is no result. `cost` is any measure of the work in a cell. Without a limit the
/// longest cells start first, so that no worker is left with a long one at the end; with a limit the plan runs in its own
/// order, so that what is cut off is its end.
pub fn run<S: CellStore, E: Send>(
    cells: &[Cell],
    cost: impl Fn(usize) -> u64,
    store: &mut S,
    limits: &Limits,
    execute: impl Fn(usize, &(dyn Fn() -> bool + Sync)) -> Result<Option<Record>, E> + Sync,
    cancelled: impl Fn() -> bool + Sync,
) -> Result<Progress, Fault<S::Error, E>> {
    let known = look_up::<S, E>(cells, store)?;
    carry_on(cells, known, cost, store, limits, execute, cancelled)
}

/// Runs the cells that [`look_up`] did not find. Those are the ones that a caller has prepared: what other processes have
/// stored since then runs again, and gives the same bits.
pub fn carry_on<S: CellStore, E: Send>(
    cells: &[Cell],
    (ids, mut records, mut missing): Missing,
    cost: impl Fn(usize) -> u64,
    store: &mut S,
    limits: &Limits,
    execute: impl Fn(usize, &(dyn Fn() -> bool + Sync)) -> Result<Option<Record>, E> + Sync,
    cancelled: impl Fn() -> bool + Sync,
) -> Result<Progress, Fault<S::Error, E>> {
    let found = ids.iter().collect::<HashSet<_>>().len() - missing.len();
    if limits.cells.is_none() && limits.until.is_none() {
        missing.sort_by_key(|&i| std::cmp::Reverse(cost(i)));
    }
    missing.truncate(limits.cells.unwrap_or(usize::MAX));
    let mut ran = 0;
    let mut fault = None;
    if !missing.is_empty() {
        let given_up = AtomicBool::new(false);
        let late = || limits.until.is_some_and(|t| Instant::now() >= t);
        let stop = || given_up.load(Ordering::Relaxed) || cancelled() || late();
        let next = AtomicUsize::new(0);
        let work = |results: mpsc::Sender<(usize, Result<Option<Record>, E>)>| {
            while !stop()
                && let Some(&i) = missing.get(next.fetch_add(1, Ordering::Relaxed))
            {
                // The receiver only goes away together with this function.
                if results.send((i, execute(i, &stop))).is_err() {
                    break;
                }
            }
        };
        let done = |i: usize, record: Record| Done {
            id: ids[i],
            cell: cells[i].clone(),
            record,
        };
        thread::scope(|scope| {
            let (send, receive) = mpsc::channel();
            let workers = limits.workers.clamp(1, missing.len());
            let mut threads = Vec::with_capacity(workers);
            for _ in 0..workers {
                let (send, work) = (send.clone(), &work);
                match thread::Builder::new().spawn_scoped(scope, move || work(send)) {
                    Ok(thread) => threads.push(thread),
                    // The others do the work. Without any, there is nothing to receive below.
                    Err(e) => {
                        if threads.is_empty() {
                            fault = Some(Fault::Worker(e.to_string()));
                        }
                        break;
                    }
                }
            }
            drop(send);
            // One writer. Everything that has ended while it wrote goes into its next transaction.
            while let Ok(first) = receive.recv() {
                let mut batch = Vec::new();
                for (i, result) in std::iter::once(first).chain(receive.try_iter()) {
                    match result {
                        Ok(Some(record)) => batch.push((i, done(i, record))),
                        Ok(None) => {}
                        Err(e) => {
                            given_up.store(true, Ordering::Relaxed);
                            // The earliest cell of the plan speaks, whichever worker was first.
                            let later = |f: &Fault<_, _>| matches!(f, Fault::Run(j, _) if *j > i);
                            if fault.as_ref().is_none_or(later) {
                                fault = Some(Fault::Run(i, e));
                            }
                        }
                    }
                }
                if matches!(fault, Some(Fault::Store(_))) || batch.is_empty() {
                    continue;
                }
                let (places, batch): (Vec<_>, Vec<_>) = batch.into_iter().unzip();
                match store.insert(&batch) {
                    Ok(others) => {
                        if let Some(&other) = others.first() {
                            given_up.store(true, Ordering::Relaxed);
                            fault = Some(Fault::TwoResults(batch[other].id));
                        }
                        ran += batch.len();
                        for (i, done) in places.into_iter().zip(batch) {
                            records[i] = Some(done.record);
                        }
                    }
                    Err(e) => {
                        given_up.store(true, Ordering::Relaxed);
                        fault = Some(Fault::Store(e));
                    }
                }
            }
            for thread in threads {
                if thread.join().is_err() && fault.is_none() {
                    fault = Some(Fault::Worker("a worker panicked".into()));
                }
            }
        });
    }
    if let Some(fault) = fault {
        return Err(fault);
    }
    // A cell that the plan holds twice ran once.
    let first: HashMap<CellId, usize> = ids
        .iter()
        .enumerate()
        .rev()
        .map(|(i, &id)| (id, i))
        .collect();
    for (i, id) in ids.iter().enumerate() {
        if records[i].is_none() {
            records[i] = records[first[id]].clone();
        }
    }
    Ok(Progress {
        ids,
        records,
        found,
        ran,
    })
}
