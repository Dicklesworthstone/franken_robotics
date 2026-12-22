# ADR-DEC-N37-31: Admit `cap-std = "=4.0.3"` in `frob-verbs` for Handle-Relative Path Jail

- **ID:** `ADR-DEC-N37-31`
- **Status:** `accepted (2026-12-21)`
- **Governing bead:** `N37-31` (`frob-n37-31-mrz1`)
- **Downstream impact:** 2,387 open beads (M0/M1 chokepoint)
- **First milestone:** `M0`
- **Plan references:** ADR-SAFE-04, Rule L-5 (`xtask check-deps`), `N37-11` (path jail), `GATE-SAFE-10`

## Context & Verified Ground Truth

1. `ADR-SAFE-04` requires all user-supplied path arguments in `frob-verbs` (`N37-11`) to open each component relative to a retained directory file descriptor, preventing TOCTOU symlink swaps (`exports/a` swapped between string check and open).
2. Standard library `std::fs` does not expose safe handle-relative `openat` operations without `unsafe` FFI, and the core workspace enforces `unsafe_code = "deny"`.
3. Workspace rule **L-5** restricts core runtime dependencies to `std`, Franken foundations, and exact-pinned `serde`/`serde_json` in boundary crates unless a named L-5 exception and admission record exist.
4. **Verified sibling precedent:** `fastmcp_rust/Cargo.toml:100` already pins `cap-std = { version = "=4.0.3", default-features = false }` (transitive: `cap-primitives`, `io-extras`, `io-lifetimes`, `rustix`) for its own MCP filesystem jail.

## Recommended Decision

**Admit `cap-std = "=4.0.3"` (`default-features = false`) exclusively in `frob-verbs` via a narrow, crate-scoped L-5 exception and standalone admission record.**

- `xtask check-deps` recognizes `cap-std = "=4.0.3"` ONLY for `crates/frob-verbs` (any other core crate importing `cap-std` still fails with `L-5.third-party`).
- `frob-core` remains strictly zero-third-party (`fs-blake3`, `fs-qty` only).
- Core `unsafe_code = "deny"` remains completely intact (zero `unsafe` written in `frob-verbs`).
- Admission is explicit in its own record (`frob-verbs` never inherits `fastmcp_rust`'s admission).

## Fail-Closed Interim Posture (Until Owner Ratification)

- Read arguments resolve only when no component is a symlink.
- Write arguments outside a fresh process-created run-private directory are refused with `FROB-REF-734` (`observed = root-unset`).

## Alternatives Excluded

- **Hand-rolled `unsafe` POSIX `openat` wrapper in `frob-verbs`:** Violates core `unsafe_code = "deny"` and duplicates audited OS portability logic.
- **String canonicalization before open:** Defeated by TOCTOU symlink race (`ADR-SAFE-04` violation).
- **Permanent interim posture:** Blocks all M1 export verbs and restricts `GATE-SAFE-10` to refusal-only coverage.

## Enforced by

- `crates/xtask/src/check_deps_exception.rs`: `cargo xtask check-deps` admits the pair only with its `[[exception]]` row in `franken-stack.lock` and a valid passing record at the present `FD-FMCP` pin. It also reports `cap_std` named outside `crates/frob-verbs/src/jail/`.
- `crates/frob-verbs/tests/admit_cap_std.rs`: the nine probes, and a check-then-open control that must leak.
- `N37-11` TOCTOU symlink-swap negative controls under `GATE-SAFE-10`.

## Revisit when

- Rust `std::fs` stabilizes safe handle-relative directory open APIs (`Dir::open_file` / `openat` equivalent).

## Ratification (2026-12-21)

**Option A is accepted as recommended.** The project owner delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21.

- The exception is one triple: crate `frob-verbs`, package `cap-std`, version `=4.0.3`. A second exception needs its own ADR.
- `cap-fs-ext`, which `fastmcp_rust` also uses, is not admitted here.
- The interim posture above stays in force until the admission record of `N37-31` exists with status `pass`. This decision is not that record.

## What the admission found (2026-12-21)

- The core graph did not already hold these packages, as the Bead had supposed. `surface/frob-mcp` is a separate workspace, so the core lockfile grows from 409 to 430 packages. All 21 are at the version and checksum that `fastmcp_rust` locks at its pin. Ten of them are for Windows and are not compiled here.
- `cap-std`, `cap-primitives` and `rustix` occur once each. `io-lifetimes` occurs twice (2.0.4 and 3.0.1), as it does in the MCP library's lockfile.
- Exchanging a directory for a link takes two renames, and the path does not exist between them. With that recipe the check-then-open control leaked nothing in 1,000 calls, so it proved nothing. The probe also replaces one link by another, which is a single rename, and there the control leaks.
- On Linux with ext4, a create through a link that is being replaced can land in the directory that holds the link instead of the link's target: `R/out-7` in place of `R/a/out-7`. The call succeeds and the file is inside `R`. It happened in 237 of 146,008 creates with `cap-std`, and also with `std::fs` alone. It did not happen on tmpfs, nor on ext4 while a second hard link kept each replaced link alive, so the likely cause is that the kernel clears a freed link's target while a lookup still reads it. The probe counts these files separately (`at_root`).
- Two consequences for `N37-11`. Its rule that no component of a write path may be a link also rules this out for writes, so that rule must not be relaxed to "links that stay beneath the root". A `read` that follows links can, during a swap, return a file of the same name from the link's own directory; it is still a file inside the root.

## Withdrawal

The row is removed, and the interim posture returns, if a probe fails on a supported platform at the pinned version, if the MCP library drops `cap-std` and the owner does not re-affirm it, or if a published defect in the pinned version reopens the swapped-link case.
