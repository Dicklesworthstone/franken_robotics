#![deny(unsafe_code)]

//! Milestone exit tooling and registers (`N41-01`, `N41-03`, `N40-35`, `N40-05`).
//!
//! - [`open`]: Open-question register (`registries/open.toml`, schema `frob.open/1`),
//!   nine loader rules, append-only `registries/open.lock` (`frob.open.lock/1`),
//!   default-ADR writer (`docs/adr/templates/open-default.md`), `due(Mn)` query,
//!   all-defaults product summary (`K41-16`, `K41-17`), deterministic Markdown printout
//!   (`docs/delivery/open-questions.md`), and CLI driver for `--example open_questions`.
//! - [`risks`]: Risk register (`registries/risks.toml`, schema `frob.risk/1`), five loader
//!   rules + completeness + cross-register checks, growth/retirement rules, severity tally
//!   (with `X41-52` mutant `severity-tally-printed-rows-only`), exit review step (`frob.riskreview/1`,
//!   `N40-05` attached-check JSON), deterministic Markdown printout (`docs/delivery/risks.md`),
//!   and CLI driver for `--example risks`.

pub mod open;
pub mod risks;
