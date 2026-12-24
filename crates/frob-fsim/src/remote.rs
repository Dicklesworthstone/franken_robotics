//! The referee in a process of its own (`ADR-SUITE-02`): the core's side of the [job protocol](crate::job).

mod supervisor;

pub use supervisor::{
    Case, Config, Death, NoWorker, Received, Supervisor, Transport, WorkerEvent, WorkerEventKind,
    worker_path,
};
