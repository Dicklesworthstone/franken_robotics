# BEGIN FROB PROCESS SUPERVISOR (also embedded by frob-launch)
import errno
import os
import resource
import shutil
import signal
import stat
import subprocess
import sys
import time

wall_limit_s = float(sys.argv[1])
mem_limit_gib = float(sys.argv[2])
res_file = sys.argv[3]
caller_pid = int(sys.argv[4])
def command_argv(args):
    """Resolve one explicitly requested executable, preserving argv boundaries."""
    if not args or not args[0]:
        raise FileNotFoundError("missing command")
    executable = shutil.which(args[0])
    if executable is None:
        if os.path.dirname(args[0]) and os.path.exists(args[0]):
            raise PermissionError(args[0])
        raise FileNotFoundError(args[0])
    return [os.path.abspath(executable), *args[1:]]

mem_limit_bytes = int(mem_limit_gib * 1024 * 1024 * 1024)
orig_ppid = os.getppid()
my_pid = os.getpid()
my_pgid = os.getpgrp()
my_sid = os.getsid(0)
guard_id = f"{my_pid}:{time.monotonic_ns()}"
parent_tree = os.environ.get("FROB_ENVELOPE_TREE", "")
parent_ancestors = os.environ.get("FROB_ENVELOPE_ANCESTORS", "")
parent_outer_sid = os.environ.get("FROB_ENVELOPE_OUTER_SID", "")

_HAS_WAITID_NOWAIT = hasattr(os, "waitid") and hasattr(os, "WNOWAIT")
_PROC_ROOT = "/proc"


def _safe_pgid(pid):
    if pid <= 1:
        return 0
    try:
        return os.getpgid(pid)
    except OSError:
        return 0


# Enclosing ancestor/self PGIDs captured before spawning any child: never owned descendants.
_anc_pgids = frozenset(
    pg for pg in (my_pgid, my_pid, my_sid, _safe_pgid(orig_ppid), _safe_pgid(caller_pid)) if pg > 1
)


def pid_alive(pid):
    """True only when `pid` exists and is not a zombie (Linux /proc, Darwin getsid)."""
    if pid <= 1:
        return True
    if sys.platform.startswith("linux") and os.path.isdir(_PROC_ROOT):
        try:
            with open(f"{_PROC_ROOT}/{pid}/stat", "r", encoding="ascii", errors="ignore") as fh:
                st = fh.read()
            rp = st.rfind(")")
            if rp >= 0:
                fields = st[rp + 2:].split()
                if fields:
                    return fields[0] not in ("Z", "X", "x")
        except FileNotFoundError:
            return False
        except OSError:
            pass
    if sys.platform == "darwin":
        try:
            os.getsid(pid)
            return True
        except ProcessLookupError:
            return False
        except PermissionError:
            return True
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def parent_gone():
    if os.getppid() != orig_ppid or not pid_alive(caller_pid):
        return True
    return orig_ppid != caller_pid and not pid_alive(orig_ppid)


def pgrp_present(pgid):
    if pgid <= 1 or pgid == my_pgid:
        return False
    try:
        os.killpg(pgid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        # macOS returns EPERM for killpg(pgid, 0) when a group holds a zombie alongside live members.
        return True


def pid_is_live_in_group(pid, pgid, expected_sid):
    """True only when `pid` is a non-zombie process in `(pgid, expected_sid)`."""
    if pid <= 1 or pid == my_pid or pgid <= 1 or pgid == my_pgid:
        return False
    if sys.platform.startswith("linux") and os.path.isdir(_PROC_ROOT):
        try:
            with open(f"{_PROC_ROOT}/{pid}/stat", "r", encoding="ascii", errors="ignore") as fh:
                stat = fh.read()
            rp = stat.rfind(")")
            if rp < 0:
                return False
            fields = stat[rp + 2:].split()
            return (
                len(fields) >= 4
                and fields[0] not in ("Z", "X", "x")
                and int(fields[2]) == pgid
                and int(fields[3]) == expected_sid
            )
        except (OSError, ValueError):
            return False
    try:
        # On macOS/BSD os.getsid() returns ESRCH for zombies, so a matching sid proves live non-zombie.
        return os.getsid(pid) == expected_sid and os.getpgid(pid) == pgid
    except OSError:
        return False


_PAGE_SIZE = os.sysconf("SC_PAGE_SIZE") if hasattr(os, "sysconf") else 4096
sampling_cpu = 0.0


def children_cpu_seconds():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def _ps_query_pgids(pgids, timeout_s):
    global sampling_cpu
    if not pgids:
        return "ok", ""
    if sys.platform == "darwin":
        ps_cmd = ["ps", "-g", ",".join(str(pg) for pg in pgids), "-o", "pid=,pgid=,rss=,stat="]
    else:
        ps_cmd = ["ps", "-eo", "pid=,pgid=,rss=,stat="]
    # Darwin's ps sampler is our own child, outside the metered group.
    # The guarded child stays unreaped until teardown, so only the reaped
    # sampler contributes CPU during this window.
    begin_cpu = children_cpu_seconds()
    try:
        out = subprocess.check_output(
            ps_cmd,
            stderr=subprocess.DEVNULL,
            text=True,
            timeout=max(0.05, float(timeout_s)),
        )
        return "ok", out
    except subprocess.CalledProcessError:
        return "rc_error", ""
    except (OSError, subprocess.SubprocessError):
        return "timeout", ""
    finally:
        sampling_cpu += children_cpu_seconds() - begin_cpu


def _load_darwin_libproc():
    if sys.platform != "darwin":
        return None
    try:
        import ctypes as ct
        libc = ct.CDLL(None)
        listpids = libc.proc_listpids
        listpids.argtypes = [ct.c_uint32, ct.c_uint32, ct.c_void_p, ct.c_int]
        listpids.restype = ct.c_int
        pidinfo = libc.proc_pidinfo
        pidinfo.argtypes = [ct.c_int, ct.c_int, ct.c_uint64, ct.c_void_p, ct.c_int]
        pidinfo.restype = ct.c_int
        return ct, listpids, pidinfo
    except (AttributeError, ImportError, OSError):
        return None


_DARWIN_LIBPROC = _load_darwin_libproc()


def _darwin_group_members(pgids, expected_sid, need_rss=True):
    """Take an in-process snapshot on macOS, returning `(bytes, groups, failed_pgs)` or `None`."""
    # libproc.h, sys/proc_info.h. Only the first two uint64_t fields of
    # proc_taskinfo are needed (virtual size and resident bytes).
    if _DARWIN_LIBPROC is None:
        return None
    ct, listpids, pidinfo = _DARWIN_LIBPROC
    PROC_PGRP_ONLY, PROC_PIDTASKINFO = 2, 4
    total_bytes = 0
    groups = {}
    failed = []
    task = (ct.c_uint64 * 64)() if need_rss else None
    for pg in pgids:
        count = 32
        pg_failed = False
        while True:
            buf = (ct.c_int * count)()
            nbytes = listpids(PROC_PGRP_ONLY, pg, buf, ct.sizeof(buf))
            if nbytes <= 0:
                if pgrp_present(pg):
                    pg_failed = True
                break
            if nbytes < ct.sizeof(buf):
                break
            if count >= 65536:
                pg_failed = True
                break
            count *= 2
        if pg_failed:
            failed.append(pg)
            continue
        if nbytes <= 0:
            continue
        pg_seen = set()
        pg_bytes = 0
        pg_pids = []
        for pid in buf[:nbytes // ct.sizeof(ct.c_int)]:
            if pid in pg_seen or not pid_is_live_in_group(pid, pg, expected_sid):
                continue
            if need_rss:
                n = pidinfo(pid, PROC_PIDTASKINFO, 0, task, ct.sizeof(task))
                if n < 16:
                    if pid_is_live_in_group(pid, pg, expected_sid):
                        pg_failed = True
                        break
                    continue
                pg_bytes += task[1]
            pg_seen.add(pid)
            pg_pids.append(pid)
        if pg_failed:
            failed.append(pg)
            continue
        if pg_pids:
            total_bytes += pg_bytes
            groups[pg] = pg_pids
    return total_bytes, groups, failed


def _scan_owned_pgids_checked(pgids, expected_sid, timeout_s=1.0, need_rss=True):
    """Return `(total_rss_bytes, members_by_pgid, complete)` for live members in `expected_sid`."""
    target = {pg for pg in pgids if pg > 1 and pg != my_pgid}
    if not target:
        return 0, {}, True
    # Linux: walk /proc directly (zero subprocess forks, exact pgid+sid match).
    if sys.platform.startswith("linux") and os.path.isdir(_PROC_ROOT):
        total_bytes = 0
        members = {}
        complete = True
        try:
            entries = os.listdir(_PROC_ROOT)
        except OSError:
            return 0, {}, False
        for name in entries:
            if not name.isdigit():
                continue
            pid = int(name)
            if pid <= 1 or pid == my_pid:
                continue
            try:
                with open(f"{_PROC_ROOT}/{name}/stat", "r", encoding="ascii", errors="ignore") as fh:
                    stat = fh.read()
                rp = stat.rfind(")")
                if rp < 0:
                    continue
                fields = stat[rp + 2:].split()
                if len(fields) < 4 or fields[0] in ("Z", "X", "x"):
                    continue
                pg = int(fields[2])
                sid = int(fields[3])
                if pg not in target or sid != expected_sid:
                    continue
                members.setdefault(pg, []).append(pid)
                if need_rss:
                    with open(f"{_PROC_ROOT}/{name}/statm", "r", encoding="ascii", errors="ignore") as fh:
                        sm = fh.read().split()
                    if len(sm) >= 2:
                        total_bytes += int(sm[1]) * _PAGE_SIZE
            except OSError as exc:
                if exc.errno in (errno.EACCES, errno.EPERM):
                    # Foreign-user /proc entries are safely skipped, but an unreadable owned
                    # process in `(target, expected_sid)` must keep the scan incomplete.
                    try:
                        if os.getsid(pid) == expected_sid and os.getpgid(pid) in target:
                            complete = False
                    except OSError:
                        pass
                elif exc.errno not in (errno.ENOENT, errno.ESRCH):
                    complete = False
                continue
            except ValueError:
                continue
        return total_bytes, members, complete

    present = [pg for pg in sorted(target) if pgrp_present(pg)]
    if not present:
        return 0, {}, True
    deadline = time.monotonic() + max(0.05, float(timeout_s))
    complete = True
    total_bytes = 0
    members = {}
    ps_targets = present
    if sys.platform == "darwin":
        # Spawning ps for every poll can itself outlast the TERM grace period.
        # Only fall back to ps for the specific live PGID(s) libproc could not describe.
        sample = _darwin_group_members(present, expected_sid, need_rss=need_rss)
        if sample is not None:
            if len(sample) == 3:
                total_bytes, members, ps_targets = sample
                if not ps_targets:
                    return total_bytes, members, True
            else:
                return sample[0], sample[1], True
        status, out = _ps_query_pgids(ps_targets, deadline - time.monotonic())
        if status == "rc_error" and len(ps_targets) > 1:
            # macOS `ps -g a,b` exits 1 if even one pgid died after pgrp_present; query individually
            # within the remaining shared deadline (never retry after timeout).
            chunks = []
            for pg in ps_targets:
                rem = deadline - time.monotonic()
                if rem <= 0.02:
                    complete = False
                    break
                st_one, one = _ps_query_pgids([pg], rem)
                if st_one == "ok" and one:
                    chunks.append(one)
                elif st_one == "timeout" or (st_one == "rc_error" and pgrp_present(pg)):
                    complete = False
            out = "\n".join(chunks)
        elif status != "ok":
            if status == "timeout" or any(pgrp_present(pg) for pg in ps_targets):
                complete = False
            out = ""
    else:
        status, out = _ps_query_pgids(ps_targets, deadline - time.monotonic())
        if status != "ok":
            complete = False
            out = ""

    ps_target_set = set(ps_targets)
    total_kib = 0
    for line in out.splitlines():
        parts = line.split()
        if len(parts) < 4:
            continue
        try:
            pid = int(parts[0])
            pg = int(parts[1])
            rss = int(parts[2])
        except ValueError:
            continue
        stat = parts[3]
        if stat.startswith("Z") or pg not in ps_target_set or pid <= 1 or pid == my_pid:
            continue
        try:
            if os.getsid(pid) != expected_sid or os.getpgid(pid) != pg:
                continue
        except OSError:
            continue
        members.setdefault(pg, []).append(pid)
        total_kib += rss
    return total_bytes + total_kib * 1024, members, complete


def scan_owned_pgids(pgids, expected_sid, timeout_s=1.0, need_rss=True):
    """Return `(total_rss_bytes, members_by_pgid)` for live non-zombie members in `expected_sid`."""
    total_bytes, members, _ = _scan_owned_pgids_checked(
        pgids, expected_sid, timeout_s=timeout_s, need_rss=need_rss
    )
    return total_bytes, members


def child_wait_status(proc_ref):
    """Return exit code 0..255 if `proc_ref` exited, else None, keeping it unreaped while waitid works."""
    if proc_ref.returncode is not None:
        rc = proc_ref.returncode
        return rc if rc >= 0 else (128 - rc)
    if _HAS_WAITID_NOWAIT:
        try:
            si = os.waitid(os.P_PID, proc_ref.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)
        except ChildProcessError:
            rc = proc_ref.poll()
            if rc is None:
                return None
            return rc if rc >= 0 else (128 - rc)
        if si is None or si.si_pid == 0:
            return None
        if si.si_code == os.CLD_EXITED:
            return si.si_status
        return 128 + si.si_status
    rc = proc_ref.poll()
    if rc is None:
        return None
    return rc if rc >= 0 else (128 - rc)


def open_tree(path, flags, *, require_single_link=True):
    """Open the guard's append-only registry without blocking on a pipe or following a link."""
    fd = os.open(path, flags | os.O_NONBLOCK | os.O_NOFOLLOW, 0o600)
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or (require_single_link and info.st_nlink != 1):
            raise OSError("expected a single regular file")
        return fd
    except OSError:
        os.close(fd)
        raise


def _new_pg_state():
    return {"known": {}, "live": set(), "retired": set(), "members": {}}


def _normalize_anchor_pids(anchor):
    if anchor is None:
        return ()
    if isinstance(anchor, int):
        return (anchor,)
    return tuple(anchor)


def _record_members(seen_members, pg, pids, *, complete=True):
    if seen_members is None:
        return
    if complete:
        if pids:
            seen_members[pg] = list(dict.fromkeys(pids))
        else:
            seen_members.pop(pg, None)
        return
    if pids:
        prev = seen_members.get(pg, [])
        seen_members[pg] = list(dict.fromkeys((*prev, *pids)))


def read_tree_pgids(path, own_guard_id, own_child_pgid, known=None, *, pg_state=None, extra_excluded=()):
    """Return ordered candidate nested PGIDs currently owned by `own_guard_id`.

    When multiple lines share a PGID in the append-only tree file (same-session PID reuse),
    only the latest registration owns that PGID; superseded or retired `(pgid, line_idx)`
    generations are evicted so stale IDs cannot signal unrelated same-session processes.
    """
    excluded = _anc_pgids | {own_child_pgid, *extra_excluded}
    retired = pg_state["retired"] if pg_state is not None else ()
    known_gens = pg_state["known"] if pg_state is not None else None
    seen_members = pg_state["members"] if pg_state is not None else None
    latest = {}
    readable = False
    if path and os.path.exists(path):
        try:
            # Reading never mutates the file; still enforce O_NONBLOCK|O_NOFOLLOW and S_ISREG,
            # while allowing post-registration hardlinks so already-registered descendants cannot hide.
            with os.fdopen(
                open_tree(path, os.O_RDONLY, require_single_link=False), "r", encoding="ascii", errors="ignore"
            ) as fh:
                readable = True
                for line_idx, raw in enumerate(fh, 1):
                    parts = raw.split()
                    if len(parts) != 2 or len(parts[0]) > 10 or not parts[0].isdigit():
                        continue
                    pg = int(parts[0])
                    if not 1 < pg < (1 << 31) or pg in excluded:
                        continue
                    latest[pg] = (line_idx, own_guard_id in parts[1].split(","))
        except OSError:
            readable = False

    pgids = []
    seen = set()
    if readable:
        # Evict any cached PGID superseded by another owner or explicitly retired, while
        # retaining earlier cached PGIDs if the tree file was truncated after registration.
        if known is not None:
            known[:] = [
                pg for pg in known
                if pg not in excluded
                and (pg not in latest or latest[pg][1])
                and (known_gens is None or (pg, known_gens.get(pg, 0)) not in retired)
            ]
        cached_prev = list(known_gens.items()) if known_gens is not None else [(pg, 0) for pg in (known or ())]
        for pg, gen in cached_prev:
            if pg in latest or not 1 < pg < (1 << 31) or pg in excluded or pg in seen or (pg, gen) in retired:
                continue
            seen.add(pg)
            pgids.append(pg)
        for pg, (line_idx, owned) in latest.items():
            if not owned or (pg, line_idx) in retired:
                if known_gens is not None:
                    known_gens.pop(pg, None)
                if seen_members is not None:
                    seen_members.pop(pg, None)
                continue
            if pg not in seen:
                seen.add(pg)
                pgids.append(pg)
            if known is not None and pg not in known:
                known.append(pg)
            if known_gens is not None:
                known_gens[pg] = line_idx
        return pgids

    # Fall back to previously cached owned PGIDs if the tree file disappeared or became unsafe.
    cached = list(known_gens.items()) if known_gens is not None else [(pg, 0) for pg in (known or ())]
    for pg, gen in cached:
        if 1 < pg < (1 << 31) and pg not in excluded and pg not in seen and (pg, gen) not in retired:
            seen.add(pg)
            pgids.append(pg)
    return pgids


def verify_nested_pgids(candidates, expected_sid, anchors, timeout_s=0.35, *, pg_state=None):
    """Return `(verified, uncertain)` candidate nested PGIDs for `expected_sid`.

    `verified` contains PGIDs proven to have live member(s) in `expected_sid`.
    `uncertain` contains leaderless/zombie-leader PGIDs that are still `pgrp_present`
    after an incomplete scan (`complete=False`) and were not ruled out as foreign;
    callers keep retrying verification within their deadline without passing unverified
    PGIDs to `os.killpg`.
    """
    if not candidates or expected_sid <= 1:
        return [], []
    seen_members = pg_state["members"] if pg_state is not None else None
    live_gens = pg_state["live"] if pg_state is not None else None
    retired_gens = pg_state["retired"] if pg_state is not None else None
    known_gens = pg_state["known"] if pg_state is not None else None
    verified = set()
    uncertain = set()
    need_slow = []

    def mark_live(pg):
        verified.add(pg)
        if live_gens is not None and known_gens is not None:
            gen = known_gens.get(pg)
            if gen is not None:
                live_gens.add((pg, gen))

    def mark_gone(pg):
        anchors.pop(pg, None)
        if seen_members is not None:
            seen_members.pop(pg, None)
        if live_gens is not None and retired_gens is not None and known_gens is not None:
            gen = known_gens.get(pg)
            if gen is not None and (pg, gen) in live_gens:
                retired_gens.add((pg, gen))
                known_gens.pop(pg, None)

    for pg in candidates:
        if pg in _anc_pgids:
            anchors.pop(pg, None)
            if seen_members is not None:
                seen_members.pop(pg, None)
            continue
        if not pgrp_present(pg):
            mark_gone(pg)
            continue
        # Fast path A: group leader is alive (reject immediately if recycled into another session).
        if pid_is_live_in_group(pg, pg, expected_sid):
            anchors[pg] = pg
            _record_members(seen_members, pg, [pg], complete=False)
            mark_live(pg)
            continue
        try:
            if os.getsid(pg) != expected_sid:
                anchors.pop(pg, None)
                if seen_members is not None:
                    seen_members.pop(pg, None)
                continue
        except PermissionError:
            anchors.pop(pg, None)
            if seen_members is not None:
                seen_members.pop(pg, None)
            continue
        except ProcessLookupError:
            pass
        # Fast path B: previously verified live member(s) in this leaderless/zombie-leader group.
        anchor = anchors.get(pg)
        if anchor is not None and pid_is_live_in_group(anchor, pg, expected_sid):
            mark_live(pg)
            continue
        if seen_members is not None:
            live_prev = [p for p in seen_members.get(pg, ()) if pid_is_live_in_group(p, pg, expected_sid)]
            if live_prev:
                seen_members[pg] = live_prev
                anchors[pg] = live_prev[0]
                mark_live(pg)
                continue
        need_slow.append(pg)
    if need_slow:
        _, members_by_pg, complete = _scan_owned_pgids_checked(
            need_slow, expected_sid, timeout_s=timeout_s, need_rss=False
        )
        for pg in need_slow:
            pids = members_by_pg.get(pg)
            if pids:
                anchors[pg] = pids[0]
                _record_members(seen_members, pg, pids, complete=complete)
                mark_live(pg)
            elif not complete and pgrp_present(pg):
                uncertain.add(pg)
            else:
                anchors.pop(pg, None)
                if seen_members is not None:
                    seen_members.pop(pg, None)
    return (
        [pg for pg in candidates if pg in verified],
        [pg for pg in candidates if pg in uncertain],
    )


def _signal_verified_members(pgid, sig, expected_sid, members, complete):
    if not members:
        return False
    sent = False
    failed = False
    for pid in members:
        if pid_is_live_in_group(pid, pgid, expected_sid):
            try:
                os.kill(pid, sig)
                sent = True
            except ProcessLookupError:
                pass
            except OSError:
                if pid_is_live_in_group(pid, pgid, expected_sid):
                    failed = True
    return sent and complete and not failed


def signal_verified_pgrp(pgid, sig, expected_sid, proc_ref=None, timeout_s=0.35, anchor=None):
    """Signal one verified process group; re-verify nested PGIDs and handle Darwin EPERM.

    Returns True only when the whole verified group was signaled cleanly (`complete=True` and
    no live member failed `os.kill`). When a scan is incomplete, previously verified anchor
    member(s) are still re-verified and signaled for teardown progress, but False is returned
    so callers do not falsely mark the group completely signaled.
    """
    is_direct = proc_ref is not None and proc_ref.returncode is None and pgid == proc_ref.pid
    if pgid <= 1 or pgid == my_pgid or (not is_direct and pgid in _anc_pgids):
        return False
    if not is_direct and not pid_is_live_in_group(pgid, pgid, expected_sid):
        # Nested leader is dead, zombie, or recycled: reject other sessions immediately,
        # and for leaderless/zombie-leader groups signal only verified live members.
        try:
            if os.getsid(pgid) != expected_sid:
                return False
        except PermissionError:
            return False
        except ProcessLookupError:
            pass
        _, members_by_pg, complete = _scan_owned_pgids_checked(
            [pgid], expected_sid, timeout_s=timeout_s, need_rss=False
        )
        members = list(members_by_pg.get(pgid, []))
        for apid in _normalize_anchor_pids(anchor):
            if apid not in members and pid_is_live_in_group(apid, pgid, expected_sid):
                members.append(apid)
        return _signal_verified_members(pgid, sig, expected_sid, members, complete)
    try:
        os.killpg(pgid, sig)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        _, members_by_pg, complete = _scan_owned_pgids_checked(
            [pgid], expected_sid, timeout_s=timeout_s, need_rss=False
        )
        members = list(members_by_pg.get(pgid, []))
        if (
            is_direct
            and child_wait_status(proc_ref) is None
            and proc_ref.pid not in members
        ):
            members.append(proc_ref.pid)
        elif not is_direct and pgid not in members and pid_is_live_in_group(pgid, pgid, expected_sid):
            members.append(pgid)
        for apid in _normalize_anchor_pids(anchor):
            if apid not in members and pid_is_live_in_group(apid, pgid, expected_sid):
                members.append(apid)
        return _signal_verified_members(pgid, sig, expected_sid, members, complete)


def any_group_alive(pgids, expected_sid, proc_ref=None, anchors=None, scan_timeout_s=0.35, known_members=None):
    """True if `proc_ref` is still running, any verified member survives, or a live-pgrp scan was incomplete."""
    if proc_ref is not None and child_wait_status(proc_ref) is None:
        return True
    need_scan = []
    for pg in pgids:
        if not pgrp_present(pg):
            continue
        if pid_is_live_in_group(pg, pg, expected_sid):
            return True
        if anchors is not None:
            anchor = anchors.get(pg)
            if anchor is not None and pid_is_live_in_group(anchor, pg, expected_sid):
                return True
        if known_members is not None:
            for mpid in known_members.get(pg, ()):
                if pid_is_live_in_group(mpid, pg, expected_sid):
                    return True
        need_scan.append(pg)
    if not need_scan:
        return False
    _, members_by_pg, complete = _scan_owned_pgids_checked(
        need_scan, expected_sid, timeout_s=scan_timeout_s, need_rss=False
    )
    found = False
    for pg, pids in members_by_pg.items():
        if pids:
            if anchors is not None:
                anchors[pg] = pids[0]
            if known_members is not None:
                _record_members(known_members, pg, pids, complete=complete)
            found = True
    if found:
        return True
    return not complete and any(pgrp_present(pg) for pg in need_scan)


def terminate_owned_tree(
    pgid,
    expected_sid,
    tree_path,
    own_guard_id,
    proc_ref=None,
    grace_s=0.35,
    known=None,
    *,
    is_nested_guard=None,
    nest_depth=None,
    seed_anchors=None,
    pg_state=None,
):
    """Two-phase shared-deadline teardown for `child_pgid` and all verified nested PGIDs.

    SAFETY: `proc_ref` stays unreaped throughout Phases 1-2 so `expected_sid` (equal to `proc_ref.pid`
    for root guards, or `os.getsid(0)` for nested guards) remains kernel-anchored against PID reuse.
    Phase 1 signals `child_pgid` first so parent shells see SIGTERM pending before nested children exit.
    Phase 2 kills `child_pgid` first and drains `tree_path` to a fixed point before reaping `proc_ref`.
    """
    anchors = dict(seed_anchors) if seed_anchors else {}
    seen_members = pg_state["members"] if pg_state is not None else None
    nested_flag = is_nested if is_nested_guard is None else bool(is_nested_guard)
    extra_excluded = (expected_sid,) if nested_flag else ()

    def read_candidates():
        return read_tree_pgids(
            tree_path, own_guard_id, pgid, known, pg_state=pg_state, extra_excluded=extra_excluded
        )

    def known_for(target_pg):
        pids = []
        a = anchors.get(target_pg)
        if a is not None:
            pids.append(a)
        if seen_members is not None:
            for p in seen_members.get(target_pg, ()):
                if p not in pids:
                    pids.append(p)
        return tuple(pids) if pids else None

    nested, uncertain = verify_nested_pgids(
        read_candidates(),
        expected_sid,
        anchors,
        timeout_s=min(0.25, max(0.05, grace_s)),
        pg_state=pg_state,
    )
    if nest_depth is None:
        depth = len(parent_ancestors.split(",")) if (nested_flag and parent_ancestors) else (1 if nested_flag else 0)
    else:
        depth = int(nest_depth)
    has_nested = bool(nested or uncertain)
    # Give ONLY the root guard 0.75s when it owns nested groups; nested guards get strictly
    # shorter grace so inner guards kill TERM-resistant leaves and let frob-launch settle
    # before the outer guard enters Phase-2 SIGKILL within the existing wall budget.
    if not nested_flag:
        effective_grace_s = max(grace_s, 0.75) if has_nested else grace_s
    elif has_nested:
        effective_grace_s = min(grace_s, max(0.15, grace_s / max(1, depth)))
    else:
        effective_grace_s = min(grace_s, 0.15)
    deadline = time.monotonic() + effective_grace_s
    termed = set()

    # Phase 1: SIGTERM direct child group first, then verified nested groups (shallowest first).
    p1_to = min(0.25, max(0.05, deadline - time.monotonic()))
    signal_verified_pgrp(pgid, signal.SIGTERM, expected_sid, proc_ref, timeout_s=p1_to, anchor=known_for(pgid))
    for npg in nested:
        p1_to = min(0.25, max(0.05, deadline - time.monotonic()))
        if signal_verified_pgrp(npg, signal.SIGTERM, expected_sid, timeout_s=p1_to, anchor=known_for(npg)):
            termed.add(npg)

    while time.monotonic() < deadline:
        rem = min(0.25, max(0.05, deadline - time.monotonic()))
        fresh, fresh_uncertain = verify_nested_pgids(
            read_candidates(),
            expected_sid,
            anchors,
            timeout_s=rem,
            pg_state=pg_state,
        )
        for npg in fresh:
            if npg not in termed:
                p1_to = min(0.25, max(0.05, deadline - time.monotonic()))
                if signal_verified_pgrp(npg, signal.SIGTERM, expected_sid, timeout_s=p1_to, anchor=known_for(npg)):
                    termed.add(npg)
        nested, uncertain = fresh, fresh_uncertain
        rem = min(0.25, max(0.05, deadline - time.monotonic()))
        if not uncertain and not any_group_alive(
            [pgid, *nested],
            expected_sid,
            proc_ref=proc_ref,
            anchors=anchors,
            scan_timeout_s=rem,
            known_members=seen_members,
        ):
            # Barrier order: after direct child group is empty, re-read tree_path to catch any
            # nested child that registered and left child_pgid during the check.
            recheck, recheck_uncertain = verify_nested_pgids(
                read_candidates(),
                expected_sid,
                anchors,
                timeout_s=min(0.25, max(0.05, deadline - time.monotonic())),
                pg_state=pg_state,
            )
            if not recheck and not recheck_uncertain:
                break
            for npg in recheck:
                if npg not in termed:
                    p1_to = min(0.25, max(0.05, deadline - time.monotonic()))
                    if signal_verified_pgrp(npg, signal.SIGTERM, expected_sid, timeout_s=p1_to, anchor=known_for(npg)):
                        termed.add(npg)
            nested, uncertain = recheck, recheck_uncertain
        time.sleep(min(0.02, max(0.005, deadline - time.monotonic())))

    # Phase 2: Refresh nested PGIDs before AND after checking child_pgid so a child that registered
    # and detached during Phase 1's final sleep cannot skip Phase 2.
    nested, uncertain = verify_nested_pgids(
        read_candidates(),
        expected_sid,
        anchors,
        timeout_s=0.25,
        pg_state=pg_state,
    )
    need_kill = bool(uncertain) or any_group_alive(
        [pgid, *nested],
        expected_sid,
        proc_ref=proc_ref,
        anchors=anchors,
        scan_timeout_s=0.25,
        known_members=seen_members,
    )
    if not need_kill:
        nested, uncertain = verify_nested_pgids(
            read_candidates(),
            expected_sid,
            anchors,
            timeout_s=0.25,
            pg_state=pg_state,
        )
        need_kill = bool(nested or uncertain)
    if need_kill:
        kill_deadline = time.monotonic() + 1.0
        while True:
            rem = min(0.35, max(0.05, kill_deadline - time.monotonic()))
            signal_verified_pgrp(pgid, signal.SIGKILL, expected_sid, proc_ref, timeout_s=rem, anchor=known_for(pgid))
            nested, uncertain = verify_nested_pgids(
                read_candidates(),
                expected_sid,
                anchors,
                timeout_s=min(0.35, max(0.05, kill_deadline - time.monotonic())),
                pg_state=pg_state,
            )
            for npg in nested:
                signal_verified_pgrp(
                    npg,
                    signal.SIGKILL,
                    expected_sid,
                    timeout_s=min(0.35, max(0.05, kill_deadline - time.monotonic())),
                    anchor=known_for(npg),
                )
            # Let the kernel process SIGKILL before scanning groups (avoids a wasted ps fork).
            settle_until = min(kill_deadline, time.monotonic() + 0.08)
            while time.monotonic() < settle_until:
                child_live = proc_ref is not None and child_wait_status(proc_ref) is None
                if not child_live and not any(pgrp_present(npg) for npg in (*nested, *uncertain)):
                    break
                time.sleep(0.01)
            still_up = bool(uncertain) or any_group_alive(
                [pgid, *nested],
                expected_sid,
                proc_ref=proc_ref,
                anchors=anchors,
                scan_timeout_s=min(0.35, max(0.05, kill_deadline - time.monotonic())),
                known_members=seen_members,
            )
            if not still_up:
                late, late_uncertain = verify_nested_pgids(
                    read_candidates(),
                    expected_sid,
                    anchors,
                    timeout_s=min(0.35, max(0.05, kill_deadline - time.monotonic())),
                    pg_state=pg_state,
                )
                if not late and not late_uncertain:
                    break
                for npg in late:
                    signal_verified_pgrp(
                        npg,
                        signal.SIGKILL,
                        expected_sid,
                        timeout_s=min(0.35, max(0.05, kill_deadline - time.monotonic())),
                        anchor=known_for(npg),
                    )
            if time.monotonic() >= kill_deadline:
                break
            time.sleep(0.02)

    # Phase 3: Reap direct child only after all nested groups are terminated.
    if proc_ref is not None:
        try:
            proc_ref.wait(timeout=0.5)
        except (OSError, subprocess.TimeoutExpired):
            proc_ref.poll()


t0 = time.monotonic()
proc = None
child_pgid = 0
expected_sid = 0
tree_file = res_file + ".pgids"
tree_fd = None
is_nested = False
breach_kind = ""
breach_obs = ""
breach_thr = ""
breach_unit = ""
peak_rss_bytes = 0
exit_code = 0
cancelled_by_parent = False

_STOP = {}


def on_signal(signum, _frame):
    # Poll loop handles cleanup once; single atomic latch avoids mixed-signal races.
    _STOP.setdefault("signal", signum)


def stop_signal():
    return _STOP.get("signal", 0)


signal.signal(signal.SIGTERM, on_signal)
signal.signal(signal.SIGINT, on_signal)
signal.signal(signal.SIGHUP, on_signal)

try:
    if stop_signal():
        exit_code = 128 + stop_signal()
    elif parent_gone():
        cancelled_by_parent = True
        exit_code = 143
    else:
        cmd_argv = command_argv(sys.argv[5:])
        env_keys = ("FROB_ENVELOPE_TREE", "FROB_ENVELOPE_ANCESTORS", "FROB_ENVELOPE_OUTER_SID")
        any_parent_env = any(k in os.environ for k in env_keys)
        if any_parent_env and parent_outer_sid != str(my_sid):
            if not (parent_tree and parent_ancestors and parent_outer_sid):
                raise ValueError("cannot register nested command: incomplete FROB_ENVELOPE_* context")
            if not parent_outer_sid.isdigit():
                raise ValueError("cannot register nested command: malformed FROB_ENVELOPE_OUTER_SID")
            if any(ch.isspace() for ch in parent_ancestors) or any(
                not part for part in parent_ancestors.split(",")
            ):
                raise ValueError("cannot register nested command: malformed ancestor chain")
            try:
                tree_fd = open_tree(parent_tree, os.O_WRONLY | os.O_CREAT | os.O_APPEND)
            except OSError as exc:
                # A detached fallback here would escape the parent's budget and teardown.
                raise ValueError(f"cannot register nested command: {exc}") from exc
            tree_file = parent_tree
            is_nested = True

        # Test binaries run from their package directory. Anchor relative metadata
        # here before any descendant changes cwd, preserving symlink/.. semantics.
        if not os.path.isabs(tree_file):
            tree_file = os.path.join(os.getcwd(), tree_file)
        child_ancestors = f"{parent_ancestors},{guard_id}" if is_nested else guard_id
        child_outer_sid = parent_outer_sid if is_nested else str(my_sid)
        child_env = dict(os.environ)
        child_env["FROB_ENVELOPE_TREE"] = tree_file
        child_env["FROB_ENVELOPE_ANCESTORS"] = child_ancestors
        child_env["FROB_ENVELOPE_OUTER_SID"] = child_outer_sid

        def child_preexec():
            # Restore default termination handlers before registration/exec so a signal arriving
            # between fork() and execve() aborts the child rather than being swallowed by on_signal.
            for _sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
                signal.signal(_sig, signal.SIG_DFL)
            if stop_signal():
                if is_nested and tree_fd is not None:
                    os.close(tree_fd)
                raise OSError(f"stopped by signal {stop_signal()}")
            if os.getppid() != my_pid or not pid_alive(orig_ppid) or not pid_alive(caller_pid):
                if is_nested and tree_fd is not None:
                    os.close(tree_fd)
                raise OSError("parent or caller gone before exec")
            if is_nested:
                # Register our PID in the shared ancestor tree BEFORE leaving the parent PGID:
                # before write we are still in the parent PGID; after setpgid we remain in root_sid.
                line = f"{os.getpid()} {child_ancestors}\n".encode("ascii")
                try:
                    if os.write(tree_fd, line) != len(line):
                        raise OSError("incomplete nested group registration")
                finally:
                    os.close(tree_fd)
                os.setpgid(0, 0)
            else:
                os.setsid()
            # A metered launch constrains even programs that ignore BLAS thread
            # limits, without expanding the CPU set provided by the worker.
            if "FROB_ENVELOPE_TOKEN" in os.environ and hasattr(os, "sched_setaffinity"):
                allowed = sorted(os.sched_getaffinity(0))
                os.sched_setaffinity(0, allowed[:int(os.environ["FROB_ENVELOPE_CORES"])])
            # Resident-memory sampling below is the primary enforcement on both Linux and
            # macOS so memory kills are always logged as a breach with observed RSS.
            # On Linux keep RLIMIT_AS only as a looser backstop (at least 2x the limit,
            # and >= limit + 512 MiB) so virtual-address overhead cannot trigger an
            # unlogged MemoryError while RSS is still below mem_limit_bytes.
            if sys.platform.startswith("linux") and os.environ.get("FROB_ENVELOPE_NO_RLIMIT_AS") != "1":
                try:
                    _soft, hard = resource.getrlimit(resource.RLIMIT_AS)
                    cap = max(mem_limit_bytes * 2, mem_limit_bytes + 512 * 1024 * 1024)
                    if hard != resource.RLIM_INFINITY and cap > hard:
                        cap = hard
                    resource.setrlimit(resource.RLIMIT_AS, (cap, hard))
                except (ValueError, OSError):
                    pass

        pass_fds = (tree_fd,) if (is_nested and tree_fd is not None) else ()
        try:
            if stop_signal():
                exit_code = 128 + stop_signal()
            elif parent_gone():
                cancelled_by_parent = True
                exit_code = 143
            else:
                proc = subprocess.Popen(  # ubs:ignore — supervisor execs resolved argv with shell=False
                    cmd_argv,
                    shell=False,
                    preexec_fn=child_preexec,
                    env=child_env,
                    pass_fds=pass_fds,
                )
                child_pgid = proc.pid
                expected_sid = my_sid if is_nested else proc.pid
        finally:
            if tree_fd is not None:
                try:
                    os.close(tree_fd)
                except OSError:
                    pass
                tree_fd = None
except FileNotFoundError:
    exit_code = 127
    breach_kind = ""
except PermissionError:
    exit_code = 126
    breach_kind = ""
except (OSError, ValueError, subprocess.SubprocessError) as exc:
    sig = stop_signal()
    if sig:
        exit_code = 128 + sig
    elif parent_gone():
        cancelled_by_parent = True
        exit_code = 143
    else:
        print(f"envelope: cannot launch command: {exc}", file=sys.stderr)
        exit_code = 126

if proc is not None:
    last_rss_sample = 0.0
    rss_anchors = {}
    known_tree_pgids = []
    pg_state = _new_pg_state()
    while True:
        sig = stop_signal()
        if sig:
            terminate_owned_tree(
                child_pgid,
                expected_sid,
                tree_file,
                guard_id,
                proc,
                grace_s=0.35,
                known=known_tree_pgids,
                seed_anchors=rss_anchors,
                pg_state=pg_state,
            )
            exit_code = 128 + sig
            break

        # Parent-death detection (covers SIGTERM/SIGKILL/zombie of calling shell or launcher watcher).
        if parent_gone():
            cancelled_by_parent = True
            terminate_owned_tree(
                child_pgid,
                expected_sid,
                tree_file,
                guard_id,
                proc,
                grace_s=0.35,
                known=known_tree_pgids,
                seed_anchors=rss_anchors,
                pg_state=pg_state,
            )
            exit_code = 143
            break

        exited_code = child_wait_status(proc)
        now = time.monotonic()
        elapsed = now - t0

        if exited_code is None and elapsed >= wall_limit_s:
            breach_kind = "wall_time"
            breach_obs = f"{elapsed:.3f}"
            breach_thr = f"{wall_limit_s:g}"
            breach_unit = "s"
            terminate_owned_tree(
                child_pgid,
                expected_sid,
                tree_file,
                guard_id,
                proc,
                grace_s=0.35,
                known=known_tree_pgids,
                seed_anchors=rss_anchors,
                pg_state=pg_state,
            )
            exit_code = 124
            break

        remaining_s = wall_limit_s - elapsed
        if exited_code is None and remaining_s >= 0.15 and (now - last_rss_sample) >= 0.10:
            last_rss_sample = now
            nested_pgids, uncertain_pgids = verify_nested_pgids(
                read_tree_pgids(tree_file, guard_id, child_pgid, known_tree_pgids, pg_state=pg_state),
                expected_sid,
                rss_anchors,
                pg_state=pg_state,
            )
            rss_b, members_by_pg, scan_ok = _scan_owned_pgids_checked(
                [child_pgid, *nested_pgids, *uncertain_pgids],
                expected_sid,
                timeout_s=min(0.5, remaining_s - 0.05),
                need_rss=True,
            )
            for pg, pids in members_by_pg.items():
                if pids:
                    _record_members(pg_state["members"], pg, pids, complete=scan_ok)
                    if pg not in rss_anchors:
                        rss_anchors[pg] = pids[0]
            peak_rss_bytes = max(peak_rss_bytes, rss_b)
            if rss_b > mem_limit_bytes:
                breach_kind = "memory"
                breach_obs = f"{rss_b / (1024.0 ** 3):.3f}"
                breach_thr = f"{mem_limit_gib:g}"
                breach_unit = "GiB"
                terminate_owned_tree(
                    child_pgid,
                    expected_sid,
                    tree_file,
                    guard_id,
                    proc,
                    grace_s=0.35,
                    known=known_tree_pgids,
                    seed_anchors=rss_anchors,
                    pg_state=pg_state,
                )
                exit_code = 137
                break

        if exited_code is not None:
            exit_code = exited_code
            # Terminate any lingering background children in child_pgid or verified nested groups
            # BEFORE reaping proc (keeping root_sid anchored for root guards).
            nested_pgids, uncertain_pgids = verify_nested_pgids(
                read_tree_pgids(tree_file, guard_id, child_pgid, known_tree_pgids, pg_state=pg_state),
                expected_sid,
                rss_anchors,
                timeout_s=0.35,
                pg_state=pg_state,
            )
            scan_targets = [child_pgid, *nested_pgids, *uncertain_pgids]
            rss_b, members_by_pg, scan_ok = _scan_owned_pgids_checked(
                scan_targets, expected_sid, timeout_s=0.35, need_rss=True
            )
            peak_rss_bytes = max(peak_rss_bytes, rss_b)
            for pg, pids in members_by_pg.items():
                if pids:
                    _record_members(pg_state["members"], pg, pids, complete=scan_ok)
                    if pg not in rss_anchors:
                        rss_anchors[pg] = pids[0]
            if not members_by_pg and not nested_pgids and not uncertain_pgids:
                # Barrier order: re-read tree_file AFTER observing child_pgid empty so a nested
                # child that registered and detached right before child_pgid emptied cannot escape.
                nested_pgids, uncertain_pgids = verify_nested_pgids(
                    read_tree_pgids(tree_file, guard_id, child_pgid, known_tree_pgids, pg_state=pg_state),
                    expected_sid,
                    rss_anchors,
                    timeout_s=0.35,
                    pg_state=pg_state,
                )
            if (
                members_by_pg
                or nested_pgids
                or uncertain_pgids
                or (not scan_ok and any(pgrp_present(pg) for pg in scan_targets))
            ):
                terminate_owned_tree(
                    child_pgid,
                    expected_sid,
                    tree_file,
                    guard_id,
                    proc,
                    grace_s=0.35,
                    known=known_tree_pgids,
                    seed_anchors=rss_anchors,
                    pg_state=pg_state,
                )
            else:
                try:
                    proc.wait(timeout=0.5)
                except (OSError, subprocess.TimeoutExpired):
                    proc.poll()
            # Detect RLIMIT_AS-induced allocation failure on Linux if rss sampler saw high usage.
            if sys.platform.startswith("linux") and exit_code != 0 and not breach_kind:
                ru = resource.getrusage(resource.RUSAGE_CHILDREN)
                ru_bytes = ru.ru_maxrss * 1024
                peak_rss_bytes = max(peak_rss_bytes, ru_bytes)
                if ru_bytes > mem_limit_bytes:
                    breach_kind = "memory"
                    breach_obs = f"{ru_bytes / (1024.0 ** 3):.3f}"
                    breach_thr = f"{mem_limit_gib:g}"
                    breach_unit = "GiB"
            break

        time.sleep(min(0.05, max(0.005, wall_limit_s - (time.monotonic() - t0))))

    # Fold child rusage maxrss for short-lived commands.
    ru = resource.getrusage(resource.RUSAGE_CHILDREN)
    ru_bytes = ru.ru_maxrss if sys.platform == "darwin" else ru.ru_maxrss * 1024
    peak_rss_bytes = max(peak_rss_bytes, ru_bytes)

wall_s = time.monotonic() - t0
wall_ms = round(wall_s * 1000.0)
peak_rss_mib = peak_rss_bytes / (1024.0 * 1024.0)

with open(res_file, "w", encoding="utf-8") as fh:
    fh.write(f"EXIT={exit_code}\n")
    fh.write(f"WALL_S={wall_s:.3f}\n")
    fh.write(f"WALL_MS={wall_ms}\n")
    fh.write(f"PEAK_RSS_MIB={peak_rss_mib:.3f}\n")
    fh.write(f"PEAK_RSS_BYTES={peak_rss_bytes}\n")
    core_seconds = max(0.0, children_cpu_seconds() - sampling_cpu)
    fh.write(f"CORE_US={round(core_seconds * 1000000)}\n")
    fh.write(f"CANCELLED={int(bool(stop_signal()) or cancelled_by_parent or parent_gone())}\n")
    fh.write(f"BREACH_KIND={breach_kind}\n")
    fh.write(f"BREACH_OBS={breach_obs}\n")
    fh.write(f"BREACH_THR={breach_thr}\n")
    fh.write(f"BREACH_UNIT={breach_unit}\n")

# Protect interpreter teardown (Py_FinalizeEx resets Python signal handlers to
# SIG_DFL) from repeated SIGTERM/SIGINT/SIGHUP forwarded by frob-launch WATCH.
for _sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
    signal.signal(_sig, signal.SIG_IGN)
sys.exit(exit_code)
# END FROB PROCESS SUPERVISOR
