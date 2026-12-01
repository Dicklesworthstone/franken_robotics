#![deny(unsafe_code)]

//! Milestone exit tooling and registers (`N41-03`, `N40-35`, `N40-05`).
//!
//! - [`open`]: Open-question register (`registries/open.toml`, schema `frob.open/1`),
//!   nine loader rules, append-only `registries/open.lock` (`frob.open.lock/1`),
//!   default-ADR writer (`docs/adr/templates/open-default.md`), `due(Mn)` query,
//!   all-defaults product summary (`K41-16`, `K41-17`), deterministic Markdown printout
//!   (`docs/delivery/open-questions.md`), and CLI driver for `--example open_questions`.

pub mod open;
