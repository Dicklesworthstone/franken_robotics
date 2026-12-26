#!/usr/bin/env python3
"""Bounded FIFO-handshake regressions for nested scripts/lib/envelope_guard.py (0zbt6).

Exercises the real scripts/lib/envelope.sh (`frob_envelope_run`), scripts/test_product.sh,
and embedded scripts/lib/envelope_guard.py supervisor with TERM/INT/HUP-resistant children
and grandchildren, FIFO readiness handshakes, externally verified pipe closure, and FIFO
liveness-guard cleanup on failure (zero racing sleeps, zero raw-PID kills).

Run: python3 -B scripts/lib/tests/test_envelope_guard.py
"""
from __future__ import annotations

import importlib.util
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
FROB_LAUNCH_RS = REPO_ROOT / "crates" / "frob-conformance" / "src" / "bin" / "frob-launch.rs"

FIFO_TIMEOUT_S = 25.0
WATCHDOG_S = 30.0


def _extract_embedded_supervisor() -> str:
    """Match crates/frob-conformance/src/launch.rs:28-34 extraction verbatim."""
    raw = GUARD_PY.read_text(encoding="utf-8")
    _, tail = raw.split("# BEGIN FROB PROCESS SUPERVISOR", 1)
    _, tail = tail.split("\n", 1)
    embedded, _ = tail.split("# END FROB PROCESS SUPERVISOR", 1)
    return embedded


def _extract_frob_launch_watch() -> str:
    """Extract the real WATCH Python source from crates/frob-conformance/src/bin/frob-launch.rs."""
    raw = FROB_LAUNCH_RS.read_text(encoding="utf-8")
    _, tail = raw.split('const WATCH: &str = r#"\n', 1)
    watch, _ = tail.split('\n"#;', 1)
    compile(watch, str(FROB_LAUNCH_RS), "exec")
    return watch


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


def _read_fifo_json(
    fd: int, timeout: float = FIFO_TIMEOUT_S, proc: subprocess.Popen | None = None
) -> dict:
    raw = _read_fifo_line(fd, timeout=timeout, proc=proc)
    try:
        return json.loads(raw)
    except json.JSONDecodeError as exc:
        raise AssertionError(f"invalid JSON from FIFO: {raw!r}: {exc}") from exc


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
            f'exec 4< "{leader_release}"\n'
            f"printf '%s %s\\n' \"$$\" \"$gpid\" > \"{ready}\"\n"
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
                    [wrapper], wall_s="30", log_file=scratch / "outer.ndjson", scratch=scratch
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
                # Both release signals are FIFO EOF. Open the reader before
                # announcing readiness or a fast release can leave open(2)
                # waiting for a writer that has already closed.
                arm_c1 = f'exec 5< "{c1_release}"\n' if leader_exits else ""
                wait_c1 = "IFS= read -r _ <&5 || true\n" if leader_exits else ""
                c1 = _write_script(
                    scratch / "c1.sh",
                    f'python3 -I -B "{GUARD_PY}" 30 16 "{res_inner}" "$$" "{leaf}" < /dev/null &\n'
                    "g2=$!\n"
                    f'{arm_c1}printf \'%s %s\\n\' "$$" "$g2" > "{c1_ready}"\n'
                    'wait "$g2" || true\n'
                    f"{wait_c1}exit 17\n",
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

    def test_late_registration_during_phase1_and_normal_exit_never_escapes(self):
        # Subtest A: C1 catches SIGTERM during Phase 1 grace, spawns a nested guard with
        # TERM-resistant C2+GC2, and exits as soon as C2 detaches into its own PGID.
        with self.subTest(case="phase1_trap_spawn"):
            scratch = self.d / "late_phase1"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            c1_ready = scratch / "c1_ready.fifo"
            c2_ready = scratch / "c2_ready.fifo"
            c2_ack = scratch / "c2_ack.fifo"
            log_file = scratch / "outer.ndjson"
            res_inner = scratch / "inner.kv"
            leaf = _write_script(
                scratch / "leaf.sh",
                "trap '' TERM INT HUP\n"
                f'exec 3< "{guard}"\n'
                "( trap '' TERM INT HUP; IFS= read -r _ <&3 ) &\n"
                "gpid=$!\n"
                f"printf '%s %s\\n' \"$$\" \"$gpid\" > \"{c2_ready}\"\n"
                f"printf 'ok\\n' > \"{c2_ack}\"\n"
                'wait "$gpid"\n',
            )
            c1 = _write_script(
                scratch / "c1.sh",
                "spawn_on_term() {\n"
                f'  python3 -I -B "{GUARD_PY}" 30 16 "{res_inner}" "$$" "{leaf}" < /dev/null &\n'
                f'  IFS= read -r _ < "{c2_ack}" || true\n'
                "  exit 0\n"
                "}\n"
                "trap spawn_on_term TERM\n"
                f'printf \'ready\\n\' > "{c1_ready}"\n'
                f'exec 4< "{guard}"\n'
                "while IFS= read -r _ <&4; do :; done\n",
            )
            with (
                _liveness_guard(guard),
                _fifo_reader(c1_ready) as fd_c1,
                _fifo_reader(c2_ready) as fd_c2,
                _fifo_reader(c2_ack),
                self._envelope([c1], wall_s="30", log_file=log_file, scratch=scratch) as outer,
            ):
                self.assertEqual(_read_fifo_line(fd_c1, proc=outer).strip(), "ready")
                outer.send_signal(signal.SIGTERM)
                out, err = outer.communicate(timeout=WATCHDOG_S)
                self.assertEqual(outer.returncode, 143, out + err)
                # Drain any C2+GC2 PIDs if C2 registered before Phase 2 killed C1, and verify dead.
                raw = b""
                while True:
                    ready_r, _, _ = select.select([fd_c2], [], [], 0.05)
                    if not ready_r:
                        break
                    try:
                        chunk = os.read(fd_c2, 4096)
                    except BlockingIOError:
                        break
                    if not chunk:
                        break
                    raw += chunk
                if raw.strip():
                    for tok in raw.decode("utf-8").splitlines()[0].split():
                        self.assertTrue(_wait_gone(int(tok)), f"Phase-1 late nested pid {tok} survived")

        # Subtest B: C1 spawns a background nested guard with resistant C2+GC2 and exits 0
        # immediately once C2 registers (normal-exit check-order barrier regression).
        with self.subTest(case="normal_exit_background_nested"):
            scratch = self.d / "late_normal_exit"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            c2_ready = scratch / "c2_ready.fifo"
            c2_ack = scratch / "c2_ack.fifo"
            log_file = scratch / "outer.ndjson"
            res_inner = scratch / "inner.kv"
            leaf = _write_script(
                scratch / "leaf.sh",
                "trap '' TERM INT HUP\n"
                f'exec 3< "{guard}"\n'
                "( trap '' TERM INT HUP; IFS= read -r _ <&3 ) &\n"
                "gpid=$!\n"
                f"printf '%s %s\\n' \"$$\" \"$gpid\" > \"{c2_ready}\"\n"
                f"printf 'ok\\n' > \"{c2_ack}\"\n"
                'wait "$gpid"\n',
            )
            c1 = _write_script(
                scratch / "c1.sh",
                f'python3 -I -B "{GUARD_PY}" 30 16 "{res_inner}" "$$" "{leaf}" < /dev/null &\n'
                "g2=$!\n"
                f'IFS= read -r _ < "{c2_ack}" || true\n'
                'kill -9 "$g2" 2>/dev/null || true\n'
                "exit 0\n",
            )
            with (
                _liveness_guard(guard),
                _fifo_reader(c2_ready) as fd_c2,
                _fifo_reader(c2_ack),
                self._envelope([c1], wall_s="30", log_file=log_file, scratch=scratch) as outer,
            ):
                c2_pids = [int(tok) for tok in _read_fifo_line(fd_c2, proc=outer).split()]
                self.assertEqual(len(c2_pids), 2, c2_pids)
                out, err = outer.communicate(timeout=WATCHDOG_S)
                self.assertEqual(outer.returncode, 0, out + err)
                for pid in c2_pids:
                    self.assertTrue(_wait_gone(pid), f"normal-exit nested pid {pid} survived")

    def test_malformed_ancestors_refused_and_post_registration_hardlink_still_cleans_tree(self):
        # Subtest A: whitespace in FROB_ENVELOPE_ANCESTORS would corrupt 2-column registry lines;
        # nested guard must fail closed (exit 126) without launching the command.
        with self.subTest(case="malformed_ancestors"):
            scratch = self.d / "bad_ancestors"
            scratch.mkdir()
            marker = scratch / "ran"
            leaf = _write_script(scratch / "leaf.sh", f'printf ran > "{marker}"\n')
            wrapper = _write_script(
                scratch / "nested.sh",
                'export FROB_ENVELOPE_ANCESTORS="bad ancestor chain"\n'
                f'export FROB_ENVELOPE_LOG_FILE="{scratch}/inner.ndjson"\n'
                f'exec sh "{ENVELOPE_SH}" run --wall-s 5 -- "{leaf}"\n',
            )
            with self._envelope(
                [wrapper], wall_s="30", log_file=scratch / "outer.ndjson", scratch=scratch
            ) as outer:
                out, err = outer.communicate(timeout=WATCHDOG_S)
            self.assertFalse(marker.exists(), out + err)
            self.assertEqual(outer.returncode, 126, out + err)
            self.assertIn("nested", err)

        # Subtest B: a hardlink created on FROB_ENVELOPE_TREE AFTER nested registration
        # (raising st_nlink to 2) must never blind the outer guard's teardown reader.
        with self.subTest(case="post_registration_hardlink"):
            scratch = self.d / "post_hardlink"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            linked = scratch / "linked.fifo"
            log_file = scratch / "outer.ndjson"
            inner_log = scratch / "inner.ndjson"
            leaf = _resistant_tree_script(scratch / "leaf.sh", guard, ready)
            c1 = _write_script(
                scratch / "c1.sh",
                f'FROB_ENVELOPE_LOG_FILE="{inner_log}" sh "{ENVELOPE_SH}" run --wall-s 30 -- "{leaf}" &\n'
                "child=$!\n"
                f'exec 4< "{linked}"\n'
                "IFS= read -r _ <&4 || true\n"
                'ln "$FROB_ENVELOPE_TREE" "' + str(scratch / "tree.hardlink") + '"\n'
                f'printf \'linked\\n\' > "{linked}.done"\n'
                'wait "$child"\n',
            )
            linked_done = scratch / "linked.fifo.done"
            with (
                _liveness_guard(guard),
                _liveness_guard(linked) as trigger_link,
                _fifo_reader(ready) as fd_ready,
                _fifo_reader(linked_done) as fd_done,
                self._envelope([c1], wall_s="30", log_file=log_file, scratch=scratch) as outer,
            ):
                pids = [int(tok) for tok in _read_fifo_line(fd_ready, proc=outer).split()]
                self.assertEqual(len(pids), 2, pids)
                trigger_link()
                self.assertEqual(_read_fifo_line(fd_done, proc=outer).strip(), "linked")
                outer.send_signal(signal.SIGTERM)
                out, err = outer.communicate(timeout=WATCHDOG_S)
                self.assertEqual(outer.returncode, 143, out + err)
                for pid in pids:
                    self.assertTrue(_wait_gone(pid), f"hardlinked-tree descendant {pid} survived SIGTERM")

    def test_signal_during_nested_spawn_aborts_before_exec_and_reports_signal_exit(self):
        # Inject real SIGTERM right after open_tree (before Popen) and right before child_preexec
        # runs in a real subprocess executing envelope_guard.py: command must not exec, tree file
        # must stay empty, exit code must be 143 (never 126), and CANCELLED=1.
        for mode in ("pre_popen", "preexec"):
            with self.subTest(mode=mode):
                scratch = self.d / f"sig_spawn_{mode}"
                scratch.mkdir()
                marker = scratch / "must_not_run"
                tree_file = scratch / "outer.pgids"
                res_file = scratch / "inner.kv"
                leaf = _write_script(scratch / "leaf.sh", f'printf ran > "{marker}"\n')
                driver = scratch / "driver.py"
                driver.write_text(
                    "import os, signal, subprocess, sys\n"
                    "mode, guard_path, res_path, leaf_path = sys.argv[1:5]\n"
                    "real_popen = subprocess.Popen\n"
                    "if mode == 'pre_popen':\n"
                    "    real_open = os.open\n"
                    "    fired = [False]\n"
                    "    def hook_open(path, flags, *args, **kwargs):\n"
                    "        fd = real_open(path, flags, *args, **kwargs)\n"
                    "        if not fired[0] and path == os.environ.get('FROB_ENVELOPE_TREE'):\n"
                    "            fired[0] = True\n"
                    "            os.kill(os.getpid(), signal.SIGTERM)\n"
                    "        return fd\n"
                    "    os.open = hook_open\n"
                    "else:\n"
                    "    def hook_popen(*args, **kwargs):\n"
                    "        orig = kwargs.get('preexec_fn')\n"
                    "        def wrapped_preexec():\n"
                    "            os.kill(os.getppid(), signal.SIGTERM)\n"
                    "            os.kill(os.getpid(), signal.SIGTERM)\n"
                    "            if orig is not None:\n"
                    "                orig()\n"
                    "        kwargs['preexec_fn'] = wrapped_preexec\n"
                    "        return real_popen(*args, **kwargs)\n"
                    "    subprocess.Popen = hook_popen\n"
                    "sys.argv = [guard_path, '10', '1', res_path, str(os.getppid()), leaf_path]\n"
                    "with open(guard_path, 'r', encoding='utf-8') as _fh:\n"
                    "    code = _fh.read()\n"
                    "exec(compile(code, guard_path, 'exec'), {'__name__': '__main__', '__file__': guard_path})\n",
                    encoding="utf-8",
                )
                env = _clean_env(scratch, scratch / "unused.ndjson")
                env["FROB_ENVELOPE_TREE"] = str(tree_file)
                env["FROB_ENVELOPE_ANCESTORS"] = "99999:1"
                env["FROB_ENVELOPE_OUTER_SID"] = "1"
                with _managed_popen(
                    [sys.executable, "-I", "-B", str(driver), mode, str(GUARD_PY), str(res_file), leaf],
                    env=env,
                ) as proc:
                    out, err = proc.communicate(timeout=WATCHDOG_S)
                    self.assertEqual(proc.returncode, 143, out + err)
                self.assertFalse(marker.exists(), f"{mode}: command ran after pre-exec SIGTERM")
                if tree_file.exists():
                    self.assertEqual(tree_file.read_text(encoding="ascii"), "", f"{mode}: leaked tree entry")
                self.assertNotIn("cannot launch command", err)
                kv = dict(
                    line.split("=", 1)
                    for line in res_file.read_text(encoding="utf-8").splitlines()
                    if "=" in line
                )
                self.assertEqual(kv.get("EXIT"), "143", kv)
                self.assertEqual(kv.get("CANCELLED"), "1", kv)

    def _write_settling_standin(
        self,
        path: Path,
        *,
        res_file: Path,
        info_fifo: Path,
        settled_file: Path,
        wall_s: str,
        mem_gib: str,
        leaf_cmd: list[str],
        hold_zombie: bool = False,
    ) -> str:
        """Stand-in for `frob-launch --settling` executing the real embedded supervisor."""
        script = path.with_suffix(".py")
        script.write_text(
            "import json, os, subprocess, sys\n"
            "res_file, info_fifo, settled_file, wall_s, mem_gib, hold_z = sys.argv[1:7]\n"
            "leaf_cmd = sys.argv[7:]\n"
            "embedded_path = os.environ['TEST_EMBEDDED_SUPERVISOR_FILE']\n"
            "with open(embedded_path, 'r', encoding='utf-8') as fh:\n"
            "    embedded = fh.read()\n"
            "zombie = None\n"
            "if hold_z == '1':\n"
            "    zombie = subprocess.Popen([sys.executable, '-I', '-B', '-c', 'pass'])\n"
            "    os.waitid(os.P_PID, zombie.pid, os.WEXITED | os.WNOWAIT)\n"
            "caller = os.environ.pop('FROB_LAUNCH_PARENT', str(os.getpid()))\n"
            "info = {\n"
            "    'pid': os.getpid(),\n"
            "    'pgid': os.getpgrp(),\n"
            "    'sid': os.getsid(0),\n"
            "    'caller': int(caller),\n"
            "    'zombie': zombie.pid if zombie is not None else 0,\n"
            "}\n"
            "with open(info_fifo, 'w', encoding='ascii') as fh:\n"
            "    fh.write(json.dumps(info) + '\\n')\n"
            "rc = subprocess.call(\n"
            "    [sys.executable, '-I', '-B', '-c', embedded, wall_s, mem_gib, res_file, caller, *leaf_cmd]\n"
            ")\n"
            "if zombie is not None:\n"
            "    zombie.wait(timeout=5.0)\n"
            "with open(settled_file, 'w', encoding='ascii') as fh:\n"
            "    fh.write(f'{rc}\\n')\n"
            "sys.exit(rc)\n",
            encoding="utf-8",
        )
        quoted = " ".join(f'"{a}"' for a in leaf_cmd)
        return _write_script(
            path,
            f'exec "{sys.executable}" -I -B "{script}" "{res_file}" "{info_fifo}" '
            f'"{settled_file}" "{wall_s}" "{mem_gib}" "{"1" if hold_zombie else "0"}" {quoted}\n',
        )

    def test_frob_launch_watch_standalone_and_nested_session_cancellation(self):
        watch_src = _extract_frob_launch_watch()
        embedded_file = self.d / "embedded_supervisor.py"
        embedded_file.write_text(_extract_embedded_supervisor(), encoding="utf-8")

        # Subtest A: standalone WATCH preserves os.setsid() and settles cleanly on SIGTERM.
        with self.subTest(case="standalone_setsid_and_sigterm"):
            scratch = self.d / "watch_standalone"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            info_fifo = scratch / "info.fifo"
            res_file = scratch / "usage.kv"
            settled_file = scratch / "settled.txt"
            leaf = _resistant_tree_script(scratch / "leaf.sh", guard, ready)
            settling = self._write_settling_standin(
                scratch / "settling.sh",
                res_file=res_file,
                info_fifo=info_fifo,
                settled_file=settled_file,
                wall_s="30",
                mem_gib="1",
                leaf_cmd=[leaf],
            )
            env = _clean_env(scratch, scratch / "unused.ndjson")
            env["TEST_EMBEDDED_SUPERVISOR_FILE"] = str(embedded_file)
            with (
                _liveness_guard(guard),
                _fifo_reader(ready) as fd_ready,
                _fifo_reader(info_fifo) as fd_info,
                _managed_popen([sys.executable, "-I", "-B", "-c", watch_src, settling], env=env) as watch,
            ):
                info = _read_fifo_json(fd_info, proc=watch)
                pids = [int(tok) for tok in _read_fifo_line(fd_ready, proc=watch).split()]
                self.assertEqual(len(pids), 2, pids)
                self.assertEqual(info["caller"], watch.pid)
                self.assertEqual(info["pgid"], info["pid"])
                self.assertEqual(info["sid"], info["pid"])
                self.assertNotEqual(info["sid"], os.getsid(watch.pid))
                watch.send_signal(signal.SIGTERM)
                out, err = watch.communicate(timeout=WATCHDOG_S)
                self.assertEqual(watch.returncode, 143, out + err)
                for pid in pids:
                    self.assertTrue(_wait_gone(pid), f"standalone WATCH descendant {pid} survived SIGTERM")
            self.assertEqual(settled_file.read_text(encoding="ascii").strip(), "143")
            kv = dict(line.split("=", 1) for line in res_file.read_text(encoding="utf-8").splitlines() if "=" in line)
            self.assertEqual(kv.get("EXIT"), "143", kv)
            self.assertEqual(kv.get("CANCELLED"), "1", kv)

        # Subtest B: nested WATCH inside frob_envelope_run keeps the outer session while isolating
        # the settlement process group, so outer SIGTERM and wall timeout kill resistant descendants.
        for mode, wall_s, want_rc in (("outer_sigterm", "30", 143), ("outer_wall_timeout", "5.0", 124)):
            with self.subTest(case=f"nested_{mode}"):
                scratch = self.d / f"watch_nested_{mode}"
                scratch.mkdir()
                guard = scratch / "guard.fifo"
                ready = scratch / "ready.fifo"
                info_fifo = scratch / "info.fifo"
                w_fifo = scratch / "watch.fifo"
                res_file = scratch / "usage.kv"
                settled_file = scratch / "settled.txt"
                log_file = scratch / "outer.ndjson"
                leaf = _resistant_tree_script(scratch / "leaf.sh", guard, ready)
                settling = self._write_settling_standin(
                    scratch / "settling.sh",
                    res_file=res_file,
                    info_fifo=info_fifo,
                    settled_file=settled_file,
                    wall_s="30",
                    mem_gib="1",
                    leaf_cmd=[leaf],
                )
                watch_file = scratch / "watch.py"
                watch_file.write_text(watch_src, encoding="utf-8")
                wrapper = _write_script(
                    scratch / "run_watch.sh",
                    f'printf \'%s\\n\' "$$" > "{w_fifo}"\n'
                    f'exec "{sys.executable}" -I -B "{watch_file}" "{settling}"\n',
                )
                with (
                    _liveness_guard(guard),
                    _fifo_reader(ready) as fd_ready,
                    _fifo_reader(info_fifo) as fd_info,
                    _fifo_reader(w_fifo) as fd_w,
                    self._envelope(
                        [wrapper],
                        wall_s=wall_s,
                        log_file=log_file,
                        scratch=scratch,
                        extra_env={"TEST_EMBEDDED_SUPERVISOR_FILE": str(embedded_file)},
                    ) as outer,
                ):
                    w_pid = int(_read_fifo_line(fd_w, proc=outer).strip())
                    info = _read_fifo_json(fd_info, proc=outer)
                    pids = [int(tok) for tok in _read_fifo_line(fd_ready, proc=outer).split()]
                    self.assertEqual(len(pids), 2, pids)
                    # Nested WATCH keeps outer session (w_pid == C1 session leader) while isolating P's PGID.
                    self.assertEqual(info["caller"], w_pid)
                    self.assertEqual(info["sid"], w_pid)
                    self.assertNotEqual(info["pid"], w_pid)
                    self.assertEqual(info["pgid"], info["pid"])
                    self.assertEqual(os.getsid(pids[0]), w_pid)
                    if mode == "outer_sigterm":
                        outer.send_signal(signal.SIGTERM)
                    out, err = outer.communicate(timeout=WATCHDOG_S)
                    self.assertEqual(outer.returncode, want_rc, out + err)
                    for pid in (*pids, info["pid"]):
                        self.assertTrue(_wait_gone(pid), f"nested WATCH {mode}: pid {pid} survived")
                # The outer deadline may return 124, but the nested supervisor
                # receives SIGTERM and must finish settlement before escalation.
                self.assertEqual(settled_file.read_text(encoding="ascii").strip(), "143")
                kv = dict(line.split("=", 1) for line in res_file.read_text(encoding="utf-8").splitlines() if "=" in line)
                self.assertEqual(kv.get("EXIT"), "143", kv)
                self.assertEqual(kv.get("CANCELLED"), "1", kv)
                if mode == "outer_wall_timeout":
                    events = _load_ndjson(log_file)
                    self.assertLess(_wall_s_metric(events), 7.5, events)

        # Subtest C: outer memory budget meters and kills payload nested beneath WATCH.
        with self.subTest(case="nested_memory_budget"):
            scratch = self.d / "watch_nested_mem"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            info_fifo = scratch / "info.fifo"
            res_file = scratch / "usage.kv"
            settled_file = scratch / "settled.txt"
            log_file = scratch / "outer.ndjson"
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
                "gc.wait()\n",
                encoding="utf-8",
            )
            settling = self._write_settling_standin(
                scratch / "settling.sh",
                res_file=res_file,
                info_fifo=info_fifo,
                settled_file=settled_file,
                wall_s="30",
                mem_gib="1",
                leaf_cmd=[sys.executable, "-B", str(alloc_py), str(guard), str(ready)],
            )
            watch_file = scratch / "watch.py"
            watch_file.write_text(watch_src, encoding="utf-8")
            with (
                _liveness_guard(guard),
                _fifo_reader(ready) as fd_ready,
                _fifo_reader(info_fifo) as fd_info,
                self._envelope(
                    [sys.executable, "-I", "-B", str(watch_file), settling],
                    wall_s="30",
                    mem_gib="0.08",
                    log_file=log_file,
                    scratch=scratch,
                    extra_env={"TEST_EMBEDDED_SUPERVISOR_FILE": str(embedded_file)},
                ) as outer,
            ):
                _read_fifo_line(fd_info, proc=outer)
                pids = [int(tok) for tok in _read_fifo_line(fd_ready, proc=outer).split()]
                self.assertEqual(len(pids), 2, pids)
                out, err = outer.communicate(timeout=WATCHDOG_S)
                self.assertEqual(outer.returncode, 137, out + err)
                for pid in pids:
                    self.assertTrue(_wait_gone(pid), f"nested WATCH memory descendant {pid} survived")
            events = _load_ndjson(log_file)
            self.assertTrue(
                any(e.get("event") == "assert" and e.get("status") == "fail" and "memory" in e.get("name", "") for e in events),
                events,
            )

    def test_zombie_caller_breaks_piped_deadlock_and_blocks_pre_spawn(self):
        watch_src = _extract_frob_launch_watch()
        embedded = _extract_embedded_supervisor()
        embedded_file = self.d / "embedded_supervisor.py"
        embedded_file.write_text(embedded, encoding="utf-8")

        # Subtest A: exact piped circular-wait reproducer (frob-e2e Command::output / communicate).
        # SIGKILL WATCH without reaping it; communicate() waits on pipe EOF held by P/G2/C2 while
        # WATCH sits as a zombie. G2 must reject the zombie caller_pid and exit well before wall_s=30.
        with self.subTest(case="piped_zombie_watch_sigkill"):
            scratch = self.d / "zombie_pipe"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            info_fifo = scratch / "info.fifo"
            res_file = scratch / "usage.kv"
            settled_file = scratch / "settled.txt"
            leaf = _resistant_tree_script(scratch / "leaf.sh", guard, ready)
            settling = self._write_settling_standin(
                scratch / "settling.sh",
                res_file=res_file,
                info_fifo=info_fifo,
                settled_file=settled_file,
                wall_s="30",
                mem_gib="1",
                leaf_cmd=[leaf],
            )
            env = _clean_env(scratch, scratch / "unused.ndjson")
            env["TEST_EMBEDDED_SUPERVISOR_FILE"] = str(embedded_file)
            with (
                _liveness_guard(guard),
                _fifo_reader(ready) as fd_ready,
                _fifo_reader(info_fifo) as fd_info,
                _managed_popen([sys.executable, "-I", "-B", "-c", watch_src, settling], env=env) as watch,
            ):
                info = _read_fifo_json(fd_info, proc=watch)
                pids = [int(tok) for tok in _read_fifo_line(fd_ready, proc=watch).split()]
                self.assertEqual(len(pids), 2, pids)
                self.assertEqual(info["caller"], watch.pid)
                t_kill = time.monotonic()
                os.kill(watch.pid, signal.SIGKILL)
                # Keep watch unreaped: communicate() drains stdout/stderr to EOF before waitpid().
                out, err = watch.communicate(timeout=10.0)
                elapsed = time.monotonic() - t_kill
                self.assertEqual(watch.returncode, -signal.SIGKILL, out + err)
                self.assertLess(elapsed, 10.0, f"piped zombie WATCH teardown stalled ({elapsed:.2f}s)")
                for pid in (*pids, info["pid"]):
                    self.assertTrue(_wait_gone(pid), f"piped zombie WATCH pid {pid} survived")
            self.assertEqual(settled_file.read_text(encoding="ascii").strip(), "143")
            kv = dict(line.split("=", 1) for line in res_file.read_text(encoding="utf-8").splitlines() if "=" in line)
            self.assertEqual(kv.get("EXIT"), "143", kv)
            self.assertEqual(kv.get("CANCELLED"), "1", kv)

        # Subtest B: dead or zombie caller_pid refuses to spawn the command at all (pre-spawn check).
        for mode in ("dead_caller", "zombie_caller"):
            with self.subTest(case=mode):
                scratch = self.d / f"prespawn_{mode}"
                scratch.mkdir()
                marker = scratch / "must_not_run"
                res_file = scratch / "usage.kv"
                tree_file = scratch / "outer.pgids"
                leaf = _write_script(scratch / "leaf.sh", f'printf ran > "{marker}"\n')
                env = _clean_env(scratch, scratch / "unused.ndjson")
                env["FROB_ENVELOPE_TREE"] = str(tree_file)
                env["FROB_ENVELOPE_ANCESTORS"] = "99999:1"
                env["FROB_ENVELOPE_OUTER_SID"] = "1"
                helper = subprocess.Popen([sys.executable, "-I", "-B", "-c", "pass"])
                try:
                    if mode == "dead_caller":
                        helper.wait(timeout=5.0)
                    else:
                        os.waitid(os.P_PID, helper.pid, os.WEXITED | os.WNOWAIT)
                    with _managed_popen(
                        [sys.executable, "-I", "-B", "-c", embedded, "10", "1", str(res_file), str(helper.pid), leaf],
                        env=env,
                    ) as proc:
                        out, err = proc.communicate(timeout=WATCHDOG_S)
                        self.assertEqual(proc.returncode, 143, out + err)
                finally:
                    if helper.returncode is None:
                        helper.wait(timeout=5.0)
                self.assertFalse(marker.exists(), f"{mode}: command ran despite dead/zombie caller")
                self.assertFalse(tree_file.exists(), f"{mode}: touched nested tree file despite gone caller")
                self.assertNotIn("cannot launch command", err)
                kv = dict(line.split("=", 1) for line in res_file.read_text(encoding="utf-8").splitlines() if "=" in line)
                self.assertEqual(kv.get("EXIT"), "143", kv)
                self.assertEqual(kv.get("CANCELLED"), "1", kv)

    def test_frob_launch_watch_ownership_zombie_group_and_permission_error(self):
        watch_src = _extract_frob_launch_watch()
        embedded_file = self.d / "embedded_supervisor.py"
        embedded_file.write_text(_extract_embedded_supervisor(), encoding="utf-8")

        # Subtest A: an unreaped zombie inside P's settlement group alongside live G2 must NOT
        # crash WATCH on Darwin EPERM and must still deliver SIGTERM to live G2.
        with self.subTest(case="zombie_member_in_settlement_group"):
            scratch = self.d / "watch_zombie_member"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            info_fifo = scratch / "info.fifo"
            res_file = scratch / "usage.kv"
            settled_file = scratch / "settled.txt"
            leaf = _resistant_tree_script(scratch / "leaf.sh", guard, ready)
            settling = self._write_settling_standin(
                scratch / "settling.sh",
                res_file=res_file,
                info_fifo=info_fifo,
                settled_file=settled_file,
                wall_s="30",
                mem_gib="1",
                leaf_cmd=[leaf],
                hold_zombie=True,
            )
            env = _clean_env(scratch, scratch / "unused.ndjson")
            env["TEST_EMBEDDED_SUPERVISOR_FILE"] = str(embedded_file)
            with (
                _liveness_guard(guard),
                _fifo_reader(ready) as fd_ready,
                _fifo_reader(info_fifo) as fd_info,
                _managed_popen([sys.executable, "-I", "-B", "-c", watch_src, settling], env=env) as watch,
            ):
                info = _read_fifo_json(fd_info, proc=watch)
                self.assertGreater(info["zombie"], 1)
                pids = [int(tok) for tok in _read_fifo_line(fd_ready, proc=watch).split()]
                self.assertEqual(len(pids), 2, pids)
                watch.send_signal(signal.SIGTERM)
                out, err = watch.communicate(timeout=WATCHDOG_S)
                self.assertEqual(watch.returncode, 143, out + err)
                self.assertNotIn("PermissionError", err)
                for pid in (*pids, info["pid"]):
                    self.assertTrue(_wait_gone(pid), f"zombie-member WATCH pid {pid} survived SIGTERM")
            self.assertEqual(settled_file.read_text(encoding="ascii").strip(), "143")
            kv = dict(line.split("=", 1) for line in res_file.read_text(encoding="utf-8").splitlines() if "=" in line)
            self.assertEqual(kv.get("EXIT"), "143", kv)
            self.assertEqual(kv.get("CANCELLED"), "1", kv)

        # Subtest B: a PermissionError while P is actually alive (and no zombie explains it) must
        # never be hidden by WATCH.
        with self.subTest(case="live_process_permission_error_propagates"):
            scratch = self.d / "watch_live_eperm"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            watch_file = scratch / "watch.py"
            watch_file.write_text(watch_src, encoding="utf-8")
            live_child = _write_script(
                scratch / "live_child.sh",
                f'exec 3< "{guard}"\nprintf \'%s\\n\' "$$" > "{ready}"\nIFS= read -r _ <&3 || true\n',
            )
            driver = scratch / "eperm_driver.py"
            driver.write_text(
                "import errno, os, sys\n"
                "watch_path = sys.argv[1]\n"
                "def deny_killpg(pgid, sig):\n"
                "    raise PermissionError(errno.EPERM, 'simulated live process EPERM')\n"
                "os.killpg = deny_killpg\n"
                "sys.argv = [watch_path, *sys.argv[2:]]\n"
                "with open(watch_path, 'r', encoding='utf-8') as fh:\n"
                "    code = fh.read()\n"
                "exec(compile(code, watch_path, 'exec'), {'__name__': '__main__', '__file__': watch_path})\n",
                encoding="utf-8",
            )
            with (
                _liveness_guard(guard) as release_guard,
                _fifo_reader(ready) as fd_ready,
                _managed_popen(
                    [sys.executable, "-I", "-B", str(driver), str(watch_file), live_child],
                    env=_clean_env(scratch, scratch / "unused.ndjson"),
                ) as watch,
            ):
                child_pid = int(_read_fifo_line(fd_ready, proc=watch).strip())
                watch.send_signal(signal.SIGTERM)
                # Drain stderr while waiting for WATCH to abort so a small OS pipe buffer
                # never blocks traceback writes while live_child still holds the pipe open.
                if watch.stderr is None:
                    self.fail("expected stderr pipe on WATCH subprocess")
                err_fd = watch.stderr.fileno()
                err_chunks: list[bytes] = []
                deadline = time.monotonic() + WATCHDOG_S
                while watch.poll() is None:
                    rem = deadline - time.monotonic()
                    self.assertGreater(rem, 0, "WATCH did not abort on live-process PermissionError")
                    ready_r, _, _ = select.select([err_fd], [], [], min(0.05, rem))
                    if ready_r:
                        chunk = os.read(err_fd, 4096)
                        if chunk:
                            err_chunks.append(chunk)
                rc = watch.returncode
                release_guard()
                out, tail_err = watch.communicate(timeout=WATCHDOG_S)
                err = b"".join(err_chunks).decode("utf-8", errors="replace") + tail_err
                self.assertNotEqual(rc, 0, out + err)
                self.assertIn("PermissionError", err)
                self.assertTrue(_wait_gone(child_pid), f"live_child {child_pid} survived cleanup")

    def test_frob_launch_watch_bounds_inconclusive_darwin_scans(self):
        # Run the real WATCH with an owned child and inject only the failing
        # Darwin signal/probe calls. One timeout is recoverable. Repeated
        # zombie-only scans and timeouts on every second scan must be bounded.
        faults = """
import errno, os, sys, subprocess
sys.platform = "darwin"
sys.modules["ctypes"] = None
mode = os.environ["TEST_WATCH_FAULT"]
attempts = 0
deliver = os.killpg
def deny(pg, sig):
    global attempts
    attempts += 1
    print("delivery attempt", attempts, file=sys.stderr)
    if mode == "timeout_then_success" and attempts > 1:
        return deliver(pg, sig)
    if attempts > (6 if mode == "retry_timeout" else 3):
        raise AssertionError("unbounded delivery retries")
    raise PermissionError(errno.EPERM, "injected group denial")
def probe(cmd, **kw):
    if cmd[:2] != ["ps", "-g"]:
        raise AssertionError(cmd)
    if mode == "retry_timeout" and attempts % 2:
        return f"{cmd[2]} {cmd[2]} S\\n"
    if mode != "zombie_only":
        raise subprocess.TimeoutExpired(cmd, kw["timeout"])
    return f"{cmd[2]} {cmd[2]} Z\\n"
os.killpg = deny
subprocess.check_output = probe
"""
        child = """
import os, signal, sys
signal.signal(signal.SIGTERM, signal.SIG_DFL)
with open(sys.argv[1]) as guard:
    with open(sys.argv[2], "w") as ready:
        print(os.getpid(), file=ready)
    guard.read()
"""
        watch_src = _extract_frob_launch_watch()
        for mode, count in (
            ("timeout_then_success", 2),
            ("zombie_only", 3),
            ("retry_timeout", 6),
        ):
            with self.subTest(mode=mode):
                scratch = self.d / mode
                scratch.mkdir()
                guard, ready = scratch / "guard.fifo", scratch / "ready.fifo"
                env = _clean_env(scratch, scratch / "unused.ndjson")
                env["TEST_WATCH_FAULT"] = mode
                command = [
                    sys.executable, "-I", "-B", "-c", faults + watch_src,
                    sys.executable, "-I", "-B", "-c", child, str(guard), str(ready),
                ]
                with (
                    _liveness_guard(guard) as release,
                    _fifo_reader(ready) as fd,
                    _managed_popen(command, env=env) as watch,
                ):
                    pid = int(_read_fifo_line(fd, proc=watch))
                    watch.send_signal(signal.SIGTERM)
                    watch.wait(timeout=WATCHDOG_S)
                    release()
                    out, err = watch.communicate(timeout=WATCHDOG_S)
                    self.assertTrue(_wait_gone(pid), f"WATCH child {pid} survived cleanup")
                    self.assertEqual(err.count("delivery attempt"), count, out + err)
                    if mode == "timeout_then_success":
                        self.assertEqual(watch.returncode, 143, out + err)
                    else:
                        self.assertNotEqual(watch.returncode, 0, out + err)
                        self.assertIn("PermissionError", err)
                        self.assertNotIn("unbounded delivery retries", err)

    def test_nested_watch_settlement_registration_grace_and_fail_closed(self):
        watch_src = _extract_frob_launch_watch()
        embedded_file = self.d / "embedded_supervisor.py"
        embedded_file.write_text(_extract_embedded_supervisor(), encoding="utf-8")

        # Subtest A: settlement process blocked pre-G2 (ignoring TERM/INT/HUP) MUST be registered
        # in FROB_ENVELOPE_TREE before setpgid so outer G1 never exits while P is alive.
        with self.subTest(case="pre_g2_stuck_settlement_killed_before_outer_exits"):
            scratch = self.d / "watch_pre_g2"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            watch_file = scratch / "watch.py"
            watch_file.write_text(watch_src, encoding="utf-8")
            stuck_p = _write_script(
                scratch / "stuck_p.sh",
                f'exec 3< "{guard}"\nprintf \'%s\\n\' "$$" > "{ready}"\nIFS= read -r _ <&3 || true\n',
            )
            res_outer = scratch / "outer.kv"
            with _liveness_guard(guard), _fifo_reader(ready) as fd_ready:
                outer = subprocess.Popen(
                    [
                        sys.executable, "-I", "-B", str(GUARD_PY), "1.5", "16", str(res_outer),
                        str(os.getpid()), sys.executable, "-I", "-B", str(watch_file), stuck_p,
                    ],
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    env=_clean_env(scratch, scratch / "outer.ndjson"),
                    start_new_session=True,
                )
                try:
                    p_pid = int(_read_fifo_line(fd_ready, proc=outer).strip())
                    # Wait directly on G1 exit without any stdout pipe draining.
                    rc = outer.wait(timeout=WATCHDOG_S)
                    self.assertEqual(rc, 124)
                    self.assertTrue(
                        _wait_gone(p_pid, timeout=0.5),
                        f"pre-G2 settlement process {p_pid} survived outer G1 exit",
                    )
                finally:
                    _stop_owned(outer)

        # Subtest B: real settlement on outer SIGTERM within grace MUST finish before outer SIGKILL.
        with self.subTest(case="settlement_on_term_within_grace_finishes_before_kill"):
            scratch = self.d / "watch_grace_settle"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            info_fifo = scratch / "info.fifo"
            res_file = scratch / "usage.kv"
            settled_file = scratch / "settled.txt"
            log_file = scratch / "outer.ndjson"
            # Normal TERM-responsive payload (does NOT trap TERM) so G2 + P settle well inside 0.35s.
            responsive_leaf = _write_script(
                scratch / "leaf_resp.sh",
                f'exec 3< "{guard}"\nprintf \'%s\\n\' "$$" > "{ready}"\nIFS= read -r _ <&3 || true\n',
            )
            settling = self._write_settling_standin(
                scratch / "settling.sh",
                res_file=res_file,
                info_fifo=info_fifo,
                settled_file=settled_file,
                wall_s="30",
                mem_gib="1",
                leaf_cmd=[responsive_leaf],
            )
            watch_file = scratch / "watch.py"
            watch_file.write_text(watch_src, encoding="utf-8")
            with (
                _liveness_guard(guard),
                _fifo_reader(ready) as fd_ready,
                _fifo_reader(info_fifo) as fd_info,
                self._envelope(
                    [sys.executable, "-I", "-B", str(watch_file), settling],
                    wall_s="30",
                    log_file=log_file,
                    scratch=scratch,
                    extra_env={"TEST_EMBEDDED_SUPERVISOR_FILE": str(embedded_file)},
                ) as outer,
            ):
                info = _read_fifo_json(fd_info, proc=outer)
                c2_pid = int(_read_fifo_line(fd_ready, proc=outer).strip())
                outer.send_signal(signal.SIGTERM)
                out, err = outer.communicate(timeout=WATCHDOG_S)
                self.assertEqual(outer.returncode, 143, out + err)
                for pid in (c2_pid, info["pid"]):
                    self.assertTrue(_wait_gone(pid), f"pid {pid} survived graceful nested settlement")
            self.assertTrue(settled_file.exists(), "settlement was killed before completing within grace")
            self.assertEqual(settled_file.read_text(encoding="ascii").strip(), "143")
            kv = dict(line.split("=", 1) for line in res_file.read_text(encoding="utf-8").splitlines() if "=" in line)
            self.assertEqual(kv.get("EXIT"), "143", kv)
            self.assertEqual(kv.get("CANCELLED"), "1", kv)

        # Subtest C: nested WATCH fails closed (exit 126, never starts P) on unsafe FROB_ENVELOPE_TREE.
        with self.subTest(case="nested_watch_bad_tree_fails_closed"):
            scratch = self.d / "watch_bad_tree"
            scratch.mkdir()
            marker = scratch / "must_not_run"
            target = scratch / "preserve"
            target.write_text("keep\n", encoding="ascii")
            bad_link = scratch / "bad_tree"
            bad_link.symlink_to(target)
            watch_file = scratch / "watch.py"
            watch_file.write_text(watch_src, encoding="utf-8")
            leaf = _write_script(scratch / "leaf.sh", f'printf ran > "{marker}"\n')
            wrapper = _write_script(
                scratch / "wrap.sh",
                f'export FROB_ENVELOPE_TREE="{bad_link}"\n'
                f'exec "{sys.executable}" -I -B "{watch_file}" "{leaf}"\n',
            )
            with self._envelope(
                [wrapper], wall_s="30", log_file=scratch / "outer.ndjson", scratch=scratch
            ) as outer:
                out, err = outer.communicate(timeout=WATCHDOG_S)
            self.assertEqual(outer.returncode, 126, out + err)
            self.assertFalse(marker.exists(), out + err)
            self.assertEqual(target.read_text(encoding="ascii"), "keep\n")
            self.assertIn("nested", err)

    def test_darwin_scan_unknown_vs_empty_reverification_and_subshell_parent_kill(self):
        # Load envelope_guard.py helper definitions directly as a temp module (no mock logic,
        # no eval/exec, and no mutation of this test process's sys.argv).
        code = GUARD_PY.read_text(encoding="utf-8")
        helpers = code.split("\nt0 = time.monotonic()\n", 1)[0]
        helpers = (
            helpers.replace("float(sys.argv[1])", "10.0")
            .replace("float(sys.argv[2])", "1.0")
            .replace("sys.argv[3]", repr(str(self.d / "unused.kv")))
            .replace("int(sys.argv[4])", str(os.getpid()))
        )
        helper_path = self.d / "guard_helpers.py"
        helper_path.write_text(helpers, encoding="utf-8")
        spec = importlib.util.spec_from_file_location("guard_helpers", helper_path)
        if spec is None or spec.loader is None:
            self.fail("failed to load guard_helpers spec")
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)

        # Subtest A + B: unknown ps timeout stays conservatively alive, and Darwin membership-only
        # libproc scan succeeds without proc_pidinfo(PROC_PIDTASKINFO).
        with self.subTest(case="unknown_scan_alive_and_darwin_membership_without_pidinfo"):
            scratch = self.d / "scan_unknown"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            sh = _write_script(
                scratch / "leaderless.sh",
                f'exec 3< "{guard}"\n( IFS= read -r _ <&3 ) &\nprintf \'%s %s\\n\' "$$" "$!" > "{ready}"\nexit 0\n',
            )
            with _liveness_guard(guard), _fifo_reader(ready) as fd_ready, _managed_popen([sh]) as leader:
                c_pid, gc_pid = (int(tok) for tok in _read_fifo_line(fd_ready, proc=leader).split())
                leader.wait(timeout=5.0)
                if sys.platform == "darwin" and getattr(mod, "_DARWIN_LIBPROC", None) is not None:
                    ct, listpids, orig_pidinfo = mod._DARWIN_LIBPROC
                    mod._DARWIN_LIBPROC = (ct, listpids, lambda *a: 0)
                    try:
                        mem_only = mod._darwin_group_members([c_pid], c_pid, need_rss=False)
                        self.assertIsNotNone(mem_only)
                        self.assertIn(gc_pid, mem_only[1].get(c_pid, []))
                    finally:
                        mod._DARWIN_LIBPROC = (ct, listpids, orig_pidinfo)
                orig_dm = mod._darwin_group_members
                orig_ps = mod._ps_query_pgids
                mod._darwin_group_members = lambda *a, **kw: None
                mod._ps_query_pgids = lambda *a, **kw: ("timeout", "")
                try:
                    self.assertTrue(
                        mod.any_group_alive([c_pid], c_pid, proc_ref=None, anchors={}, scan_timeout_s=0.05),
                        "timed-out scan must stay conservatively alive rather than returning False",
                    )
                finally:
                    mod._darwin_group_members = orig_dm
                    mod._ps_query_pgids = orig_ps

                # Exercise the caller too. A leaderless group must survive an
                # inconclusive scan as a candidate, never as permission to kill.
                scan = mod._scan_owned_pgids_checked
                mod._scan_owned_pgids_checked = lambda *a, **kw: (0, {}, False)
                try:
                    for sid in (c_pid, os.getsid(0)):
                        self.assertEqual(mod.verify_nested_pgids([c_pid], sid, {}), ([], [c_pid]))
                        self.assertFalse(mod.signal_verified_pgrp(c_pid, signal.SIGTERM, sid))
                    self.assertEqual(os.getpgid(gc_pid), c_pid)
                finally:
                    mod._scan_owned_pgids_checked = scan
                anchors = {}
                self.assertEqual(mod.verify_nested_pgids([c_pid], c_pid, anchors), ([c_pid], []))
                self.assertEqual(anchors.get(c_pid), gc_pid)
                self.assertEqual(mod.verify_nested_pgids([c_pid], os.getsid(0), anchors), ([], []))
                self.assertNotIn(c_pid, anchors)
                self.assertEqual(os.getsid(gc_pid), c_pid)
            self.assertTrue(_wait_gone(gc_pid), f"leaderless child {gc_pid} survived FIFO EOF")

        # Subtest C: signal_verified_pgrp re-verifies expected_sid and never signals unrelated session.
        with self.subTest(case="signal_verified_pgrp_rejects_unrelated_session"):
            scratch = self.d / "unrelated_reverify"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            unrelated_sh = _write_script(
                scratch / "unrelated.sh",
                f'exec 3< "{guard}"\nprintf \'%s\\n\' "$$" > "{ready}"\nIFS= read -r _ <&3 || true\n',
            )
            with _liveness_guard(guard), _fifo_reader(ready) as fd_ready, _managed_popen([unrelated_sh]) as unrelated:
                u_pid = int(_read_fifo_line(fd_ready, proc=unrelated).strip())
                self.assertFalse(
                    mod.signal_verified_pgrp(u_pid, signal.SIGTERM, expected_sid=os.getsid(0)),
                    "signal_verified_pgrp must reject an unrelated-session PGID",
                )
                self.assertIsNone(unrelated.poll())
                os.kill(u_pid, 0)

        # Subtest D: piped subshell (orig_ppid != caller_pid) SIGKILL tears down guard promptly.
        with self.subTest(case="piped_subshell_sigkill_tears_down_promptly"):
            scratch = self.d / "subshell_kill"
            scratch.mkdir()
            guard = scratch / "guard.fifo"
            ready = scratch / "ready.fifo"
            res_kv = scratch / "guard.kv"
            leaf = _resistant_tree_script(scratch / "leaf.sh", guard, ready)
            mid_py = scratch / "mid.py"
            mid_py.write_text(
                "import subprocess, sys\n"
                "guard_py, res_kv, caller_pid, leaf = sys.argv[1:5]\n"
                "p = subprocess.Popen([sys.executable, '-I', '-B', guard_py, '20', '1', res_kv, caller_pid, leaf])\n"
                "p.wait()\n",
                encoding="utf-8",
            )
            with (
                _liveness_guard(guard),
                _fifo_reader(ready) as fd_ready,
                _managed_popen(
                    [sys.executable, "-I", "-B", str(mid_py), str(GUARD_PY), str(res_kv), str(os.getpid()), leaf],
                    env=_clean_env(scratch, scratch / "unused.ndjson"),
                ) as mid,
            ):
                pids = [int(tok) for tok in _read_fifo_line(fd_ready, proc=mid).split()]
                os.kill(mid.pid, signal.SIGKILL)
                out, err = mid.communicate(timeout=10.0)
                self.assertEqual(mid.returncode, -signal.SIGKILL, out + err)
                for pid in pids:
                    self.assertTrue(_wait_gone(pid), f"subshell-killed guard descendant {pid} survived")
            kv = dict(line.split("=", 1) for line in res_kv.read_text(encoding="utf-8").splitlines() if "=" in line)
            self.assertEqual(kv.get("EXIT"), "143", kv)
            self.assertEqual(kv.get("CANCELLED"), "1", kv)


if __name__ == "__main__":
    unittest.main(verbosity=2)
