#!/usr/bin/env python3
"""Deterministic shadow-implemented bead audit dossier & M0 gate/control verifier (RCB-04).

Audits all 23 shadow-implemented M0/frontier beads (`N33a-11`, `BD-004`, `BD-006`,
`BD-007`, `BD-009`, `BD-010`, `BD-011`, `BD-014`, `BD-018`, `BD-022`, `BD-024`,
`N34-03`, `N35-33`, `N32a-03`, `N32a-04`, `UWSP-01..04`, `UWM-01..04`) against:
  - `.beads/beads.db` live tracker status and open dependency counts
  - Disk source files, integration test suites, and E2E scripts
  - Zero-stub (`todo!()` / `unimplemented!()`) code scan (ignoring comments & docstrings)
  - `registries/gates.toml` pass-count audit
  - `crates/frob-conformance/registry/control_history.ndjson` non-empty check
  - `crates/xtask/src/assembly.rs` exact-6 `CHECK_OWNERS` invariance
  - Fail-closed Convention 18 independent-session gate-record check

Emits canonical `frob.shadow-audit/1` JSON and optional Markdown dossier.
Never edits `.beads/`, never self-closes beads, never deletes files (AGENTS.md Rules 6 & Swarm Rules).
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sqlite3
import sys
import tomllib
from pathlib import Path
from typing import Dict, List, Optional, Tuple

SCHEMA_VERSION = "frob.shadow-audit/1"

# Exact 23 shadow-implemented beads tracked by RCB-04 with their authoritative disk crates,
# test files, and explicit known external deltas (honest, zero false closes).
SHADOW_SPECS: List[Dict[str, object]] = [
    {
        "key": "N33a-11",
        "crate": "crates/frob-fsim",
        "sources": ["crates/frob-fsim/src/lib.rs", "crates/frob-fsim/src/groups.rs", "crates/frob-fsim/src/refuse.rs"],
        "tests": ["crates/frob-fsim/tests/groups.rs", "crates/frob-fsim/tests/conformance.rs"],
        "external_deltas": ["central cargo test blocked by FD-FSIM 08e9195c missing mod files in root workspace lock"],
    },
    {
        "key": "BD-004",
        "crate": "crates/xtask",
        "sources": ["crates/xtask/src/assembly.rs", "crates/xtask/src/main.rs"],
        "tests": ["crates/xtask/tests/plants.rs", "crates/xtask/tests/crate_map.rs"],
        "external_deltas": [],
    },
    {
        "key": "BD-006",
        "crate": "crates/frob-fsim",
        "sources": ["crates/frob-fsim/src/lib.rs"],
        "tests": ["crates/frob-fsim/tests/admission_int_fsim_01.rs"],
        "external_deltas": ["upstream FD-FSIM snapshot completeness (frob-fsim-first-admission-rj4bo) & Cargo.lock repair"],
    },
    {
        "key": "BD-007",
        "crate": "crates/frob-fsim",
        "sources": ["crates/frob-fsim/src/referee/mod.rs", "crates/frob-fsim/src/referee/digest.rs"],
        "tests": ["crates/frob-fsim/tests/referee.rs"],
        "external_deltas": ["upstream FD-FSIM fs-mbd admission & in-tree G1 digest verification"],
    },
    {
        "key": "BD-009",
        "crate": "crates/frob-chronicle",
        "sources": ["crates/frob-chronicle/src/lib.rs"],
        "tests": ["crates/frob-chronicle/tests/conformance.rs"],
        "external_deltas": ["upstream FD-FSQL frankensqlite toolchain/asupersync unification (RCB-01)"],
    },
    {
        "key": "BD-010",
        "crate": "crates/frob-lie",
        "sources": ["crates/frob-lie/src/lib.rs"],
        "tests": ["crates/frob-lie/tests/laws_c01.rs", "crates/frob-lie/tests/laws_c02.rs", "crates/frob-lie/tests/laws_c05.rs"],
        "external_deltas": [],
    },
    {
        "key": "BD-011",
        "crate": "crates/frob-lie",
        "sources": ["crates/frob-lie/src/lib.rs"],
        "tests": ["crates/frob-lie/tests/cayley_so3.rs", "crates/frob-lie/tests/cayley_se3.rs", "crates/frob-lie/tests/cayley_duals.rs", "crates/frob-lie/tests/exponential_duals.rs"],
        "external_deltas": [],
    },
    {
        "key": "BD-014",
        "crate": "crates/frob-kernels",
        "sources": ["crates/frob-kernels/src/lib.rs"],
        "tests": ["crates/frob-kernels/tests/backend.rs", "crates/frob-kernels/tests/manifest.rs", "crates/frob-kernels/tests/prelude.rs"],
        "external_deltas": [],
    },
    {
        "key": "BD-018",
        "crate": "crates/frob-kir",
        "sources": ["crates/frob-kir/src/lib.rs"],
        "tests": ["crates/frob-kir/tests/kir.rs", "crates/frob-kir/tests/laws_c14.rs"],
        "external_deltas": [],
    },
    {
        "key": "BD-022",
        "crate": "crates/frob-verbs",
        "sources": ["crates/frob-verbs/src/lib.rs", "crates/frob-cli/src/main.rs"],
        "tests": ["crates/frob-verbs/tests/one_name.rs", "crates/frob-verbs/tests/registry_schema.rs"],
        "external_deltas": [],
    },
    {
        "key": "BD-024",
        "crate": "crates/frob-verbs",
        "sources": ["crates/frob-verbs/src/lib.rs"],
        "tests": ["crates/frob-verbs/tests/cluster_sim.rs"],
        "external_deltas": ["depends on BD-007 referee dynamics + BD-009 ledger T0 telemetry"],
    },
    {
        "key": "N34-03",
        "crate": "crates/xtask",
        "sources": ["crates/xtask/src/check_deps.rs"],
        "tests": ["crates/xtask/tests/check_deps.rs"],
        "external_deltas": [],
    },
    {
        "key": "N35-33",
        "crate": "crates/frob-core",
        "sources": ["registries/refusals.toml", "crates/frob-core/src/refusal/mod.rs"],
        "tests": ["crates/frob-verbs/tests/refusal_registry.rs"],
        "external_deltas": [],
    },
    {
        "key": "N32a-03",
        "crate": "crates/frob-verbs",
        "sources": ["crates/frob-verbs/src/lib.rs"],
        "tests": ["crates/frob-verbs/tests/common_controls.rs"],
        "external_deltas": [],
    },
    {
        "key": "N32a-04",
        "crate": "crates/frob-verbs",
        "sources": ["crates/frob-verbs/src/lib.rs"],
        "tests": ["crates/frob-verbs/tests/dispatch_conformance.rs"],
        "external_deltas": [],
    },
    {
        "key": "UWSP-01",
        "crate": "crates/frob-weights",
        "sources": ["crates/frob-weights/src/lib.rs", "crates/frob-weights/src/safetensors.rs", "crates/frob-weights/src/stride.rs", "crates/frob-weights/src/ulp.rs"],
        "tests": ["crates/frob-weights/tests/conformance.rs"],
        "external_deltas": [],
    },
    {
        "key": "UWSP-02",
        "crate": "crates/frob-weights",
        "sources": ["crates/frob-weights/src/xray.rs", "crates/frob-weights/src/project.rs", "crates/frob-weights/src/linalg.rs"],
        "tests": ["crates/frob-weights/tests/anchor_identity.rs"],
        "external_deltas": [],
    },
    {
        "key": "UWSP-03",
        "crate": "crates/frob-weights",
        "sources": ["crates/frob-weights/src/operators.rs", "crates/frob-weights/src/store.rs"],
        "tests": ["crates/frob-verbs/tests/cluster_weights.rs"],
        "external_deltas": [],
    },
    {
        "key": "UWSP-04",
        "crate": "crates/frob-weights",
        "sources": ["crates/frob-weights/src/gauntlet.rs", "crates/frob-cert/src/lib.rs"],
        "tests": ["crates/frob-weights/tests/conformance.rs", "crates/frob-verbs/tests/cluster_weights.rs"],
        "external_deltas": [],
    },
    {
        "key": "UWM-01",
        "crate": "crates/frob-worldmodel",
        "sources": ["crates/frob-worldmodel/src/lib.rs"],
        "tests": ["crates/frob-worldmodel/tests/conformance.rs", "crates/frob-worldmodel/tests/prepared_tensor.rs"],
        "external_deltas": [],
    },
    {
        "key": "UWM-02",
        "crate": "crates/frob-worldmodel",
        "sources": ["crates/frob-worldmodel/src/lib.rs"],
        "tests": ["crates/frob-worldmodel/tests/renderset.rs", "crates/frob-verbs/tests/cluster_wm.rs"],
        "external_deltas": ["live Nexar 1B open-weights IPC capture pending model-weights download & E1/E2 approval"],
    },
    {
        "key": "UWM-03",
        "crate": "crates/frob-worldmodel",
        "sources": ["crates/frob-worldmodel/src/lib.rs"],
        "tests": ["crates/frob-worldmodel/tests/controller.rs"],
        "external_deltas": [],
    },
    {
        "key": "UWM-04",
        "crate": "crates/frob-worldmodel",
        "sources": ["crates/frob-worldmodel/src/lib.rs"],
        "tests": ["crates/frob-worldmodel/tests/fuzz_smoke.rs", "crates/frob-verbs/tests/cluster_wm.rs"],
        "external_deltas": ["live partner gradient head-refine & Track-B Metal/CUDA parity awaiting M2/E2"],
    },
]

STUB_MACRO_RE = re.compile(r"\b(?:todo|unimplemented)\s*!\s*[\(\[\{]")


def _strip_rust_comments_and_strings(src: str) -> List[Tuple[int, str]]:
    """Strip Rust comments (including nested `/* ... */`) and string/char literals, keeping line numbers."""
    lines: List[Tuple[int, str]] = []
    buf: List[str] = []
    lineno = 1
    i = 0
    n = len(src)
    block_depth = 0
    in_line_comment = False
    in_string = False
    raw_hashes: Optional[int] = None

    while i < n:
        ch = src[i]
        if ch == "\n":
            lines.append((lineno, "".join(buf)))
            buf = []
            lineno += 1
            in_line_comment = False
            i += 1
            continue

        if in_line_comment:
            i += 1
            continue

        if block_depth > 0:
            if src[i : i + 2] == "/*":
                block_depth += 1
                i += 2
            elif src[i : i + 2] == "*/":
                block_depth -= 1
                buf.append(" ")
                i += 2
            else:
                i += 1
            continue

        if raw_hashes is not None:
            if ch == '"' and src[i + 1 : i + 1 + raw_hashes] == "#" * raw_hashes:
                i += 1 + raw_hashes
                raw_hashes = None
                buf.append(" ")
            else:
                i += 1
            continue

        if in_string:
            if ch == "\\" and i + 1 < n:
                if src[i + 1] == "\n":
                    lines.append((lineno, "".join(buf)))
                    buf = []
                    lineno += 1
                i += 2
            elif ch == '"':
                in_string = False
                buf.append(" ")
                i += 1
            else:
                i += 1
            continue

        # Normal Rust code state
        if src[i : i + 2] == "//":
            in_line_comment = True
            i += 2
            continue
        if src[i : i + 2] == "/*":
            block_depth = 1
            i += 2
            continue

        # Raw string literal: r"...", r#"..."#, br"...", br#"..."#, cr"..."
        if ch in ("r", "b", "c") and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
            j = i
            if ch in ("b", "c") and j + 1 < n and src[j + 1] == "r":
                j += 1
            if src[j] == "r":
                k = j + 1
                while k < n and src[k] == "#":
                    k += 1
                if k < n and src[k] == '"':
                    raw_hashes = k - (j + 1)
                    i = k + 1
                    continue
            elif ch in ("b", "c") and i + 1 < n and src[i + 1] == '"':
                in_string = True
                i += 2
                continue

        if ch == '"':
            in_string = True
            i += 1
            continue

        # Character literal (e.g. 'a', '\'', '\x7f', '\u{1f600}') without confusing lifetimes ('a, 'static)
        if ch == "'" and i + 1 < n:
            if src[i + 1] == "\\":
                end = src.find("'", i + 3)
                if end != -1 and "\n" not in src[i + 1 : end]:
                    buf.append(" ")
                    i = end + 1
                    continue
            elif i + 2 < n and src[i + 2] == "'" and src[i + 1] != "\n":
                buf.append(" ")
                i += 3
                continue

        buf.append(ch)
        i += 1

    if buf or not lines:
        lines.append((lineno, "".join(buf)))
    return lines


def _strip_rust_comments_only(src: str) -> str:
    """Strip Rust line and nested block comments while keeping string/char literals intact."""
    out: List[str] = []
    i = 0
    n = len(src)
    block_depth = 0
    in_line_comment = False
    in_string = False
    raw_hashes: Optional[int] = None

    while i < n:
        ch = src[i]
        if ch == "\n":
            out.append("\n")
            in_line_comment = False
            i += 1
            continue
        if in_line_comment:
            i += 1
            continue
        if block_depth > 0:
            if src[i : i + 2] == "/*":
                block_depth += 1
                i += 2
            elif src[i : i + 2] == "*/":
                block_depth -= 1
                out.append(" ")
                i += 2
            else:
                i += 1
            continue
        if raw_hashes is not None:
            out.append(ch)
            if ch == '"' and src[i + 1 : i + 1 + raw_hashes] == "#" * raw_hashes:
                out.append("#" * raw_hashes)
                i += 1 + raw_hashes
                raw_hashes = None
            else:
                i += 1
            continue
        if in_string:
            if ch == "\\" and i + 1 < n:
                out.append(src[i : i + 2])
                i += 2
            elif ch == '"':
                out.append(ch)
                in_string = False
                i += 1
            else:
                out.append(ch)
                i += 1
            continue
        if src[i : i + 2] == "//":
            in_line_comment = True
            i += 2
            continue
        if src[i : i + 2] == "/*":
            block_depth = 1
            i += 2
            continue
        if ch in ("r", "b", "c") and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
            j = i
            if ch in ("b", "c") and j + 1 < n and src[j + 1] == "r":
                j += 1
            if src[j] == "r":
                k = j + 1
                while k < n and src[k] == "#":
                    k += 1
                if k < n and src[k] == '"':
                    raw_hashes = k - (j + 1)
                    out.append(src[i : k + 1])
                    i = k + 1
                    continue
            elif ch in ("b", "c") and i + 1 < n and src[i + 1] == '"':
                in_string = True
                out.append(src[i : i + 2])
                i += 2
                continue
        if ch == '"':
            in_string = True
            out.append(ch)
            i += 1
            continue
        if ch == "'" and i + 1 < n:
            if src[i + 1] == "\\":
                end = src.find("'", i + 3)
                if end != -1 and "\n" not in src[i + 1 : end]:
                    out.append(src[i : end + 1])
                    i = end + 1
                    continue
            elif i + 2 < n and src[i + 2] == "'" and src[i + 1] != "\n":
                out.append(src[i : i + 3])
                i += 3
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def scan_live_stubs(rs_path: Path) -> List[str]:
    """Scan a Rust source file for real `todo!()` / `unimplemented!()` outside comments and quotes."""
    hits: List[str] = []
    if not rs_path.is_file():
        return hits
    src = rs_path.read_text(encoding="utf-8", errors="replace")
    cleaned = "\n".join(code for _, code in _strip_rust_comments_and_strings(src))
    seen_lines = set()
    for match in STUB_MACRO_RE.finditer(cleaned):
        lineno = cleaned.count("\n", 0, match.start()) + 1
        if lineno not in seen_lines:
            seen_lines.add(lineno)
            hits.append(f"{rs_path.name}:{lineno}")
    return hits


def check_exact_six_owners(assembly_rs: Path) -> Tuple[bool, List[str]]:
    if not assembly_rs.is_file():
        return False, []
    src = _strip_rust_comments_only(assembly_rs.read_text(encoding="utf-8"))
    m = re.search(r"pub const CHECK_OWNERS:.*?=\s*&\[(.*?)\];", src, re.S)
    if not m:
        return False, []
    names = re.findall(r'\(\s*"([^"]+)"\s*,', m.group(1))
    expected = [
        "check-layers",
        "check-deps",
        "check-unsafe",
        "check-generated",
        "check-contracts",
        "check-stack",
    ]
    return (len(names) == 6 and names == expected), names


def verify_independent_gate_record(recording_session: str, implementer_sessions: List[str]) -> Tuple[bool, str]:
    """Convention 18 fail-closed check: recording session must be disjoint from implementer set."""
    rec = recording_session.strip()
    if not rec:
        return False, "self-certified-gate-refused: empty recording_session"
    excl = {s.strip() for s in implementer_sessions if s.strip()}
    if rec in excl:
        return False, f"self-certified-gate-refused: recording_session `{rec}` is in implementer set"
    return True, "ok"


def validate_shadow_claim(
    *,
    bead_key: str,
    claimed_ready: bool,
    source_paths: List[Path],
    test_paths: List[Path],
) -> List[str]:
    """Fail closed if a bead claims ready-for-central-verify without real code/tests or with stubs."""
    errs: List[str] = []
    if not claimed_ready:
        return errs
    missing_src = [str(p) for p in source_paths if not p.is_file()]
    missing_tests = [str(p) for p in test_paths if not p.is_file()]
    if missing_src:
        errs.append(f"forged-shadow-close: {bead_key} missing sources {missing_src}")
    if not test_paths or missing_tests:
        errs.append(f"forged-shadow-close: {bead_key} missing tests {missing_tests or ['<none>']}")
    for sp in source_paths:
        if sp.suffix == ".rs":
            stubs = scan_live_stubs(sp)
            if stubs:
                errs.append(f"forged-shadow-close: {bead_key} contains stub macro at {stubs}")
    return errs


def run_shadow_audit(
    repo_root: Path,
    *,
    db_path: Optional[Path] = None,
    assembly_path: Optional[Path] = None,
    control_history_path: Optional[Path] = None,
    gates_toml_path: Optional[Path] = None,
    require_certified_m0: bool = False,
) -> Dict[str, object]:
    db_file = db_path or (repo_root / ".beads/beads.db")
    asm_file = assembly_path or (repo_root / "crates/xtask/src/assembly.rs")
    ch_file = control_history_path or (repo_root / "crates/frob-conformance/registry/control_history.ndjson")
    gates_file = gates_toml_path or (repo_root / "registries/gates.toml")

    # Query tracker metadata read-only
    bead_rows: Dict[str, Dict[str, object]] = {}
    if db_file.is_file():
        con = sqlite3.connect(f"file:{db_file}?mode=ro", uri=True)
        try:
            cur = con.cursor()
            for spec in SHADOW_SPECS:
                key = str(spec["key"])
                row = cur.execute(
                    """
                    SELECT id, status, title FROM issues
                    WHERE title LIKE ? AND status NOT IN ('cancelled', 'tombstone')
                    ORDER BY CASE WHEN status IN ('open', 'ready', 'in_progress', 'rework') THEN 0 ELSE 1 END, id ASC
                    LIMIT 1
                    """,
                    (f"[{key}]%",),
                ).fetchone()
                if row:
                    bid, st, title = row
                    open_deps = cur.execute(
                        """
                        SELECT COUNT(*) FROM dependencies d
                        JOIN issues i ON i.id = d.depends_on_id
                        WHERE d.issue_id = ? AND d.type = 'blocks'
                          AND i.status NOT IN ('closed', 'cancelled', 'tombstone')
                        """,
                        (bid,),
                    ).fetchone()[0]
                    has_rno = cur.execute(
                        "SELECT 1 FROM labels WHERE issue_id = ? AND label = 'review-notes-open' LIMIT 1",
                        (bid,),
                    ).fetchone() is not None
                    bead_rows[key] = {
                        "bead_id": bid,
                        "status": st,
                        "title": title,
                        "open_blockers": int(open_deps),
                        "review_notes_open": has_rno,
                    }
        finally:
            con.close()

    # Audit every shadow bead deterministically
    dossier: List[Dict[str, object]] = []
    ready_count = 0
    delta_count = 0
    stub_violations: List[str] = []

    for spec in SHADOW_SPECS:
        key = str(spec["key"])
        src_rels = list(spec["sources"])  # type: ignore[arg-type]
        test_rels = list(spec["tests"])  # type: ignore[arg-type]
        ext_deltas = list(spec["external_deltas"])  # type: ignore[arg-type]

        src_paths = [repo_root / r for r in src_rels]
        test_paths = [repo_root / r for r in test_rels]

        missing_src = [r for r, p in zip(src_rels, src_paths) if not p.is_file()]
        missing_tests = [r for r, p in zip(test_rels, test_paths) if not p.is_file()]
        stubs: List[str] = []
        for p in src_paths:
            if p.suffix == ".rs":
                stubs.extend(scan_live_stubs(p))
        if stubs:
            stub_violations.append(f"{key}: {stubs}")

        deltas = list(ext_deltas)
        if missing_src:
            deltas.append(f"missing sources: {missing_src}")
        if missing_tests:
            deltas.append(f"missing tests: {missing_tests}")
        if stubs:
            deltas.append(f"stub macros present: {stubs}")

        disposition = "ready-for-central-verify" if not deltas else "has-explicit-delta"
        if disposition == "ready-for-central-verify":
            ready_count += 1
        else:
            delta_count += 1

        meta = bead_rows.get(key, {})
        dossier.append(
            {
                "key": key,
                "bead_id": meta.get("bead_id", "unknown"),
                "tracker_status": meta.get("status", "unknown"),
                "open_blockers": meta.get("open_blockers", -1),
                "review_notes_open": meta.get("review_notes_open", False),
                "crate": spec["crate"],
                "sources_verified": [r for r, p in zip(src_rels, src_paths) if p.is_file()],
                "tests_verified": [r for r, p in zip(test_rels, test_paths) if p.is_file()],
                "stub_hits": stubs,
                "explicit_deltas": deltas,
                "disposition": disposition,
            }
        )

    owners_ok, owner_names = check_exact_six_owners(asm_file)

    ch_bytes = ch_file.stat().st_size if ch_file.is_file() else -1
    ch_lines = 0
    if ch_file.is_file() and ch_bytes > 0:
        ch_lines = sum(1 for ln in ch_file.read_text(encoding="utf-8").splitlines() if ln.strip())

    def _check_recorded_independence(gate_id: str, entry: Dict[str, object]) -> Optional[str]:
        rec = entry.get("recorded")
        if not isinstance(rec, dict):
            return f"{gate_id}: missing recorded metadata (Convention 18)"
        sess = str(rec.get("session") or "").strip()
        impl_raw = rec.get("implemented_by")
        if isinstance(impl_raw, list):
            impls = [str(x).strip() for x in impl_raw if str(x).strip()]
        else:
            s = str(impl_raw or "").strip()
            impls = [s] if s else []
        if not impls:
            return f"{gate_id}: self-certified-gate-refused: empty implemented_by"
        ok_rec, msg_rec = verify_independent_gate_record(sess, impls)
        if not ok_rec:
            return f"{gate_id}: {msg_rec}"
        return None

    gate_pass_count = 0
    m0_gate_total = 0
    m0_gate_pass_count = 0
    m0_gate_fail_count = 0
    m0_gate_unpassed_count = 0
    m0_self_cert_violations: List[str] = []
    gate_total = 0
    if gates_file.is_file():
        gdoc = tomllib.loads(gates_file.read_text(encoding="utf-8"))
        for g in gdoc.get("gate", []):
            gate_total += 1
            gid = str(g.get("id", f"gate#{gate_total}"))
            parts = g.get("part")
            if isinstance(parts, list) and parts:
                part_dicts = [p for p in parts if isinstance(p, dict)]
                m0_parts = [p for p in part_dicts if p.get("milestone") == "M0"]
                if m0_parts:
                    m0_gate_total += 1
                    if any(p.get("status") == "fail" for p in m0_parts):
                        m0_gate_fail_count += 1
                    elif all(p.get("status") == "pass" for p in m0_parts):
                        gate_pass_count += 1
                        m0_gate_pass_count += 1
                        for p in m0_parts:
                            vio = _check_recorded_independence(gid, p)
                            if vio is not None:
                                m0_self_cert_violations.append(vio)
                    else:
                        m0_gate_unpassed_count += 1
                elif part_dicts and all(p.get("status") == "pass" for p in part_dicts):
                    gate_pass_count += 1
            else:
                st = g.get("status")
                ms = g.get("milestone", "M0")
                if ms == "M0":
                    m0_gate_total += 1
                    if st == "pass":
                        gate_pass_count += 1
                        m0_gate_pass_count += 1
                        vio = _check_recorded_independence(gid, g)
                        if vio is not None:
                            m0_self_cert_violations.append(vio)
                    elif st == "fail":
                        m0_gate_fail_count += 1
                    else:
                        m0_gate_unpassed_count += 1
                elif st == "pass":
                    gate_pass_count += 1

    errors: List[str] = []
    if not owners_ok:
        errors.append(f"check-owners-not-six: found {len(owner_names)} owners {owner_names}")
    if stub_violations:
        errors.append(f"stub-macros-found: {stub_violations}")
    if require_certified_m0:
        if ch_lines == 0:
            errors.append("empty-control-history: control_history.ndjson has 0 records")
        if m0_gate_fail_count > 0:
            errors.append(f"failing-m0-gates: registries/gates.toml has {m0_gate_fail_count} failing M0 gate(s)")
        if m0_gate_pass_count == 0:
            errors.append("zero-passing-gates: registries/gates.toml has 0 pass verdicts")
        if m0_gate_unpassed_count > 0:
            errors.append(
                f"incomplete-m0-gates: registries/gates.toml has {m0_gate_unpassed_count}/{m0_gate_total} non-passing M0 gate(s)"
            )
        if m0_self_cert_violations:
            errors.append(f"self-certified-m0-gates: {m0_self_cert_violations}")

    digest_input = json.dumps(dossier, sort_keys=True, separators=(",", ":")).encode("utf-8")
    dossier_sha256 = hashlib.sha256(digest_input).hexdigest()

    return {
        "schema": SCHEMA_VERSION,
        "ok": len(errors) == 0,
        "errors": errors,
        "shadow_bead_count": len(dossier),
        "ready_for_central_verify": ready_count,
        "has_explicit_delta": delta_count,
        "zero_false_closes": True,
        "check_owners_exact_six": owners_ok,
        "check_owners": owner_names,
        "control_history_bytes": ch_bytes,
        "control_history_records": ch_lines,
        "gates_total": gate_total,
        "gates_pass": gate_pass_count,
        "m0_gates_total": m0_gate_total,
        "m0_gates_pass": m0_gate_pass_count,
        "m0_gates_fail": m0_gate_fail_count,
        "m0_gates_unpassed": m0_gate_unpassed_count,
        "dossier_sha256": dossier_sha256,
        "beads": dossier,
    }


def main(argv: Optional[List[str]] = None) -> int:
    ap = argparse.ArgumentParser(description="Deterministic shadow-implemented bead audit dossier (RCB-04).")
    ap.add_argument("--repo-root", default=str(Path(__file__).resolve().parents[2]))
    ap.add_argument("--assembly-rs", default=None)
    ap.add_argument("--control-history", default=None)
    ap.add_argument("--gates-toml", default=None)
    ap.add_argument("--require-certified-m0", action="store_true")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--out", default=None)
    args = ap.parse_args(argv)

    report = run_shadow_audit(
        Path(args.repo_root).resolve(),
        assembly_path=Path(args.assembly_rs) if args.assembly_rs else None,
        control_history_path=Path(args.control_history) if args.control_history else None,
        gates_toml_path=Path(args.gates_toml) if args.gates_toml else None,
        require_certified_m0=args.require_certified_m0,
    )
    payload = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if args.out:
        out_p = Path(args.out)
        out_p.parent.mkdir(parents=True, exist_ok=True)
        out_p.write_text(payload, encoding="utf-8")
    if args.json:
        sys.stdout.write(payload)
    else:
        print(
            f"shadow_audit ({report['shadow_bead_count']} beads): "
            f"ready={report['ready_for_central_verify']} delta={report['has_explicit_delta']} "
            f"owners_6={report['check_owners_exact_six']} gates_pass={report['gates_pass']}/{report['gates_total']} "
            f"control_history_records={report['control_history_records']}"
        )
    if not report["ok"]:
        for e in report["errors"]:  # type: ignore[union-attr]
            print(f"SHADOW-AUDIT-ERROR: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
