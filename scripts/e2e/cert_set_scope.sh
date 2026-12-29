#!/usr/bin/env bash
# e2e: bead=N12-03 milestone=M1 labels=lemma,frob-cert,set-scope seed=0 timeout_s=600 needs=cpu plants=append-empty-to-dup,append-empty-to-mismatch,canonical-only-with-query
#
# Bounded CLI + library end-to-end regression for frob-cert-set-scope-24ghi
# (coordinating with N12-03 and N12-04):
#   1. build-auditor        Build standalone std-only `frob-verify` via the normal cargo/RCH
#                           and E0 envelope lane (isolated target dir + disk preflight).
#   2. generate-fixtures    Generate isolated frob.cert/1 rational-ldlt bundles, distinct
#                           duplicate filenames, schemaless `{}` / unknown-schema inputs,
#                           offered queries, unsupported bundles, and a 6-leaf (5 Certified
#                           + 1 Tested) set using an independent pure-Python BLAKE3 oracle
#                           (6/3/2/1 odd-level carry).
#   3. reproduction-matrix  Drive the real `env -i frob-verify` binary in BOTH `--json` and
#                           plain-text renderings across the full matrix, recording argv,
#                           input digests, computed vs declared root, reviewed class, first
#                           failure, stdout, stderr, and exit code for every case.
#   4. library-tests        Run `frob-cert` schema and independence_and_cli integration tests
#                           against the same scope contract.
#   5. verify-immutability  Confirm all original input files remained byte-identical and
#                           emit summary metrics and evidence JSON.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).
# Never records gate verdicts (STD-E2E).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_write_helper_py() {
  local dest="$1"
  # Extract embedded Python from file instead of piping a >16 KiB heredoc
  # (avoids macOS Homebrew GNU bash 5.3 heredoc_write pipe deadlock).
  python3 -B -c '
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
body = src.split(": <<\x27CERT_SET_SCOPE_HELPER_PY\x27\n", 1)[1].split("\nCERT_SET_SCOPE_HELPER_PY\n", 1)[0] + "\n"
pathlib.Path(sys.argv[2]).write_text(body, encoding="utf-8")
' "${BASH_SOURCE[0]}" "${dest}"
  if false; then : <<'CERT_SET_SCOPE_HELPER_PY'
#!/usr/bin/env python3
"""Stdlib-only independent BLAKE3 oracle, fixture generator, and CLI matrix runner
for frob-cert-set-scope-24ghi (N12-03 / N12-04)."""

import json
import os
import pathlib
import struct
import subprocess
import sys

# --- Pure-Python BLAKE3 reference implementation (independent oracle) ---
_IV = (
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A,
    0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
)
_MSG_PERM = (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)
_CHUNK_START = 1 << 0
_CHUNK_END = 1 << 1
_PARENT = 1 << 2
_ROOT = 1 << 3
_MASK32 = 0xFFFFFFFF


def _rotr32(x: int, n: int) -> int:
    return ((x >> n) | ((x << (32 - n)) & _MASK32)) & _MASK32


def _g(state, a, b, c, d, mx, my):
    state[a] = (state[a] + state[b] + mx) & _MASK32
    state[d] = _rotr32(state[d] ^ state[a], 16)
    state[c] = (state[c] + state[d]) & _MASK32
    state[b] = _rotr32(state[b] ^ state[c], 12)
    state[a] = (state[a] + state[b] + my) & _MASK32
    state[d] = _rotr32(state[d] ^ state[a], 8)
    state[c] = (state[c] + state[d]) & _MASK32
    state[b] = _rotr32(state[b] ^ state[c], 7)


def _round(state, m):
    _g(state, 0, 4, 8, 12, m[0], m[1])
    _g(state, 1, 5, 9, 13, m[2], m[3])
    _g(state, 2, 6, 10, 14, m[4], m[5])
    _g(state, 3, 7, 11, 15, m[6], m[7])
    _g(state, 0, 5, 10, 15, m[8], m[9])
    _g(state, 1, 6, 11, 12, m[10], m[11])
    _g(state, 2, 7, 8, 13, m[12], m[13])
    _g(state, 3, 4, 9, 14, m[14], m[15])


def _compress(cv, block_words, counter, block_len, flags):
    state = [
        cv[0], cv[1], cv[2], cv[3],
        cv[4], cv[5], cv[6], cv[7],
        _IV[0], _IV[1], _IV[2], _IV[3],
        counter & _MASK32, (counter >> 32) & _MASK32,
        block_len & _MASK32, flags & _MASK32,
    ]
    m = list(block_words)
    for r in range(7):
        _round(state, m)
        if r < 6:
            m = [m[i] for i in _MSG_PERM]
    for i in range(8):
        state[i] ^= state[i + 8]
        state[i + 8] ^= cv[i]
    return state


def _words_from_le(data: bytes):
    padded = data + b"\x00" * (64 - len(data))
    return struct.unpack("<16I", padded)


def _chunk_output(chunk: bytes, chunk_counter: int):
    cv = list(_IV)
    if not chunk:
        return (cv, _words_from_le(b""), chunk_counter, 0, _CHUNK_START | _CHUNK_END)
    n_blocks = (len(chunk) + 63) // 64
    for bi in range(n_blocks):
        block = chunk[bi * 64 : (bi + 1) * 64]
        flags = 0
        if bi == 0:
            flags |= _CHUNK_START
        if bi == n_blocks - 1:
            flags |= _CHUNK_END
            return (cv, _words_from_le(block), chunk_counter, len(block), flags)
        cv = _compress(cv, _words_from_le(block), chunk_counter, len(block), flags)[:8]
    raise AssertionError("unreachable")


def _parent_output(left_cv, right_cv):
    return (list(_IV), list(left_cv) + list(right_cv), 0, 64, _PARENT)


def _output_cv(out):
    cv, words, counter, block_len, flags = out
    return _compress(cv, words, counter, block_len, flags)[:8]


def _output_root_bytes(out) -> bytes:
    cv, words, counter, block_len, flags = out
    words_out = _compress(cv, words, counter, block_len, flags | _ROOT)[:8]
    return struct.pack("<8I", *words_out)


def blake3_bytes(data: bytes) -> bytes:
    if len(data) <= 1024:
        return _output_root_bytes(_chunk_output(data, 0))
    cv_stack = []
    chunk_counter = 0
    pos = 0
    while pos + 1024 < len(data):
        out = _chunk_output(data[pos : pos + 1024], chunk_counter)
        new_cv = _output_cv(out)
        chunk_counter += 1
        total_chunks = chunk_counter
        while (total_chunks & 1) == 0:
            left_cv = cv_stack.pop()
            new_cv = _output_cv(_parent_output(left_cv, new_cv))
            total_chunks >>= 1
        cv_stack.append(new_cv)
        pos += 1024
    out = _chunk_output(data[pos:], chunk_counter)
    while cv_stack:
        left_cv = cv_stack.pop()
        out = _parent_output(left_cv, _output_cv(out))
    return _output_root_bytes(out)


def blake3_hex(data: bytes) -> str:
    return blake3_bytes(data).hex()


def self_check_blake3():
    # Official BLAKE3 test vectors (empty, "abc", 1024, 1025, 2048, and 2049 bytes).
    assert (
        blake3_hex(b"")
        == "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    ), "BLAKE3 empty vector mismatch"
    assert (
        blake3_hex(b"abc")
        == "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
    ), "BLAKE3 abc vector mismatch"
    for length, expected in (
        (1024, "42214739f095a406f3fc83deb889744ac00df831c10daa55189b5d121c855af7"),
        (1025, "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444"),
        (2048, "e776b6028c7cd22a4d0ba182a8bf62205d2ef576467e838ed6f2529b85fba24a"),
        (2049, "5f4d72f40d7a5f82b15ca2b2e44b1de3c2ef86c426c95c1af0b6879522563030"),
    ):
        seq = bytes(i % 251 for i in range(length))
        assert blake3_hex(seq) == expected, f"BLAKE3 {length}-byte vector mismatch"


def canonical_json(obj) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def bundle_leaf_digest(doc: dict) -> bytes:
    # N12-03 Merkle leaf rule: BLAKE3 over canonical JSON bytes with
    # `lineage.merkle_root` set to "" (no 0x00 prefix; inner nodes prefix 0x01,
    # disjoint from canonical JSON's leading '{').
    cloned = json.loads(canonical_json(doc))
    cloned["lineage"]["merkle_root"] = ""
    body = canonical_json(cloned).encode("utf-8")
    return blake3_bytes(body)


def merkle_root_and_widths(leaves):
    level = sorted(leaves)
    widths = [len(level)]
    while len(level) > 1:
        nxt = []
        i = 0
        while i < len(level):
            if i + 1 < len(level):
                nxt.append(blake3_bytes(b"\x01" + level[i] + level[i + 1]))
                i += 2
            else:
                # Odd carry: unchanged last node (N12-03).
                nxt.append(level[i])
                i += 1
        widths.append(len(nxt))
        level = nxt
    return level[0].hex(), widths


def make_ldlt_doc(diag_a: int, class_label: str, proof_kind: str = "rational-ldlt") -> dict:
    matrix = [[str(diag_a), "1"], ["1", "2"]]
    domain = {
        "cell": {"hi": ["0", "1"], "lo": ["0", "1"]},
        "chart": "fixed matrix instance",
    }
    policy_class = {"kind": "fixed-matrix", "randomization": "none"}
    policy_digest = blake3_hex(canonical_json(policy_class).encode("utf-8"))
    query_obj = {
        "assumptions": [],
        "domain": domain,
        "model": "matrix:synthetic",
        "policy_class": policy_class,
        "quantifiers": [],
        "schema": "frob.kernel.query/1",
        "statement": {
            "claim": "symmetric with positive pivots",
            "matrix": matrix,
            "schema": "frob.cert.payload.rational-ldlt/1",
        },
    }
    query_bytes = canonical_json(query_obj)
    return {
        "assumptions": [],
        "authorization": {
            "execution_authorized": False,
            "hardware_safety_signoff": False,
            "sim_to_real_certified": False,
        },
        "checker": {"build": "0.0.1", "name": "frob-verify"},
        "claim": {
            "class": class_label,
            "horizon": "none",
            "kind": "kernel-identity",
            "quantifiers": [],
        },
        "definitions": {
            "clocks": [],
            "frame": "matrix basis",
            "ports_ordered": [],
            "units": "dimensionless",
        },
        "domain": domain,
        "expected_verdict": "accept",
        "lineage": {"alpha_spend": [], "merkle_root": ""},
        "plant": {"model": "matrix:synthetic", "policy_class": policy_digest},
        "proof": {
            "kind": proof_kind,
            "payload": {
                "claim": "symmetric with positive pivots",
                "matrix": matrix,
            },
            "primitive_equations": [
                "A = transpose(A)",
                "A = L*diag(d)*transpose(L)",
                "diag(L) = 1",
                "d > 0",
            ],
            "version": 1,
        },
        "query": {
            "blake3": blake3_hex(query_bytes.encode("utf-8")),
            "bytes": query_bytes,
        },
        "schema": "frob.cert/1",
    }


def seal_singleton(doc: dict):
    root_hex = bundle_leaf_digest(doc).hex()
    doc["lineage"]["merkle_root"] = root_hex
    return canonical_json(doc).encode("utf-8"), root_hex


def cmd_generate(inputs_dir: pathlib.Path, manifest_path: pathlib.Path):
    self_check_blake3()
    inputs_dir.mkdir(parents=True, exist_ok=True)

    b1_doc = make_ldlt_doc(2, "Certified")
    q_match = b1_doc["query"]["bytes"].encode("utf-8")
    b1_bytes, b1_root = seal_singleton(b1_doc)

    b2_doc = make_ldlt_doc(3, "Certified")
    q_diff = b2_doc["query"]["bytes"].encode("utf-8")
    b2_bytes, b2_root = seal_singleton(b2_doc)
    pair_root, pair_widths = merkle_root_and_widths(
        [bundle_leaf_digest(b1_doc), bundle_leaf_digest(b2_doc)]
    )
    assert pair_root != b1_root

    six_docs = [
        make_ldlt_doc(2, "Certified"),
        make_ldlt_doc(3, "Certified"),
        make_ldlt_doc(4, "Certified"),
        make_ldlt_doc(5, "Certified"),
        make_ldlt_doc(6, "Certified"),
        make_ldlt_doc(7, "Tested"),
    ]
    six_root, six_widths = merkle_root_and_widths(
        [bundle_leaf_digest(d) for d in six_docs]
    )
    assert six_widths == [6, 3, 2, 1], f"unexpected widths {six_widths}"
    six_names = [
        "s1.frobcert",
        "s2.frobcert",
        "s3.frobcert",
        "s4.frobcert",
        "s5.frobcert",
        "s6_tested.frobcert",
    ]
    files = {
        "b1.frobcert": b1_bytes,
        "b1_copy.frobcert": b1_bytes,
        "b2.frobcert": b2_bytes,
        "empty.json": b"{}",
        "unknown_schema.json": b'{"schema":"frob.other/1"}',
        "q_match.json": q_match,
        "q_diff.json": q_diff,
    }
    for doc, name in zip(six_docs, six_names):
        doc["lineage"]["merkle_root"] = six_root
        files[name] = canonical_json(doc).encode("utf-8")

    s1_mut = make_ldlt_doc(99, "Certified")
    s1_mut["lineage"]["merkle_root"] = six_root
    files["s1_mutated.frobcert"] = canonical_json(s1_mut).encode("utf-8")

    u_docs = [
        make_ldlt_doc(10, "Certified"),
        make_ldlt_doc(11, "Certified", proof_kind="interval-root"),
    ]
    u_root, _ = merkle_root_and_widths([bundle_leaf_digest(d) for d in u_docs])
    for doc, name in zip(u_docs, ["u_accept.frobcert", "u_unsup.frobcert"]):
        doc["lineage"]["merkle_root"] = u_root
        files[name] = canonical_json(doc).encode("utf-8")

    digests = {}
    for name, raw in sorted(files.items()):
        (inputs_dir / name).write_bytes(raw)
        digests[name] = blake3_hex(raw)

    # Unreadable sibling ensures frob-verify never reads unnamed files in cwd.
    sibling = inputs_dir / "unreadable_sibling.json"
    sibling.write_bytes(b'{"secret":true}')

    manifest = {
        "b1_root": b1_root,
        "b2_root": b2_root,
        "pair_root": pair_root,
        "pair_widths": pair_widths,
        "six_root": six_root,
        "six_widths": six_widths,
        "u_root": u_root,
        "input_digests": digests,
    }
    manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"generated {len(files)} isolated fixtures; six_root={six_root} widths={six_widths}")


def _run_auditor(verify_bin: str, cwd: pathlib.Path, args: list):
    proc = subprocess.run(
        [verify_bin] + args,
        cwd=str(cwd),
        env={},
        capture_output=True,
        text=True,
        check=False,
    )
    return proc.returncode, proc.stdout, proc.stderr


def cmd_run_matrix(
    verify_bin: str,
    inputs_dir: pathlib.Path,
    manifest_path: pathlib.Path,
    out_dir: pathlib.Path,
    matrix_out: pathlib.Path,
):
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    out_dir.mkdir(parents=True, exist_ok=True)
    digests = manifest["input_digests"]
    b1_root = manifest["b1_root"]
    pair_root = manifest["pair_root"]
    six_root = manifest["six_root"]
    reser_out = out_dir / "b1_canonical_reserialized.frobcert"

    sibling = inputs_dir / "unreadable_sibling.json"
    os.chmod(sibling, 0o000)

    six_fwd = ["s1.frobcert", "s2.frobcert", "s3.frobcert", "s4.frobcert", "s5.frobcert", "s6_tested.frobcert"]
    six_perm = ["s4.frobcert", "s6_tested.frobcert", "s1.frobcert", "s5.frobcert", "s2.frobcert", "s3.frobcert"]
    six_mut = ["s1_mutated.frobcert", "s2.frobcert", "s3.frobcert", "s4.frobcert", "s5.frobcert", "s6_tested.frobcert"]

    # Each tuple: (name, args, expect_exit, expect_overall, expect_rule, expect_refusal,
    #              expect_recomputed, expect_root, expect_class, expect_plain_tokens, declared_root)
    cases = [
        ("singleton_b1", ["b1.frobcert"], 0, "accept", None, None, False, b1_root, "Certified",
         ["set: accept entries=1 class=Certified", "merkle_root=not-recomputed", f"declared_merkle_root={b1_root}", "recomputed=false"], b1_root),
        ("dup_repeated_path", ["b1.frobcert", "b1.frobcert"], 3, "reject", "hash.merkle-duplicate", None, False, None, "Certified",
         ["set: reject rule=hash.merkle-duplicate"], b1_root),
        ("dup_distinct_filenames", ["b1.frobcert", "b1_copy.frobcert"], 3, "reject", "hash.merkle-duplicate", None, False, None, "Certified",
         ["set: reject rule=hash.merkle-duplicate"], b1_root),
        ("dup_plus_empty_tail", ["b1.frobcert", "b1.frobcert", "empty.json"], 3, "reject", "schema.missing-field", None, False, None, None,
         ["set: reject rule=schema.missing-field", "bundles[2].schema"], b1_root),
        ("dup_plus_empty_head", ["empty.json", "b1.frobcert", "b1.frobcert"], 3, "reject", "schema.missing-field", None, False, None, None,
         ["set: reject rule=schema.missing-field", "bundles[0].schema"], b1_root),
        ("dup_plus_empty_mid", ["b1.frobcert", "empty.json", "b1.frobcert"], 3, "reject", "schema.missing-field", None, False, None, None,
         ["set: reject rule=schema.missing-field", "bundles[1].schema"], b1_root),
        ("dup_distinct_plus_empty", ["b1.frobcert", "b1_copy.frobcert", "empty.json"], 3, "reject", "schema.missing-field", None, False, None, None,
         ["set: reject rule=schema.missing-field", "bundles[2].schema"], b1_root),
        ("pair_mismatched_root", ["b1.frobcert", "b2.frobcert"], 3, "reject", "hash.merkle-root", None, True, pair_root, "Certified",
         ["set: reject rule=hash.merkle-root", f"merkle_root={pair_root}"], b1_root),
        ("pair_mismatched_plus_empty_tail", ["b1.frobcert", "b2.frobcert", "empty.json"], 3, "reject", "schema.missing-field", None, False, None, None,
         ["set: reject rule=schema.missing-field", "bundles[2].schema"], b1_root),
        ("pair_mismatched_plus_empty_head", ["empty.json", "b1.frobcert", "b2.frobcert"], 3, "reject", "schema.missing-field", None, False, None, None,
         ["set: reject rule=schema.missing-field", "bundles[0].schema"], b1_root),
        ("six_leaf_forward", six_fwd, 0, "accept", None, None, True, six_root, "Tested",
         ["set: accept entries=6 class=Tested", f"merkle_root={six_root}", "recomputed=true"], six_root),
        ("six_leaf_permuted", six_perm, 0, "accept", None, None, True, six_root, "Tested",
         ["set: accept entries=6 class=Tested", f"merkle_root={six_root}", "recomputed=true"], six_root),
        ("six_leaf_one_member_changed", six_mut, 3, "reject", "hash.merkle-root", None, True, "DIFFERENT", "Tested",
         ["set: reject rule=hash.merkle-root"], six_root),
        ("unknown_schema_mixed", ["b1.frobcert", "unknown_schema.json"], 3, "reject", "schema.unknown", None, False, None, None,
         ["set: reject rule=schema.unknown", "bundles[1].schema"], b1_root),
        ("query_match", ["--query", "q_match.json", "b1.frobcert"], 0, "accept", None, None, False, b1_root, "Certified",
         ["accept   b1.frobcert"], b1_root),
        ("query_diff", ["--query", "q_diff.json", "b1.frobcert"], 3, "reject", "query.mismatch", "FROB-REF-826", False, None, None,
         ["rule=query.mismatch", "refusal=FROB-REF-826"], b1_root),
        ("canonical_only_with_query", ["--canonical-only", "--query", "q_diff.json", "b1.frobcert"], 3, "usage-error", None, None, None, None, None,
         [], b1_root),
        ("query_against_empty", ["--query", "q_diff.json", "empty.json"], 3, "reject", "schema.missing-field", None, None, None, None,
         ["rule=schema.missing-field", "path=schema"], None),
        ("empty_standalone_m0", ["empty.json"], 0, "accept", None, None, None, None, None,
         ["accept   empty.json"], None),
        ("canonical_only_reserialize", ["--canonical-only", "--reserialize", str(reser_out), "b1.frobcert"], 0, "accept", None, None, None, None, None,
         ["accept   b1.frobcert"], b1_root),
        ("query_mismatch_precedes_dup", ["--query", "q_diff.json", "b1.frobcert", "b1.frobcert"], 3, "reject", "query.mismatch", "FROB-REF-826", False, None, None,
         ["set: reject rule=query.mismatch", "refusal=FROB-REF-826"], b1_root),
        ("unsupported_pair", ["u_accept.frobcert", "u_unsup.frobcert"], 2, "unsupported", None, None, True, manifest["u_root"], "Certified",
         ["set: unsupported entries=2 class=Certified"], manifest["u_root"]),
        ("unsupported_dup", ["u_unsup.frobcert", "u_unsup.frobcert"], 3, "reject", "hash.merkle-duplicate", None, False, None, "Certified",
         ["set: reject rule=hash.merkle-duplicate"], manifest["u_root"]),
    ]

    records = []
    failures = []
    try:
        for (
            name,
            args,
            exp_exit,
            exp_overall,
            exp_rule,
            exp_refusal,
            exp_recomputed,
            exp_root,
            exp_class,
            plain_tokens,
            declared_root,
        ) in cases:
            case_digests = {a: digests[a] for a in args if a in digests}
            # 1. JSON rendering
            j_args = ["--json"] + args
            j_exit, j_out, j_err = _run_auditor(verify_bin, inputs_dir, j_args)
            # 2. Plain rendering
            p_exit, p_out, p_err = _run_auditor(verify_bin, inputs_dir, args)

            rec = {
                "case": name,
                "declared_root": declared_root,
                "input_digests": case_digests,
                "json": {
                    "argv": [verify_bin] + j_args,
                    "exit": j_exit,
                    "stdout": j_out,
                    "stderr": j_err,
                },
                "plain": {
                    "argv": [verify_bin] + args,
                    "exit": p_exit,
                    "stdout": p_out,
                    "stderr": p_err,
                },
            }

            if j_exit != exp_exit:
                failures.append(f"{name}[json]: exit {j_exit} != {exp_exit} stderr={j_err!r}")
            if p_exit != exp_exit:
                failures.append(f"{name}[plain]: exit {p_exit} != {exp_exit} stderr={p_err!r}")

            if exp_overall == "usage-error":
                if j_out.strip() != "" or p_out.strip() != "":
                    failures.append(f"{name}: expected empty stdout on usage error")
                if "--canonical-only" not in j_err or "--query" not in j_err:
                    failures.append(f"{name}[json]: missing option diagnostics in stderr={j_err!r}")
                if "--canonical-only" not in p_err or "--query" not in p_err:
                    failures.append(f"{name}[plain]: missing option diagnostics in stderr={p_err!r}")
                rec["computed_root"] = None
                rec["reviewed_class"] = None
                rec["first_failure"] = j_err.strip()
            else:
                try:
                    jdoc = json.loads(j_out)
                except Exception as exc:
                    failures.append(f"{name}[json]: invalid JSON output ({exc}): {j_out!r}")
                    records.append(rec)
                    continue
                obs_overall = jdoc.get("overall")
                if obs_overall != exp_overall:
                    failures.append(f"{name}[json]: overall {obs_overall!r} != {exp_overall!r}")
                set_obj = jdoc.get("set")
                r0 = jdoc.get("reports", [{}])[0]
                obs_rule = (set_obj or {}).get("rule") or r0.get("rule")
                obs_refusal = (set_obj or {}).get("refusal") or r0.get("refusal")
                obs_root = (set_obj or {}).get("merkle_root")
                obs_recomputed = (set_obj or {}).get("recomputed")
                obs_class = (set_obj or {}).get("class")
                rec["computed_root"] = obs_root
                rec["reviewed_class"] = obs_class
                rec["first_failure"] = {
                    "rule": obs_rule,
                    "refusal": obs_refusal,
                    "path": (set_obj or {}).get("path") or r0.get("path"),
                } if obs_rule else None

                if exp_rule is not None and obs_rule != exp_rule:
                    failures.append(f"{name}[json]: rule {obs_rule!r} != {exp_rule!r}")
                if exp_refusal is not None and obs_refusal != exp_refusal:
                    failures.append(f"{name}[json]: refusal {obs_refusal!r} != {exp_refusal!r}")
                if exp_recomputed is not None and obs_recomputed != exp_recomputed:
                    failures.append(f"{name}[json]: recomputed {obs_recomputed!r} != {exp_recomputed!r}")
                if exp_root == "DIFFERENT":
                    if not obs_root or obs_root == declared_root:
                        failures.append(f"{name}[json]: expected root != {declared_root!r}, got {obs_root!r}")
                elif exp_root is not None and obs_root != exp_root:
                    failures.append(f"{name}[json]: merkle_root {obs_root!r} != {exp_root!r}")
                if exp_class is not None and obs_class != exp_class:
                    failures.append(f"{name}[json]: class {obs_class!r} != {exp_class!r}")
                if name in ("six_leaf_forward", "six_leaf_permuted"):
                    if (set_obj or {}).get("level_widths") != [6, 3, 2, 1]:
                        failures.append(f"{name}[json]: widths {(set_obj or {}).get('level_widths')} != [6,3,2,1]")
                    if (set_obj or {}).get("weakest_entry") != "s6_tested.frobcert":
                        failures.append(f"{name}[json]: weakest_entry {(set_obj or {}).get('weakest_entry')!r}")
                for tok in plain_tokens:
                    if tok not in p_out:
                        failures.append(f"{name}[plain]: missing {tok!r} in stdout={p_out!r}")
                if name == "canonical_only_reserialize":
                    if not reser_out.is_file() or reser_out.read_bytes() != (inputs_dir / "b1.frobcert").read_bytes():
                        failures.append(f"{name}: reserialized output is not byte-identical")

            records.append(rec)
    finally:
        # Always restore permissions on sibling file (never delete files).
        os.chmod(sibling, 0o644)

    # Verify original input files were never mutated.
    for fname, expected_digest in sorted(digests.items()):
        actual_digest = blake3_hex((inputs_dir / fname).read_bytes())
        if actual_digest != expected_digest:
            failures.append(f"immutability: {fname} digest changed {expected_digest} -> {actual_digest}")

    matrix_out.write_text(
        json.dumps(
            {
                "bead": "frob-cert-set-scope-24ghi",
                "related": ["N12-03", "N12-04"],
                "cases_run": len(records),
                "renderings_per_case": 2,
                "failures": failures,
                "records": records,
            },
            indent=2,
            sort_keys=True,
        )
        + "\n",
        encoding="utf-8",
    )
    print(f"matrix_cases={len(records)} renderings={len(records) * 2} failures={len(failures)}")
    if failures:
        for f in failures:
            print(f"FAIL: {f}", file=sys.stderr)
        sys.exit(1)


def cmd_plant(plant_name: str, verify_bin: str, inputs_dir: pathlib.Path):
    if plant_name == "append-empty-to-dup":
        rc, out, err = _run_auditor(verify_bin, inputs_dir, ["--json", "b1.frobcert", "b1.frobcert", "empty.json"])
        doc = json.loads(out) if out.strip() else {}
        if rc == 3 and doc.get("overall") == "reject" and (doc.get("set") or {}).get("rule") == "schema.missing-field":
            print(f"PLANT_CAUGHT {plant_name} exit={rc} rule=schema.missing-field path={(doc.get('set') or {}).get('path')}")
            sys.exit(0)
        print(f"PLANT_MISSED {plant_name} exit={rc} out={out!r} err={err!r}", file=sys.stderr)
        sys.exit(1)
    elif plant_name == "append-empty-to-mismatch":
        rc, out, err = _run_auditor(verify_bin, inputs_dir, ["--json", "b1.frobcert", "b2.frobcert", "empty.json"])
        doc = json.loads(out) if out.strip() else {}
        if rc == 3 and doc.get("overall") == "reject" and (doc.get("set") or {}).get("rule") == "schema.missing-field":
            print(f"PLANT_CAUGHT {plant_name} exit={rc} rule=schema.missing-field path={(doc.get('set') or {}).get('path')}")
            sys.exit(0)
        print(f"PLANT_MISSED {plant_name} exit={rc} out={out!r} err={err!r}", file=sys.stderr)
        sys.exit(1)
    elif plant_name == "canonical-only-with-query":
        rc, out, err = _run_auditor(verify_bin, inputs_dir, ["--canonical-only", "--query", "q_diff.json", "b1.frobcert"])
        if rc == 3 and out.strip() == "" and "--canonical-only" in err and "--query" in err:
            print(f"PLANT_CAUGHT {plant_name} exit={rc} stderr={err.strip()}")
            sys.exit(0)
        print(f"PLANT_MISSED {plant_name} exit={rc} out={out!r} err={err!r}", file=sys.stderr)
        sys.exit(1)
    else:
        print(f"unknown plant {plant_name!r}", file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    action = sys.argv[1]
    if action == "self-check":
        self_check_blake3()
        print("blake3_self_check=ok")
    elif action == "generate":
        cmd_generate(pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3]))
    elif action == "run-matrix":
        cmd_run_matrix(
            sys.argv[2],
            pathlib.Path(sys.argv[3]),
            pathlib.Path(sys.argv[4]),
            pathlib.Path(sys.argv[5]),
            pathlib.Path(sys.argv[6]),
        )
    elif action == "plant":
        cmd_plant(sys.argv[2], sys.argv[3], pathlib.Path(sys.argv[4]))
    else:
        print(f"unknown action {action!r}", file=sys.stderr)
        sys.exit(2)
CERT_SET_SCOPE_HELPER_PY
  fi
}

_resolve_verify_bin() {
  local target_dir="$1"
  if [ -n "${FROB_VERIFY_BIN:-}" ] && [ -x "${FROB_VERIFY_BIN}" ]; then
    printf '%s' "${FROB_VERIFY_BIN}"
    return 0
  fi
  if [ -x "${target_dir}/debug/frob-verify" ]; then
    printf '%s' "${target_dir}/debug/frob-verify"
    return 0
  fi
  if [ -x "${E2E_REPO_ROOT}/target/debug/frob-verify" ]; then
    printf '%s' "${E2E_REPO_ROOT}/target/debug/frob-verify"
    return 0
  fi
  printf '%s' "${target_dir}/debug/frob-verify"
}

_run_main() {
  local init_args=()
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --dry-run)
        export E2E_DRY_RUN=1
        shift
        ;;
      *)
        init_args=("${init_args[@]}" "$1")
        shift
        ;;
    esac
  done

  e2e_init "cert_set_scope" "N12-03" ${init_args[@]+"${init_args[@]}"}

  if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
    printf '[dry-run] bead=N12-03 issue=frob-cert-set-scope-24ghi seed=%s\n' "${E2E_SEED}"
    printf '[dry-run] step 1 (build-auditor): cargo build --offline --config profile.dev.debug=0 -j 1 -p frob-cert --bin frob-verify\n'
    printf '[dry-run] step 2 (generate-fixtures): independent pure-Python BLAKE3 + 6/3/2/1 bundle fixtures\n'
    printf '[dry-run] step 3 (reproduction-matrix): env -i frob-verify in --json and plain renderings (23 cases x 2)\n'
    printf '[dry-run] step 4 (library-tests): cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 -p frob-cert --test schema --test independence_and_cli\n'
    printf '[dry-run] step 5 (verify-immutability): digest invariance + summary artifact\n'
    exit 77
  fi

  frob_disk_preflight "${E2E_WORK_DIR}" "1"

  local target_dir
  target_dir="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-$(frob_target_dir "cert-set-scope")}}"
  mkdir -p "${target_dir}"

  local helper_py="${E2E_WORK_DIR}/cert_set_scope_helper.py"
  local inputs_dir="${E2E_WORK_DIR}/inputs"
  local manifest_json="${E2E_WORK_DIR}/fixtures_manifest.json"
  _write_helper_py "${helper_py}"

  # Isolated early-exit --verify-plants arms (must precede Step 1 so `frob-e2e lint` stays 0
  # and every failed assert's name carries the active plant name; fails closed with exit 2 on
  # launch/build/driver errors so missing executables never count as caught).
  _run_plant_arm() {
    local pname="$1"
    e2e_step "plant-${pname}" "Verify planted scope regression ${pname} is rejected by real frob-verify"
    local verify_bin
    verify_bin="$(_resolve_verify_bin "${target_dir}")"
    if [ ! -x "${verify_bin}" ]; then
      e2e_cmd --name "${pname}:build_frob_verify" --expect-exit "0" -- \
        env "CARGO_TARGET_DIR=${target_dir}" \
        cargo build --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline --config profile.dev.debug=0 -j 1 -p frob-cert --bin frob-verify || true
      verify_bin="$(_resolve_verify_bin "${target_dir}")"
    fi
    if [ ! -x "${verify_bin}" ]; then
      e2e_assert_eq "harness_driver_execution_error" "missing_binary:${verify_bin}" "executable_frob_verify"
      exit 2
    fi
    if ! python3 -B "${helper_py}" generate "${inputs_dir}" "${manifest_json}" >/dev/null 2>&1; then
      e2e_assert_eq "harness_driver_execution_error" "fixture_generation_failed" "generated_fixtures"
      exit 2
    fi
    local plant_rc=0
    e2e_cmd --name "${pname}:check_auditor" --expect-exit "0,1" -- \
      python3 -B "${helper_py}" plant "${pname}" "${verify_bin}" "${inputs_dir}" || plant_rc=$?
    if [ "${plant_rc}" -eq 0 ] && [ "${E2E_LAST_EXIT}" = "0" ] && grep -Fq "PLANT_CAUGHT ${pname}" "${E2E_LAST_STDOUT}"; then
      # Authentic rejection by frob-verify: record a failing assert bearing the plant name
      # so lib.sh's EXIT trap exits 1 (plant caught by --verify-plants).
      e2e_assert_eq "${pname}:auditor_rejected_plant" "rejected:${pname}" "accepted"
      exit 0
    fi
    if [ "${E2E_LAST_EXIT}" = "1" ] && grep -Fq "PLANT_MISSED ${pname}" "${E2E_LAST_STDERR}"; then
      # Auditor erroneously accepted the planted defect: exit 0 so --verify-plants flags an uncaught plant.
      e2e_assert_eq "${pname}:auditor_missed_plant" "accepted" "accepted"
      exit 0
    fi
    e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "plant_caught_diagnostic"
    exit 2
  }

  if e2e_plant "append-empty-to-dup"; then
    _run_plant_arm "append-empty-to-dup"
  fi
  if e2e_plant "append-empty-to-mismatch"; then
    _run_plant_arm "append-empty-to-mismatch"
  fi
  if e2e_plant "canonical-only-with-query"; then
    _run_plant_arm "canonical-only-with-query"
  fi

  # ---------------------------------------------------------------------------
  # Step 1: Build standalone std-only frob-verify binary via cargo/RCH + E0
  # ---------------------------------------------------------------------------
  e2e_step "build-auditor" "Build standalone std-only frob-verify binary via cargo/RCH"
  local verify_bin
  verify_bin="$(_resolve_verify_bin "${target_dir}")"
  if [ ! -x "${verify_bin}" ]; then
    e2e_cmd --name "cargo_build_frob_verify" --expect-exit "0" -- \
      env "CARGO_TARGET_DIR=${target_dir}" \
      cargo build --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline --config profile.dev.debug=0 -j 1 -p frob-cert --bin frob-verify
    verify_bin="$(_resolve_verify_bin "${target_dir}")"
  fi
  e2e_assert_file "frob_verify_binary_exists" "${verify_bin}"

  # ---------------------------------------------------------------------------
  # Step 2: Generate isolated fixtures with independent pure-Python BLAKE3 oracle
  # ---------------------------------------------------------------------------
  e2e_step "generate-fixtures" "Generate isolated frob.cert/1 bundle-set and offered-query fixtures"
  e2e_cmd --name "generate_isolated_fixtures" --expect-exit "0" -- \
    python3 -B "${helper_py}" generate "${inputs_dir}" "${manifest_json}"
  e2e_assert_file "fixtures_manifest_exists" "${manifest_json}"

  # ---------------------------------------------------------------------------
  # Step 3: Run full CLI reproduction matrix in BOTH --json and plain renderings
  # ---------------------------------------------------------------------------
  e2e_step "reproduction-matrix" "Run env -i frob-verify reproduction matrix in both --json and plain modes"
  local matrix_json="${E2E_ARTIFACTS_DIR}/cert_set_scope_matrix.json"
  e2e_cmd --name "run_cli_reproduction_matrix" --expect-exit "0" -- \
    python3 -B "${helper_py}" run-matrix "${verify_bin}" "${inputs_dir}" "${manifest_json}" "${E2E_WORK_DIR}" "${matrix_json}"
  e2e_assert_file "matrix_evidence_json" "${matrix_json}"

  # ---------------------------------------------------------------------------
  # Step 4: Run library & CLI integration tests at their respective scopes
  # ---------------------------------------------------------------------------
  e2e_step "library-tests" "Run frob-cert library and CLI integration test suites"
  e2e_cmd --name "cargo_test_frob_cert_schema_and_cli" --expect-exit "0" -- \
    env "CARGO_TARGET_DIR=${target_dir}" \
    cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 -p frob-cert --test schema --test independence_and_cli

  # ---------------------------------------------------------------------------
  # Step 5: Summary metrics & artifact
  # ---------------------------------------------------------------------------
  e2e_step "verify-immutability" "Record bounded CLI E2E summary metrics and evidence"
  local cases_run="0"
  cases_run="$(python3 -B - "${matrix_json}" <<'PY'
import json, pathlib, sys
doc = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
print(doc["cases_run"])
PY
)"
  e2e_metric "matrix_cases_run" "${cases_run}" "cases" ">=" "20"
  e2e_metric "renderings_verified" "$((cases_run * 2))" "runs" ">=" "40"

  local summary_json="${E2E_ARTIFACTS_DIR}/cert_set_scope_summary.json"
  python3 -B - "${matrix_json}" "${manifest_json}" "${summary_json}" <<'PY'
import json, pathlib, sys
matrix = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
manifest = json.loads(pathlib.Path(sys.argv[2]).read_text(encoding="utf-8"))
summary = {
    "bead": "frob-cert-set-scope-24ghi",
    "related": ["N12-03", "N12-04"],
    "cases_run": matrix["cases_run"],
    "renderings_verified": matrix["cases_run"] * 2,
    "failures": len(matrix["failures"]),
    "six_root": manifest["six_root"],
    "six_widths": manifest["six_widths"],
    "pair_root": manifest["pair_root"],
    "b1_root": manifest["b1_root"],
}
pathlib.Path(sys.argv[3]).write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
  e2e_assert_file "summary_evidence_json" "${summary_json}"
  printf 'summary: issue=frob-cert-set-scope-24ghi cases=%s renderings=%s failures=0\n' \
    "${cases_run}" "$((cases_run * 2))"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  _run_main "$@"
fi
