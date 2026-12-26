#!/usr/bin/env python3
"""Bounded FIFO-handshake regressions for nested scripts/lib/envelope_guard.py (0zbt6).

Exercises the real scripts/lib/envelope.sh (`frob_envelope_run`), scripts/test_product.sh,
and embedded scripts/lib/envelope_guard.py supervisor with TERM/INT/HUP-resistant children
and grandchildren, FIFO readiness handshakes, externally verified pipe closure, and FIFO
liveness-guard cleanup on failure (zero racing sleeps, zero raw-PID kills).

Run: python3 -B scripts/lib/tests/test_envelope_guard.py
"""
from __future__ import annotations

import json
import os
import select
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from contextlib import contextmanager
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
LIB_DIR = TESTS_DIR.parent
REPO_ROOT = LIB_DIR.parent.parent
ENVELOPE_SH = LIB_DIR / "envelope.sh"
GUARD_PY = LIB_DIR / "envelope_guard.py"
TEST_PRODUCT_SH = LIB_DIR.parent / "test_product.sh"

FIFO_TIMEOUT_S = 25.0
WATCHDOG_S = 30.0


@contextmanager
def _liveness_guard(path: Path):
    """Hold the sole write fd to a FIFO; closing (manually or on exit) sends EOF to readers."""
    os.mkfifo(path)
    r_fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
    try:
        w_fd = os.open(path, os.O_WRONLY)  # ubs:ignore — POSIX FIFO writer handle closed in finally
    finally:
        os.close(r_fd)
    holder = [w_fd]

    def release() -> None:
        if holder:
            os.close(holder.pop())

    try:
        yield release
    finally:
        release()


@contextmanager
def _fifo_reader(path: Path):
    """Open a readiness FIFO non-blockingly and always close its descriptor."""
    os.mkfifo(path)
    fd = os.open(path, os.O_RDWR | os.O_NONBLOCK)  # ubs:ignore — nonblocking FIFO fd closed in finally
    try:
        yield fd
    finally:
        os.close(fd)


def _read_fifo_line(
    fd: int, timeout: float = FIFO_TIMEOUT_S, proc: subprocess.Popen | None = None
) -> str:
    """Read one newline-terminated line from a nonblocking FIFO fd without sleep loops."""
    deadline = time.monotonic() + timeout
    buf = bytearray()
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError(
                f"FIFO readiness line not received within {timeout:.1f}s (got {bytes(buf)!r})"
            )
        ready, _, _ = select.select([fd], [], [], min(remaining, 0.2))
        if ready:
            try:
                chunk = os.read(fd, 4096)
            except BlockingIOError:
                chunk = b""
            if chunk:
                buf.extend(chunk)
                if b"\n" in buf:
                    return buf.split(b"\n", 1)[0].decode("utf-8")
        if proc is not None and proc.poll() is not None:
            # Drain once more in case writer flushed just before exit.
            try:
                tail = os.read(fd, 4096)
            except BlockingIOError:
                tail = b""
            if tail:
                buf.extend(tail)
                if b"\n" in buf:
                    return buf.split(b"\n", 1)[0].decode("utf-8")
            out, err = proc.communicate(timeout=5.0)
            raise RuntimeError(
                f"watched process exited {proc.returncode} before FIFO ready "
                f"(got {bytes(buf)!r}); stdout={out!r} stderr={err!r}"
            )


def _wait_gone(pid: int, timeout: float = 5.0) -> bool:
    """Wait up to `timeout` seconds for `pid` to disappear (ESRCH)."""
    deadline = time.monotonic() + timeout
    while True:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return True
        except PermissionError:
            return False
        if time.monotonic() >= deadline:
            return False
        time.sleep(0.01)


def _stop_owned(proc: subprocess.Popen) -> None:
    """Terminate an owned session-leader Popen only while still unreaped, reap it, and close pipes."""
    try:
        if proc.returncode is None:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            except PermissionError:
                try:
                    proc.kill()
                except OSError:
                    pass
            try:
                proc.wait(timeout=5.0)
            except subprocess.TimeoutExpired:
                pass
    finally:
        for stream in (proc.stdout, proc.stderr, proc.stdin):
            if stream is not None:
                try:
                    stream.close()
                except OSError:
                    pass


@contextmanager
def _managed_popen(argv: list[str], *, env: dict[str, str] | None = None):
    """Spawn a session-leader subprocess and guarantee bounded cleanup, reaping, and pipe closure."""
    proc = subprocess.Popen(
        argv,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        env=env,
        start_new_session=True,
    )
    try:
        yield proc
    finally:
        _stop_owned(proc)


def _write_script(path: Path, body: str) -> str:
    path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return str(path)


def _clean_env(scratch: Path, log_file: Path) -> dict[str, str]:
    """Isolated environment starting a fresh root envelope even when invoked inside precommit.sh."""
    env = dict(os.environ)
    for key in (
        "FROB_ENVELOPE_TREE",
        "FROB_ENVELOPE_ANCESTORS",
        "FROB_ENVELOPE_OUTER_SID",
        "E2E_META_DIR",
        "E2E_LOG_FILE",
        "E2E_TRANSCRIPT_FILE",
        "E2E_RUN_ID",
        "FROB_E2E_TOOL",
    ):
        env.pop(key, None)
    env["FROB_REPO_ROOT"] = str(REPO_ROOT)
    env["BIG_SCRATCH"] = str(scratch)
    env["E2E_META_DIR"] = str(scratch / "meta")
    env["FROB_ENVELOPE_LOG_FILE"] = str(log_file)
    return env


def _load_ndjson(path: Path) -> list[dict]:
    events: list[dict] = []
    for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        try:
            events.append(json.loads(line))
        except json.JSONDecodeError as exc:
            raise AssertionError(f"{path}:{lineno}: invalid NDJSON: {exc}") from exc
    return events


def _wall_s_metric(events: list[dict]) -> float:
    for ev in events:
        if ev.get("event") == "metric" and ev.get("name") == "wall_s":
            return float(ev["value"])
    raise AssertionError(f"wall_s metric missing from events: {events}")


def _resistant_tree_script(
    path: Path, guard: Path, ready: Path, *, leader_release: Path | None = None
) -> str:
    """TERM/INT/HUP-resistant child + grandchild inheriting stdout/stderr, synced via FIFOs."""
    if leader_release is not None:
        body = (
            "trap '' TERM INT HUP\n"
            f'exec 3< "{guard}"\n'
            "( trap '' TERM INT HUP; IFS= read -r _ <&3 ) &\n"
            "gpid=$!\n"
            f"printf '%s %s\\n' \"$$\" \"$gpid\" > \"{ready}\"\n"
            f'exec 4< "{leader_release}"\n'
            "IFS= read -r _ <&4 || true\n"
            "exit 0\n"
        )
    else:
        body = (
            "trap '' TERM INT HUP\n"
            f'exec 3< "{guard}"\n'
            "( trap '' TERM INT HUP; IFS= read -r _ <&3 ) &\n"
            "gpid=$!\n"
            f"printf '%s %s\\n' \"$$\" \"$gpid\" > \"{ready}\"\n"
            'wait "$gpid"\n'
        )
    return _write_script(path, body)


class NestedEnvelopeGuardTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="frob-envguard-")
        self.d = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    @contextmanager
    def _envelope(
        self,
        cmd: list[str],
        *,
        wall_s: str,
        mem_gib: str | None = None,
        log_file: Path,
        scratch: Path,
        extra_env: dict[str, str] | None = None,
    ):
        argv = ["sh", str(ENVELOPE_SH), "run", "--wall-s", wall_s]
        if mem_gib is not None:
            argv.extend(["--mem-gib", mem_gib])
        argv.append("--")
        argv.extend(cmd)
        env = _clean_env(scratch, log_file)
        if extra_env:
            env.update(extra_env)
        with _managed_popen(argv, env=env) as proc:
            yield proc

    def test_standalone_wall_timeout_preserves_deadline_and_skips_pgids_file(self):
        scratch = self.d / "standalone"
        scratch.mkdir()
        guard = scratch / "guard.fifo"
        ready = scratch / "ready.fifo"
        log_file = scratch / "env.ndjson"
        child = _resistant_tree_script(scratch / "leaf.sh", guard, ready)

        with (
            _liveness_guard(guard),
            _fifo_reader(ready) as ready_fd,
            self._envelope([child], wall_s="2.0", log_file=log_file, scratch=scratch) as outer,
        ):
            pids = [int(tok) for tok in _read_fifo_line(ready_fd, proc=outer).split()]
            self.assertEqual(len(pids), 2, pids)
            out, err = outer.communicate(timeout=WATCHDOG_S)
            self.assertEqual(outer.returncode, 124, out + err)
            for pid in pids:
                self.assertTrue(_wait_gone(pid), f"standalone descendant {pid} survived timeout")

        pgids_files = list((scratch / "meta").glob("*.pgids"))
        self.assertEqual(pgids_files, [], f"standalone run must not create .pgids files: {pgids_files}")
        events = _load_ndjson(log_file)
        self.assertLess(_wall_s_metric(events), 4.0, events)
        self.assertTrue(
            any(e.get("event") == "assert" and e.get("status") == "fail" and "wall_time" in e.get("name", "") for e in events),
            events,
        )

    def test_nested_registration_failure_never_starts_an_untracked_command(self):
        # The first nested guard creates its registry lazily. If it cannot
        # append there it must refuse the command before it leaves the group.
        for kind in ("directory", "symlink", "hardlink", "fifo"):
            with self.subTest(kind=kind):
                scratch = self.d / kind
                scratch.mkdir()
                marker = scratch / "ran"
                leaf = _write_script(scratch / "leaf.sh", f'printf ran > "{marker}"\n')
                target = scratch / "unrelated"
                target.write_text("preserve\n", encoding="ascii")
                registry = scratch / "registry"
                if kind == "directory":
                    registry.mkdir()
                elif kind == "symlink":
                    registry.symlink_to(target)
                elif kind == "hardlink":
                    registry.hardlink_to(target)
                else:
                    os.mkfifo(registry)
                wrapper = _write_script(
                    scratch / "nested.sh",
                    f'export FROB_ENVELOPE_TREE="{registry}"\n'
                    f'export FROB_ENVELOPE_LOG_FILE="{scratch}/inner.ndjson"\n'
                    f'exec sh "{ENVELOPE_SH}" run --wall-s 5 -- "{leaf}"\n',
                )
                with self._envelope(
                    [wrapper], wall_s="10", log_file=scratch / "outer.ndjson", scratch=scratch
                ) as outer:
                    out, err = outer.communicate(timeout=WATCHDOG_S)
                self.assertEqual(target.read_text(encoding="ascii"), "preserve\n")
                self.assertFalse(marker.exists(), out + err)
                self.assertEqual(outer.returncode, 126, out + err)
                self.assertIn("nested", err)

    def test_nested_wall_timeout_kills_resistant_child_and_grandchild_and_closes_pipes(self):
        scratch = self.d / "nested_wall"
        scratch.mkdir()
        guard = scratch / "guard.fifo"
        ready = scratch / "ready.fifo"
        log_file = scratch / "outer.ndjson"
        inner_log = scratch / "inner.ndjson"
        leaf = _resistant_tree_script(scratch / "leaf.sh", guard, ready)
        inner_wrapper = _write_script(
            scratch / "inner.sh",
            f'FROB_ENVELOPE_LOG_FILE="{inner_log}" exec sh "{ENVELOPE_SH}" run --wall-s 30 -- "{leaf}"\n',
        )

        with (
            _liveness_guard(guard),
            _fifo_reader(ready) as ready_fd,
            self._envelope([inner_wrapper], wall_s="6.0", log_file=log_file, scratch=scratch) as outer,
        ):
            pids = [int(tok) for tok in _read_fifo_line(ready_fd, proc=outer).split()]
            self.assertEqual(len(pids), 2, pids)
            # communicate() returns only after stdout and stderr pipes have zero live writers.
            out, err = outer.communicate(timeout=WATCHDOG_S)
            self.assertEqual(outer.returncode, 124, out + err)
            for pid in pids:
                self.assertTrue(_wait_gone(pid), f"nested descendant {pid} survived outer wall timeout")

        events = _load_ndjson(log_file)
        self.assertLess(_wall_s_metric(events), 8.5, events)
        self.assertTrue(
            any(e.get("event") == "assert" and e.get("status") == "fail" and "wall_time" in e.get("name", "") for e in events),
            events,
        )

    def test_nested_external_signals_kill_resistant_tree_and_preserve_exit_codes(self):
        for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
            with self.subTest(signal=sig.name):
                scratch = self.d / f"nested_{sig.name.lower()}"
                scratch.mkdir()
                guard = scratch / "guard.fifo"
                ready = scratch / "ready.fifo"
                log_file = scratch / "outer.ndjson"
                inner_log = scratch / "inner.ndjson"
                leaf = _resistant_tree_script(scratch / "leaf.sh", guard, ready)
                inner_wrapper = _write_script(
                    scratch / "inner.sh",
                    f'FROB_ENVELOPE_LOG_FILE="{inner_log}" exec sh "{ENVELOPE_SH}" run --wall-s 30 -- "{leaf}"\n',
                )

                with (
                    _liveness_guard(guard),
                    _fifo_reader(ready) as ready_fd,
                    self._envelope([inner_wrapper], wall_s="30", log_file=log_file, scratch=scratch) as outer,
                ):
                    pids = [int(tok) for tok in _read_fifo_line(ready_fd, proc=outer).split()]
                    self.assertEqual(len(pids), 2, pids)
                    for pid in pids:
                        os.kill(pid, 0)
                    outer.send_signal(sig)
                    out, err = outer.communicate(timeout=WATCHDOG_S)
                    self.assertEqual(outer.returncode, 128 + int(sig), out + err)
                    for pid in pids:
                        self.assertTrue(_wait_gone(pid), f"nested descendant {pid} survived outer {sig.name}")

    def test_abrupt_inner_guard_death_cleans_resistant_descendants_and_leaderless_grandchild(self):
        for case, leader_exits in (("leader_alive", False), ("leaderless_grandchild", True)):
            with self.subTest(case=case):
                scratch = self.d / f"abrupt_{case}"
                scratch.mkdir()
                guard = scratch / "guard.fifo"
                ready = scratch / "ready.fifo"
                c1_ready = scratch / "c1_ready.fifo"
                c2_release = scratch / "c2_release.fifo"
                c1_release = scratch / "c1_release.fifo"
                log_file = scratch / "outer.ndjson"
                res_inner = scratch / "inner.kv"
                leaf = _resistant_tree_script(
                    scratch / "leaf.sh", guard, ready, leader_release=c2_release if leader_exits else None
                )
                c1_wait_tail = (
                    f'exec 5< "{c1_release}"\nIFS= read -r _ <&5 || true\n' if leader_exits else ""
                )
                c1 = _write_script(
                    scratch / "c1.sh",
                    f'python3 -I -B "{GUARD_PY}" 30 16 "{res_inner}" "$$" "{leaf}" < /dev/null &\n'
                    "g2=$!\n"
                    f'printf \'%s %s\\n\' "$$" "$g2" > "{c1_ready}"\n'
                    'wait "$g2" || true\n'
                    + c1_wait_tail
                    + "exit 17\n",
                )

                with (
                    _liveness_guard(guard),
                    _liveness_guard(c2_release) as release_c2,
                    _liveness_guard(c1_release) as release_c1,
                    _fifo_reader(ready) as ready_fd,
                    _fifo_reader(c1_ready) as c1_fd,
                    self._envelope([c1], wall_s="30", log_file=log_file, scratch=scratch) as outer,
                ):
                    c1_pid, g2_pid = (int(tok) for tok in _read_fifo_line(c1_fd, proc=outer).split())
                    c2_pid, gc2_pid = (int(tok) for tok in _read_fifo_line(ready_fd, proc=outer).split())
                    # Confirm g2_pid belongs to C1's session before simulating abrupt SIGKILL of G2.
                    self.assertEqual(os.getsid(g2_pid), c1_pid)
                    os.kill(g2_pid, signal.SIGKILL)
                    if leader_exits:
                        self.assertTrue(_wait_gone(g2_pid), "inner guard G2 did not die")
                        release_c2()
                        # C2 exits and is reaped by PID 1; GC2 remains alive in a leaderless PGID.
                        self.assertTrue(_wait_gone(c2_pid), "leader C2 should exit before C1 exits")
                        os.kill(gc2_pid, 0)
                        release_c1()
                    out, err = outer.communicate(timeout=WATCHDOG_S)
                    self.assertEqual(outer.returncode, 17, out + err)
                    for pid in (c2_pid, gc2_pid):
                        self.assertTrue(_wait_gone(pid), f"{case}: descendant {pid} survived abrupt G2 death")

    def test_three_level_subtree_isolation_spares_sibling_and_forged_cross_session_pid(self):
        # Part A: 3-level subtree G1 -> (G2a -> G3a -> resistant C3a+GC3a) || (G2b -> sibling).
        # Synchronized strictly via FIFO readiness handshakes before canceling G2a (zero startup race).
        scratch_a = self.d / "three_level"
        scratch_a.mkdir()
        guard_a = scratch_a / "guard_a.fifo"
        ready_a = scratch_a / "ready_a.fifo"
        ready_b = scratch_a / "ready_b.fifo"
        ready_g2a = scratch_a / "ready_g2a.fifo"
        done_a = scratch_a / "done_a.fifo"
        log_a = scratch_a / "outer.ndjson"
        leaf_a = _resistant_tree_script(scratch_a / "leaf_a.sh", guard_a, ready_a)
        leaf_b = _resistant_tree_script(scratch_a / "leaf_b.sh", guard_a, ready_b)
        g3_wrap = _write_script(
            scratch_a / "g3.sh",
            f'FROB_ENVELOPE_LOG_FILE="{scratch_a}/g3.ndjson" exec sh "{ENVELOPE_SH}" run --wall-s 30 -- "{leaf_a}"\n',
        )
        c1 = _write_script(
            scratch_a / "c1.sh",
            f'FROB_ENVELOPE_LOG_FILE="{scratch_a}/g2b.ndjson" sh "{ENVELOPE_SH}" run --wall-s 30 -- "{leaf_b}" &\n'
            "bp=$!\n"
            f'FROB_ENVELOPE_LOG_FILE="{scratch_a}/g2a.ndjson" sh "{ENVELOPE_SH}" run --wall-s 30 -- "{g3_wrap}" &\n'
            "ap=$!\n"
            f'printf \'%s %s\\n\' "$$" "$ap" > "{ready_g2a}"\n'
            'rc=0; wait "$ap" || rc=$?\n'
            f'printf \'%s\\n\' "$rc" > "{done_a}"\n'
            'wait "$bp"\n',
        )

        with (
            _liveness_guard(guard_a),
            _fifo_reader(ready_a) as fd_a,
            _fifo_reader(ready_b) as fd_b,
            _fifo_reader(ready_g2a) as fd_g2a,
            _fifo_reader(done_a) as fd_done,
            self._envelope([c1], wall_s="30", log_file=log_a, scratch=scratch_a) as outer,
        ):
            c1_pid, g2a_shell_pid = (int(tok) for tok in _read_fifo_line(fd_g2a, proc=outer).split())
            a_pids = [int(tok) for tok in _read_fifo_line(fd_a, proc=outer).split()]
            b_pids = [int(tok) for tok in _read_fifo_line(fd_b, proc=outer).split()]
            self.assertEqual(os.getsid(g2a_shell_pid), c1_pid)
            os.kill(g2a_shell_pid, signal.SIGTERM)
            g2a_rc = int(_read_fifo_line(fd_done, proc=outer).strip())
            self.assertEqual(g2a_rc, 143)
            for pid in a_pids:
                self.assertTrue(_wait_gone(pid), f"3-level descendant {pid} survived G2a SIGTERM")
            # Sibling branch must remain completely untouched.
            for pid in b_pids:
                os.kill(pid, 0)
            # Now cancel G1 and confirm sibling branch terminates cleanly.
            outer.send_signal(signal.SIGTERM)
            out, err = outer.communicate(timeout=WATCHDOG_S)
            self.assertEqual(outer.returncode, 143, out + err)
            for pid in b_pids:
                self.assertTrue(_wait_gone(pid), f"sibling descendant {pid} survived G1 SIGTERM")

        # Part B: Forged unrelated-session PID injected into FROB_ENVELOPE_TREE must never be signaled.
        scratch_b = self.d / "forged"
        scratch_b.mkdir()
        guard_u = scratch_b / "guard_u.fifo"
        ready_u = scratch_b / "ready_u.fifo"
        ready_f = scratch_b / "ready_f.fifo"
        log_b = scratch_b / "outer.ndjson"
        unrelated_script = _write_script(
            scratch_b / "unrelated.sh",
            f'exec 3< "{guard_u}"\nprintf \'%s\\n\' "$$" > "{ready_u}"\nIFS= read -r _ <&3\n',
        )
        forger = _write_script(
            scratch_b / "forger.sh",
            'u_pid="$1"\n'
            'printf \'%s %s\\n\' "$u_pid" "$FROB_ENVELOPE_ANCESTORS" >> "$FROB_ENVELOPE_TREE"\n'
            f'printf \'ready\\n\' > "{ready_f}"\n'
            f'exec 3< "{guard_u}"\n'
            "IFS= read -r _ <&3\n",
        )

        with (
            _liveness_guard(guard_u),
            _fifo_reader(ready_u) as fd_u,
            _fifo_reader(ready_f) as fd_f,
            _managed_popen([unrelated_script]) as unrelated,
        ):
            u_pid = int(_read_fifo_line(fd_u, proc=unrelated).strip())
            self.assertEqual(u_pid, unrelated.pid)
            with self._envelope(
                [forger, str(u_pid)], wall_s="4.0", log_file=log_b, scratch=scratch_b
            ) as outer:
                self.assertEqual(_read_fifo_line(fd_f, proc=outer).strip(), "ready")
                out, err = outer.communicate(timeout=WATCHDOG_S)
                self.assertEqual(outer.returncode, 124, out + err)
                # Unrelated process in another session MUST remain untouched.
                self.assertIsNone(unrelated.poll(), "forged cross-session PID was signaled!")
                os.kill(u_pid, 0)

    def test_nested_primary_memory_budget_enforced_by_outer_guard(self):
        scratch = self.d / "nested_mem"
        scratch.mkdir()
        guard = scratch / "guard.fifo"
        ready = scratch / "ready.fifo"
        log_file = scratch / "outer.ndjson"
        inner_log = scratch / "inner.ndjson"
        alloc_py = scratch / "alloc.py"
        alloc_py.write_text(
            "import os, signal, subprocess, sys, time\n"
            "signal.signal(signal.SIGTERM, signal.SIG_IGN)\n"
            "gc = subprocess.Popen(\n"
            "    ['/bin/sh', '-c', f\"trap '' TERM INT HUP; exec 3< '{sys.argv[1]}'; IFS= read -r _ <&3\"],\n"
            ")\n"
            "with open(sys.argv[2], 'w', encoding='ascii') as fh:\n"
            "    fh.write(f'{os.getpid()} {gc.pid}\\n')\n"
            "chunks = []\n"
            "for i in range(16):\n"
            "    buf = bytearray(16 * 1024 * 1024)\n"
            "    for off in range(0, len(buf), 4096):\n"
            "        buf[off] = (i + 1) & 0xFF\n"
            "    chunks.append(buf)\n"
            "    if len(chunks) >= 9:\n"
            "        time.sleep(0.15)\n"
            "gc.wait()\n"
            "if not chunks:\n"
            "    sys.exit(1)\n",
            encoding="utf-8",
        )
        inner_wrap = _write_script(
            scratch / "inner_mem.sh",
            f'FROB_ENVELOPE_LOG_FILE="{inner_log}" exec sh "{ENVELOPE_SH}" run --mem-gib 1 --wall-s 30 -- '
            f'python3 -B "{alloc_py}" "{guard}" "{ready}"\n',
        )

        with (
            _liveness_guard(guard),
            _fifo_reader(ready) as ready_fd,
            self._envelope(
                [inner_wrap], wall_s="30", mem_gib="0.08", log_file=log_file, scratch=scratch
            ) as outer,
        ):
            pids = [int(tok) for tok in _read_fifo_line(ready_fd, proc=outer).split()]
            self.assertEqual(len(pids), 2, pids)
            out, err = outer.communicate(timeout=WATCHDOG_S)
            self.assertEqual(outer.returncode, 137, out + err)
            for pid in pids:
                self.assertTrue(_wait_gone(pid), f"nested memory-breach descendant {pid} survived")

        events = _load_ndjson(log_file)
        self.assertTrue(
            any(e.get("event") == "assert" and e.get("status") == "fail" and "memory" in e.get("name", "") for e in events),
            events,
        )

    def test_embedded_launch_supervisor_markers_and_kv_contract(self):
        # Match crates/frob-conformance/src/launch.rs:28-34 extraction verbatim.
        raw = GUARD_PY.read_text(encoding="utf-8")
        _, tail = raw.split("# BEGIN FROB PROCESS SUPERVISOR", 1)
        _, tail = tail.split("\n", 1)
        embedded, _ = tail.split("# END FROB PROCESS SUPERVISOR", 1)

        scratch = self.d / "embedded_launch"
        scratch.mkdir()
        res_file = scratch / "launch_usage.kv"
        with _managed_popen(
            [sys.executable, "-I", "-B", "-c", embedded, "5", "1", str(res_file), str(os.getpid()), "sh", "-c", "exit 7"],
            env=_clean_env(scratch, scratch / "unused.ndjson"),
        ) as proc:
            out, err = proc.communicate(timeout=WATCHDOG_S)
            self.assertEqual(proc.returncode, 7, out + err)

        kv = dict(line.split("=", 1) for line in res_file.read_text(encoding="utf-8").splitlines() if "=" in line)
        for key in (
            "EXIT", "WALL_S", "WALL_MS", "PEAK_RSS_MIB", "PEAK_RSS_BYTES",
            "CORE_US", "CANCELLED", "BREACH_KIND", "BREACH_OBS", "BREACH_THR", "BREACH_UNIT",
        ):
            self.assertIn(key, kv, kv)
        self.assertEqual(kv["EXIT"], "7")
        self.assertEqual(kv["CANCELLED"], "0")
        self.assertEqual(kv["BREACH_KIND"], "")
        self.assertGreater(int(kv["PEAK_RSS_BYTES"]), 0)

    def test_outer_envelope_wrapping_test_product_sh_kills_resistant_build_standin(self):
        # Exact motivating scenario from 0zbt6: outer frob_envelope_run wraps scripts/test_product.sh,
        # whose line 81 starts a second frob_envelope_run around `cargo test --no-run`. Uses a fake
        # cargo stand-in on PATH (zero real builds).
        if shutil.disk_usage(self.d).free < 42 * 1024**3:
            self.skipTest("less than 42 GiB free in temp dir for test_product.sh disk preflight")
        for mode, wall_s, want_rc in (("wall_timeout", "10.0", 124), ("outer_sigterm", "30", 143)):
            with self.subTest(mode=mode):
                scratch = self.d / f"tp_{mode}"
                fake_bin = scratch / "bin"
                fake_bin.mkdir(parents=True)
                guard = scratch / "guard.fifo"
                ready = scratch / "ready.fifo"
                log_file = scratch / "outer.ndjson"
                _resistant_tree_script(fake_bin / "cargo", guard, ready)
                extra_env = {
                    "PATH": f"{fake_bin}{os.pathsep}{os.environ.get('PATH', '')}",
                    "CARGO_TARGET_DIR": str(scratch / "target"),
                    "FROB_PLANTED_TARGET_DIR": str(scratch / "planted"),
                }
                cmd = [
                    "bash",
                    str(TEST_PRODUCT_SH),
                    "--root",
                    str(scratch),
                    "--jobs",
                    "1",
                    "--log-dir",
                    str(scratch / "logs"),
                ]
                with (
                    _liveness_guard(guard),
                    _fifo_reader(ready) as ready_fd,
                    self._envelope(
                        cmd, wall_s=wall_s, log_file=log_file, scratch=scratch, extra_env=extra_env
                    ) as outer,
                ):
                    pids = [int(tok) for tok in _read_fifo_line(ready_fd, proc=outer).split()]
                    self.assertEqual(len(pids), 2, pids)
                    if mode == "outer_sigterm":
                        for pid in pids:
                            os.kill(pid, 0)
                        outer.send_signal(signal.SIGTERM)
                    out, err = outer.communicate(timeout=WATCHDOG_S)
                    self.assertEqual(outer.returncode, want_rc, out + err)
                    for pid in pids:
                        self.assertTrue(_wait_gone(pid), f"test_product.sh {mode}: descendant {pid} survived")


if __name__ == "__main__":
    unittest.main(verbosity=2)
