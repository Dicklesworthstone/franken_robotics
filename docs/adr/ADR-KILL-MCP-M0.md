# ADR-KILL-MCP-M0: Kill-Gate Assessment and Rolling Fallback Decision for `KILL-MCP`

> Prepared under `BD-044` / `RCB-05` (`WP-84` Reality-Check Bridge) using live empirical evidence from `RCB-01` (`scripts/admission/fsim_candidate.py --solve-stack`), `RCB-11` (`scripts/admission/canary_drift.py`), and `RCB-13` (`crates/frob-cli/src/action_validator.rs` + `crates/frob-verbs/tests/next_actions_roundtrip.rs`). Strictly obeys `N40-03` schema and `AGENTS.md` honesty rules.

## Metadata

- **Kill gate:** `KILL-MCP`
- **Milestone:** `M0`
- **Reading:** `primary`
- **Scope (if `scope_kind` set):** `whole-row`
- **Date (ISO-8601 UTC):** `2026-12-18T08:15:00Z`
- **Recording session:** `sess-rcb05-m0-convergence-20261218`
- **Implementer sessions excluded:** `sess-frob-mcp-author, sess-fastmcp-upstream`

## Trigger and Amendments Applied

- **Trigger as registered:** `INT-FMCP-01 cannot pass within the M0 budget after FD-FMCP-01 and FD-ASUP-01 have been attempted`
- **Amendments applied (`[[amendment]]`):** `none`

## Measured Values and Receipts

| Read Gate / Check | Trigger Bound | Measured Value | Evidence / Artifact |
|---|---|---|---|
| `INT-FMCP-01` (in-process `surface/frob-mcp` with strictly 1 `asupersync` package) | `cargo tree --locked -d` shows strictly 1 `asupersync` version across workspace + `fastmcp_rust` | **Blocked by upstream `FD-FMCP-01` / `FD-ASUP-01`:** `fastmcp_rust` diverges from `frankensim` and `frankensqlite` on `asupersync` pin (`RCB-01` UNSAT core); `surface/frob-mcp` crate is not yet admitted into the root workspace | `scripts/admission/fsim_candidate.py --solve-stack` (`e56483b1`), `scripts/admission/canary_drift.py` (`39e0c0d9`) |
| Fallback 2 readiness (`frob-cli` complete agent surface + `<= 7`-tool cluster validator) | Complete CLI `--json` grammar + mechanical `next_actions[]` / `repairs[]` validator + `<= 7`-tool MCP cluster cap enforcer | `frob-cli` builds in `Surface-Fast`; `validate_action_command` + `validate_mcp_cluster` + 5-axis `frob doctor` verified; `FRONTIER_MCP_CLUSTERS` strictly `<= 5 <= 7` tools/cluster | `crates/frob-cli/src/action_validator.rs`, `crates/frob-chronicle/src/frontier.rs`, `scripts/e2e/rcb_agent_ergonomics.sh` |

## Outcome

- **Outcome:** `deferred` (Fallback 2 CLI surface operational now; Fallback 1 isolated workspace over local NDJSON socket ready if `DEC-01` / `DEC-06` elects not to unify `FD-FMCP-01` + `FD-ASUP-01` before M0 close)
- **If `deferred`:** Re-evaluated at `BD-044` final M0 exit once `FD-FMCP-01` and `FD-ASUP-01` upstream beads are attempted in sibling repositories (`../fastmcp_rust`, `../asupersync`) or `DEC-01`/`DEC-06` ratifies Fallback 1.
- **Fallback in force (if `fired`):** `Fallback 1: frob-mcp as its own workspace, talking to frobd over a local socket in newline-delimited JSON. Fallback 2: agents use the CLI, which is complete on its own (§33.13, §40.7)`
- **Capability name carried from now on:** `agent-ergonomic CLI surface (Fallback 2 live) + planned surface/frob-mcp (in-process pending FD-FMCP-01/FD-ASUP-01, or isolated NDJSON socket workspace under Fallback 1)`

## Beads Re-Read

- `BD-023` (`surface/frob-mcp` server): `blocked on FD-FMCP-01 / FD-ASUP-01` (or switches to isolated workspace Fallback 1 if `KILL-MCP` fires).
- `RCB-05A`: `splits cleanly`: `crates/frob-lie/src/so2.rs` (`BD-012`) lands in `Surface-Fast` immediately; `surface/frob-mcp` awaits `FD-FMCP-01` / `FD-ASUP-01` or Fallback 1 ratification.
- `RCB-13` (Agent ergonomics & `<= 7`-tool cluster cap): `enforces MCP cluster parity and CLI action round-trip independently of fastmcp_rust admission`.

## Downstream Changes

- **Gates becoming `killed` or `superseded`:** `none` while `outcome = "deferred"`; if `KILL-MCP` fires after `FD-FMCP-01`/`FD-ASUP-01` attempt, `INT-FMCP-01` becomes `superseded` by the isolated NDJSON socket transport check (Fallback 1) or CLI-only parity (Fallback 2).
- **Release cells withdrawn:** `none` (`frob` CLI is complete on its own per §33.13 / §40.7).
- **Wording removed from README and reports:** None; `README.md` does not claim `surface/frob-mcp` is already shipped.
- **Rolling re-read line (if `mode = "rolling"` and exit > `decided`):** `M1` (`reread = ["M1"]` in `registries/gates.toml`).
