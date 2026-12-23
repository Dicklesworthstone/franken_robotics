#!/usr/bin/env bash
# e2e: bead=UBR-03 milestone=M0 labels=m0,bridge,frob-verbs,frob-cli,solid seed=0 timeout_s=1800 needs=cpu plants=stale-receipt-lockfile-mismatch
#
# Verifies that default builds of frob-verbs and frob-cli link no FrankenSim airlock crate
# (`frob-fsim`, `frob-chronicle`, the referee group's `fs-mbd`), that `referee` stays an opt-in
# feature that does link them, that `sim.run` in a default build answers one FROB-REF-790
# envelope with exit 5, that `--features referee` executes the M0 G1 free-fall, that the
# KILL-FSIM ledger parses with monotone dates, and that AC4 stack lockstep holds
# (`cargo metadata --locked --offline`, `receipts/HEAD` + `Cargo.lock` BLAKE3/package parity,
# and `xtask check-stack --json` structural checks). The planted controls run inside stage 2,
# stage 4, stage 7, and `--verify-plants`.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

# Reusable helper script writers (also exercised build-free by
# scripts/e2e/tests/bridge_fsim_decouple_test.sh).

ubr03_write_manifest_decouple_check() {
  cat >"$1" <<'PY'
import sys, tomllib
from pathlib import Path

def expand_feature(features: dict, start: str) -> set[str]:
    seen = set()
    stack = [start]
    while stack:
        item = stack.pop()
        if item in seen:
            continue
        seen.add(item)
        if item in features:
            stack.extend(features[item])
    return seen

root = Path(sys.argv[1])
verbs = tomllib.loads((root / "crates/frob-verbs/Cargo.toml").read_text(encoding="utf-8"))
cli = tomllib.loads((root / "crates/frob-cli/Cargo.toml").read_text(encoding="utf-8"))
vf = verbs["features"]
assert vf["default"] == ["handlers"], vf["default"]
default_closure = expand_feature(vf, "default")
handlers_closure = expand_feature(vf, "handlers")
referee_closure = expand_feature(vf, "referee")
for dep in ("dep:frob-fsim", "dep:frob-chronicle", "frob-fsim/referee"):
    assert dep not in default_closure, (dep, sorted(default_closure))
    assert dep not in handlers_closure, (dep, sorted(handlers_closure))
    assert dep in referee_closure, (dep, sorted(referee_closure))
assert "meter" not in default_closure, sorted(default_closure)
assert "meter" not in handlers_closure, sorted(handlers_closure)
assert verbs["dependencies"]["frob-fsim"].get("default-features") is False
assert "referee" not in cli["features"]["default"], cli["features"]["default"]
assert cli["features"]["referee"] == ["frob-verbs/referee"], cli["features"]["referee"]
assert cli["dependencies"]["frob-verbs"].get("default-features") is False
print("UBR-03 manifest check OK")
PY
}

ubr03_write_verify_libtest_exact() {
  cat >"$1" <<'PY'
import json, re, sys
from pathlib import Path

label, target_desc, features_desc, expected_test, list_path, run_path, exit_code = sys.argv[1:8]
rc = int(exit_code)
list_text = Path(list_path).read_text(encoding="utf-8", errors="replace")
run_text = Path(run_path).read_text(encoding="utf-8", errors="replace")

registered = [
    ln[:-6].strip()
    for ln in list_text.splitlines()
    if ln.strip().endswith(": test")
]
m_run = re.search(r"running (\d+) tests?", run_text)
m_res = re.search(
    r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out",
    run_text,
)
exact_ok_line = f"test {expected_test} ... ok"
summary = {
    "label": label,
    "target": target_desc,
    "features": features_desc,
    "expected_test": expected_test,
    "cargo_exit": rc,
    "registered_matches": registered,
    "running_count": int(m_run.group(1)) if m_run else None,
    "result_status": m_res.group(1) if m_res else None,
    "passed": int(m_res.group(2)) if m_res else None,
    "failed": int(m_res.group(3)) if m_res else None,
    "ignored": int(m_res.group(4)) if m_res else None,
    "exact_ok_present": exact_ok_line in run_text,
}
print(json.dumps(summary, sort_keys=True))

errors = []
if rc != 0:
    errors.append(f"cargo test exited {rc}, expected 0")
if registered != [expected_test]:
    errors.append(f"--list selected {registered!r}, expected [{expected_test!r}]")
if summary["running_count"] != 1:
    errors.append(f"running count was {summary['running_count']!r}, expected 1")
if summary["result_status"] != "ok" or summary["passed"] != 1 or summary["failed"] != 0 or summary["ignored"] != 0:
    errors.append(
        f"test summary was status={summary['result_status']!r} passed={summary['passed']!r} "
        f"failed={summary['failed']!r} ignored={summary['ignored']!r}, expected ok/1/0/0"
    )
if not summary["exact_ok_present"]:
    errors.append(f"missing exact pass line: {exact_ok_line!r}")

if errors:
    sys.stderr.write(f"verify_libtest_exact({label}) FAILED: " + "; ".join(errors) + "\n")
    sys.exit(1)
PY
}

ubr03_write_verify_790_cli() {
  cat >"$1" <<'PY'
import json, sys
from pathlib import Path

bin_path, stdout_path, stderr_path, exit_code = sys.argv[1:5]
rc = int(exit_code)
raw_out = Path(stdout_path).read_text(encoding="utf-8", errors="replace").strip()
raw_err = Path(stderr_path).read_text(encoding="utf-8", errors="replace")
decoder = json.JSONDecoder()
docs = []
idx = 0
while idx < len(raw_out):
    obj, end = decoder.raw_decode(raw_out, idx)
    docs.append(obj)
    idx = end
    while idx < len(raw_out) and raw_out[idx].isspace():
        idx += 1

assert rc == 5, f"expected exit 5, observed {rc}; stderr={raw_err!r}"
assert len(docs) == 1, f"expected exactly 1 JSON envelope, observed {len(docs)}"
env = docs[0]
assert env.get("schema") == "frob.envelope/1", env.get("schema")
assert env.get("ok") is False, env.get("ok")
assert env.get("exit") == 5, env.get("exit")
assert env.get("verb") == "sim.run", env.get("verb")
ref = env.get("refusal") or {}
assert ref.get("code") == "FROB-REF-790", ref
assert ref.get("pointer") == "foundation/referee/compiled", ref
assert ref.get("observed") == "none", ref
assert ref.get("required") == "referee", ref
print(json.dumps({
    "binary": bin_path,
    "features": "default (no referee)",
    "exit": rc,
    "envelope_count": len(docs),
    "refusal_code": ref.get("code"),
    "refusal_pointer": ref.get("pointer"),
    "stderr_bytes": len(raw_err.encode("utf-8")),
}, sort_keys=True))
PY
}

ubr03_write_verify_referee_g1_cli() {
  cat >"$1" <<'PY'
import json, re, sys
from pathlib import Path

bin_path, out_a, err_a, rc_a, out_b, err_b, rc_b = sys.argv[1:8]
HEX64 = re.compile(r"^[0-9a-f]{64}$")

def parse_one(stdout_path: str, stderr_path: str, exit_code: str):
    rc = int(exit_code)
    raw_out = Path(stdout_path).read_text(encoding="utf-8", errors="replace").strip()
    raw_err = Path(stderr_path).read_text(encoding="utf-8", errors="replace")
    decoder = json.JSONDecoder()
    docs = []
    idx = 0
    while idx < len(raw_out):
        obj, end = decoder.raw_decode(raw_out, idx)
        docs.append(obj)
        idx = end
        while idx < len(raw_out) and raw_out[idx].isspace():
            idx += 1
    assert rc in (0, 2), f"expected exit 0 or 2, observed {rc}; stderr={raw_err!r}"
    assert len(docs) == 1, f"expected 1 JSON envelope, observed {len(docs)}"
    env = docs[0]
    assert env.get("schema") == "frob.envelope/1", env.get("schema")
    assert env.get("ok") is True, env
    assert env.get("exit") == rc, (env.get("exit"), rc)
    assert env.get("verb") == "sim.run", env.get("verb")
    res = env.get("result") or {}
    assert res.get("outcome") == "completed", res.get("outcome")
    assert res.get("steps") == 960, res.get("steps")
    assert res.get("sim_seconds") == [2, 1], res.get("sim_seconds")
    chunks = res.get("chunks") or []
    assert [c.get("tick_range") for c in chunks] == [[0, 256], [256, 512], [512, 768], [768, 960]], chunks
    assert HEX64.match(str(res.get("final_state_digest", ""))), res.get("final_state_digest")
    t0 = res.get("t0") or {}
    assert HEX64.match(str(t0.get("forward_dynamics_digest", ""))), t0.get("forward_dynamics_digest")
    assert t0.get("links", 0) > 0 and t0.get("nq", 0) > 0 and t0.get("nv", 0) > 0, t0
    g = float(t0["gravity_m_s2"])
    mass = float(t0["mass_kg"])
    drop = float(t0["com_drop_m"])
    mom = float(t0["vertical_momentum_kg_m_s"])
    assert mass > 0 and g > 9.0, (mass, g)
    assert abs(drop + 2.0 * g) <= 2.0 * g / 480.0, (drop, g)
    assert abs(mom + 2.0 * g * mass) < 0.01, (mom, g, mass)
    findings = res.get("findings") or []
    if rc == 0:
        assert not findings, findings
    else:
        assert findings and all(f.get("code") in ("oracle-match", "rollout-match") for f in findings), findings
    return rc, res

rc1, res1 = parse_one(out_a, err_a, rc_a)
rc2, res2 = parse_one(out_b, err_b, rc_b)
assert rc1 == rc2, (rc1, rc2)
assert res1["run"] == res2["run"], (res1["run"], res2["run"])
assert res1["trace"] != res2["trace"], "reexecution must allocate a distinct trace"
assert res1["chunks"] == res2["chunks"], "reexecution chunks diverged"
assert res1["final_state_digest"] == res2["final_state_digest"], "reexecution digest diverged"
assert res2.get("reproduced") is True, res2.get("reproduced")
print(json.dumps({
    "binary": bin_path,
    "features": "referee",
    "exit": rc1,
    "run": res1["run"],
    "steps": res1["steps"],
    "oracle_match": res1.get("oracle_match"),
    "rollout_match": res1.get("rollout_match"),
    "com_drop_m": res1["t0"]["com_drop_m"],
    "vertical_momentum_kg_m_s": res1["t0"]["vertical_momentum_kg_m_s"],
    "final_state_digest": res1["final_state_digest"],
    "reproduced": res2["reproduced"],
}, sort_keys=True))
PY
}

ubr03_write_verify_stack_lockstep() {
  cat >"$1" <<'PY'
import json, re, shutil, subprocess, sys, tomllib
from pathlib import Path

HEX64 = re.compile(r"^[0-9a-f]{64}$")

FORBIDDEN_RULES = frozenset({
    "stack.lock-schema",
    "stack.receipt-missing",
    "stack.receipt-hash",
    "stack.resolution",
    "stack.toolchain",
    "stack.toolchain-file",
    "stack.lockfile",
    "stack.patch",
    "stack.profile",
    "stack.env",
    "stack.admission-record",
    "stack.lift",
    "stack.firewall",
    "stack.own-lock",
})

REQUIRED_WORKSPACE_PACKAGES = (
    "frob-verbs",
    "frob-cli",
    "xtask",
    "frob-core",
    "frob-cert",
    "frob-fsim",
)

def _rotr32(x: int, n: int) -> int:
    return ((x >> n) | (x << (32 - n))) & 0xFFFFFFFF

def _blake3_pure_py(data: bytes) -> str:
    """Reference single-hash BLAKE3 (32-byte digest) fallback when b3sum is absent."""
    iv = [
        0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A,
        0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
    ]
    perm = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8]
    chunk_start, chunk_end, parent, root = 1, 2, 4, 8

    def g(st, a, b, c, d, mx, my):
        st[a] = (st[a] + st[b] + mx) & 0xFFFFFFFF
        st[d] = _rotr32(st[d] ^ st[a], 16)
        st[c] = (st[c] + st[d]) & 0xFFFFFFFF
        st[b] = _rotr32(st[b] ^ st[c], 12)
        st[a] = (st[a] + st[b] + my) & 0xFFFFFFFF
        st[d] = _rotr32(st[d] ^ st[a], 8)
        st[c] = (st[c] + st[d]) & 0xFFFFFFFF
        st[b] = _rotr32(st[b] ^ st[c], 7)

    def compress(cv, block, counter, block_len, flags):
        m = [int.from_bytes(block[4 * i : 4 * i + 4], "little") for i in range(16)]
        st = [
            cv[0], cv[1], cv[2], cv[3], cv[4], cv[5], cv[6], cv[7],
            iv[0], iv[1], iv[2], iv[3],
            counter & 0xFFFFFFFF, (counter >> 32) & 0xFFFFFFFF, block_len, flags,
        ]
        for r in range(7):
            g(st, 0, 4, 8, 12, m[0], m[1])
            g(st, 1, 5, 9, 13, m[2], m[3])
            g(st, 2, 6, 10, 14, m[4], m[5])
            g(st, 3, 7, 11, 15, m[6], m[7])
            g(st, 0, 5, 10, 15, m[8], m[9])
            g(st, 1, 6, 11, 12, m[10], m[11])
            g(st, 2, 7, 8, 13, m[12], m[13])
            g(st, 3, 4, 9, 14, m[14], m[15])
            if r < 6:
                m = [m[p] for p in perm]
        for i in range(8):
            st[i] ^= st[i + 8]
            st[i + 8] ^= cv[i]
        return st

    def chunk_output(chunk_bytes, counter):
        cv = list(iv)
        if not chunk_bytes:
            return (cv, b"\x00" * 64, counter, 0, chunk_start | chunk_end)
        pos = 0
        n = len(chunk_bytes)
        while pos < n:
            blk = chunk_bytes[pos : pos + 64]
            is_first = pos == 0
            is_last = pos + 64 >= n
            flags = (chunk_start if is_first else 0) | (chunk_end if is_last else 0)
            padded = blk.ljust(64, b"\x00")
            if is_last:
                return (cv, padded, counter, len(blk), flags)
            cv = compress(cv, padded, counter, len(blk), flags)[:8]
            pos += 64
        raise AssertionError("unreachable")

    def parent_output(left_cv, right_cv):
        blk = b"".join(w.to_bytes(4, "little") for w in (left_cv + right_cv))
        return (list(iv), blk, 0, 64, parent)

    def chaining_value(out):
        return compress(*out)[:8]

    cv_stack = []
    if not data:
        out = chunk_output(b"", 0)
    else:
        total_chunks = (len(data) + 1023) // 1024
        for idx in range(total_chunks):
            chunk = data[idx * 1024 : (idx + 1) * 1024]
            out = chunk_output(chunk, idx)
            if idx + 1 == total_chunks:
                break
            cv = chaining_value(out)
            merge_count = idx + 1
            while (merge_count & 1) == 0:
                cv = chaining_value(parent_output(cv_stack.pop(), cv))
                merge_count >>= 1
            cv_stack.append(cv)
        while cv_stack:
            out = parent_output(cv_stack.pop(), chaining_value(out))
    words = compress(out[0], out[1], out[2], out[3], out[4] | root)[:8]
    return b"".join(w.to_bytes(4, "little") for w in words).hex()

def b3_file(path: Path) -> str:
    b3bin = shutil.which("b3sum")
    if b3bin:
        proc = subprocess.run(
            [b3bin, "--no-names", str(path)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=True,
        )
        digest = proc.stdout.decode("ascii").strip()
        if HEX64.match(digest):
            return digest
    return _blake3_pure_py(path.read_bytes())

def parse_args(argv):
    receipt_override = None
    strict_pins = False
    pos = []
    i = 0
    while i < len(argv):
        if argv[i] == "--receipt-override":
            if i + 1 >= len(argv):
                raise ValueError("--receipt-override requires a path")
            receipt_override = Path(argv[i + 1])
            i += 2
        elif argv[i] == "--strict-pins":
            strict_pins = True
            i += 1
        else:
            pos.append(argv[i])
            i += 1
    if len(pos) != 5:
        raise ValueError(
            "usage: verify_stack_lockstep.py <repo_root> <metadata_json> <metadata_exit> "
            "<xtask_json> <xtask_exit> [--receipt-override <path>] [--strict-pins]"
        )
    return Path(pos[0]), Path(pos[1]), int(pos[2]), Path(pos[3]), int(pos[4]), receipt_override, strict_pins

def main() -> int:
    repo_root, meta_path, meta_rc, xtask_path, xtask_rc, receipt_override, strict_pins = parse_args(sys.argv[1:])
    errors = []

    # 1. cargo metadata --locked --offline
    meta_pkg_count = 0
    if meta_rc != 0:
        errors.append(f"cargo metadata --locked --offline exited {meta_rc}, expected 0")
    else:
        try:
            meta = json.loads(meta_path.read_text(encoding="utf-8"))
            pkgs = meta.get("packages") or []
            meta_pkg_count = len(pkgs)
            pkg_names = {p.get("name") for p in pkgs if isinstance(p, dict)}
            missing = [n for n in REQUIRED_WORKSPACE_PACKAGES if n not in pkg_names]
            if missing:
                errors.append(f"cargo metadata missing required packages: {missing}")
            if not (meta.get("workspace_members") or []):
                errors.append("cargo metadata returned empty workspace_members")
        except Exception as exc:
            errors.append(f"cargo metadata JSON parse error: {exc}")

    # 2. receipts/HEAD + Cargo.lock BLAKE3 and package-count lockstep
    head_file = repo_root / "receipts/HEAD"
    cargo_lock = repo_root / "Cargo.lock"
    tc_file = repo_root / "rust-toolchain.toml"
    head_hash = ""
    core_lock_hash = ""
    core_lock_packages = 0

    if not head_file.is_file():
        errors.append("receipts/HEAD missing")
    else:
        head_hash = head_file.read_text(encoding="utf-8").strip()
        if not HEX64.match(head_hash):
            errors.append(f"receipts/HEAD is not a 64-hex BLAKE3 digest: {head_hash!r}")

    if not cargo_lock.is_file():
        errors.append("Cargo.lock missing")
    else:
        core_lock_hash = b3_file(cargo_lock)
        try:
            lock_doc = tomllib.loads(cargo_lock.read_text(encoding="utf-8"))
            core_lock_packages = len(lock_doc.get("package") or [])
        except Exception as exc:
            errors.append(f"Cargo.lock parse error: {exc}")

    expected_toolchain = ""
    if tc_file.is_file():
        try:
            tc_doc = tomllib.loads(tc_file.read_text(encoding="utf-8"))
            expected_toolchain = str((tc_doc.get("toolchain") or {}).get("channel", "")).strip()
        except Exception as exc:
            errors.append(f"rust-toolchain.toml parse error: {exc}")
    else:
        errors.append("rust-toolchain.toml missing")

    receipt_path = receipt_override if receipt_override is not None else (repo_root / "receipts" / f"{head_hash}.json")
    if not receipt_path.is_file():
        errors.append(f"stack receipt file missing: {receipt_path}")
    else:
        if receipt_override is None and HEX64.match(head_hash):
            actual_rec_b3 = b3_file(receipt_path)
            if actual_rec_b3 != head_hash:
                errors.append(f"receipt BLAKE3 {actual_rec_b3} != receipts/HEAD {head_hash}")
        try:
            rec = json.loads(receipt_path.read_text(encoding="utf-8"))
            if rec.get("schema") != "frob.stack-receipt/1":
                errors.append(f"receipt schema was {rec.get('schema')!r}, expected 'frob.stack-receipt/1'")
            if expected_toolchain and rec.get("toolchain") != expected_toolchain:
                errors.append(f"receipt toolchain {rec.get('toolchain')!r} != rust-toolchain.toml {expected_toolchain!r}")
            lockfiles = [lf for lf in (rec.get("lockfiles") or []) if isinstance(lf, dict)]
            core_entries = [lf for lf in lockfiles if lf.get("workspace") == "core"]
            if len(core_entries) != 1:
                errors.append(f"expected exactly 1 core lockfile entry in receipt, got {len(core_entries)}")
            else:
                ce = core_entries[0]
                if ce.get("hash") != core_lock_hash:
                    errors.append(f"Cargo.lock BLAKE3 {core_lock_hash} != receipt core hash {ce.get('hash')!r}")
                if ce.get("packages") != core_lock_packages:
                    errors.append(f"Cargo.lock package count {core_lock_packages} != receipt core packages {ce.get('packages')!r}")
        except Exception as exc:
            errors.append(f"stack receipt JSON parse error: {exc}")

    # 3. xtask check-stack --json report
    lockstep_findings = 0
    unadmitted_use_findings = 0
    sibling_drift_findings = 0
    unexpected_findings = 0

    if xtask_rc not in (0, 2):
        errors.append(f"xtask check-stack exited {xtask_rc}, expected 0 or 2")
    else:
        try:
            rep = json.loads(xtask_path.read_text(encoding="utf-8"))
            if rep.get("schema") != "frob.xtask.report/1":
                errors.append(f"xtask report schema was {rep.get('schema')!r}, expected 'frob.xtask.report/1'")
            if rep.get("check") != "check-stack":
                errors.append(f"xtask report check was {rep.get('check')!r}, expected 'check-stack'")
            findings = rep.get("findings")
            if not isinstance(findings, list):
                errors.append("xtask report findings is not a list")
                findings = []
            if xtask_rc == 0 and findings:
                errors.append(f"xtask check-stack exited 0 but reported {len(findings)} findings")
            if xtask_rc == 2 and not findings:
                errors.append("xtask check-stack exited 2 with empty findings list")
            for f in findings:
                if not isinstance(f, dict):
                    unexpected_findings += 1
                    errors.append(f"non-object finding in check-stack report: {f!r}")
                    continue
                rule = str(f.get("rule", ""))
                msg = str(f.get("message", ""))
                if rule in FORBIDDEN_RULES:
                    lockstep_findings += 1
                    errors.append(f"forbidden check-stack finding ({rule}): {msg}")
                elif rule == "stack.pin" and msg.startswith("lock-edited:"):
                    lockstep_findings += 1
                    errors.append(f"forbidden check-stack lock-edited finding: {msg}")
                elif rule == "stack.admission" and msg.startswith("unadmitted-use:"):
                    unadmitted_use_findings += 1
                elif rule in ("stack.pin", "stack.sibling"):
                    sibling_drift_findings += 1
                    if strict_pins:
                        errors.append(f"strict-pins check-stack finding ({rule}): {msg}")
                else:
                    unexpected_findings += 1
                    errors.append(f"unexpected check-stack finding ({rule}): {msg}")
        except Exception as exc:
            errors.append(f"xtask check-stack JSON parse error: {exc}")

    summary = {
        "receipt_head": head_hash,
        "core_lock_hash": core_lock_hash,
        "core_lock_packages": core_lock_packages,
        "metadata_packages": meta_pkg_count,
        "check_stack_exit": xtask_rc,
        "lockstep_findings": lockstep_findings,
        "unadmitted_use_findings": unadmitted_use_findings,
        "sibling_drift_findings": sibling_drift_findings,
        "unexpected_findings": unexpected_findings,
        "ok": len(errors) == 0,
    }
    print(json.dumps(summary, sort_keys=True))
    if errors:
        sys.stderr.write("verify_stack_lockstep FAILED: " + "; ".join(errors) + "\n")
        return 1
    return 0

if __name__ == "__main__":
    sys.exit(main())
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

e2e_init "bridge_fsim_decouple" "UBR-03" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bridge_fsim_decouple.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-ubr03-${E2E_RUN_ID}}"
JOBS="${CARGO_BUILD_JOBS:-4}"
mkdir -p "${TARGET_DIR}"

_py_verify_stack_lockstep="${E2E_WORK_DIR}/verify_stack_lockstep.py"
ubr03_write_verify_stack_lockstep "${_py_verify_stack_lockstep}"

if e2e_plant "stale-receipt-lockfile-mismatch"; then
  e2e_step "plant_stale_receipt_lockfile_mismatch" "Verify a stale stack receipt whose core Cargo.lock hash disagrees fails Stage 7"
  e2e_cmd --name "plant_metadata_locked_offline" -- \
    cargo metadata --format-version 1 --locked --offline --no-deps --manifest-path "${MANIFEST}"
  PLANT_META_OUT="${E2E_LAST_STDOUT}"
  PLANT_META_RC="${E2E_LAST_EXIT}"
  PLANT_RECEIPT="${E2E_WORK_DIR}/planted_stale_receipt.json"
  PLANT_XTASK_JSON="${E2E_WORK_DIR}/planted_clean_check_stack.json"
  _py_make_stale_plant="${E2E_WORK_DIR}/make_stale_receipt_plant.py"
  cat >"${_py_make_stale_plant}" <<'PY'
import json, sys
from pathlib import Path

repo = Path(sys.argv[1])
dst_rec = Path(sys.argv[2])
dst_xt = Path(sys.argv[3])
head = (repo / "receipts/HEAD").read_text(encoding="utf-8").strip()
rec = json.loads((repo / "receipts" / f"{head}.json").read_text(encoding="utf-8"))
for lf in rec.get("lockfiles", []):
    if lf.get("workspace") == "core":
        lf["hash"] = "0" * 64
        lf["packages"] = 233
dst_rec.write_text(json.dumps(rec, sort_keys=True), encoding="utf-8")
dst_xt.write_text(json.dumps({"schema": "frob.xtask.report/1", "check": "check-stack", "findings": []}), encoding="utf-8")
PY
  python3 -B "${_py_make_stale_plant}" "${E2E_REPO_ROOT}" "${PLANT_RECEIPT}" "${PLANT_XTASK_JSON}"
  e2e_cmd --name "plant_stale_receipt_verify" --expect-exit "0,1" -- \
    python3 -B "${_py_verify_stack_lockstep}" "${E2E_REPO_ROOT}" \
    "${PLANT_META_OUT}" "${PLANT_META_RC}" "${PLANT_XTASK_JSON}" "0" \
    --receipt-override "${PLANT_RECEIPT}"
  e2e_assert_eq "stale-receipt-lockfile-mismatch:lockstep_exit" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_manifest_check" "Default features exclude referee; referee alone links frob-fsim and frob-chronicle"
# e2e_cmd runs its command with a null stdin, so the program is written to a file first.
_py_manifest_decouple_check="${E2E_WORK_DIR}/manifest_decouple_check.py"
ubr03_write_manifest_decouple_check "${_py_manifest_decouple_check}"
e2e_cmd --name "manifest_decouple_check" -- python3 "${_py_manifest_decouple_check}" "${E2E_REPO_ROOT}"
e2e_assert_eq "manifest_decouple_check_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_xtask_tests" "Feature walk over declared metadata and the KILL-FSIM ledger test, with their planted controls"
e2e_cmd --name "xtask_fsim_decouple_tests" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p xtask --test fsim_decouple
e2e_assert_eq "xtask_fsim_decouple_tests_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage3_cargo_tree" "cargo tree of frob-verbs and frob-cli (default features) has no frob-fsim, frob-chronicle or fs-mbd"
for pkg in frob-verbs frob-cli; do
  # `cargo tree --output-file` is unstable; e2e_cmd keeps the command's stdout as an artifact.
  e2e_cmd --name "cargo_tree_${pkg}" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo tree --offline --manifest-path "${MANIFEST}" -p "${pkg}" -e normal,build \
    --prefix none --format "{p}" --charset ascii
  e2e_assert_eq "cargo_tree_${pkg}_exit" "${E2E_LAST_EXIT}" "0"
  tree_out="${E2E_LAST_STDOUT}"
  hits=0
  root_lines=0
  if [ -f "${tree_out}" ]; then
    hits="$(grep -cE '^(frob-fsim|frob-chronicle|fs-mbd|fs-mbd-material|fs-contact) ' "${tree_out}" || true)"
    root_lines="$(head -n 1 "${tree_out}" | grep -c "^${pkg} v" || true)"
  fi
  # The tree must be real (its first line is the package itself) before zero hits means anything.
  e2e_assert_eq "cargo_tree_${pkg}_root_listed" "${root_lines}" "1"
  e2e_assert_eq "cargo_tree_${pkg}_airlock_edges" "${hits}" "0"
done

e2e_step "stage4_sim_run_790" "sim.run in a default build answers one FROB-REF-790 envelope with exit 5"
_py_verify_libtest="${E2E_WORK_DIR}/verify_libtest_exact.py"
ubr03_write_verify_libtest_exact "${_py_verify_libtest}"

_py_verify_790_cli="${E2E_WORK_DIR}/verify_790_cli.py"
ubr03_write_verify_790_cli "${_py_verify_790_cli}"

VERBS_790_FULL="handlers::sim_run::without_referee_tests::sim_run_without_referee_feature_returns_790"
e2e_cmd --name "frob_verbs_790_unit_list" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-verbs --lib \
  -- "${VERBS_790_FULL}" --exact --list
e2e_assert_eq "frob_verbs_790_unit_list_exit" "${E2E_LAST_EXIT}" "0"
VERBS_790_LIST_OUT="${E2E_LAST_STDOUT}"

e2e_cmd --name "frob_verbs_790_unit" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-verbs --lib \
  -- "${VERBS_790_FULL}" --exact --nocapture
e2e_assert_eq "frob_verbs_790_unit_exit" "${E2E_LAST_EXIT}" "0"
VERBS_790_RUN_OUT="${E2E_LAST_STDOUT}"
VERBS_790_RUN_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_verbs_790_unit_verify" -- \
  python3 "${_py_verify_libtest}" "frob-verbs::lib" "frob-verbs --lib" "default (handlers; no referee)" \
  "${VERBS_790_FULL}" "${VERBS_790_LIST_OUT}" "${VERBS_790_RUN_OUT}" "${VERBS_790_RUN_RC}"
e2e_assert_eq "frob_verbs_790_unit_exact_count" "${E2E_LAST_EXIT}" "0"

CLI_790_FULL="missing_referee_group_790"
e2e_cmd --name "frob_cli_790_envelope_list" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-cli --test cli \
  -- "${CLI_790_FULL}" --exact --list
e2e_assert_eq "frob_cli_790_envelope_list_exit" "${E2E_LAST_EXIT}" "0"
CLI_790_LIST_OUT="${E2E_LAST_STDOUT}"

e2e_cmd --name "frob_cli_790_envelope" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-cli --test cli \
  -- "${CLI_790_FULL}" --exact --nocapture
e2e_assert_eq "frob_cli_790_envelope_exit" "${E2E_LAST_EXIT}" "0"
CLI_790_RUN_OUT="${E2E_LAST_STDOUT}"
CLI_790_RUN_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_cli_790_envelope_verify" -- \
  python3 "${_py_verify_libtest}" "frob-cli::cli" "frob-cli --test cli" "default (no referee)" \
  "${CLI_790_FULL}" "${CLI_790_LIST_OUT}" "${CLI_790_RUN_OUT}" "${CLI_790_RUN_RC}"
e2e_assert_eq "frob_cli_790_envelope_exact_count" "${E2E_LAST_EXIT}" "0"

FROB_DEFAULT_BIN="${TARGET_DIR}/debug/frob"
if [ ! -x "${FROB_DEFAULT_BIN}" ]; then
  e2e_cmd --name "build_frob_default" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
    cargo build --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-cli --bin frob
  e2e_assert_eq "build_frob_default_exit" "${E2E_LAST_EXIT}" "0"
fi
e2e_expect_refusal "FROB-REF-790" "5" -- \
  env -i "FROB_STORE=${E2E_WORK_DIR}/default_790_unused.db" \
  "${FROB_DEFAULT_BIN}" sim run g1 --tier referee --seconds 2 --key ubr03-default-790 --json
e2e_assert_eq "frob_cli_default_790_exit" "${E2E_LAST_EXIT}" "5"
CLI_LIVE_OUT="${E2E_LAST_STDOUT}"
CLI_LIVE_ERR="${E2E_LAST_STDERR}"
CLI_LIVE_RC="${E2E_LAST_EXIT}"
e2e_cmd --name "frob_cli_default_790_check" -- \
  python3 "${_py_verify_790_cli}" "${FROB_DEFAULT_BIN}" "${CLI_LIVE_OUT}" "${CLI_LIVE_ERR}" "${CLI_LIVE_RC}"
e2e_assert_eq "frob_cli_default_790_verified" "${E2E_LAST_EXIT}" "0"

# Negative control: a misspelled / short --exact filter makes cargo test exit 0 with 0 tests;
# the harness MUST reject that zero-test summary.
MISSPELLED_FILTER="sim_run_without_referee_feature_returns_790"
e2e_cmd --name "misspelled_filter_list" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-verbs --lib \
  -- "${MISSPELLED_FILTER}" --exact --list
MISSPELLED_LIST_OUT="${E2E_LAST_STDOUT}"
e2e_cmd --name "misspelled_filter_run" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-verbs --lib \
  -- "${MISSPELLED_FILTER}" --exact
e2e_assert_eq "misspelled_filter_cargo_exit_zero" "${E2E_LAST_EXIT}" "0"
MISSPELLED_RUN_OUT="${E2E_LAST_STDOUT}"
MISSPELLED_RUN_RC="${E2E_LAST_EXIT}"
e2e_expect_caught "misspelled-filter-zero-run" -- \
  python3 "${_py_verify_libtest}" "misspelled-control" "frob-verbs --lib" "default (handlers; no referee)" \
  "${VERBS_790_FULL}" "${MISSPELLED_LIST_OUT}" "${MISSPELLED_RUN_OUT}" "${MISSPELLED_RUN_RC}"
e2e_assert_eq "misspelled_filter_zero_run_caught" "${E2E_LAST_EXIT}" "1"

e2e_step "stage5_referee_opt_in" "frob-verbs and frob-cli compile and execute the real M0 G1 free-fall under --features referee"
e2e_cmd --name "cargo_check_referee" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo check --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-verbs -p frob-cli --features referee
e2e_assert_eq "cargo_check_referee_exit" "${E2E_LAST_EXIT}" "0"

VERBS_REF_SANITY="handlers::sim_run::referee::tests::sanity_metrics_recorded"
e2e_cmd --name "frob_verbs_referee_sanity_list" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-verbs --lib --features referee \
  -- "${VERBS_REF_SANITY}" --exact --list
e2e_assert_eq "frob_verbs_referee_sanity_list_exit" "${E2E_LAST_EXIT}" "0"
VERBS_REF_SANITY_LIST="${E2E_LAST_STDOUT}"

e2e_cmd --name "frob_verbs_referee_sanity_run" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-verbs --lib --features referee \
  -- "${VERBS_REF_SANITY}" --exact --nocapture
e2e_assert_eq "frob_verbs_referee_sanity_run_exit" "${E2E_LAST_EXIT}" "0"
VERBS_REF_SANITY_OUT="${E2E_LAST_STDOUT}"
VERBS_REF_SANITY_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_verbs_referee_sanity_verify" -- \
  python3 "${_py_verify_libtest}" "frob-verbs::referee-sanity" "frob-verbs --lib" "referee" \
  "${VERBS_REF_SANITY}" "${VERBS_REF_SANITY_LIST}" "${VERBS_REF_SANITY_OUT}" "${VERBS_REF_SANITY_RC}"
e2e_assert_eq "frob_verbs_referee_sanity_exact_count" "${E2E_LAST_EXIT}" "0"

VERBS_REF_REEXEC="handlers::sim_run::referee::tests::reexecution_same_run_id_new_trace"
e2e_cmd --name "frob_verbs_referee_reexec_list" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-verbs --lib --features referee \
  -- "${VERBS_REF_REEXEC}" --exact --list
e2e_assert_eq "frob_verbs_referee_reexec_list_exit" "${E2E_LAST_EXIT}" "0"
VERBS_REF_REEXEC_LIST="${E2E_LAST_STDOUT}"

e2e_cmd --name "frob_verbs_referee_reexec_run" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-verbs --lib --features referee \
  -- "${VERBS_REF_REEXEC}" --exact --nocapture
e2e_assert_eq "frob_verbs_referee_reexec_run_exit" "${E2E_LAST_EXIT}" "0"
VERBS_REF_REEXEC_OUT="${E2E_LAST_STDOUT}"
VERBS_REF_REEXEC_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_verbs_referee_reexec_verify" -- \
  python3 "${_py_verify_libtest}" "frob-verbs::referee-reexec" "frob-verbs --lib" "referee" \
  "${VERBS_REF_REEXEC}" "${VERBS_REF_REEXEC_LIST}" "${VERBS_REF_REEXEC_OUT}" "${VERBS_REF_REEXEC_RC}"
e2e_assert_eq "frob_verbs_referee_reexec_exact_count" "${E2E_LAST_EXIT}" "0"

FROB_REFEREE_BIN="${TARGET_DIR}/debug/frob"
e2e_cmd --name "build_frob_referee" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo build --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p frob-cli --bin frob --features referee
e2e_assert_eq "build_frob_referee_exit" "${E2E_LAST_EXIT}" "0"

_py_verify_referee_g1="${E2E_WORK_DIR}/verify_referee_g1_cli.py"
ubr03_write_verify_referee_g1_cli "${_py_verify_referee_g1}"

REFEREE_STORE="${E2E_WORK_DIR}/referee_g1_m0.db"
e2e_cmd --name "frob_cli_referee_g1_run_a" --expect-exit "0,2" -- \
  env -i "FROB_STORE=${REFEREE_STORE}" \
  "${FROB_REFEREE_BIN}" sim run g1 --tier referee --seconds 2 --seed 0 --worlds 1 --key ubr03-referee-m0-a --json
REF_A_OUT="${E2E_LAST_STDOUT}"
REF_A_ERR="${E2E_LAST_STDERR}"
REF_A_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_cli_referee_g1_run_b" --expect-exit "0,2" -- \
  env -i "FROB_STORE=${REFEREE_STORE}" \
  "${FROB_REFEREE_BIN}" sim run g1 --tier referee --seconds 2 --seed 0 --worlds 1 --key ubr03-referee-m0-b --json
REF_B_OUT="${E2E_LAST_STDOUT}"
REF_B_ERR="${E2E_LAST_STDERR}"
REF_B_RC="${E2E_LAST_EXIT}"

e2e_cmd --name "frob_cli_referee_g1_verify" -- \
  python3 "${_py_verify_referee_g1}" "${FROB_REFEREE_BIN}" \
  "${REF_A_OUT}" "${REF_A_ERR}" "${REF_A_RC}" \
  "${REF_B_OUT}" "${REF_B_ERR}" "${REF_B_RC}"
e2e_assert_eq "frob_cli_referee_g1_verified" "${E2E_LAST_EXIT}" "0"

e2e_step "stage6_ledger" "The KILL-FSIM ledger records the 2026-11-26..29 sibling breakage"
ledger_hits="$(grep -c 'UBR-03: 2026-11-26..29 sibling churn' "${E2E_REPO_ROOT}/docs/delivery/kill-fsim/ledger.toml" || true)"
e2e_assert_eq "kill_fsim_ledger_ubr03_entry" "${ledger_hits}" "1"

e2e_step "stage7_stack_lockstep" "AC4: cargo metadata --locked --offline, receipts/HEAD Cargo.lock parity, and xtask check-stack structural checks"
e2e_cmd --name "cargo_metadata_locked_offline" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo metadata --format-version 1 --locked --offline --manifest-path "${MANIFEST}"
e2e_assert_eq "cargo_metadata_locked_offline_exit" "${E2E_LAST_EXIT}" "0"
META_LOCKED_OUT="${E2E_LAST_STDOUT}"
META_LOCKED_RC="${E2E_LAST_EXIT}"

XTASK_BIN="${TARGET_DIR}/debug/xtask"
if [ ! -x "${XTASK_BIN}" ]; then
  e2e_cmd --name "build_xtask_bin" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
    cargo build --offline -j "${JOBS}" --manifest-path "${MANIFEST}" -p xtask --bin xtask
  e2e_assert_eq "build_xtask_bin_exit" "${E2E_LAST_EXIT}" "0"
fi

e2e_cmd --name "xtask_check_stack" --expect-exit "0,2" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  "${XTASK_BIN}" check-stack --root "${E2E_REPO_ROOT}" --json
XTASK_STACK_OUT="${E2E_LAST_STDOUT}"
XTASK_STACK_RC="${E2E_LAST_EXIT}"

STACK_VERIFY_ARGS=("${E2E_REPO_ROOT}" "${META_LOCKED_OUT}" "${META_LOCKED_RC}" "${XTASK_STACK_OUT}" "${XTASK_STACK_RC}")
if [ "${FROB_UBR03_STRICT_PINS:-0}" = "1" ]; then
  STACK_VERIFY_ARGS=("${STACK_VERIFY_ARGS[@]}" "--strict-pins")
fi

e2e_cmd --name "stack_lockstep_verify" -- \
  python3 -B "${_py_verify_stack_lockstep}" "${STACK_VERIFY_ARGS[@]}"
e2e_assert_eq "stack_lockstep_verified" "${E2E_LAST_EXIT}" "0"
STACK_SUMMARY_OUT="${E2E_LAST_STDOUT}"

STACK_METRICS="$(python3 -B -c 'import json,sys; d=json.loads(open(sys.argv[1],encoding="utf-8").read()); print(f"{d[\"check_stack_exit\"]}\t{d[\"unadmitted_use_findings\"]}\t{d[\"sibling_drift_findings\"]}\t{d[\"core_lock_packages\"]}")' "${STACK_SUMMARY_OUT}")"
IFS=$'\t' read -r CS_EXIT CS_UNADMITTED CS_SIB_DRIFT CS_LOCK_PKGS <<< "${STACK_METRICS}"
e2e_metric "check_stack_exit" "${CS_EXIT}" "code" --observe
e2e_metric "check_stack_unadmitted_use_findings" "${CS_UNADMITTED}" "findings" --observe
e2e_metric "check_stack_sibling_drift_findings" "${CS_SIB_DRIFT}" "findings" --observe
e2e_metric "core_lock_packages" "${CS_LOCK_PKGS}" "packages" --observe

# Negative control A: stale stack receipt whose core Cargo.lock hash and package count disagree.
STALE_RECEIPT="${E2E_WORK_DIR}/nc_stale_receipt.json"
CLEAN_XTASK_JSON="${E2E_WORK_DIR}/nc_clean_check_stack.json"
_py_make_nc_a="${E2E_WORK_DIR}/make_nc_stale_receipt.py"
cat >"${_py_make_nc_a}" <<'PY'
import json, sys
from pathlib import Path

repo, dst_rec, dst_xt = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
head = (repo / "receipts/HEAD").read_text(encoding="utf-8").strip()
rec = json.loads((repo / "receipts" / f"{head}.json").read_text(encoding="utf-8"))
for lf in rec.get("lockfiles", []):
    if lf.get("workspace") == "core":
        lf["hash"] = "0" * 64
        lf["packages"] = 233
dst_rec.write_text(json.dumps(rec, sort_keys=True), encoding="utf-8")
dst_xt.write_text(json.dumps({"schema": "frob.xtask.report/1", "check": "check-stack", "findings": []}), encoding="utf-8")
PY
python3 -B "${_py_make_nc_a}" "${E2E_REPO_ROOT}" "${STALE_RECEIPT}" "${CLEAN_XTASK_JSON}"
e2e_expect_caught "stale-receipt-lockfile-mismatch" -- \
  python3 -B "${_py_verify_stack_lockstep}" "${E2E_REPO_ROOT}" \
  "${META_LOCKED_OUT}" "${META_LOCKED_RC}" "${CLEAN_XTASK_JSON}" "0" \
  --receipt-override "${STALE_RECEIPT}"
e2e_assert_eq "stale_receipt_mismatch_caught" "${E2E_LAST_EXIT}" "1"

# Negative control B: xtask check-stack reports a stack.lockfile (lockfile-changed) finding.
LOCKFILE_FINDING_JSON="${E2E_WORK_DIR}/nc_lockfile_changed.json"
cat >"${LOCKFILE_FINDING_JSON}" <<'JSON'
{"schema":"frob.xtask.report/1","check":"check-stack","findings":[{"rule":"stack.lockfile","subject":"core","path":"Cargo.lock","message":"lockfile-changed: planted test finding"}]}
JSON
e2e_expect_caught "check-stack-lockfile-changed" -- \
  python3 -B "${_py_verify_stack_lockstep}" "${E2E_REPO_ROOT}" \
  "${META_LOCKED_OUT}" "${META_LOCKED_RC}" "${LOCKFILE_FINDING_JSON}" "2"
e2e_assert_eq "check_stack_lockfile_changed_caught" "${E2E_LAST_EXIT}" "1"
