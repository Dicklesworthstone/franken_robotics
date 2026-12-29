#!/usr/bin/env bash
# e2e: bead=BD-024 milestone=M0 labels=chronicle,referee,verb:sim.run seed=1 timeout_s=300 needs=cpu
set -euo pipefail

# Pure-Python verifier for FsqliteLedger durable rows, m0::request_key
# derivation, stored stack origins, trace/run linkages, and before/after
# refusal store snapshots. Exposed via FROB_SIM_RUN_G1_LIB_ONLY=1 so tests
# exercise this exact code without duplicating assertions.
# Extract from file instead of piping a >16 KiB heredoc (avoids macOS Homebrew
# GNU bash 5.3 heredoc_write pipe deadlock).
LEDGER_VERIFY_PY="$(python3 -B -c '
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
body = src.split(": <<\x27LEDGER_VERIFY_EMBED_PY\x27\n", 1)[1].split("\nLEDGER_VERIFY_EMBED_PY\n", 1)[0] + "\n"
sys.stdout.write(body)
' "${BASH_SOURCE[0]}")"
if false; then : <<'LEDGER_VERIFY_EMBED_PY'
import hashlib
import json
import pathlib
import sqlite3
import struct
import sys

_IV = (
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A,
    0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
)
_MSG_PERM = (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)
_CHUNK_START, _CHUNK_END, _PARENT, _ROOT = 1, 2, 4, 8
_M32 = 0xFFFFFFFF
_EXT_TABLES = ("requirements", "scenarios", "constraints")
_KIND_TABLE = {
    "run": "scenarios",
    "execution": "scenarios",
    "episode": "constraints",
    "meta": "requirements",
}
_METER_META_KEYS = frozenset({
    "envelope_meter/1/index",
    "envelope_meter/1/worlds_stepped",
})


def _count_meter_rows(db: sqlite3.Connection) -> int:
    if not table_exists(db, "scenarios"):
        return 0
    return int(
        db.execute(
            "select count(*) from scenarios where name like 'frob/v0/envelope_meter/%'"
        ).fetchone()[0]
    )


def _rotr32(x: int, n: int) -> int:
    return ((x >> n) | ((x << (32 - n)) & _M32)) & _M32


def _g(s, a, b, c, d, mx, my):
    s[a] = (s[a] + s[b] + mx) & _M32
    s[d] = _rotr32(s[d] ^ s[a], 16)
    s[c] = (s[c] + s[d]) & _M32
    s[b] = _rotr32(s[b] ^ s[c], 12)
    s[a] = (s[a] + s[b] + my) & _M32
    s[d] = _rotr32(s[d] ^ s[a], 8)
    s[c] = (s[c] + s[d]) & _M32
    s[b] = _rotr32(s[b] ^ s[c], 7)


def _compress(cv, block: bytes, counter: int, block_len: int, flags: int):
    m = list(struct.unpack("<16I", block.ljust(64, b"\x00")))
    s = [
        cv[0], cv[1], cv[2], cv[3], cv[4], cv[5], cv[6], cv[7],
        _IV[0], _IV[1], _IV[2], _IV[3],
        counter & _M32, (counter >> 32) & _M32, block_len, flags,
    ]
    for _ in range(7):
        _g(s, 0, 4, 8, 12, m[0], m[1])
        _g(s, 1, 5, 9, 13, m[2], m[3])
        _g(s, 2, 6, 10, 14, m[4], m[5])
        _g(s, 3, 7, 11, 15, m[6], m[7])
        _g(s, 0, 5, 10, 15, m[8], m[9])
        _g(s, 1, 6, 11, 12, m[10], m[11])
        _g(s, 2, 7, 8, 13, m[12], m[13])
        _g(s, 3, 4, 9, 14, m[14], m[15])
        m = [m[i] for i in _MSG_PERM]
    for i in range(8):
        s[i] ^= s[i + 8]
        s[i + 8] ^= cv[i]
    return s


def blake3_hex(data: bytes) -> str:
    def chunk_output(chunk: bytes, counter: int):
        cv = list(_IV)
        if not chunk:
            return (cv, b"", counter, 0, _CHUNK_START | _CHUNK_END)
        blocks = [chunk[i:i + 64] for i in range(0, len(chunk), 64)]
        for idx, blk in enumerate(blocks[:-1]):
            fl = _CHUNK_START if idx == 0 else 0
            cv = _compress(cv, blk, counter, len(blk), fl)[:8]
        fl = _CHUNK_END | (_CHUNK_START if len(blocks) == 1 else 0)
        return (cv, blocks[-1], counter, len(blocks[-1]), fl)

    def parent_cv(left, right):
        blk = struct.pack("<8I8I", *left, *right)
        return _compress(list(_IV), blk, 0, 64, _PARENT)[:8]

    stack = []
    n_chunks = max(1, (len(data) + 1023) // 1024)
    for c_idx in range(n_chunks - 1):
        out = chunk_output(data[c_idx * 1024:(c_idx + 1) * 1024], c_idx)
        cv = _compress(*out)[:8]
        total = c_idx + 1
        while (total & 1) == 0:
            cv = parent_cv(stack.pop(), cv)
            total >>= 1
        stack.append(cv)
    last_out = chunk_output(data[(n_chunks - 1) * 1024:], n_chunks - 1)
    if not stack:
        cv, blk, ctr, blen, fl = last_out
        words = _compress(cv, blk, ctr, blen, fl | _ROOT)[:8]
    else:
        cv = _compress(*last_out)[:8]
        while len(stack) > 1:
            cv = parent_cv(stack.pop(), cv)
        blk = struct.pack("<8I8I", *stack.pop(), *cv)
        words = _compress(list(_IV), blk, 0, 64, _PARENT | _ROOT)[:8]
    return struct.pack("<8I", *words).hex()


def m0_request_key(principal: str, cli_key: str) -> str:
    # Matches frob_chronicle::m0::request_key(principal, key) bit-for-bit:
    # canonical JSON array [principal, "sim.run", key] -> plain BLAKE3 hex.
    canon = json.dumps(
        [principal, "sim.run", cli_key],
        separators=(",", ":"),
        ensure_ascii=False,
    ).encode("utf-8")
    return f"sim.run/key/{blake3_hex(canon)}"


def ext_name(kind: str, logical_key: str) -> str:
    return f"frob/v0/{kind}/{logical_key.encode('utf-8').hex()}"


def decode_ext_key(kind: str, name: str):
    prefix = f"frob/v0/{kind}/"
    if not name.startswith(prefix):
        return None
    try:
        return bytes.fromhex(name[len(prefix):]).decode("utf-8")
    except Exception:
        return name[len(prefix):]


def open_ro(db_path: str):
    return sqlite3.connect(pathlib.Path(db_path).absolute().as_uri() + "?mode=ro", uri=True)


def table_exists(db: sqlite3.Connection, name: str) -> bool:
    row = db.execute(
        "select 1 from sqlite_master where type='table' and name=?",
        (name,),
    ).fetchone()
    return row is not None


def read_indexed_payload(db: sqlite3.Connection, table: str, name: str):
    row = db.execute(f"select body from {table} where name = ?", (name,)).fetchone()
    if row is None:
        return None, f"missing row {table}:{name}"
    try:
        idx = json.loads(row[0])
    except Exception as exc:
        return None, f"invalid index JSON on {table}:{name}: {exc}"
    if not isinstance(idx, dict) or not isinstance(idx.get("h"), str) or not isinstance(idx.get("l"), str):
        return None, f"malformed RowIndexDoc on {table}:{name}: {row[0]}"
    hash_hex = idx["h"]
    try:
        expected_len = int(idx["l"])
        hash_bytes = bytes.fromhex(hash_hex)
    except Exception as exc:
        return None, f"invalid hash/len on {table}:{name}: {exc}"
    if len(hash_bytes) != 32:
        return None, f"non-32-byte artifact hash on {table}:{name}: {hash_hex}"
    if not table_exists(db, "artifacts"):
        return None, f"missing artifacts table while resolving {table}:{name}"
    art = db.execute(
        "select bytes, len, chunk_count from artifacts where hash = ?",
        (hash_bytes,),
    ).fetchone()
    if art is None:
        return None, f"dangling artifact hash {hash_hex} on {table}:{name}"
    raw_bytes, art_len, chunk_count = art
    if chunk_count == 0:
        payload = bytes(raw_bytes) if raw_bytes is not None else b""
    else:
        chunks = db.execute(
            "select bytes from artifact_chunks where hash = ? order by seq",
            (hash_bytes,),
        ).fetchall()
        if len(chunks) != chunk_count:
            return None, f"artifact chunk count mismatch on {table}:{name}: {len(chunks)} != {chunk_count}"
        payload = b"".join(bytes(c[0]) for c in chunks)
    if len(payload) != expected_len or len(payload) != art_len:
        return None, (
            f"artifact length mismatch on {table}:{name}: "
            f"payload={len(payload)} idx={expected_len} art={art_len}"
        )
    actual_hash = blake3_hex(payload)
    if actual_hash != hash_hex:
        return None, f"artifact BLAKE3 mismatch on {table}:{name}: {actual_hash} != {hash_hex}"
    try:
        doc = json.loads(payload.decode("utf-8"))
    except Exception as exc:
        return None, f"invalid JSON payload on {table}:{name}: {exc}"
    return doc, None


def is_hex64(val) -> bool:
    return isinstance(val, str) and len(val) == 64 and all(c in "0123456789abcdef" for c in val)


def cmd_request_key(args):
    principal, cli_key = args
    print(m0_request_key(principal, cli_key))


def _stack_matches(observed, expected) -> bool:
    return (
        isinstance(observed, dict)
        and set(observed.keys()) == {"dev", "lock", "receipt"}
        and type(observed["dev"]) is bool
        and observed["dev"] is expected["dev"]
        and type(observed["lock"]) is str
        and observed["lock"] == expected["lock"]
        and type(observed["receipt"]) is str
        and observed["receipt"] == expected["receipt"]
    )


def _is_exact_int(val, expected: int) -> bool:
    return type(val) is int and val == expected


def _snap_cell(val):
    if isinstance(val, (bytes, bytearray, memoryview)):
        raw = bytes(val)
        return {"blake3": blake3_hex(raw), "len": len(raw)}
    return val


def cmd_snapshot(args):
    (db_path,) = args
    with open_ro(db_path) as db:
        rows = {}
        counts = {}
        for tbl in _EXT_TABLES:
            if table_exists(db, tbl):
                cols = [c[1] for c in db.execute(f"PRAGMA table_info({tbl})").fetchall()]
                sel = ", ".join('"' + c.replace('"', '""') + '"' for c in cols)
                order_col = '"name"' if "name" in cols else "rowid"
                recs = db.execute(f"select {sel} from {tbl} order by {order_col}").fetchall()
                name_idx = cols.index("name") if "name" in cols else 0
                rows[tbl] = [
                    [
                        _snap_cell(r[name_idx]),
                        {cols[i]: _snap_cell(r[i]) for i in range(len(cols))},
                    ]
                    for r in recs
                ]
                counts[tbl] = len(recs)
            else:
                rows[tbl] = []
                counts[tbl] = 0
        artifacts = []
        if table_exists(db, "artifacts"):
            art_cols = [c[1] for c in db.execute("PRAGMA table_info(artifacts)").fetchall()]
            has_bytes = "bytes" in art_cols
            has_meta = "meta" in art_cols
            has_created = "created_at" in art_cols
            sel = ["hash", "kind", "len", "chunk_count"]
            if has_bytes:
                sel.append("bytes")
            if has_meta:
                sel.append("meta")
            if has_created:
                sel.append("created_at")
            for rec in db.execute(
                f"select {', '.join(sel)} from artifacts order by hash"
            ).fetchall():
                h, kind, length, chunk_count = rec[:4]
                idx = 4
                inline_hash = None
                inline_len = None
                if has_bytes:
                    raw = rec[idx]
                    idx += 1
                    if raw is not None:
                        raw_b = bytes(raw)
                        inline_hash = blake3_hex(raw_b)
                        inline_len = len(raw_b)
                meta_val = None
                if has_meta:
                    meta_val = rec[idx]
                    idx += 1
                created_val = None
                if has_created:
                    created_val = rec[idx]
                artifacts.append([
                    bytes(h).hex(),
                    kind,
                    int(length),
                    int(chunk_count),
                    inline_hash,
                    inline_len,
                    meta_val,
                    created_val,
                ])
        chunks = []
        if table_exists(db, "artifact_chunks"):
            for h, seq, data in db.execute(
                "select hash, seq, bytes from artifact_chunks order by hash, seq"
            ).fetchall():
                chunks.append([bytes(h).hex(), int(seq), blake3_hex(bytes(data)), len(data)])
        known_tables = set(_EXT_TABLES) | {"artifacts", "artifact_chunks"}
        other_tables = {}
        for (tbl_name,) in db.execute(
            "select name from sqlite_master where type='table' and name not like 'sqlite_%' order by name"
        ).fetchall():
            if tbl_name in known_tables:
                continue
            qname = '"' + tbl_name.replace('"', '""') + '"'
            trows = [
                [_snap_cell(cell) for cell in rec]
                for rec in db.execute(f"select * from {qname}").fetchall()
            ]
            trows.sort(key=lambda r: json.dumps(r, sort_keys=True, separators=(",", ":")))
            other_tables[tbl_name] = trows
        commit_seq = None
        if table_exists(db, "requirements"):
            seq_row = db.execute(
                "select body from requirements where name = 'frob/v0/$commit_seq'"
            ).fetchone()
            if seq_row is not None:
                commit_seq = json.loads(seq_row[0]).get("commit_seq")
        meter_rows = _count_meter_rows(db)
    payload = {
        "artifacts": artifacts,
        "artifact_chunks": chunks,
        "commit_seq": commit_seq,
        "counts": counts,
        "meter_rows": meter_rows,
        "other_tables": other_tables,
        "rows": rows,
    }
    canon = json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    payload["digest"] = hashlib.sha256(canon).hexdigest()
    print(json.dumps(payload, sort_keys=True))


def cmd_diff_snapshots(args):
    before_path, after_path = args
    before = json.loads(pathlib.Path(before_path).read_text(encoding="utf-8"))
    after = json.loads(pathlib.Path(after_path).read_text(encoding="utf-8"))
    diffs = []
    if before.get("commit_seq") != after.get("commit_seq"):
        diffs.append(f"commit_seq changed: {before.get('commit_seq')} -> {after.get('commit_seq')}")
    for tbl in _EXT_TABLES:
        b_rows = before.get("rows", {}).get(tbl, [])
        a_rows = after.get("rows", {}).get(tbl, [])
        if b_rows != a_rows:
            b_map = {k: v for k, v in b_rows}
            a_map = {k: v for k, v in a_rows}
            added = sorted(set(a_map) - set(b_map))
            removed = sorted(set(b_map) - set(a_map))
            changed = sorted(k for k in (set(a_map) & set(b_map)) if a_map[k] != b_map[k])
            diffs.append(f"{tbl}: added={added} removed={removed} changed={changed}")
    b_arts = before.get("artifacts", [])
    a_arts = after.get("artifacts", [])
    if b_arts != a_arts:
        b_amap = {r[0]: r[1:] for r in b_arts}
        a_amap = {r[0]: r[1:] for r in a_arts}
        a_added = sorted(set(a_amap) - set(b_amap))
        a_removed = sorted(set(b_amap) - set(a_amap))
        a_changed = sorted(k for k in (set(a_amap) & set(b_amap)) if a_amap[k] != b_amap[k])
        diffs.append(f"artifacts: added={a_added} removed={a_removed} changed={a_changed}")
    if before.get("artifact_chunks") != after.get("artifact_chunks"):
        diffs.append("artifact_chunks changed")
    b_other = before.get("other_tables", {})
    a_other = after.get("other_tables", {})
    if b_other != a_other:
        changed_other = sorted(
            t for t in (set(b_other) | set(a_other)) if b_other.get(t) != a_other.get(t)
        )
        diffs.append(f"other_tables changed: {changed_other}")
    unchanged = (before.get("digest") == after.get("digest")) and not diffs
    print(json.dumps({
        "unchanged": unchanged,
        "before_digest": before.get("digest"),
        "after_digest": after.get("digest"),
        "before_commit_seq": before.get("commit_seq"),
        "after_commit_seq": after.get("commit_seq"),
        "before_meter_rows": before.get("meter_rows", 0),
        "after_meter_rows": after.get("meter_rows", 0),
        "diffs": diffs,
    }, sort_keys=True))


def cmd_call_record(args):
    label, build_class, mode, env_path, code, db_path, cli_key, principal = args
    doc = json.loads(pathlib.Path(env_path).read_text(encoding="utf-8"))
    ev = doc.get("evidence") or {}
    res = doc.get("result") or {}
    ref = doc.get("refusal") or {}
    findings = res.get("findings") or []
    first_chunk = next(
        (f.get("chunk") for f in findings if isinstance(f, dict) and f.get("code") == "digest-mismatch"),
        None,
    )
    stored = {
        "store_present": False,
        "meter_rows": 0,
        "request_key": m0_request_key(principal, cli_key) if cli_key else None,
        "meta_origin": None,
        "meta_run": None,
        "meta_trace": None,
        "run_origin": None,
        "episode_origin": None,
        "execution_origin": None,
        "errors": [],
    }
    if db_path and pathlib.Path(db_path).is_file():
        stored["store_present"] = True
        with open_ro(db_path) as db:
            stored["meter_rows"] = _count_meter_rows(db)
            meta_run = None
            meta_trace = None
            if cli_key:
                rk = stored["request_key"]
                mdoc, merr = read_indexed_payload(db, "requirements", ext_name("meta", rk))
                if mdoc is not None:
                    stored["meta_origin"] = mdoc.get("stack")
                    meta_run = mdoc.get("run_id")
                    mres = mdoc.get("result") if isinstance(mdoc.get("result"), dict) else {}
                    meta_trace = mres.get("trace")
                    stored["meta_run"] = meta_run
                    stored["meta_trace"] = meta_trace
                elif merr and not merr.startswith("missing row "):
                    stored["errors"].append(merr)
            lookup_run = res.get("run") or meta_run
            lookup_trace = res.get("trace") or meta_trace
            if lookup_run:
                rdoc, rerr = read_indexed_payload(db, "scenarios", ext_name("run", lookup_run))
                if rdoc is not None:
                    stored["run_origin"] = rdoc.get("stack")
                elif rerr and not rerr.startswith("missing row "):
                    stored["errors"].append(rerr)
                edoc, eerr = read_indexed_payload(db, "constraints", ext_name("episode", f"{lookup_run}/0/0"))
                if edoc is not None:
                    stored["episode_origin"] = edoc.get("stack")
                elif eerr and not eerr.startswith("missing row "):
                    stored["errors"].append(eerr)
            if lookup_trace:
                xdoc, xerr = read_indexed_payload(db, "scenarios", ext_name("execution", lookup_trace))
                if xdoc is not None:
                    stored["execution_origin"] = xdoc.get("stack")
                elif xerr and not xerr.startswith("missing row "):
                    stored["errors"].append(xerr)
    print(json.dumps({
        "label": label,
        "build_class": build_class,
        "mode": mode,
        "exit": int(code),
        "stack_receipt": ev.get("stack_receipt"),
        "stack_dev": bool(ev.get("stack_dev", False)),
        "run": res.get("run"),
        "trace": res.get("trace"),
        "reproduced": res.get("reproduced"),
        "idempotent_replay": bool(doc.get("idempotent_replay", False)),
        "refusal_code": ref.get("code"),
        "first_differing_chunk": first_chunk,
        "stored": stored,
    }, sort_keys=True))


def cmd_verify_ledger(args):
    db_path, expected_receipt, expected_lock, principal, *specs = args
    expected_receipt_hex = (
        expected_receipt[3:] if expected_receipt.startswith("sr:") else expected_receipt
    )
    parsed_specs = []
    expected_names = {k: set() for k in _KIND_TABLE}
    request_keys = {}
    failures = []
    for raw_spec in specs:
        # Use '|' separator for fields because run IDs contain ':' ("r:<64-hex>").
        fields = raw_spec.split("|")
        kind = fields[0]
        if kind == "run" and len(fields) == 3:
            _, run_id, cls = fields
            name = ext_name("run", run_id)
            expected_names["run"].add(name)
            parsed_specs.append(("run", name, run_id, cls, None, None))
        elif kind == "episode" and len(fields) == 3:
            _, run_id, cls = fields
            ep_key = f"{run_id}/0/0"
            name = ext_name("episode", ep_key)
            expected_names["episode"].add(name)
            parsed_specs.append(("episode", name, run_id, cls, ep_key, None))
        elif kind == "execution" and len(fields) == 4:
            _, trace, run_id, cls = fields
            name = ext_name("execution", trace)
            expected_names["execution"].add(name)
            parsed_specs.append(("execution", name, run_id, cls, trace, None))
        elif kind == "meta" and len(fields) == 5:
            _, cli_key, run_id, trace, cls = fields
            req_key = m0_request_key(principal, cli_key)
            request_keys[cli_key] = req_key
            name = ext_name("meta", req_key)
            expected_names["meta"].add(name)
            parsed_specs.append(("meta", name, run_id, cls, trace, cli_key))
        else:
            failures.append(f"invalid ledger spec: {raw_spec}")

    counts = {}
    actual_names = {}
    stored_origins = {}
    meter_rows = 0
    meter_meta_keys = []
    keyed_rows = not failures
    origins_ok = not failures
    linkages_ok = not failures

    with open_ro(db_path) as db:
        meter_rows = _count_meter_rows(db)
        for kind, tbl in _KIND_TABLE.items():
            if not table_exists(db, tbl):
                actual_names[kind] = set()
                counts[kind] = 0
                failures.append(f"missing table {tbl}")
                keyed_rows = False
                continue
            rows = db.execute(
                f"select name from {tbl} where name like ?",
                (f"frob/v0/{kind}/%",),
            ).fetchall()
            names = {r[0] for r in rows}
            if kind == "meta":
                meter_meta_names = {
                    n for n in names if decode_ext_key("meta", n) in _METER_META_KEYS
                }
                meter_meta_keys = sorted(
                    decode_ext_key("meta", n) for n in meter_meta_names
                )
                names = names - meter_meta_names
            actual_names[kind] = names
            counts[kind] = len(names)
            missing = sorted(expected_names[kind] - names)
            extra = sorted(names - expected_names[kind])
            if missing or extra:
                keyed_rows = False
                if missing:
                    failures.append(
                        f"missing {kind} keys: {[decode_ext_key(kind, m) for m in missing]}"
                    )
                if extra:
                    failures.append(
                        f"unexpected {kind} keys: {[decode_ext_key(kind, e) for e in extra]}"
                    )

        for kind, name, run_id, cls, extra_id, cli_key in parsed_specs:
            if cls not in ("clean", "dev"):
                failures.append(f"invalid build class {cls!r} for {kind}:{name}")
                origins_ok = False
                continue
            expected_stack = {
                "dev": (cls == "dev"),
                "lock": expected_lock,
                "receipt": expected_receipt,
            }
            tbl = _KIND_TABLE[kind]
            doc, err = read_indexed_payload(db, tbl, name)
            if err is not None:
                linkages_ok = False
                origins_ok = False
                failures.append(err)
                continue
            origin_label = (
                f"meta:{cli_key}" if kind == "meta"
                else f"execution:{extra_id}" if kind == "execution"
                else f"episode:{extra_id}" if kind == "episode"
                else f"run:{run_id}"
            )
            stack = doc.get("stack")
            stored_origins[origin_label] = stack
            if not _stack_matches(stack, expected_stack):
                origins_ok = False
                failures.append(
                    f"origin mismatch on {origin_label}: observed={stack!r} expected={expected_stack!r}"
                )
            if kind == "run":
                manifest = doc.get("manifest") if isinstance(doc.get("manifest"), dict) else {}
                if doc.get("run_id") != run_id or doc.get("state") != "completed":
                    linkages_ok = False
                    failures.append(f"run linkage mismatch on {origin_label}: {doc.get('run_id')} / {doc.get('state')}")
                if not _stack_matches(manifest.get("stack"), expected_stack):
                    origins_ok = False
                    failures.append(
                        f"manifest stack mismatch on {origin_label}: {manifest.get('stack')!r} != {expected_stack!r}"
                    )
                if type(manifest.get("stack_receipt")) is not str or manifest.get("stack_receipt") != expected_receipt_hex:
                    origins_ok = False
                    failures.append(
                        f"manifest stack_receipt mismatch on {origin_label}: "
                        f"{manifest.get('stack_receipt')!r} != {expected_receipt_hex!r}"
                    )
                for flag in ("execution_authorized", "hardware_safety_signoff", "sim_to_real_certified"):
                    if manifest.get(flag) is not False:
                        linkages_ok = False
                        failures.append(f"manifest {flag} is not false on {origin_label}")
            elif kind == "episode":
                if (
                    doc.get("run_id") != run_id
                    or not _is_exact_int(doc.get("world"), 0)
                    or not _is_exact_int(doc.get("episode"), 0)
                    or not _is_exact_int(doc.get("steps"), 960)
                    or doc.get("outcome") != "completed"
                ):
                    linkages_ok = False
                    failures.append(
                        f"episode linkage mismatch on {origin_label}: "
                        f"run_id={doc.get('run_id')} steps={doc.get('steps')} outcome={doc.get('outcome')}"
                    )
            elif kind == "execution":
                if doc.get("trace") != extra_id or doc.get("run_id") != run_id:
                    linkages_ok = False
                    failures.append(
                        f"execution linkage mismatch on {origin_label}: "
                        f"trace={doc.get('trace')} run_id={doc.get('run_id')}"
                    )
            elif kind == "meta":
                res = doc.get("result") if isinstance(doc.get("result"), dict) else {}
                if (
                    doc.get("run_id") != run_id
                    or res.get("run") != run_id
                    or res.get("trace") != extra_id
                    or not is_hex64(doc.get("request_digest"))
                ):
                    linkages_ok = False
                    failures.append(
                        f"meta linkage mismatch on {origin_label}: "
                        f"run_id={doc.get('run_id')} res.run={res.get('run')} res.trace={res.get('trace')}"
                    )
                for flag in ("execution_authorized", "hardware_safety_signoff", "sim_to_real_certified"):
                    if res.get(flag) is not False:
                        linkages_ok = False
                        failures.append(f"meta result.{flag} is not false on {origin_label}")

    print(json.dumps({
        "run": counts["run"],
        "episode": counts["episode"],
        "execution": counts["execution"],
        "meta": counts["meta"],
        "envelope_meter": meter_rows,
        "meter_meta": len(meter_meta_keys),
        "meter_meta_keys": meter_meta_keys,
        "keyed_rows": keyed_rows,
        "origins_ok": origins_ok,
        "linkages_ok": linkages_ok,
        "request_keys": request_keys,
        "stored_origins": stored_origins,
        "failures": failures,
    }, sort_keys=True))


COMMANDS = {
    "request-key": cmd_request_key,
    "snapshot": cmd_snapshot,
    "diff-snapshots": cmd_diff_snapshots,
    "call-record": cmd_call_record,
    "verify-ledger": cmd_verify_ledger,
}

if __name__ == "__main__":
    cmd = sys.argv[1]
    COMMANDS[cmd](sys.argv[2:])
LEDGER_VERIFY_EMBED_PY
fi

log_call_record() {
  local label="$1" build_class="$2" mode="$3" file="$4" code="$5"
  local db_path="${6:-}" cli_key="${7:-}"
  e2e_cmd --name "record_${label}" -- python3 "${ledger_verify_py}" call-record \
    "${label}" "${build_class}" "${mode}" "${file}" "${code}" "${db_path}" "${cli_key}" "${cli_principal}"
}

snapshot_ledger() {
  local name="$1" db_path="$2" out_file="$3"
  e2e_cmd --name "snapshot_${name}" -- python3 "${ledger_verify_py}" snapshot "${db_path}"
  cp "${E2E_LAST_STDOUT}" "${out_file}"
}

assert_ledger_unchanged() {
  local name="$1" db_path="$2" before_file="$3"
  local after_file="${E2E_SCRATCH_DIR}/snap_${name}_after.json"
  e2e_cmd --name "snapshot_${name}_after" -- python3 "${ledger_verify_py}" snapshot "${db_path}"
  cp "${E2E_LAST_STDOUT}" "${after_file}"
  e2e_cmd --name "diff_${name}" -- python3 "${ledger_verify_py}" diff-snapshots "${before_file}" "${after_file}"
  e2e_assert_json "${name}_unchanged" /unchanged true
}

check_ledger_rows() {
  local name="$1" db_path="$2" exp_runs="$3" exp_episodes="$4" exp_execs="$5" exp_metas="$6"
  shift 6
  e2e_cmd --name "${name}" -- python3 "${ledger_verify_py}" verify-ledger \
    "${db_path}" "${expected_receipt}" "${expected_lock}" "${cli_principal}" "$@"
  e2e_assert_json "${name}_run_rows" /run "${exp_runs}"
  e2e_assert_json "${name}_episode_rows" /episode "${exp_episodes}"
  e2e_assert_json "${name}_execution_rows" /execution "${exp_execs}"
  e2e_assert_json "${name}_meta_rows" /meta "${exp_metas}"
  e2e_assert_json "${name}_expected_keys" /keyed_rows true
  e2e_assert_json "${name}_stored_origins" /origins_ok true
  e2e_assert_json "${name}_row_linkages" /linkages_ok true
}

if [ "${FROB_SIM_RUN_G1_LIB_ONLY:-0}" = "1" ]; then
  if [ "${BASH_SOURCE[0]}" != "$0" ]; then
    return 0
  fi
  exit 0
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init sim_run_referee_g1 BD-024 "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ] || [ ! -x "${FROB_BIN}" ]; then
  e2e_skip "A built frob is required for the G1 referee rollout"
  exit 77
fi
bin="$(cd "$(dirname "${FROB_BIN}")" && pwd)/$(basename "${FROB_BIN}")"
expected_receipt="sr:$(tr -d '[:space:]' < "${E2E_REPO_ROOT}/receipts/HEAD")"
expected_lock="sl:$(tr -d '[:space:]' < "${E2E_REPO_ROOT}/receipts/LOCK_DIGEST")"
cli_principal="${FROB_CLI_PRINCIPAL:-local}"
store="${E2E_SCRATCH_DIR}/ledger.db"
ledger_verify_py="${E2E_SCRATCH_DIR}/ledger_verify.py"
printf '%s\n' "${LEDGER_VERIFY_PY}" > "${ledger_verify_py}"

e2e_step original "Run the built-in G1 for two seconds and check the pinned oracle"
e2e_cmd --name original --expect-exit 0,2 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier referee --seconds 2 --key run-m0 --json
first="${E2E_LAST_STDOUT}"
first_exit="${E2E_LAST_EXIT}"
e2e_assert_eq envelope_count "$(jq -rs length "${first}")" 1
e2e_assert_json clean_receipt /evidence/stack_receipt "${expected_receipt}"
e2e_assert_eq clean_stack_dev "$(jq -r '.evidence.stack_dev // "absent"' "${first}")" absent
e2e_assert_json fd_oracle /result/oracle_match equal
e2e_assert_json rollout_oracle /result/rollout_match equal
e2e_assert_json steps /result/steps 960
e2e_assert_json seed /evidence/seed 0
e2e_assert_json first_not_reproduced /result/reproduced false
e2e_assert_eq first_not_replay "$(jq -r '.idempotent_replay // "absent"' "${first}")" absent
for flag in execution_authorized hardware_safety_signoff sim_to_real_certified; do
  e2e_assert_json "${flag}" "/result/${flag}" false
done
e2e_assert_digest_eq forward_digest "$(e2e_get /result/t0/forward_dynamics_digest)" \
  "$(e2e_get /result/oracle_fd_digest)"
e2e_assert_digest_eq rollout_digest "$(e2e_get /result/final_state_digest)" \
  "$(e2e_get /result/oracle_rollout_digest)"
e2e_assert_num com_drop "$(e2e_get /result/t0/com_drop_m)" "<" 0 m
e2e_assert_num vertical_momentum "$(e2e_get /result/t0/vertical_momentum_kg_m_s)" "<" 0 kg-m/s
e2e_assert_num wall_per_sim_second "$(e2e_get /result/wall_s_per_sim_s)" ">=" 0 s/s
run="$(e2e_get /result/run)"
trace="$(e2e_get /result/trace)"
log_call_record original clean original "${first}" "${first_exit}" "${store}" run-m0

e2e_step idempotent_replay "Repeat the same key on the same clean binary and confirm original receipt"
snap_before_replay="${E2E_SCRATCH_DIR}/snap_before_replay.json"
snapshot_ledger before_replay "${store}" "${snap_before_replay}"
e2e_cmd --name idempotent_replay --expect-exit 0,2 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier referee --seconds 2 --key run-m0 --json
replay_out="${E2E_LAST_STDOUT}"
replay_exit="${E2E_LAST_EXIT}"
e2e_assert_json replay_flag /idempotent_replay true
e2e_assert_json replay_run /result/run "${run}"
e2e_assert_json replay_trace /result/trace "${trace}"
e2e_assert_json replay_reproduced /result/reproduced false
e2e_assert_eq replay_stack_dev "$(jq -r '.evidence.stack_dev // "absent"' "${replay_out}")" absent
assert_ledger_unchanged idempotent_replay_store "${store}" "${snap_before_replay}"
log_call_record idempotent_replay clean idempotent-replay "${replay_out}" "${replay_exit}" "${store}" run-m0

e2e_step reproduce "Replay the recorded argv in a fresh clean process under env -i with a fresh key"
argv=()
while IFS= read -r -d '' arg; do argv+=("${arg}"); done \
  < <(jq -j '.result.recorded_command[] | . + "\u0000"' "${first}")
e2e_assert_eq executable "${argv[0]}" frob
e2e_cmd --name reproduce --expect-exit 0,2 -- env -i "FROB_STORE=${store}" \
  "${bin}" "${argv[@]:1}" --key run-m0-reexec
reprod_out="${E2E_LAST_STDOUT}"
reprod_exit="${E2E_LAST_EXIT}"
e2e_assert_json original_run /result/run "${run}"
e2e_assert_json reproduced /result/reproduced true
e2e_assert_eq reproduced_stack_dev "$(jq -r '.evidence.stack_dev // "absent"' "${reprod_out}")" absent
e2e_assert_eq reproduced_not_replay "$(jq -r '.idempotent_replay // "absent"' "${reprod_out}")" absent
e2e_assert_digest_eq identical_final "$(e2e_get /result/final_state_digest)" \
  "$(e2e_get --file "${first}" /result/final_state_digest)"
e2e_assert_eq identical_chunks "$(jq -cS '.result.chunks' "${reprod_out}")" \
  "$(jq -cS '.result.chunks' "${first}")"
reproduced_trace="$(e2e_get /result/trace)"
e2e_assert_eq fresh_trace "$([ "${reproduced_trace}" != "${trace}" ] && printf true || printf false)" true
log_call_record reproduce clean fresh-reexec "${reprod_out}" "${reprod_exit}" "${store}" run-m0-reexec

e2e_step refusals "Check typed admission, conflict, and default-build refusals leave store unchanged"
snap_before_refusals="${E2E_SCRATCH_DIR}/snap_before_refusals.json"
snapshot_ledger before_refusals "${store}" "${snap_before_refusals}"
e2e_expect_refusal FROB-REF-724 5 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier gpu-cuda --key run-m0-tier --json
log_call_record refuse_tier clean refusal "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}" "${store}" run-m0-tier
e2e_expect_refusal FROB-REF-802 3 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier refere --key run-m0-typo --json
e2e_assert_json typo_pointer /refusal/pointer /tier
log_call_record refuse_typo clean refusal "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}" "${store}" run-m0-typo
e2e_expect_refusal FROB-REF-802 3 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier referee --seconds 0.01 --key run-m0-seconds --json
e2e_assert_json seconds_pointer /refusal/pointer /seconds
log_call_record refuse_seconds clean refusal "${E2E_LAST_STDOUT}" "${E2E_LAST_EXIT}" "${store}" run-m0-seconds
e2e_expect_refusal FROB-REF-803 7 -- env -i "FROB_STORE=${store}" \
  "${bin}" sim run g1 --tier referee --seconds 1 --key run-m0 --json
e2e_assert_json conflict_pointer /refusal/pointer /idempotency_key
key_conflict_out="${E2E_LAST_STDOUT}"
key_conflict_exit="${E2E_LAST_EXIT}"
assert_ledger_unchanged refusals_store "${store}" "${snap_before_refusals}"
log_call_record key_conflict clean key-conflict "${key_conflict_out}" "${key_conflict_exit}" "${store}" run-m0

if [ -n "${FROB_DEFAULT_BIN:-}" ] && [ -x "${FROB_DEFAULT_BIN}" ]; then
  default_bin="$(cd "$(dirname "${FROB_DEFAULT_BIN}")" && pwd)/$(basename "${FROB_DEFAULT_BIN}")"
  default_store="${E2E_SCRATCH_DIR}/default_refused.db"
  e2e_expect_refusal FROB-REF-790 5 -- env -i "FROB_STORE=${default_store}" \
    "${default_bin}" sim run g1 --tier referee --seconds 2 --key run-m0-default --json
  default_ref_out="${E2E_LAST_STDOUT}"
  default_ref_exit="${E2E_LAST_EXIT}"
  e2e_assert_json default_ref_pointer /refusal/pointer foundation/referee/compiled
  e2e_assert_eq default_no_store "$([ ! -e "${default_store}" ] && printf true || printf false)" true
  log_call_record default_refusal default default-refusal "${default_ref_out}" "${default_ref_exit}" "${default_store}" run-m0-default
else
  e2e_skip "Set FROB_DEFAULT_BIN to verify the default-build FROB-REF-790 refusal alongside the referee run"
fi

e2e_step ledger "Verify committed run, episode, execution, and request-key meta rows and origins"
check_ledger_rows ledger_rows "${store}" 1 1 2 2 \
  "run|${run}|clean" \
  "episode|${run}|clean" \
  "execution|${trace}|${run}|clean" \
  "execution|${reproduced_trace}|${run}|clean" \
  "meta|run-m0|${run}|${trace}|clean" \
  "meta|run-m0-reexec|${run}|${reproduced_trace}|clean"

e2e_step stack_dev_matrix "Run clean and dev referee binaries at the same receipt in both writer orders"
if [ -n "${FROB_DEV_BIN:-}" ] && [ -x "${FROB_DEV_BIN}" ]; then
  dev_bin="$(cd "$(dirname "${FROB_DEV_BIN}")" && pwd)/$(basename "${FROB_DEV_BIN}")"

  # Order A: clean writes first, then dev repeats same key (890), writes fresh key (distinct run),
  # repeats dev->dev (890 on same key and fresh key), then clean re-opens store unpoisoned.
  store_c2d="${E2E_SCRATCH_DIR}/ledger_clean_to_dev.db"
  e2e_cmd --name order_a_clean_first --expect-exit 0,2 -- env -i "FROB_STORE=${store_c2d}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-a-k1 --json
  oa_clean1="${E2E_LAST_STDOUT}"
  oa_clean1_exit="${E2E_LAST_EXIT}"
  e2e_assert_json oa_clean1_receipt /evidence/stack_receipt "${expected_receipt}"
  e2e_assert_eq oa_clean1_dev "$(jq -r '.evidence.stack_dev // "absent"' "${oa_clean1}")" absent
  e2e_assert_json oa_clean1_oracle /result/oracle_match equal
  e2e_assert_json oa_clean1_rollout /result/rollout_match equal
  e2e_assert_json oa_clean1_steps /result/steps 960
  e2e_assert_json oa_clean1_reproduced /result/reproduced false
  oa_run_clean="$(e2e_get /result/run)"
  oa_trace_clean1="$(e2e_get /result/trace)"
  log_call_record oa_clean1 clean original "${oa_clean1}" "${oa_clean1_exit}" "${store_c2d}" order-a-k1

  snap_oa_c2d="${E2E_SCRATCH_DIR}/snap_oa_c2d.json"
  snapshot_ledger oa_before_c2d_refusal "${store_c2d}" "${snap_oa_c2d}"
  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_c2d}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-a-k1 --json
  oa_c2d_out="${E2E_LAST_STDOUT}"
  oa_c2d_exit="${E2E_LAST_EXIT}"
  e2e_assert_json oa_c2d_pointer /refusal/pointer /evidence/stack_receipt
  e2e_assert_json oa_c2d_observed /refusal/observed "${expected_receipt}"
  e2e_assert_json oa_c2d_required /refusal/required "${expected_receipt}"
  e2e_assert_json oa_c2d_dev_flag /evidence/stack_dev true
  e2e_assert_repairs_order oa_c2d_repairs "result.revalidate,rerun,present-separately"
  assert_ledger_unchanged oa_c2d_refusal_store "${store_c2d}" "${snap_oa_c2d}"
  log_call_record oa_c2d_same_key dev cross-stack-replay "${oa_c2d_out}" "${oa_c2d_exit}" "${store_c2d}" order-a-k1

  e2e_cmd --name order_a_dev_fresh --expect-exit 0,2 -- env -i "FROB_STORE=${store_c2d}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-a-k2 --json
  oa_dev1="${E2E_LAST_STDOUT}"
  oa_dev1_exit="${E2E_LAST_EXIT}"
  e2e_assert_json oa_dev1_receipt /evidence/stack_receipt "${expected_receipt}"
  e2e_assert_json oa_dev1_dev_flag /evidence/stack_dev true
  e2e_assert_json oa_dev1_oracle /result/oracle_match equal
  e2e_assert_json oa_dev1_rollout /result/rollout_match equal
  e2e_assert_json oa_dev1_steps /result/steps 960
  e2e_assert_json oa_dev1_reproduced /result/reproduced false
  oa_run_dev="$(e2e_get /result/run)"
  oa_trace_dev1="$(e2e_get /result/trace)"
  e2e_assert_eq oa_distinct_runs "$([ "${oa_run_dev}" != "${oa_run_clean}" ] && printf true || printf false)" true
  log_call_record oa_dev1 dev original "${oa_dev1}" "${oa_dev1_exit}" "${store_c2d}" order-a-k2

  snap_oa_d2d_key="${E2E_SCRATCH_DIR}/snap_oa_d2d_key.json"
  snapshot_ledger oa_before_d2d_key_refusal "${store_c2d}" "${snap_oa_d2d_key}"
  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_c2d}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-a-k2 --json
  oa_d2d_key_out="${E2E_LAST_STDOUT}"
  oa_d2d_key_exit="${E2E_LAST_EXIT}"
  e2e_assert_json oa_d2d_key_dev /evidence/stack_dev true
  e2e_assert_repairs_order oa_d2d_key_repairs "result.revalidate,rerun,present-separately"
  assert_ledger_unchanged oa_d2d_key_refusal_store "${store_c2d}" "${snap_oa_d2d_key}"
  log_call_record oa_d2d_same_key dev cross-stack-replay "${oa_d2d_key_out}" "${oa_d2d_key_exit}" "${store_c2d}" order-a-k2

  snap_oa_d2d_fresh="${E2E_SCRATCH_DIR}/snap_oa_d2d_fresh.json"
  snapshot_ledger oa_before_d2d_fresh_refusal "${store_c2d}" "${snap_oa_d2d_fresh}"
  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_c2d}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-a-k3 --json
  oa_d2d_fresh_out="${E2E_LAST_STDOUT}"
  oa_d2d_fresh_exit="${E2E_LAST_EXIT}"
  e2e_assert_json oa_d2d_fresh_dev /evidence/stack_dev true
  e2e_assert_repairs_order oa_d2d_fresh_repairs "result.revalidate,rerun,present-separately"
  assert_ledger_unchanged oa_d2d_fresh_refusal_store "${store_c2d}" "${snap_oa_d2d_fresh}"
  log_call_record oa_d2d_fresh dev dev-to-dev-fresh "${oa_d2d_fresh_out}" "${oa_d2d_fresh_exit}" "${store_c2d}" order-a-k3

  snap_oa_clean_replay="${E2E_SCRATCH_DIR}/snap_oa_clean_replay.json"
  snapshot_ledger oa_before_clean_replay "${store_c2d}" "${snap_oa_clean_replay}"
  e2e_cmd --name order_a_clean_reopen_replay --expect-exit 0,2 -- env -i "FROB_STORE=${store_c2d}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-a-k1 --json
  oa_clean_replay="${E2E_LAST_STDOUT}"
  oa_clean_replay_exit="${E2E_LAST_EXIT}"
  e2e_assert_json oa_clean_replay_flag /idempotent_replay true
  e2e_assert_json oa_clean_replay_run /result/run "${oa_run_clean}"
  e2e_assert_json oa_clean_replay_trace /result/trace "${oa_trace_clean1}"
  e2e_assert_eq oa_clean_replay_dev "$(jq -r '.evidence.stack_dev // "absent"' "${oa_clean_replay}")" absent
  assert_ledger_unchanged oa_clean_replay_store "${store_c2d}" "${snap_oa_clean_replay}"
  log_call_record oa_clean_reopen_replay clean idempotent-replay "${oa_clean_replay}" "${oa_clean_replay_exit}" "${store_c2d}" order-a-k1

  e2e_cmd --name order_a_clean_reexec --expect-exit 0,2 -- env -i "FROB_STORE=${store_c2d}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-a-k4 --json
  oa_clean2="${E2E_LAST_STDOUT}"
  oa_clean2_exit="${E2E_LAST_EXIT}"
  e2e_assert_json oa_clean2_run /result/run "${oa_run_clean}"
  e2e_assert_json oa_clean2_reproduced /result/reproduced true
  e2e_assert_eq oa_clean2_dev "$(jq -r '.evidence.stack_dev // "absent"' "${oa_clean2}")" absent
  oa_trace_clean2="$(e2e_get /result/trace)"
  e2e_assert_eq oa_clean2_fresh_trace "$([ "${oa_trace_clean2}" != "${oa_trace_clean1}" ] && printf true || printf false)" true
  log_call_record oa_clean2 clean fresh-reexec "${oa_clean2}" "${oa_clean2_exit}" "${store_c2d}" order-a-k4

  check_ledger_rows ledger_clean_to_dev "${store_c2d}" 2 2 3 3 \
    "run|${oa_run_clean}|clean" \
    "run|${oa_run_dev}|dev" \
    "episode|${oa_run_clean}|clean" \
    "episode|${oa_run_dev}|dev" \
    "execution|${oa_trace_clean1}|${oa_run_clean}|clean" \
    "execution|${oa_trace_dev1}|${oa_run_dev}|dev" \
    "execution|${oa_trace_clean2}|${oa_run_clean}|clean" \
    "meta|order-a-k1|${oa_run_clean}|${oa_trace_clean1}|clean" \
    "meta|order-a-k2|${oa_run_dev}|${oa_trace_dev1}|dev" \
    "meta|order-a-k4|${oa_run_clean}|${oa_trace_clean2}|clean"

  # Order B: dev writes first, clean repeats same key (890), dev repeats same key (890),
  # then two clean processes under env -i run with distinct keys and reproduce cleanly.
  store_d2c="${E2E_SCRATCH_DIR}/ledger_dev_to_clean.db"
  e2e_cmd --name order_b_dev_first --expect-exit 0,2 -- env -i "FROB_STORE=${store_d2c}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-b-k1 --json
  ob_dev1="${E2E_LAST_STDOUT}"
  ob_dev1_exit="${E2E_LAST_EXIT}"
  e2e_assert_json ob_dev1_receipt /evidence/stack_receipt "${expected_receipt}"
  e2e_assert_json ob_dev1_dev_flag /evidence/stack_dev true
  e2e_assert_json ob_dev1_oracle /result/oracle_match equal
  e2e_assert_json ob_dev1_rollout /result/rollout_match equal
  e2e_assert_json ob_dev1_steps /result/steps 960
  e2e_assert_json ob_dev1_reproduced /result/reproduced false
  ob_run_dev="$(e2e_get /result/run)"
  ob_trace_dev1="$(e2e_get /result/trace)"
  log_call_record ob_dev1 dev original "${ob_dev1}" "${ob_dev1_exit}" "${store_d2c}" order-b-k1

  snap_ob_d2c="${E2E_SCRATCH_DIR}/snap_ob_d2c.json"
  snapshot_ledger ob_before_d2c_refusal "${store_d2c}" "${snap_ob_d2c}"
  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_d2c}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-b-k1 --json
  ob_d2c_out="${E2E_LAST_STDOUT}"
  ob_d2c_exit="${E2E_LAST_EXIT}"
  e2e_assert_json ob_d2c_pointer /refusal/pointer /evidence/stack_receipt
  e2e_assert_json ob_d2c_observed /refusal/observed "${expected_receipt}"
  e2e_assert_json ob_d2c_required /refusal/required "${expected_receipt}"
  e2e_assert_eq ob_d2c_dev "$(jq -r '.evidence.stack_dev // "absent"' "${ob_d2c_out}")" absent
  e2e_assert_repairs_order ob_d2c_repairs "result.revalidate,rerun,present-separately"
  assert_ledger_unchanged ob_d2c_refusal_store "${store_d2c}" "${snap_ob_d2c}"
  log_call_record ob_d2c_same_key clean cross-stack-replay "${ob_d2c_out}" "${ob_d2c_exit}" "${store_d2c}" order-b-k1

  snap_ob_d2d="${E2E_SCRATCH_DIR}/snap_ob_d2d.json"
  snapshot_ledger ob_before_d2d_refusal "${store_d2c}" "${snap_ob_d2d}"
  e2e_expect_refusal FROB-REF-890 3 -- env -i "FROB_STORE=${store_d2c}" \
    "${dev_bin}" sim run g1 --tier referee --seconds 2 --key order-b-k1 --json
  ob_d2d_out="${E2E_LAST_STDOUT}"
  ob_d2d_exit="${E2E_LAST_EXIT}"
  e2e_assert_json ob_d2d_key_dev /evidence/stack_dev true
  assert_ledger_unchanged ob_d2d_refusal_store "${store_d2c}" "${snap_ob_d2d}"
  log_call_record ob_d2d_same_key dev cross-stack-replay "${ob_d2d_out}" "${ob_d2d_exit}" "${store_d2c}" order-b-k1

  e2e_cmd --name order_b_clean_first --expect-exit 0,2 -- env -i "FROB_STORE=${store_d2c}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-b-k2 --json
  ob_clean1="${E2E_LAST_STDOUT}"
  ob_clean1_exit="${E2E_LAST_EXIT}"
  e2e_assert_json ob_clean1_receipt /evidence/stack_receipt "${expected_receipt}"
  e2e_assert_eq ob_clean1_dev "$(jq -r '.evidence.stack_dev // "absent"' "${ob_clean1}")" absent
  e2e_assert_json ob_clean1_reproduced /result/reproduced false
  ob_run_clean="$(e2e_get /result/run)"
  ob_trace_clean1="$(e2e_get /result/trace)"
  e2e_assert_eq ob_distinct_runs "$([ "${ob_run_clean}" != "${ob_run_dev}" ] && printf true || printf false)" true
  log_call_record ob_clean1 clean original "${ob_clean1}" "${ob_clean1_exit}" "${store_d2c}" order-b-k2

  e2e_cmd --name order_b_clean_second --expect-exit 0,2 -- env -i "FROB_STORE=${store_d2c}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-b-k3 --json
  ob_clean2="${E2E_LAST_STDOUT}"
  ob_clean2_exit="${E2E_LAST_EXIT}"
  e2e_assert_json ob_clean2_run /result/run "${ob_run_clean}"
  e2e_assert_json ob_clean2_reproduced /result/reproduced true
  e2e_assert_eq ob_clean2_dev "$(jq -r '.evidence.stack_dev // "absent"' "${ob_clean2}")" absent
  ob_trace_clean2="$(e2e_get /result/trace)"
  e2e_assert_eq ob_clean2_fresh_trace "$([ "${ob_trace_clean2}" != "${ob_trace_clean1}" ] && printf true || printf false)" true
  log_call_record ob_clean2 clean fresh-reexec "${ob_clean2}" "${ob_clean2_exit}" "${store_d2c}" order-b-k3

  snap_ob_clean_replay="${E2E_SCRATCH_DIR}/snap_ob_clean_replay.json"
  snapshot_ledger ob_before_clean_replay "${store_d2c}" "${snap_ob_clean_replay}"
  e2e_cmd --name order_b_clean_replay --expect-exit 0,2 -- env -i "FROB_STORE=${store_d2c}" \
    "${bin}" sim run g1 --tier referee --seconds 2 --key order-b-k2 --json
  ob_clean_replay="${E2E_LAST_STDOUT}"
  ob_clean_replay_exit="${E2E_LAST_EXIT}"
  e2e_assert_json ob_clean_replay_flag /idempotent_replay true
  e2e_assert_json ob_clean_replay_trace /result/trace "${ob_trace_clean1}"
  e2e_assert_eq ob_clean_replay_dev "$(jq -r '.evidence.stack_dev // "absent"' "${ob_clean_replay}")" absent
  assert_ledger_unchanged ob_clean_replay_store "${store_d2c}" "${snap_ob_clean_replay}"
  log_call_record ob_clean_replay clean idempotent-replay "${ob_clean_replay}" "${ob_clean_replay_exit}" "${store_d2c}" order-b-k2

  check_ledger_rows ledger_dev_to_clean "${store_d2c}" 2 2 3 3 \
    "run|${ob_run_dev}|dev" \
    "run|${ob_run_clean}|clean" \
    "episode|${ob_run_dev}|dev" \
    "episode|${ob_run_clean}|clean" \
    "execution|${ob_trace_dev1}|${ob_run_dev}|dev" \
    "execution|${ob_trace_clean1}|${ob_run_clean}|clean" \
    "execution|${ob_trace_clean2}|${ob_run_clean}|clean" \
    "meta|order-b-k1|${ob_run_dev}|${ob_trace_dev1}|dev" \
    "meta|order-b-k2|${ob_run_clean}|${ob_trace_clean1}|clean" \
    "meta|order-b-k3|${ob_run_clean}|${ob_trace_clean2}|clean"
else
  e2e_skip "Set FROB_DEV_BIN to the RCH-built FROB_STACK_DEV=1 referee binary to verify the clean/dev stack matrix"
fi

e2e_step perturb "Run the conformance-only one-ULP control"
if [ -n "${FROB_BIN_CONFORMANCE:-}" ] && [ -x "${FROB_BIN_CONFORMANCE}" ]; then
  e2e_cmd --name perturb --expect-exit 2 -- env -i "FROB_STORE=${store}" \
    "${FROB_BIN_CONFORMANCE}" sim run g1 --tier referee --seconds 2 --key run-m0-perturb --perturb-ulp q0 --json
  perturb_out="${E2E_LAST_STDOUT}"
  perturb_exit="${E2E_LAST_EXIT}"
  e2e_assert_json perturbed_fd /result/oracle_match different
  e2e_assert_json perturbed_rollout /result/rollout_match different
  perturbed_run="$(e2e_get /result/run)"
  perturbed_trace="$(e2e_get /result/trace)"
  e2e_assert_eq distinct_perturbed_run "$([ "${perturbed_run}" != "${run}" ] && printf true || printf false)" true
  e2e_assert_eq distinct_perturbed_digest "$([ "$(e2e_get /result/final_state_digest)" != "$(e2e_get --file "${first}" /result/final_state_digest)" ] && printf true || printf false)" true
  log_call_record perturb clean perturb "${perturb_out}" "${perturb_exit}" "${store}" run-m0-perturb
  check_ledger_rows ledger_after_perturb "${store}" 2 2 3 3 \
    "run|${run}|clean" \
    "run|${perturbed_run}|clean" \
    "episode|${run}|clean" \
    "episode|${perturbed_run}|clean" \
    "execution|${trace}|${run}|clean" \
    "execution|${reproduced_trace}|${run}|clean" \
    "execution|${perturbed_trace}|${perturbed_run}|clean" \
    "meta|run-m0|${run}|${trace}|clean" \
    "meta|run-m0-reexec|${run}|${reproduced_trace}|clean" \
    "meta|run-m0-perturb|${perturbed_run}|${perturbed_trace}|clean"
else
  e2e_skip "Set FROB_BIN_CONFORMANCE to the centrally built one-ULP control binary"
fi
e2e_skip "BD-023 supplies the MCP stdio parity call and the third execution row"
