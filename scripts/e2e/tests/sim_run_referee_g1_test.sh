#!/usr/bin/env bash
# Self-test for scripts/e2e/sim_run_referee_g1.sh (frob-g1-stack-replay-0bv4t).
#
# Exercises the unmodified ledger verifier, m0::request_key derivation,
# before/after refusal store-immutability snapshots, stored-origin capture, and
# same-count wrong-request-key / origin-tamper / refusal-mutation negative
# controls against synthetic FsqliteLedger SQLite stores and synthetic binaries.
# NOTE: This is a script/checker self-test, NOT a live native G1 referee proof.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/sim_run_referee_g1.sh"

# shellcheck source=scripts/lib/envelope.sh
source "${REPO_ROOT}/scripts/lib/envelope.sh"

PASS=0
FAIL=0

pass() {
  PASS=$((PASS + 1))
  printf 'PASS  %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL  %s: %s\n' "$1" "$2" >&2
}

assert_eq() {
  local name="$1" got="$2" want="$3"
  if [ "${got}" = "${want}" ]; then
    pass "${name}"
  else
    fail "${name}" "got=${got} want=${want}"
  fi
}

SCRATCH="$(frob_scratch_dir "sim_run_referee_g1_test_$$")"
mkdir -p "${SCRATCH}"

# 1. Dry-run skips cleanly with exit 77.
set +e
E2E_DRY_RUN=1 E2E_LOGS_ROOT="${SCRATCH}/dry_logs" \
  bash "${TARGET_SCRIPT}" >"${SCRATCH}/dry.out" 2>"${SCRATCH}/dry.err"
dry_rc=$?
set -e
assert_eq "dry_run_skips_77" "${dry_rc}" "77"

# 2. Source the EXACT unmodified LEDGER_VERIFY_PY from sim_run_referee_g1.sh.
FROB_SIM_RUN_G1_LIB_ONLY=1
# shellcheck source=scripts/e2e/sim_run_referee_g1.sh
source "${TARGET_SCRIPT}"
unset FROB_SIM_RUN_G1_LIB_ONLY

if [ -n "${LEDGER_VERIFY_PY:-}" ]; then
  pass "verifier_source_loaded"
else
  fail "verifier_source_loaded" "LEDGER_VERIFY_PY was empty"
  exit 1
fi

VERIFIER_FILE="${SCRATCH}/ledger_verify.py"
printf '%s\n' "${LEDGER_VERIFY_PY}" > "${VERIFIER_FILE}"

EXPECTED_RECEIPT="sr:$(tr -d '[:space:]' < "${REPO_ROOT}/receipts/HEAD")"
EXPECTED_LOCK="sl:$(tr -d '[:space:]' < "${REPO_ROOT}/receipts/LOCK_DIGEST")"

# 3. Direct unit & negative-control tests on the unmodified verifier.
# Extract from file instead of piping a >16 KiB heredoc (avoids macOS Homebrew
# GNU bash 5.3 heredoc_write pipe deadlock).
python3 -B -c '
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
body = src.split(": <<\x27SIM_G1_UNIT_PY\x27\n", 1)[1].split("\nSIM_G1_UNIT_PY\n", 1)[0] + "\n"
sys.argv = [sys.argv[1], *sys.argv[2:]]
exec(compile(body, sys.argv[0], "exec"), {"__name__": "__main__", "__file__": sys.argv[0]})
' "${BASH_SOURCE[0]}" "${VERIFIER_FILE}" "${SCRATCH}" "${EXPECTED_RECEIPT}" "${EXPECTED_LOCK}"
if false; then : <<'SIM_G1_UNIT_PY'
import importlib.util
import json
import pathlib
import shutil
import sqlite3
import subprocess
import sys

verifier_path, scratch_dir, exp_receipt, exp_lock = sys.argv[1:]
scratch = pathlib.Path(scratch_dir)
exp_receipt_hex = exp_receipt[3:]

spec = importlib.util.spec_from_file_location("ledger_verify", verifier_path)
lv = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lv)

def run_v(*args):
    out = subprocess.check_output(
        [sys.executable, verifier_path, *args], text=True
    )
    return json.loads(out) if args[0] != "request-key" else out.strip()

# 3a. BLAKE3 parity against known vectors and b3sum (if installed).
assert lv.blake3_hex(b"") == "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
assert lv.blake3_hex(b"abc") == "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
canon_rk = b'["local","sim.run","run-m0"]'
rk_m0 = run_v("request-key", "local", "run-m0")
assert rk_m0 == f"sim.run/key/{lv.blake3_hex(canon_rk)}"
if shutil.which("b3sum"):
    for payload in (b"", b"abc", canon_rk, bytes(i % 251 for i in range(2500))):
        b3 = subprocess.check_output(["b3sum", "--no-names", "-"], input=payload).decode().strip()
        assert lv.blake3_hex(payload) == b3, "blake3 mismatch vs b3sum"

def create_db(path: pathlib.Path):
    if path.exists():
        path.unlink()
    db = sqlite3.connect(path)
    db.executescript("""
        CREATE TABLE artifacts(
            hash BLOB PRIMARY KEY CHECK(length(hash) = 32),
            kind TEXT NOT NULL,
            bytes BLOB,
            len INTEGER NOT NULL,
            chunk_count INTEGER NOT NULL DEFAULT 0,
            meta TEXT,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE artifact_chunks(
            hash BLOB NOT NULL,
            seq INTEGER NOT NULL,
            bytes BLOB NOT NULL,
            PRIMARY KEY(hash, seq)
        );
        CREATE TABLE requirements(
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            body TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE scenarios(
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            body TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE constraints(
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            body TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
    """)
    db.execute(
        "INSERT INTO requirements(name, body, created_at) VALUES (?, ?, 1)",
        ("frob/v0/$header", json.dumps({"creation_receipt": exp_receipt_hex, "schema": 1}, sort_keys=True)),
    )
    db.execute(
        "INSERT INTO requirements(name, body, created_at) VALUES (?, ?, 1)",
        ("frob/v0/$commit_seq", json.dumps({"commit_seq": "1"}, sort_keys=True)),
    )
    db.commit()
    return db

def put_row(db, kind, logical_key, doc):
    tbl = {
        "run": "scenarios",
        "execution": "scenarios",
        "envelope_meter": "scenarios",
        "episode": "constraints",
        "meta": "requirements",
    }[kind]
    raw = json.dumps(doc, sort_keys=True, separators=(",", ":")).encode("utf-8")
    h_hex = lv.blake3_hex(raw)
    h_bytes = bytes.fromhex(h_hex)
    db.execute(
        "INSERT OR IGNORE INTO artifacts(hash, kind, bytes, len, chunk_count, meta, created_at) VALUES (?, 'frob.row', ?, ?, 0, NULL, 1)",
        (h_bytes, raw, len(raw)),
    )
    idx = json.dumps({"h": h_hex, "l": str(len(raw))}, sort_keys=True, separators=(",", ":"))
    name = lv.ext_name(kind, logical_key)
    db.execute(
        f"INSERT OR REPLACE INTO {tbl}(name, body, created_at) VALUES (?, ?, 1)",
        (name, idx),
    )

def stack_obj(is_dev: bool):
    return {"dev": is_dev, "lock": exp_lock, "receipt": exp_receipt}

def seed_good_db(path: pathlib.Path):
    db = create_db(path)
    run_clean = "r:" + "a" * 64
    trace_1 = "t:0000000000000001"
    trace_2 = "t:0000000000000002"
    st_clean = stack_obj(False)
    put_row(db, "run", run_clean, {
        "run_id": run_clean,
        "manifest_hash": "b" * 64,
        "manifest": {
            "design": "g1",
            "stack": st_clean,
            "stack_receipt": exp_receipt_hex,
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
        },
        "stack": st_clean,
        "state": "completed",
    })
    put_row(db, "episode", f"{run_clean}/0/0", {
        "run_id": run_clean,
        "stack": st_clean,
        "world": 0,
        "episode": 0,
        "steps": 960,
        "outcome": "completed",
    })
    put_row(db, "execution", trace_1, {"run_id": run_clean, "trace": trace_1, "stack": st_clean})
    put_row(db, "execution", trace_2, {"run_id": run_clean, "trace": trace_2, "stack": st_clean})
    for cli_key, tr in (("run-m0", trace_1), ("run-m0-reexec", trace_2)):
        put_row(db, "meta", lv.m0_request_key("local", cli_key), {
            "model_id": "m:" + "1" * 64,
            "request_digest": "c" * 64,
            "run_id": run_clean,
            "seed": "0",
            "stack": st_clean,
            "result": {
                "run": run_clean,
                "trace": tr,
                "execution_authorized": False,
                "hardware_safety_signoff": False,
                "sim_to_real_certified": False,
            },
        })
    db.commit()
    db.close()
    return run_clean, trace_1, trace_2

# 3b. Positive control passes every check and captures stored origins.
good_db = scratch / "good.db"
run_clean, trace_1, trace_2 = seed_good_db(good_db)
specs = [
    f"run|{run_clean}|clean",
    f"episode|{run_clean}|clean",
    f"execution|{trace_1}|{run_clean}|clean",
    f"execution|{trace_2}|{run_clean}|clean",
    f"meta|run-m0|{run_clean}|{trace_1}|clean",
    f"meta|run-m0-reexec|{run_clean}|{trace_2}|clean",
]
ok = run_v("verify-ledger", str(good_db), exp_receipt, exp_lock, "local", *specs)
assert ok["run"] == 1 and ok["episode"] == 1 and ok["execution"] == 2 and ok["meta"] == 2, ok
assert ok["keyed_rows"] is True and ok["origins_ok"] is True and ok["linkages_ok"] is True, ok
assert ok["failures"] == [], ok
assert ok["stored_origins"]["meta:run-m0"] == stack_obj(False), ok

# 3c. call-record captures durable stored origins (not just printed envelope).
env_path = scratch / "env.json"
env_path.write_text(json.dumps({
    "evidence": {"stack_receipt": exp_receipt},
    "result": {"run": run_clean, "trace": trace_1, "reproduced": False, "findings": []},
}), encoding="utf-8")
rec = run_v("call-record", "orig", "clean", "original", str(env_path), "0", str(good_db), "run-m0", "local")
assert rec["stored"]["store_present"] is True, rec
assert rec["stored"]["request_key"] == rk_m0, rec
assert rec["stored"]["meta_origin"] == stack_obj(False), rec
assert rec["stored"]["run_origin"] == stack_obj(False), rec
assert rec["stored"]["episode_origin"] == stack_obj(False), rec
assert rec["stored"]["execution_origin"] == stack_obj(False), rec
assert rec["stored"]["errors"] == [], rec

# 3d. SAME-COUNT WRONG-REQUEST-KEY NEGATIVE CONTROL (TealCastle reproducer).
wrong_rk_db = scratch / "wrong_rk.db"
shutil.copy2(good_db, wrong_rk_db)
db = sqlite3.connect(wrong_rk_db)
old_name = lv.ext_name("meta", lv.m0_request_key("local", "run-m0-reexec"))
bogus_name = lv.ext_name("meta", lv.m0_request_key("local", "run-m0-bogus-wrong-key"))
cur = db.execute("UPDATE requirements SET name = ? WHERE name = ?", (bogus_name, old_name))
assert cur.rowcount == 1
db.commit()
db.close()
bad_rk = run_v("verify-ledger", str(wrong_rk_db), exp_receipt, exp_lock, "local", *specs)
assert bad_rk["meta"] == 2, f"control must preserve meta=2 count: {bad_rk}"
assert bad_rk["keyed_rows"] is False, f"same-count wrong request key MUST fail: {bad_rk}"
assert any("missing meta keys" in f for f in bad_rk["failures"]), bad_rk
assert any("unexpected meta keys" in f for f in bad_rk["failures"]), bad_rk

# 3e. Wrong principal negative control.
bad_principal = run_v("verify-ledger", str(good_db), exp_receipt, exp_lock, "wrong-principal", *specs)
assert bad_principal["meta"] == 2 and bad_principal["keyed_rows"] is False, bad_principal

# 3f. Wrong stored origin negative control (dev=true stored where clean expected).
wrong_origin_db = scratch / "wrong_origin.db"
shutil.copy2(good_db, wrong_origin_db)
db = sqlite3.connect(wrong_origin_db)
put_row(db, "meta", lv.m0_request_key("local", "run-m0"), {
    "model_id": "m:" + "1" * 64,
    "request_digest": "c" * 64,
    "run_id": run_clean,
    "seed": "0",
    "stack": stack_obj(True),
    "result": {
        "run": run_clean,
        "trace": trace_1,
        "execution_authorized": False,
        "hardware_safety_signoff": False,
        "sim_to_real_certified": False,
    },
})
db.commit()
db.close()
bad_origin = run_v("verify-ledger", str(wrong_origin_db), exp_receipt, exp_lock, "local", *specs)
assert bad_origin["keyed_rows"] is True and bad_origin["origins_ok"] is False, bad_origin
assert any("origin mismatch on meta:run-m0" in f for f in bad_origin["failures"]), bad_origin

# 3g. Broken trace linkage negative control.
bad_link_db = scratch / "bad_link.db"
shutil.copy2(good_db, bad_link_db)
db = sqlite3.connect(bad_link_db)
put_row(db, "meta", lv.m0_request_key("local", "run-m0"), {
    "model_id": "m:" + "1" * 64,
    "request_digest": "c" * 64,
    "run_id": run_clean,
    "seed": "0",
    "stack": stack_obj(False),
    "result": {
        "run": run_clean,
        "trace": "t:wrong-trace",
        "execution_authorized": False,
        "hardware_safety_signoff": False,
        "sim_to_real_certified": False,
    },
})
db.commit()
db.close()
bad_link = run_v("verify-ledger", str(bad_link_db), exp_receipt, exp_lock, "local", *specs)
assert bad_link["linkages_ok"] is False, bad_link
assert any("meta linkage mismatch" in f for f in bad_link["failures"]), bad_link

# 3h. Corrupted artifact bytes negative control.
corrupt_db = scratch / "corrupt_art.db"
shutil.copy2(good_db, corrupt_db)
db = sqlite3.connect(corrupt_db)
row = db.execute("SELECT hash, bytes FROM artifacts LIMIT 1").fetchone()
flipped = bytearray(row[1])
flipped[0] ^= 0x20
db.execute("UPDATE artifacts SET bytes = ? WHERE hash = ?", (bytes(flipped), row[0]))
db.commit()
db.close()
bad_art = run_v("verify-ledger", str(corrupt_db), exp_receipt, exp_lock, "local", *specs)
assert bad_art["linkages_ok"] is False and bad_art["origins_ok"] is False, bad_art
assert any("artifact BLAKE3 mismatch" in f for f in bad_art["failures"]), bad_art

# 3i. Snapshot diff catches refused-operation store mutation.
snap1 = scratch / "snap1.json"
snap2 = scratch / "snap2.json"
snap1.write_text(json.dumps(run_v("snapshot", str(good_db)), sort_keys=True), encoding="utf-8")
snap2.write_text(json.dumps(run_v("snapshot", str(good_db)), sort_keys=True), encoding="utf-8")
same = run_v("diff-snapshots", str(snap1), str(snap2))
assert same["unchanged"] is True and same["diffs"] == [], same

mut_db = scratch / "mut.db"
shutil.copy2(good_db, mut_db)
db = sqlite3.connect(mut_db)
db.execute(
    "UPDATE requirements SET body = ? WHERE name = 'frob/v0/$commit_seq'",
    (json.dumps({"commit_seq": "2"}),),
)
db.commit()
db.close()
snap_mut = scratch / "snap_mut.json"
snap_mut.write_text(json.dumps(run_v("snapshot", str(mut_db)), sort_keys=True), encoding="utf-8")
diff = run_v("diff-snapshots", str(snap1), str(snap_mut))
assert diff["unchanged"] is False and diff["diffs"], diff

# 3j. Same-length inline artifact bytes mutation negative control (TealCastle reproducer).
#     Mutating an unchunked artifacts row from {"dev":false} to {"dev":true } with identical
#     length, hash key, kind, chunk_count, meta, and created_at MUST change snapshot digest.
inline_a = scratch / "inline_a.db"
inline_b = scratch / "inline_b.db"
inline_key = b"\x01" * 32
for p_db, body in ((inline_a, b'{"dev":false}'), (inline_b, b'{"dev":true }')):
    db = create_db(p_db)
    db.execute(
        "INSERT INTO artifacts(hash, kind, bytes, len, chunk_count, meta, created_at) VALUES (?, 'frob.row', ?, ?, 0, NULL, 1)",
        (inline_key, body, len(body)),
    )
    db.commit()
    db.close()
snap_ia = scratch / "snap_inline_a.json"
snap_ib = scratch / "snap_inline_b.json"
snap_ia.write_text(json.dumps(run_v("snapshot", str(inline_a)), sort_keys=True), encoding="utf-8")
snap_ib.write_text(json.dumps(run_v("snapshot", str(inline_b)), sort_keys=True), encoding="utf-8")
diff_inline = run_v("diff-snapshots", str(snap_ia), str(snap_ib))
assert diff_inline["unchanged"] is False, f"same-length inline bytes edit MUST fail unchanged: {diff_inline}"
assert diff_inline["before_digest"] != diff_inline["after_digest"], diff_inline
assert any(inline_key.hex() in d for d in diff_inline["diffs"]), diff_inline

# Also verify in-place same-length inline edit on good_db ("dev":false -> "dev":true ) is caught
# even when requirements/scenarios/constraints/$commit_seq are completely untouched.
inline_good_mut = scratch / "good_inline_mut.db"
shutil.copy2(good_db, inline_good_mut)
db = sqlite3.connect(inline_good_mut)
art_rows = db.execute("SELECT hash, bytes FROM artifacts WHERE bytes IS NOT NULL ORDER BY hash").fetchall()
mutated_hash = None
for ah, ab in art_rows:
    raw_b = bytes(ab)
    if b'"dev":false' in raw_b:
        patched = raw_b.replace(b'"dev":false', b'"dev":true ', 1)
        assert len(patched) == len(raw_b)
        db.execute("UPDATE artifacts SET bytes = ? WHERE hash = ?", (patched, ah))
        mutated_hash = bytes(ah).hex()
        break
assert mutated_hash is not None, "expected at least one inline artifact with \"dev\":false"
db.commit()
db.close()
snap_good_mut = scratch / "snap_good_inline_mut.json"
snap_good_mut.write_text(json.dumps(run_v("snapshot", str(inline_good_mut)), sort_keys=True), encoding="utf-8")
diff_good_inline = run_v("diff-snapshots", str(snap1), str(snap_good_mut))
assert diff_good_inline["unchanged"] is False, diff_good_inline
assert any(mutated_hash in d for d in diff_good_inline["diffs"]), diff_good_inline

# 3k. Chunked artifact (bytes=NULL, chunk_count=1) snapshots cleanly and catches chunk edits.
chunk_a = scratch / "chunk_a.db"
chunk_b = scratch / "chunk_b.db"
chunk_key = b"\x02" * 32
for p_db, cbody in ((chunk_a, b'{"dev":false}'), (chunk_b, b'{"dev":true }')):
    db = create_db(p_db)
    db.execute(
        "INSERT INTO artifacts(hash, kind, bytes, len, chunk_count, meta, created_at) VALUES (?, 'frob.row', NULL, ?, 1, NULL, 1)",
        (chunk_key, len(cbody)),
    )
    db.execute(
        "INSERT INTO artifact_chunks(hash, seq, bytes) VALUES (?, 0, ?)",
        (chunk_key, cbody),
    )
    db.commit()
    db.close()
snap_ca = scratch / "snap_chunk_a.json"
snap_cb = scratch / "snap_chunk_b.json"
snap_ca.write_text(json.dumps(run_v("snapshot", str(chunk_a)), sort_keys=True), encoding="utf-8")
snap_cb.write_text(json.dumps(run_v("snapshot", str(chunk_b)), sort_keys=True), encoding="utf-8")
diff_chunk = run_v("diff-snapshots", str(snap_ca), str(snap_cb))
assert diff_chunk["unchanged"] is False and any("artifact_chunks" in d for d in diff_chunk["diffs"]), diff_chunk

# 3l. Non-boolean JSON dev=0 in stored stack origin MUST fail (TealCastle #50395 reproducer:
#     in Python 0 == False, but Rust sim_run.rs:252 requires Tree::as_bool).
int_dev_db = scratch / "int_dev.db"
shutil.copy2(good_db, int_dev_db)
db = sqlite3.connect(int_dev_db)
put_row(db, "meta", lv.m0_request_key("local", "run-m0"), {
    "model_id": "m:" + "1" * 64,
    "request_digest": "c" * 64,
    "run_id": run_clean,
    "seed": "0",
    "stack": {"dev": 0, "lock": exp_lock, "receipt": exp_receipt},
    "result": {
        "run": run_clean,
        "trace": trace_1,
        "execution_authorized": False,
        "hardware_safety_signoff": False,
        "sim_to_real_certified": False,
    },
})
db.commit()
db.close()
bad_int_dev = run_v("verify-ledger", str(int_dev_db), exp_receipt, exp_lock, "local", *specs)
assert bad_int_dev["keyed_rows"] is True and bad_int_dev["origins_ok"] is False, bad_int_dev
assert any("origin mismatch on meta:run-m0" in f for f in bad_int_dev["failures"]), bad_int_dev

# Also verify manifest.stack.dev=0 on the run row fails closed.
int_manifest_dev_db = scratch / "int_manifest_dev.db"
shutil.copy2(good_db, int_manifest_dev_db)
db = sqlite3.connect(int_manifest_dev_db)
put_row(db, "run", run_clean, {
    "run_id": run_clean,
    "manifest_hash": "b" * 64,
    "manifest": {
        "design": "g1",
        "stack": {"dev": 0, "lock": exp_lock, "receipt": exp_receipt},
        "stack_receipt": exp_receipt_hex,
        "execution_authorized": False,
        "hardware_safety_signoff": False,
        "sim_to_real_certified": False,
    },
    "stack": stack_obj(False),
    "state": "completed",
})
db.commit()
db.close()
bad_m_dev = run_v("verify-ledger", str(int_manifest_dev_db), exp_receipt, exp_lock, "local", *specs)
assert bad_m_dev["origins_ok"] is False, bad_m_dev
assert any("manifest stack mismatch" in f for f in bad_m_dev["failures"]), bad_m_dev

# 3m. Mutating only requirements.created_at (or id) on _EXT_TABLES MUST fail snapshot diff
#     (TealCastle #50395 reproducer).
ts_mut_db = scratch / "ts_mut.db"
shutil.copy2(good_db, ts_mut_db)
db = sqlite3.connect(ts_mut_db)
rk_name = lv.ext_name("meta", lv.m0_request_key("local", "run-m0"))
cur = db.execute("UPDATE requirements SET created_at = created_at + 1 WHERE name = ?", (rk_name,))
assert cur.rowcount == 1
db.commit()
db.close()
snap_ts_mut = scratch / "snap_ts_mut.json"
snap_ts_mut.write_text(json.dumps(run_v("snapshot", str(ts_mut_db)), sort_keys=True), encoding="utf-8")
diff_ts = run_v("diff-snapshots", str(snap1), str(snap_ts_mut))
assert diff_ts["unchanged"] is False, f"created_at mutation MUST fail unchanged: {diff_ts}"
assert any("requirements:" in d and rk_name in d for d in diff_ts["diffs"]), diff_ts

# 3n. RC2-47 envelope_meter separation & immutability checks:
#     - Meter receipt rows (frob/v0/envelope_meter/*) and meter meta keys
#       (envelope_meter/1/index, envelope_meter/1/worlds_stepped) are counted apart
#       from run meta rows so verify-ledger passes on referee+meter ledgers.
#     - A bogus envelope_meter/* meta key still fails verify-ledger.
#     - A refusal/replay that adds an envelope_meter row MUST still fail diff-snapshots.
meter_db = scratch / "meter_ok.db"
shutil.copy2(good_db, meter_db)
db = sqlite3.connect(meter_db)
put_row(db, "envelope_meter", "t:meter-1", {"schema": "frob.envelope_meter/1", "outcome": "completed"})
put_row(db, "envelope_meter", "t:meter-2", {"schema": "frob.envelope_meter/1", "outcome": "completed"})
put_row(db, "meta", "envelope_meter/1/index", {"pending": [], "spent": {"adhoc": {"rows": 2, "device_us": 100}}})
put_row(db, "meta", "envelope_meter/1/worlds_stepped", 1920)
db.commit()
db.close()
ok_meter = run_v("verify-ledger", str(meter_db), exp_receipt, exp_lock, "local", *specs)
assert ok_meter["meta"] == 2 and ok_meter["envelope_meter"] == 2 and ok_meter["meter_meta"] == 2, ok_meter
assert ok_meter["keyed_rows"] is True and ok_meter["origins_ok"] is True and ok_meter["linkages_ok"] is True, ok_meter
assert ok_meter["failures"] == [], ok_meter

bogus_meter_meta_db = scratch / "meter_bogus_meta.db"
shutil.copy2(meter_db, bogus_meter_meta_db)
db = sqlite3.connect(bogus_meter_meta_db)
put_row(db, "meta", "envelope_meter/1/unexpected", {"bogus": True})
db.commit()
db.close()
bad_meter_meta = run_v("verify-ledger", str(bogus_meter_meta_db), exp_receipt, exp_lock, "local", *specs)
assert bad_meter_meta["keyed_rows"] is False and bad_meter_meta["meta"] == 3, bad_meter_meta

meter_leaked_db = scratch / "meter_leaked.db"
shutil.copy2(meter_db, meter_leaked_db)
db = sqlite3.connect(meter_leaked_db)
put_row(db, "envelope_meter", "t:meter-3-leaked", {"schema": "frob.envelope_meter/1", "outcome": "failed"})
db.commit()
db.close()
snap_m1 = scratch / "snap_m1.json"
snap_m2 = scratch / "snap_m2.json"
snap_m1.write_text(json.dumps(run_v("snapshot", str(meter_db)), sort_keys=True), encoding="utf-8")
snap_m2.write_text(json.dumps(run_v("snapshot", str(meter_leaked_db)), sort_keys=True), encoding="utf-8")
diff_m = run_v("diff-snapshots", str(snap_m1), str(snap_m2))
assert diff_m["unchanged"] is False, diff_m
assert diff_m["before_meter_rows"] == 2 and diff_m["after_meter_rows"] == 3, diff_m
print("PY_UNIT_CHECKS_OK")
SIM_G1_UNIT_PY
fi
pass "isolated_verifier_and_negative_controls"

# 4. Full end-to-end synthetic harness replay of scripts/e2e/sim_run_referee_g1.sh
#    (explicitly synthetic checker-only driver; exercises every step, Order A & B
#    before/after refusal snapshots, request-key checks, and real frob-e2e lint).
SYN_BIN_DIR="${SCRATCH}/syn_bins"
mkdir -p "${SYN_BIN_DIR}"
python3 -B -c '
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
body = src.split(": <<\x27SIM_G1_SYN_FROB_PY\x27\n", 1)[1].split("\nSIM_G1_SYN_FROB_PY\n", 1)[0] + "\n"
pathlib.Path(sys.argv[2]).write_text(body, encoding="utf-8")
' "${BASH_SOURCE[0]}" "${SYN_BIN_DIR}/syn_frob.py"
if false; then : <<'SIM_G1_SYN_FROB_PY'
#!/usr/bin/env python3
import importlib.util
import json
import os
import pathlib
import sqlite3
import sys

mode = sys.argv[1]  # clean | dev | default | conformance | bad-req-key | poison-refusal | poison-inline
args = sys.argv[2:]
store_path = pathlib.Path(os.environ["FROB_STORE"])
verifier_path = os.environ["SYN_VERIFIER_PATH"]
exp_receipt = os.environ["SYN_RECEIPT"]
exp_lock = os.environ["SYN_LOCK"]
exp_receipt_hex = exp_receipt[3:]

spec = importlib.util.spec_from_file_location("ledger_verify", verifier_path)
lv = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lv)

def emit(obj, code):
    sys.stdout.write(json.dumps(obj, sort_keys=True) + "\n")
    sys.exit(code)

def parse_args(argv):
    opts = {}
    i = 0
    while i < len(argv):
        a = argv[i]
        if a in ("--tier", "--seconds", "--key", "--perturb-ulp"):
            opts[a] = argv[i + 1]
            i += 2
        else:
            i += 1
    return opts

opts = parse_args(args)
tier = opts.get("--tier", "referee")
seconds = opts.get("--seconds", "2")
cli_key = opts.get("--key", "")
perturbed = "--perturb-ulp" in opts

is_dev = mode in ("dev", "poison-refusal", "poison-inline")
stack = {"dev": is_dev, "lock": exp_lock, "receipt": exp_receipt}
ev_base = {"seed": 0, "stack_receipt": exp_receipt}
if is_dev:
    ev_base["stack_dev"] = True

def refusal(code_str, exit_code, pointer, observed="", required="", repairs=None):
    obj = {
        "ok": False,
        "evidence": dict(ev_base),
        "refusal": {
            "code": code_str,
            "pointer": pointer,
            "observed": observed,
            "required": required,
            "repairs": [{"action": r} for r in (repairs or [])],
        },
    }
    emit(obj, exit_code)

if mode == "default":
    refusal("FROB-REF-790", 5, "foundation/referee/compiled")

if tier == "gpu-cuda":
    refusal("FROB-REF-724", 5, "/tier")
if tier != "referee":
    refusal("FROB-REF-802", 3, "/tier")
if seconds not in ("1", "2"):
    refusal("FROB-REF-802", 3, "/seconds")

def open_db():
    db = sqlite3.connect(store_path)
    db.executescript("""
        CREATE TABLE IF NOT EXISTS artifacts(
            hash BLOB PRIMARY KEY CHECK(length(hash) = 32),
            kind TEXT NOT NULL,
            bytes BLOB,
            len INTEGER NOT NULL,
            chunk_count INTEGER NOT NULL DEFAULT 0,
            meta TEXT,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS artifact_chunks(
            hash BLOB NOT NULL,
            seq INTEGER NOT NULL,
            bytes BLOB NOT NULL,
            PRIMARY KEY(hash, seq)
        );
        CREATE TABLE IF NOT EXISTS requirements(
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            body TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS scenarios(
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            body TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS constraints(
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            body TEXT NOT NULL,
            created_at INTEGER NOT NULL
        );
    """)
    db.execute(
        "INSERT OR IGNORE INTO requirements(name, body, created_at) VALUES (?, ?, 1)",
        ("frob/v0/$header", json.dumps({"creation_receipt": exp_receipt_hex, "schema": 1}, sort_keys=True)),
    )
    db.execute(
        "INSERT OR IGNORE INTO requirements(name, body, created_at) VALUES (?, ?, 1)",
        ("frob/v0/$commit_seq", json.dumps({"commit_seq": "0"}, sort_keys=True)),
    )
    return db

def read_row(db, kind, logical_key):
    tbl = {"run": "scenarios", "execution": "scenarios", "episode": "constraints", "meta": "requirements"}[kind]
    doc, _ = lv.read_indexed_payload(db, tbl, lv.ext_name(kind, logical_key))
    return doc

def put_row(db, kind, logical_key, doc):
    tbl = {
        "run": "scenarios",
        "execution": "scenarios",
        "envelope_meter": "scenarios",
        "episode": "constraints",
        "meta": "requirements",
    }[kind]
    raw = json.dumps(doc, sort_keys=True, separators=(",", ":")).encode("utf-8")
    h_hex = lv.blake3_hex(raw)
    db.execute(
        "INSERT OR IGNORE INTO artifacts(hash, kind, bytes, len, chunk_count, meta, created_at) VALUES (?, 'frob.row', ?, ?, 0, NULL, 1)",
        (bytes.fromhex(h_hex), raw, len(raw)),
    )
    idx = json.dumps({"h": h_hex, "l": str(len(raw))}, sort_keys=True, separators=(",", ":"))
    db.execute(
        f"INSERT OR REPLACE INTO {tbl}(name, body, created_at) VALUES (?, ?, 1)",
        (lv.ext_name(kind, logical_key), idx),
    )

def bump_seq(db):
    row = db.execute("SELECT body FROM requirements WHERE name = 'frob/v0/$commit_seq'").fetchone()
    seq = int(json.loads(row[0])["commit_seq"]) + 1
    db.execute(
        "UPDATE requirements SET body = ? WHERE name = 'frob/v0/$commit_seq'",
        (json.dumps({"commit_seq": str(seq)}, sort_keys=True),),
    )
    return seq

db = open_db()
req_key = lv.m0_request_key("local", cli_key)
req_digest = lv.blake3_hex(f"g1|referee|{seconds}|{perturbed}".encode())
run_tag = f"run|dev={is_dev}|perturb={perturbed}|sec={seconds}"
run_id = "r:" + lv.blake3_hex(run_tag.encode())

stored_meta = read_row(db, "meta", req_key)
if stored_meta is not None:
    if stored_meta["request_digest"] != req_digest:
        db.close()
        refusal("FROB-REF-803", 7, "/idempotency_key")
    st = stored_meta.get("stack") or {}
    if st.get("dev") or is_dev or st != stack:
        if mode == "poison-refusal":
            bump_seq(db)
            db.commit()
        elif mode == "poison-inline":
            for ah, ab in db.execute(
                "SELECT hash, bytes FROM artifacts WHERE bytes IS NOT NULL ORDER BY hash"
            ).fetchall():
                raw_b = bytes(ab)
                if b'"dev":false' in raw_b:
                    patched = raw_b.replace(b'"dev":false', b'"dev":true ', 1)
                    db.execute("UPDATE artifacts SET bytes = ? WHERE hash = ?", (patched, ah))
                    db.commit()
                    break
        db.close()
        refusal(
            "FROB-REF-890",
            3,
            "/evidence/stack_receipt",
            observed=exp_receipt,
            required=exp_receipt,
            repairs=["result.revalidate", "rerun", "present-separately"],
        )
    db.close()
    emit({
        "ok": True,
        "evidence": dict(ev_base),
        "idempotent_replay": True,
        "result": stored_meta["result"],
    }, 0)

stored_ep = read_row(db, "episode", f"{run_id}/0/0")
reproduced = False
if stored_ep is not None:
    st = stored_ep.get("stack") or {}
    if st.get("dev") or is_dev or st != stack:
        db.close()
        refusal(
            "FROB-REF-890",
            3,
            "/evidence/stack_receipt",
            observed=exp_receipt,
            required=exp_receipt,
            repairs=["result.revalidate", "rerun", "present-separately"],
        )
    reproduced = True

seq = bump_seq(db)
trace_id = f"t:{lv.blake3_hex(f'{run_id}|{cli_key}|{seq}'.encode())[:24]}"
fd_digest = "d" * 64 if not perturbed else "e" * 64
final_digest = "f" * 64 if not perturbed else "9" * 64
chunks = [{"index": 0, "digest": final_digest}]
result = {
    "run": run_id,
    "trace": trace_id,
    "final_state_digest": final_digest,
    "chunks": chunks,
    "steps": 960,
    "sim_seconds": 2,
    "oracle_match": "different" if perturbed else "equal",
    "rollout_match": "different" if perturbed else "equal",
    "oracle_fd_digest": "d" * 64,
    "oracle_rollout_digest": "f" * 64,
    "outcome": "completed",
    "reproduced": reproduced,
    "recorded_command": ["frob", "sim", "run", "g1", "--tier", "referee", "--seconds", seconds, "--json"],
    "execution_authorized": False,
    "hardware_safety_signoff": False,
    "sim_to_real_certified": False,
    "t0": {
        "forward_dynamics_digest": fd_digest,
        "com_drop_m": -0.0042,
        "vertical_momentum_kg_m_s": -1.25,
    },
    "wall_s_per_sim_s": 0.12,
    "findings": [],
}

if stored_ep is None:
    put_row(db, "run", run_id, {
        "run_id": run_id,
        "manifest_hash": lv.blake3_hex(run_id.encode()),
        "manifest": {
            "design": "g1",
            "stack": stack,
            "stack_receipt": exp_receipt_hex,
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
        },
        "stack": stack,
        "state": "completed",
    })
    put_row(db, "episode", f"{run_id}/0/0", {
        "run_id": run_id,
        "stack": stack,
        "world": 0,
        "episode": 0,
        "steps": 960,
        "outcome": "completed",
    })

stored_key = req_key
if mode == "bad-req-key" and cli_key == "run-m0-reexec":
    stored_key = lv.m0_request_key("local", "run-m0-corrupted-key")
put_row(db, "meta", stored_key, {
    "model_id": "m:" + "1" * 64,
    "request_digest": req_digest,
    "run_id": run_id,
    "seed": "0",
    "stack": stack,
    "result": result,
})
put_row(db, "execution", trace_id, {
    "run_id": run_id,
    "trace": trace_id,
    "stack": stack,
})
put_row(db, "envelope_meter", f"meter-{seq}", {
    "schema": "frob.envelope_meter/1",
    "outcome": "completed",
})
put_row(db, "meta", "envelope_meter/1/index", {
    "pending": [],
    "spent": {"adhoc": {"rows": seq, "device_us": seq * 1000}},
})
put_row(db, "meta", "envelope_meter/1/worlds_stepped", seq * 960)
db.commit()
db.close()
emit({"ok": True, "evidence": dict(ev_base), "result": result}, 2 if perturbed else 0)
SIM_G1_SYN_FROB_PY
fi
chmod +x "${SYN_BIN_DIR}/syn_frob.py"

# Preserve env vars through `env -i FROB_STORE=...` inside sim_run_referee_g1.sh by baking constants into wrappers.
make_baked_wrapper() {
  local name="$1" mode="$2"
  cat > "${SYN_BIN_DIR}/${name}" <<WRAP
#!/usr/bin/env bash
export SYN_VERIFIER_PATH="${VERIFIER_FILE}"
export SYN_RECEIPT="${EXPECTED_RECEIPT}"
export SYN_LOCK="${EXPECTED_LOCK}"
exec "${PYTHON3_BIN}" "${SYN_BIN_DIR}/syn_frob.py" "${mode}" "\$@"
WRAP
  chmod +x "${SYN_BIN_DIR}/${name}"
}
PYTHON3_BIN="$(command -v python3)"
make_baked_wrapper frob_clean clean
make_baked_wrapper frob_dev dev
make_baked_wrapper frob_default default
make_baked_wrapper frob_conformance conformance
make_baked_wrapper frob_bad_rk bad-req-key
make_baked_wrapper frob_poison poison-refusal
make_baked_wrapper frob_poison_inline poison-inline

# 4a. Full happy-path synthetic harness execution across all steps (including Order A, Order B, default, perturb).
LOG_OK="${SCRATCH}/logs_ok"
mkdir -p "${LOG_OK}"
set +e
FROB_BIN="${SYN_BIN_DIR}/frob_clean" \
FROB_DEV_BIN="${SYN_BIN_DIR}/frob_dev" \
FROB_DEFAULT_BIN="${SYN_BIN_DIR}/frob_default" \
FROB_BIN_CONFORMANCE="${SYN_BIN_DIR}/frob_conformance" \
E2E_LOGS_ROOT="${LOG_OK}" \
  bash "${TARGET_SCRIPT}" >"${SCRATCH}/syn_ok.out" 2>"${SCRATCH}/syn_ok.err"
syn_ok_rc=$?
set -e
if [ "${syn_ok_rc}" -eq 0 ]; then
  pass "synthetic_full_matrix_passes"
else
  fail "synthetic_full_matrix_passes" "rc=${syn_ok_rc}; err=$(tail -n 30 "${SCRATCH}/syn_ok.err")"
fi

NDJSON_OK="$(find "${LOG_OK}" -name '*.ndjson' | head -n 1)"
if [ -n "${NDJSON_OK}" ] && [ -f "${NDJSON_OK}" ]; then
  pass "synthetic_emits_ndjson"
  # Verify NDJSON records captured stored origins & before/after refusal checks.
  python3 - "${NDJSON_OK}" <<'PY'
import json, pathlib, sys
events = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines() if line.strip()]
assert_names = {e.get("name"): e.get("status") for e in events if e.get("event") == "assert"}
for req_assert in (
    "idempotent_replay_store_unchanged",
    "refusals_store_unchanged",
    "ledger_rows_expected_keys",
    "ledger_rows_stored_origins",
    "ledger_rows_row_linkages",
    "oa_c2d_refusal_store_unchanged",
    "oa_d2d_key_refusal_store_unchanged",
    "oa_d2d_fresh_refusal_store_unchanged",
    "oa_clean_replay_store_unchanged",
    "ledger_clean_to_dev_expected_keys",
    "ledger_clean_to_dev_stored_origins",
    "ledger_clean_to_dev_row_linkages",
    "ob_d2c_refusal_store_unchanged",
    "ob_d2d_refusal_store_unchanged",
    "ob_clean_replay_store_unchanged",
    "ledger_dev_to_clean_expected_keys",
    "ledger_dev_to_clean_stored_origins",
    "ledger_dev_to_clean_row_linkages",
    "ledger_after_perturb_expected_keys",
):
    assert assert_names.get(req_assert) == "pass", f"missing or failed assert {req_assert}: {assert_names.get(req_assert)}"
print("NDJSON_ASSERTS_VERIFIED")
PY
  pass "synthetic_ndjson_assertions_complete"

  # Run real frob-e2e lint if built locally.
  LINT_BIN=""
  for cand in \
    "${FROB_E2E_BIN:-}" \
    "/Volumes/SANDISK_SSD/build/rch-target/frob-e2e/debug/frob-e2e" \
    "${REPO_ROOT}/target/debug/frob-e2e"; do
    if [ -n "${cand}" ] && [ -x "${cand}" ]; then
      LINT_BIN="${cand}"
      break
    fi
  done
  if [ -n "${LINT_BIN}" ]; then
    set +e
    "${LINT_BIN}" lint "${NDJSON_OK}" >"${SCRATCH}/lint.out" 2>"${SCRATCH}/lint.err"
    lint_rc=$?
    set -e
    if [ "${lint_rc}" -eq 0 ]; then
      pass "real_frob_e2e_lint_zero_findings"
    else
      fail "real_frob_e2e_lint_zero_findings" "rc=${lint_rc} out=$(cat "${SCRATCH}/lint.out") err=$(cat "${SCRATCH}/lint.err")"
    fi
  fi
else
  fail "synthetic_emits_ndjson" "no ndjson file in ${LOG_OK}"
fi

# 4b. End-to-end negative control: same-count wrong request key MUST fail ledger_rows_expected_keys.
LOG_BAD_RK="${SCRATCH}/logs_bad_rk"
mkdir -p "${LOG_BAD_RK}"
set +e
FROB_BIN="${SYN_BIN_DIR}/frob_bad_rk" \
E2E_LOGS_ROOT="${LOG_BAD_RK}" \
  bash "${TARGET_SCRIPT}" >"${SCRATCH}/bad_rk.out" 2>"${SCRATCH}/bad_rk.err"
bad_rk_rc=$?
set -e
NDJSON_BAD_RK="$(find "${LOG_BAD_RK}" -name '*.ndjson' | head -n 1)"
if [ "${bad_rk_rc}" -ne 0 ] && [ -n "${NDJSON_BAD_RK}" ] && \
   python3 - "${NDJSON_BAD_RK}" <<'PY'
import json, pathlib, sys
events = [json.loads(l) for l in pathlib.Path(sys.argv[1]).read_text().splitlines() if l.strip()]
by_name = {e.get("name"): e.get("status") for e in events if e.get("event") == "assert"}
assert by_name.get("ledger_rows_meta_rows") == "pass", f"expected meta count 2 to pass: {by_name}"
assert by_name.get("ledger_rows_expected_keys") == "fail", f"expected ledger_rows_expected_keys fail: {by_name}"
PY
then
  pass "e2e_wrong_request_key_fails_closed"
else
  fail "e2e_wrong_request_key_fails_closed" "rc=${bad_rk_rc} ndjson=${NDJSON_BAD_RK:-none} err=$(tail -n 15 "${SCRATCH}/bad_rk.err")"
fi

# 4c. End-to-end negative control: refusal mutating store MUST fail oa_c2d_refusal_store_unchanged.
LOG_POISON="${SCRATCH}/logs_poison"
mkdir -p "${LOG_POISON}"
set +e
FROB_BIN="${SYN_BIN_DIR}/frob_clean" \
FROB_DEV_BIN="${SYN_BIN_DIR}/frob_poison" \
E2E_LOGS_ROOT="${LOG_POISON}" \
  bash "${TARGET_SCRIPT}" >"${SCRATCH}/poison.out" 2>"${SCRATCH}/poison.err"
poison_rc=$?
set -e
NDJSON_POISON="$(find "${LOG_POISON}" -name '*.ndjson' | head -n 1)"
if [ "${poison_rc}" -ne 0 ] && [ -n "${NDJSON_POISON}" ] && \
   python3 - "${NDJSON_POISON}" <<'PY'
import json, pathlib, sys
events = [json.loads(l) for l in pathlib.Path(sys.argv[1]).read_text().splitlines() if l.strip()]
by_name = {e.get("name"): e.get("status") for e in events if e.get("event") == "assert"}
assert by_name.get("ledger_rows_expected_keys") == "pass", f"expected main ledger pass: {by_name}"
assert by_name.get("oa_c2d_refusal_store_unchanged") == "fail", f"expected oa_c2d_refusal_store_unchanged fail: {by_name}"
PY
then
  pass "e2e_refusal_store_mutation_fails_closed"
else
  fail "e2e_refusal_store_mutation_fails_closed" "rc=${poison_rc} ndjson=${NDJSON_POISON:-none} err=$(tail -n 15 "${SCRATCH}/poison.err")"
fi

# 4d. End-to-end negative control: refusal mutating ONLY inline artifact bytes (same length,
#     no commit_seq or index row change) MUST fail oa_c2d_refusal_store_unchanged.
LOG_POISON_INLINE="${SCRATCH}/logs_poison_inline"
mkdir -p "${LOG_POISON_INLINE}"
set +e
FROB_BIN="${SYN_BIN_DIR}/frob_clean" \
FROB_DEV_BIN="${SYN_BIN_DIR}/frob_poison_inline" \
E2E_LOGS_ROOT="${LOG_POISON_INLINE}" \
  bash "${TARGET_SCRIPT}" >"${SCRATCH}/poison_inline.out" 2>"${SCRATCH}/poison_inline.err"
poison_inline_rc=$?
set -e
NDJSON_POISON_INLINE="$(find "${LOG_POISON_INLINE}" -name '*.ndjson' | head -n 1)"
if [ "${poison_inline_rc}" -ne 0 ] && [ -n "${NDJSON_POISON_INLINE}" ] && \
   python3 - "${NDJSON_POISON_INLINE}" <<'PY'
import json, pathlib, sys
events = [json.loads(l) for l in pathlib.Path(sys.argv[1]).read_text().splitlines() if l.strip()]
by_name = {e.get("name"): e.get("status") for e in events if e.get("event") == "assert"}
assert by_name.get("ledger_rows_expected_keys") == "pass", f"expected main ledger pass: {by_name}"
assert by_name.get("oa_c2d_refusal_store_unchanged") == "fail", f"expected oa_c2d_refusal_store_unchanged fail: {by_name}"
PY
then
  pass "e2e_refusal_inline_artifact_mutation_fails_closed"
else
  fail "e2e_refusal_inline_artifact_mutation_fails_closed" "rc=${poison_inline_rc} ndjson=${NDJSON_POISON_INLINE:-none} err=$(tail -n 15 "${SCRATCH}/poison_inline.err")"
fi

printf '\nsim_run_referee_g1_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
