# ADR-OPEN-SUITE-2: One Toolchain `T` for the Core Graph and `frob-mcp` In Process

- ID: `ADR-OPEN-SUITE-2`
- Status: Decided (pending M0 admission confirmation under `N41-14`)
- Date: 2026-11-22
- Authority: Owner
- Decided by: Owner
- Signed by: Owner
- Questions decided: `OPEN-SUITE-2`, `OPEN-TETHER-1`
- Decision bead: `N41-14` (companion beads `BD-031`, `BD-023`)
- Plan references: §42.2, §42.3, §42.4, §33.13, §32.12, §41.3 (`RISK-02`, `RISK-03`)
- Confirmation gates: `INT-TOOLCHAIN-01`, `INT-FMCP-01`, `KILL-MCP`

> Note on identifier numbering: `ADR-SUITE-02` is taken by the plan's §33.14 decision moving the
> referee behind a process boundary; this open-question decision record uses the register's
> `ADR-OPEN-<ID>` convention (`ADR-OPEN-SUITE-2`).

## Questions as Asked

1. **`OPEN-SUITE-2`:** Whether the core build graph moves to a nightly compiler at or above Rust
   1.100 so that the MCP server crate `frob-mcp` may join the core graph. As found, sibling
   `fastmcp_rust` declared a minimum compiler version of 1.100 while FrankenSim pinned a 1.99
   nightly; Cargo refuses such a build unless told to ignore the declared minimum, and this
   design does not build on an ignored constraint.
2. **`OPEN-TETHER-1`:** Whether `frob-mcp` links the verb handler crates in process, or must talk
   to a separate process over an IPC boundary.

## Decision

The whole core build graph uses **one toolchain `T`**, chosen at admission gate `INT-TOOLCHAIN-01`
in the fixed order of preference below:

- **Candidate (a):** The suite's common nightly, the one most siblings already pin
  (`nightly-2026-08-31` as a fact recorded on the day of writing), requiring advancing
  FrankenSim's pin from `nightly-2026-07-06` in FrankenSim's own repository and moving
  FrankenSymPy and `fastmcp_rust`.
- **Candidate (b):** FrankenSim's present pin (`nightly-2026-07-06` as recorded on the day of
  writing), if FrankenSim cannot yet build on candidate (a), with the toolchain train to (a)
  scheduled.

Sibling `fastmcp_rust` is brought onto toolchain `T` by upstream work item `FD-FMCP-01`
(priority P0, at M0), carried out in `fastmcp_rust`'s own repository under its own rules, and
complete when `fastmcp_rust`'s own test suite and MCP conformance checks pass on `T`.

**`frob-mcp` is an ordinary member of the core workspace:** it links `frob-verbs`, executes verb
implementations in process through the shared dispatch interface, and shares the one toolchain
`T` and the one `asupersync` package (`FD-ASUP-01`, `INT-ASUP-01`) with the rest of the core
graph.

No annex or crate carries a toolchain file of its own, apart from the stated exceptions: the Lean
directory is not Rust, and `frob-cert` builds on `T` in the graph and also alone on a pinned
stable release (`OPEN-WS-3`).

## Costs and Fallback

- **Upfront cost:** Upstream alignment work `FD-FMCP-01` and `FD-ASUP-01` at M0.
- **Fallback (`KILL-MCP`):** If admission gate `INT-FMCP-01` cannot pass within the M0 budget
  after both `FD-FMCP-01` and `FD-ASUP-01` have been attempted, `KILL-MCP` names the fallbacks in
  order. Agents meanwhile use the CLI, which is complete on its own. This owner decision remains
  the target state and receives a dated note if a fallback is invoked.

## Rejected Alternatives

Recorded so that nobody re-proposes them without new facts:

1. **Ignoring declared `rust-version`:** Building with `--ignore-rust-version` or equivalent is
   rejected; an ignored constraint is not a foundation.
2. **Second toolchain for an MCP annex over a process boundary:** Rejected because it requires
   moving two toolchains, duplicates shared types, and prevents verbs from running in process.
3. **Forking `fastmcp_rust`:** Rejected; siblings are owned by the project owner and updated in
   their own repositories, never forked without a recorded kill decision.

## Confirmed by

*Open — to be populated at the M0 exit by `N41-14` (`suite-02-confirm`) once `INT-TOOLCHAIN-01`
and `INT-FMCP-01` have passing recorded admission results and `cargo tree -d` confirms a single
`asupersync` package.*
