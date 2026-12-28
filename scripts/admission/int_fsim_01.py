"""Measure INT-FSIM-01 at the locked pins: FrankenSim consumed by path from outside its tree.

    BIG_SCRATCH=/big/disk python3 -B scripts/admission/int_fsim_01.py checks
    BIG_SCRATCH=/big/disk python3 -B scripts/admission/int_fsim_01.py necessity
    BIG_SCRATCH=/big/disk python3 -B scripts/admission/int_fsim_01.py tests
    RCH_SHIM_LOCAL_IDE=1 BIG_SCRATCH=/big/disk python3 -B scripts/admission/int_fsim_01.py checks --local

Each mode exports this repository's HEAD and the four siblings the core workspace compiles, each at its
franken-stack.lock revision, and runs one remote job over those exports (with `--local`, the same job on this
machine, for the m5-ultra host class; the record's host block names the machine that measured). `checks` measures the cold, warm and
touched-file checks and counts the dependency closure. `necessity` repeats the check without the build identity,
without the root patch and without the FrankenSQLite profile overrides. `tests` runs the frob-fsim suite with and without
those overrides. Results land in results/measured.json and one log per step. This script writes no admission
record: `cargo run -p frob-conformance --example admission -- record --gate INT-FSIM-01` does that.
"""

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import tomllib
from pathlib import Path

JOBS = "1"  # one rustc of this graph peaks near 10 GB, so two could pass the 16 GiB envelope
CHECK = ["cargo", "check", "--locked", "--all-targets", "-p", "frob-fsim", "-j", JOBS]
ADMITTED = ("fs-contact", "fs-ga", "fs-mbd", "fs-query", "fs-time")
OMIT = {
    "frankensqlite": {"legacy_sqlite_code"},
    "frankenscipy": {"tests"},
    "franken_robotics": {"artifacts", "planning", "web"},
}
# frob-core compiles this file in (registry/refusal_allocations.rs).
COMPILED_IN = "planning/fable/blend/APPENDIX_O_REFUSALS.md"
TRACKERS = {".beads", ".github", ".rch", ".rch.env", ".rchignore"}


# ---------------------------------------------------------------------------
# Worker side
# ---------------------------------------------------------------------------


DARWIN = sys.platform == "darwin"


def crate_of(pid):
    """The `--crate-name` of a rustc process, or its program name."""
    try:
        if DARWIN:
            argv = subprocess.run(
                ["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True, check=True
            ).stdout.split()
        else:
            argv = Path(f"/proc/{pid}/cmdline").read_bytes().decode(errors="replace").split("\0")
    except (OSError, subprocess.CalledProcessError):
        return "?"
    if not argv:
        return "?"
    if "--crate-name" in argv:
        idx = argv.index("--crate-name")
        if idx + 1 < len(argv):
            return argv[idx + 1]
    return Path(argv[0]).name


def tree_rss_darwin(group):
    """macOS has no /proc: the same sums from `ps`, by process group (the child leads a new session and group)."""
    total, largest, pid = 0, 0, None
    rows = subprocess.run(["ps", "-A", "-o", "pid=,pgid=,rss="], capture_output=True, text=True).stdout
    for row in rows.splitlines():
        fields = row.split()
        if len(fields) == 3 and int(fields[1]) == group:
            rss = int(fields[2]) * 1024
            total += rss
            if rss > largest:
                largest, pid = rss, fields[0]
    return total, largest, pid


def _kill_pgroup(pgid, sig):
    """Send `sig` to process group `pgid`, handling macOS EPERM on zombie groups."""
    try:
        os.killpg(pgid, sig)
    except ProcessLookupError:
        pass
    except PermissionError:
        try:
            os.kill(pgid, sig)
        except (ProcessLookupError, PermissionError):
            pass


def tree_rss(session):
    """Resident bytes of every process in `session`, which holds the whole cargo process tree, and the largest one."""
    if DARWIN:
        return tree_rss_darwin(session)
    total, largest, pid = 0, 0, None
    page = os.sysconf("SC_PAGE_SIZE")
    for stat in Path("/proc").glob("[0-9]*/stat"):
        try:
            fields = stat.read_text().rpartition(")")[2].split()
            if len(fields) < 22:
                continue
            if int(fields[3]) == session:
                rss = int(fields[21]) * page
                total += rss
                if rss > largest:
                    largest, pid = rss, stat.parent.name
        except (OSError, ValueError):
            continue
    return total, largest, pid


class Worker:
    def __init__(self, top):
        self.top = top
        self.out = top / "results"
        self.out.mkdir()
        self.target = Path(tempfile.mkdtemp(prefix="int-fsim-01-target.", dir=top))
        free = shutil.disk_usage(top).free
        if free < 12 << 30:
            raise SystemExit(f"disk preflight: {free} bytes free, need 12 GiB")
        self.steps = {}
        for archive in sorted(top.glob("*.tgz")):
            dest = top / archive.stem
            dest.mkdir()
            subprocess.run(["tar", "-xzf", archive, "-C", dest], check=True)
        self.core = top / "franken_robotics"

    def step(self, name, argv, cwd=None, target="cold", timeout=3000, env=None, mem_limit_bytes=16 << 30):
        """Run one command, record exit code, wall time and peak memory, and keep its full log."""
        full = dict(os.environ, CARGO_TARGET_DIR=str(self.target / target), CARGO_TERM_COLOR="never")
        for key in ("FRANKENSIM_DEPGRAPH_SALT", "FRANKENSIM_DEPGRAPH_RECEIPT"):
            full.pop(key, None)
        full.update(env or {})
        log = self.out / f"{name}.log"
        print("step", name, " ".join(argv), flush=True)
        began, peak, top, top_crate = time.monotonic(), 0, 0, None
        interrupted_sig = []
        oom_killed = False
        timed_out = False

        def _on_signal(signum, _frame):
            if not interrupted_sig:
                interrupted_sig.append(signum)

        prev_handlers = {}
        for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
            try:
                prev_handlers[sig] = signal.getsignal(sig)
                signal.signal(sig, _on_signal)
            except (OSError, ValueError):
                pass

        status = None
        usage = None
        child = None
        try:
            with log.open("wb") as stream:
                child = subprocess.Popen(
                    argv, cwd=cwd or self.core, env=full, stdout=stream, stderr=subprocess.STDOUT, start_new_session=True
                )
                killed = False
                while True:
                    pid, st, ruse = os.wait4(child.pid, os.WNOHANG)
                    if pid:
                        status, usage = st, ruse
                        break
                    total, largest, owner = tree_rss(child.pid)
                    peak = max(peak, total)
                    if largest > top:
                        top, top_crate = largest, crate_of(owner)
                    if not killed and interrupted_sig:
                        killed = True
                        _kill_pgroup(child.pid, signal.SIGTERM)
                        deadline = time.monotonic() + 1.5
                        while time.monotonic() < deadline:
                            pid2, st2, ruse2 = os.wait4(child.pid, os.WNOHANG)
                            if pid2:
                                status, usage = st2, ruse2
                                break
                            time.sleep(0.05)
                        _kill_pgroup(child.pid, signal.SIGKILL)
                        if status is not None:
                            break
                    elif not killed and mem_limit_bytes and total > mem_limit_bytes:
                        killed = True
                        oom_killed = True
                        _kill_pgroup(child.pid, signal.SIGKILL)
                    elif not killed and time.monotonic() - began > timeout:
                        killed = True
                        timed_out = True
                        _kill_pgroup(child.pid, signal.SIGKILL)
                    time.sleep(0.2)
        finally:
            if child is not None:
                _kill_pgroup(child.pid, signal.SIGKILL)
                if status is None:
                    try:
                        _, status, usage = os.wait4(child.pid, 0)
                    except ChildProcessError:
                        pass
            for sig, handler in prev_handlers.items():
                try:
                    signal.signal(sig, handler)
                except (OSError, ValueError):
                    pass

        if interrupted_sig:
            raise SystemExit(128 + interrupted_sig[0])

        child.returncode = os.waitstatus_to_exitcode(status) if status is not None else -9
        if oom_killed:
            child.returncode = 137
        elif timed_out:
            child.returncode = 124
        largest = (usage.ru_maxrss * (1 if DARWIN else 1024)) if usage is not None else 0  # bytes on macOS, KiB on Linux
        self.steps[name] = {
            "argv": argv,
            "exit": child.returncode,
            "wall_s": round(time.monotonic() - began, 3),
            "peak_tree_rss_bytes": max(peak, largest),
            "max_process_rss_bytes": largest,
            "max_process_crate": top_crate,
        }
        print("step", name, json.dumps(self.steps[name]), flush=True)
        self.save()
        return log.read_text(errors="replace")

    def save(self, **extra):
        self.steps.update(extra)
        (self.out / "measured.json").write_text(json.dumps(self.steps, indent=2, sort_keys=True) + "\n")

    def metadata(self, name, cwd, *flags):
        """`cargo metadata` as JSON. Its stderr is kept apart from the document."""
        proc = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", *flags], cwd=cwd, capture_output=True, text=True
        )
        (self.out / f"{name}.log").write_text(proc.stderr)
        return json.loads(proc.stdout) if proc.returncode == 0 else None

    def variant(self, name, path, pattern, expected):
        """A sibling copy of the core tree with the lines matching `pattern` removed from `path`."""
        copy = self.top / name
        shutil.copytree(self.core, copy, symlinks=True)
        text, hits = re.subn(pattern, "", (copy / path).read_text())
        if hits != expected:
            raise SystemExit(f"{name}: removed {hits} entries from {path}, expected {expected}")
        (copy / path).write_text(text)
        return copy

    def without_profiles(self):
        manifest = tomllib.loads((self.core / "Cargo.toml").read_text())
        count = sum(k.startswith("fsqlite") for k in manifest["profile"]["dev"]["package"])
        return self.variant(
            "no-profiles", "Cargo.toml", r"(?m)^\[profile\.dev\.package\.fsqlite[^\]]*\]\nopt-level = 1\n", count
        )


def closure(meta, roots):
    """FrankenSim packages reachable from `roots` over normal and build edges, as frob-fsim's test counts them."""
    if meta is None:
        return []
    packages = {p["id"]: p for p in meta["packages"]}
    edges = {
        n["id"]: [d["pkg"] for d in n["deps"] if any(k["kind"] in (None, "build") for k in d["dep_kinds"])]
        for n in meta["resolve"]["nodes"]
    }
    queue = [i for i, p in packages.items() if p["name"] in roots and p["source"] is None]
    seen = set(queue)
    while queue:
        for child in edges.get(queue.pop(), ()):
            if child not in seen:
                seen.add(child)
                queue.append(child)
    return [packages[i] for i in seen if "/frankensim/crates/" in packages[i]["manifest_path"]]


def _count_file_lines(path: Path) -> int:
    with path.open("rb") as fh:
        return sum(1 for _ in fh)


def library_lines(packages):
    return sum(
        _count_file_lines(path)
        for p in packages
        for path in (Path(p["manifest_path"]).parent / "src").rglob("*.rs")
    )


def asupersync(meta):
    return sum(p["name"] == "asupersync" for p in meta["packages"]) if meta else 0


def worker_checks(w):
    w.step("fetch", ["cargo", "fetch", "--locked"])
    w.step("cold", CHECK)
    w.step("warm", CHECK)
    os.utime(w.core / "crates/frob-fsim/src/lib.rs")
    w.step("touch", CHECK)
    meta = w.metadata("metadata", w.core, "--locked", "--offline")
    admitted = closure(meta, ADMITTED) if meta is not None else None
    default = closure(meta, ("frob-fsim",)) if meta is not None else None
    lock = tomllib.loads((w.core / "Cargo.lock").read_text())["package"]
    fsim = tomllib.loads((w.top / "frankensim/Cargo.lock").read_text())["package"]
    capacity = re.search(
        r"MAX_CONTACTS: usize = (\d+)",
        (w.top / "frankensim/crates/fs-contact/src/sustained/solve.rs").read_text(),
    )
    w.save(
        counts={
            "metadata_ok": meta is not None,
            "admitted_closure_crates": len(admitted) if admitted is not None else None,
            "admitted_closure_lines": library_lines(admitted) if admitted is not None else None,
            "default_closure_crates": len(default) if default is not None else None,
            "default_closure_lines": library_lines(default) if default is not None else None,
            "lock_packages": len(lock),
            "lock_registry": sum("source" in p for p in lock),
            "fsim_lock_packages": len(fsim),
            "fsim_lock_registry": sum("source" in p for p in fsim),
            "asupersync_packages": asupersync(meta),
            "max_contacts": int(capacity.group(1)) if capacity else None,
        }
    )


def worker_necessity(w):
    w.step("fetch", ["cargo", "fetch", "--locked"])
    copy = w.variant("no-salt", ".cargo/config.toml", r"(?m)^FRANKENSIM_DEPGRAPH_SALT = .*\n", 1)
    log = w.step("necessity_salt_unset", CHECK, cwd=copy, target="no-salt")
    panic = [line.strip() for line in log.splitlines() if "FRANKENSIM_DEPGRAPH" in line]
    w.save(salt_panic=panic[:3])

    copy = w.variant("no-patch", "Cargo.toml", r"(?m)^\[patch\.crates-io\]\nasupersync = .*\n", 1)
    meta = w.metadata("necessity_patch_metadata", copy)
    unlocked = [a for a in CHECK if a != "--locked"]
    w.step("necessity_patch_removed", unlocked, cwd=copy)
    w.save(patch_removed_asupersync=asupersync(meta))

    w.step("necessity_profiles_removed", CHECK, cwd=w.without_profiles())


def worker_tests(w):
    # The admission tests read `cargo metadata --locked --offline`, which needs every locked package in the
    # cache, while a test build downloads only what it compiles.
    w.step("fetch", ["cargo", "fetch", "--locked"])
    light = {"CARGO_PROFILE_DEV_DEBUG": "0", "CARGO_PROFILE_TEST_DEBUG": "0"}
    test = ["cargo", "test", "--locked", "-p", "frob-fsim", "--test", "admission_int_fsim_01", "-j", JOBS]
    w.step("tests_build", [*test, "--no-run"], env=light)
    w.step("tests", [*test, "--", "--test-threads=1", "--nocapture"], env=light)


def worker(mode, channel):
    os.environ["RUSTUP_TOOLCHAIN"] = channel
    w = Worker(Path.cwd())
    if DARWIN:
        memory_bytes = int(subprocess.run(["sysctl", "-n", "hw.memsize"], capture_output=True, text=True).stdout)
    else:
        memory = re.search(r"MemTotal:\s+(\d+) kB", Path("/proc/meminfo").read_text())
        memory_bytes = int(memory.group(1)) * 1024
    rustc = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    (w.out / "rustc.txt").write_text(rustc)
    w.save(
        host={
            "cpus": os.cpu_count(),
            "memory_bytes": memory_bytes,
            "platform": sys.platform,
            "rustc": rustc.splitlines()[0],
            "toolchain": channel,
            "jobs": int(JOBS),
        }
    )
    {"checks": worker_checks, "necessity": worker_necessity, "tests": worker_tests}[mode](w)


# ---------------------------------------------------------------------------
# Local side
# ---------------------------------------------------------------------------


def main():
    import fsim_candidate as base

    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("mode", choices=("checks", "necessity", "tests"))
    parser.add_argument(
        "--local",
        action="store_true",
        help="run the worker side on this machine (the m5-ultra host class) instead of an rch worker",
    )
    args = parser.parse_args()

    core = base.git(base.ROOT, "rev-parse", "HEAD").decode().strip()
    stack = tomllib.loads(base.git(base.ROOT, "show", core + ":franken-stack.lock").decode())
    rows = {row["id"]: row for row in stack["foundation"]}
    revisions = {name: rows[fd]["git_rev"] for name, fd in base.SOURCES.items()}
    revisions["franken_robotics"] = core
    root = Path(tempfile.mkdtemp(prefix=f"int-fsim-01-{args.mode}-", dir=base.admission_scratch_dir()))
    print("scratch", root, json.dumps(revisions), flush=True)
    for name, revision in revisions.items():
        repo = base.ROOT if name == "franken_robotics" else base.ROOT.parent / name
        omit = TRACKERS | OMIT.get(name, set())
        listed = base.git(repo, "ls-tree", "--name-only", revision).decode().splitlines()
        paths = [path for path in listed if path not in omit]
        if name == "franken_robotics":
            paths.append(COMPILED_IN)
        files = base.inventory(repo, revision, paths)
        base.require_inputs(name, files)
        base.export(repo, revision, root / f"{name}.tgz", files, paths)
    (root / "run.py").write_bytes(Path(__file__).read_bytes())
    (root / "run.sh").write_text('#!/usr/bin/env bash\nexec python3 -B run.py --worker "$1" ' + args.mode + "\n")
    channel = stack["toolchain"]
    if args.local:
        # The same worker side, run here from the same exports. Cargo goes through this machine's shim, so the
        # caller sets RCH_SHIM_LOCAL_IDE=1 for a local build; JOBS still caps the build at one rustc.
        subprocess.run([sys.executable, "-B", "run.py", "--worker", channel, args.mode], cwd=root, check=True)
        results = root / "results"
    else:
        results, _ = base.pinned.remote(root, channel, base.workers(channel), time.monotonic() + 3400)
    print((results / "measured.json").read_text())


if __name__ == "__main__":
    if sys.argv[1:2] == ["--worker"]:
        worker(sys.argv[3], sys.argv[2])
    else:
        main()
