#!/usr/bin/env python3
"""PILOT-SKEL-02 (N14a-23): Exact rational oracle for the limb port interface.

Standalone exact-rational script outside the Cargo workspace (zero product code):
  - Re-derives KA-264 (identity fixture diag(0, 1, 1, 1, 1, 1)), Case A (1-link
    planar limb, m = 2 kg, L = 1/2 m), and Case B (2-link planar limb, L1 = 2/5 m,
    m1 = 1 kg, L2 = 3/10 m, m2 = 1 kg, q1 = 0, q2 = 1/4 turn, plus bias at
    tau2 = 1 N*m) by TWO independent mathematical routes:
      Route 1: articulated-body backward recursion (I - I s (s^T I s)^-1 s^T I,
               spatial transform X^T I X).
      Route 2: full Newton-Euler equations solving directly for joint accelerations
               under the six unit spatial port accelerations and tau2 = 1 N*m.
  - Verifies symmetry, exact pivoted LDL^T positive semidefiniteness (no negative
    pivots), exact rank (5, 2, 3 — never definite rank 6), and root-joint null
    vector I_port * s1 == 0.
  - Negative control (`--plant omit-reduction`): omits Case A Route 1's joint
    reduction, producing unreduced rank-3 inertia with (wz, wz) = 1/2 != 0; the
    comparison with Route 2 must catch it and exit 2.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import platform
import struct
import sys
from fractions import Fraction
from pathlib import Path
from typing import Any

PILOT_ID = "PILOT-SKEL-02"
BEAD_ID = "N14a-23"
KILL_GATE = "KILL-SKEL-PORT"
PROTOCOL_REL = "docs/pilots/skel-limb-port.md"

AXIS_NAMES = ("wx", "wy", "wz", "vx", "vy", "vz")
S_X = [Fraction(1), Fraction(0), Fraction(0), Fraction(0), Fraction(0), Fraction(0)]
S_Z = [Fraction(0), Fraction(0), Fraction(1), Fraction(0), Fraction(0), Fraction(0)]


_B3_IV = (
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A,
    0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
)
_B3_PERM = (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)
_B3_M32 = 0xFFFFFFFF


def _b3_rotr(x: int, n: int) -> int:
    return ((x >> n) | ((x << (32 - n)) & _B3_M32)) & _B3_M32


def _b3_g(s: list[int], a: int, b: int, c: int, d: int, mx: int, my: int) -> None:
    s[a] = (s[a] + s[b] + mx) & _B3_M32
    s[d] = _b3_rotr(s[d] ^ s[a], 16)
    s[c] = (s[c] + s[d]) & _B3_M32
    s[b] = _b3_rotr(s[b] ^ s[c], 12)
    s[a] = (s[a] + s[b] + my) & _B3_M32
    s[d] = _b3_rotr(s[d] ^ s[a], 8)
    s[c] = (s[c] + s[d]) & _B3_M32
    s[b] = _b3_rotr(s[b] ^ s[c], 7)


def _b3_compress(cv: list[int], block: bytes, counter: int, block_len: int, flags: int) -> list[int]:
    m = list(struct.unpack("<16I", block))
    s = list(cv) + list(_B3_IV[:4]) + [counter & _B3_M32, (counter >> 32) & _B3_M32, block_len, flags]
    for r in range(7):
        _b3_g(s, 0, 4, 8, 12, m[0], m[1])
        _b3_g(s, 1, 5, 9, 13, m[2], m[3])
        _b3_g(s, 2, 6, 10, 14, m[4], m[5])
        _b3_g(s, 3, 7, 11, 15, m[6], m[7])
        _b3_g(s, 0, 5, 10, 15, m[8], m[9])
        _b3_g(s, 1, 6, 11, 12, m[10], m[11])
        _b3_g(s, 2, 7, 8, 13, m[12], m[13])
        _b3_g(s, 3, 4, 9, 14, m[14], m[15])
        if r < 6:
            m = [m[i] for i in _B3_PERM]
    for i in range(8):
        s[i] ^= s[i + 8]
        s[i + 8] ^= cv[i]
    return s


def compute_blake3_hex(path: Path) -> str:
    """Pure-Python standard BLAKE3 (256-bit hex) with zero external binary dependencies."""
    data = path.read_bytes()
    chunks = [data[i : i + 1024] for i in range(0, len(data), 1024)] or [b""]

    def compress_chunk(chunk: bytes, idx: int, is_root: bool) -> list[int]:
        cv = list(_B3_IV)
        if not chunk:
            return _b3_compress(cv, b"\x00" * 64, idx, 0, 1 | 2 | (8 if is_root else 0))[:8]
        nblocks = (len(chunk) + 63) // 64
        for bi in range(nblocks):
            blk = chunk[bi * 64 : (bi + 1) * 64]
            fl = (1 if bi == 0 else 0) | (2 if bi == nblocks - 1 else 0)
            if is_root and bi == nblocks - 1:
                fl |= 8
            cv = _b3_compress(cv, blk.ljust(64, b"\x00"), idx, len(blk), fl)[:8]
        return cv

    def parent_cv(left: list[int], right: list[int], is_root: bool) -> list[int]:
        blk = struct.pack("<8I8I", *left, *right)
        return _b3_compress(list(_B3_IV), blk, 0, 64, 4 | (8 if is_root else 0))[:8]

    if len(chunks) == 1:
        return struct.pack("<8I", *compress_chunk(chunks[0], 0, True)).hex()

    stack: list[list[int]] = []
    for idx, ch in enumerate(chunks):
        cv = compress_chunk(ch, idx, False)
        total = idx + 1
        while (total & 1) == 0 and idx + 1 < len(chunks):
            cv = parent_cv(stack.pop(), cv, False)
            total >>= 1
        stack.append(cv)
    while len(stack) > 2:
        right = stack.pop()
        left = stack.pop()
        stack.append(parent_cv(left, right, False))
    return struct.pack("<8I", *parent_cv(stack[0], stack[1], True)).hex()


def fstr(x: Fraction) -> str:
    return str(x)


def mat_to_str(m: list[list[Fraction]]) -> list[list[str]]:
    return [[fstr(x) for x in row] for row in m]


def vec_to_str(v: list[Fraction]) -> list[str]:
    return [fstr(x) for x in v]


def mat_digest(m: list[list[Fraction]]) -> str:
    payload = json.dumps(mat_to_str(m), separators=(",", ":")).encode("ascii")
    return "sha256:" + hashlib.sha256(payload).hexdigest()


def zeros(r: int, c: int) -> list[list[Fraction]]:
    return [[Fraction(0) for _ in range(c)] for _ in range(r)]


def matmul(a: list[list[Fraction]], b: list[list[Fraction]]) -> list[list[Fraction]]:
    r, k, c = len(a), len(b), len(b[0])
    return [[sum((a[i][m] * b[m][j] for m in range(k)), Fraction(0)) for j in range(c)] for i in range(r)]


def matvec(a: list[list[Fraction]], v: list[Fraction]) -> list[Fraction]:
    return [sum((a[i][j] * v[j] for j in range(len(v))), Fraction(0)) for i in range(len(a))]


def dot(u: list[Fraction], v: list[Fraction]) -> Fraction:
    return sum((a * b for a, b in zip(u, v)), Fraction(0))


def transpose(a: list[list[Fraction]]) -> list[list[Fraction]]:
    return [[a[i][j] for i in range(len(a))] for j in range(len(a[0]))]


def add_mat(a: list[list[Fraction]], b: list[list[Fraction]]) -> list[list[Fraction]]:
    return [[a[i][j] + b[i][j] for j in range(len(a[0]))] for i in range(len(a))]


def cross3(a: list[Fraction], b: list[Fraction]) -> list[Fraction]:
    return [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]


def skew3(c: list[Fraction]) -> list[list[Fraction]]:
    return [
        [Fraction(0), -c[2], c[1]],
        [c[2], Fraction(0), -c[0]],
        [-c[1], c[0], Fraction(0)],
    ]


def point_mass_spatial_inertia(m: Fraction, c: list[Fraction]) -> list[list[Fraction]]:
    """I = [[m * c_hat^T * c_hat, m * c_hat], [m * c_hat^T, m * I_3]]."""
    ch = skew3(c)
    cht = transpose(ch)
    tl = matmul(cht, ch)
    mat = zeros(6, 6)
    for i in range(3):
        for j in range(3):
            mat[i][j] = m * tl[i][j]
            mat[i][3 + j] = m * ch[i][j]
            mat[3 + i][j] = m * cht[i][j]
            mat[3 + i][3 + j] = m if i == j else Fraction(0)
    return mat


def motion_xform_from_parent(r_parent_to_child: list[Fraction]) -> list[list[Fraction]]:
    """X_{child <- parent}: (w_c, v_c) = (w_p, v_p + w_p x r) = (w_p, v_p - r_hat * w_p)."""
    rh = skew3(r_parent_to_child)
    x = zeros(6, 6)
    for i in range(3):
        x[i][i] = Fraction(1)
        x[3 + i][3 + i] = Fraction(1)
        for j in range(3):
            x[3 + i][j] = -rh[i][j]
    return x


def reduce_joint(
    inertia: list[list[Fraction]],
    bias: list[Fraction],
    s: list[Fraction],
    tau: Fraction,
) -> tuple[list[list[Fraction]], list[Fraction], Fraction]:
    """Single revolute joint elimination: I^a = I - (I s)(I s)^T / D, p^a = p + (I s / D)(tau - s^T p)."""
    is_vec = matvec(inertia, s)
    d_piv = dot(s, is_vec)
    if d_piv == 0:
        raise RuntimeError("degenerate joint inertia pivot D == 0")
    i_a = [[inertia[i][j] - (is_vec[i] * is_vec[j]) / d_piv for j in range(6)] for i in range(6)]
    p_a = [bias[i] + is_vec[i] * (tau - dot(s, bias)) / d_piv for i in range(6)]
    return i_a, p_a, d_piv


def exact_pivoted_ldlt(mat: list[list[Fraction]]) -> dict[str, Any]:
    """Exact rational diagonally-pivoted LDL^T verifying symmetry, PSD, pivots, and rank."""
    n = len(mat)
    symmetric = all(mat[i][j] == mat[j][i] for i in range(n) for j in range(n))
    if not symmetric:
        return {
            "symmetric": False,
            "psd": False,
            "rank": -1,
            "pivots": [],
            "smallest_pivot": None,
            "perm": list(range(n)),
        }

    a = [row[:] for row in mat]
    perm = list(range(n))
    l_mat = [[Fraction(1 if i == j else 0) for j in range(n)] for i in range(n)]
    d_vec = [Fraction(0)] * n
    psd = True

    for k in range(n):
        piv_idx = max(range(k, n), key=lambda i: a[i][i])
        if a[piv_idx][piv_idx] < 0:
            psd = False
            break
        if a[piv_idx][piv_idx] == 0:
            # Remaining block must be identically zero for PSD
            for i in range(k, n):
                for j in range(k, n):
                    if a[i][j] != 0:
                        psd = False
            break
        if piv_idx != k:
            a[k], a[piv_idx] = a[piv_idx], a[k]
            for i in range(n):
                a[i][k], a[i][piv_idx] = a[i][piv_idx], a[i][k]
            perm[k], perm[piv_idx] = perm[piv_idx], perm[k]
            for j in range(k):
                l_mat[k][j], l_mat[piv_idx][j] = l_mat[piv_idx][j], l_mat[k][j]
        piv = a[k][k]
        d_vec[k] = piv
        for i in range(k + 1, n):
            l_mat[i][k] = a[i][k] / piv
        for i in range(k + 1, n):
            for j in range(k + 1, n):
                a[i][j] -= l_mat[i][k] * l_mat[j][k] * piv

    if psd:
        ld = [[l_mat[i][j] * d_vec[j] for j in range(n)] for i in range(n)]
        rebuilt = matmul(ld, transpose(l_mat))
        pmp = [[mat[perm[i]][perm[j]] for j in range(n)] for i in range(n)]
        if rebuilt != pmp:
            raise RuntimeError("exact LDL^T reconstruction mismatch")

    rank = sum(1 for x in d_vec if x > 0) if psd else -1
    smallest = min(d_vec) if d_vec else Fraction(0)
    return {
        "symmetric": True,
        "psd": psd,
        "rank": rank,
        "pivots": [fstr(x) for x in d_vec],
        "smallest_pivot": fstr(smallest),
        "perm": [AXIS_NAMES[i] for i in perm],
    }


def compare_matrices(
    m1: list[list[Fraction]], m2: list[list[Fraction]]
) -> tuple[int, dict[str, Any] | None]:
    diffs = 0
    first_diff: dict[str, Any] | None = None
    for i in range(6):
        for j in range(6):
            if m1[i][j] != m2[i][j]:
                diffs += 1
                if first_diff is None:
                    first_diff = {
                        "row": i,
                        "col": j,
                        "axes": [AXIS_NAMES[i], AXIS_NAMES[j]],
                        "route1": fstr(m1[i][j]),
                        "route2": fstr(m2[i][j]),
                        "sheet_path": PROTOCOL_REL,
                    }
    return diffs, first_diff


def compare_vectors(
    v1: list[Fraction], v2: list[Fraction]
) -> tuple[int, dict[str, Any] | None]:
    diffs = 0
    first_diff: dict[str, Any] | None = None
    for i in range(6):
        if v1[i] != v2[i]:
            diffs += 1
            if first_diff is None:
                first_diff = {
                    "index": i,
                    "axis": AXIS_NAMES[i],
                    "route1": fstr(v1[i]),
                    "route2": fstr(v2[i]),
                    "sheet_path": PROTOCOL_REL,
                }
    return diffs, first_diff


def solve_ka_264() -> dict[str, Any]:
    """KA-264: identity body I_6 on revolute joint s_x => diag(0, 1, 1, 1, 1, 1), rank 5."""
    i_body = [[Fraction(1 if i == j else 0) for j in range(6)] for i in range(6)]
    r1, _, d_piv = reduce_joint(i_body, [Fraction(0)] * 6, S_X, Fraction(0))

    # Route 2: direct equations for unit inertia I_6 with free alpha_x + ddq = 0 => ddq = -alpha_x
    r2 = zeros(6, 6)
    for col in range(6):
        a = [Fraction(1 if i == col else 0) for i in range(6)]
        ddq = -a[0]
        a_body = [a[0] + ddq, a[1], a[2], a[3], a[4], a[5]]
        for row in range(6):
            r2[row][col] = a_body[row]

    diff_count, first_diff = compare_matrices(r1, r2)
    ldlt1 = exact_pivoted_ldlt(r1)
    ldlt2 = exact_pivoted_ldlt(r2)
    null_ok = all(x == 0 for x in matvec(r1, S_X)) and all(x == 0 for x in matvec(r2, S_X))
    expected_diag = [Fraction(0), Fraction(1), Fraction(1), Fraction(1), Fraction(1), Fraction(1)]
    diag_ok = all(r1[i][i] == expected_diag[i] for i in range(6)) and all(
        r1[i][j] == 0 for i in range(6) for j in range(6) if i != j
    )
    return {
        "case_id": "KA_264_identity",
        "expected_rank": 5,
        "pivot_d": fstr(d_piv),
        "route1_matrix": mat_to_str(r1),
        "route2_matrix": mat_to_str(r2),
        "route1_digest": mat_digest(r1),
        "route2_digest": mat_digest(r2),
        "entry_diff_count": diff_count,
        "first_diff": first_diff,
        "route1_ldlt": ldlt1,
        "route2_ldlt": ldlt2,
        "null_vector_zero": null_ok,
        "matches_expected": diag_ok and diff_count == 0 and ldlt1["rank"] == 5 and null_ok,
    }


def solve_case_a(plant: str) -> dict[str, Any]:
    """Case A: 1-link planar limb (m = 2 kg, L = 1/2 m) about z at port."""
    m = Fraction(2)
    length = Fraction(1, 2)
    r_pos = [length, Fraction(0), Fraction(0)]

    # Route 1: articulated-body recursion (or planted unreduced inertia when plant == "omit-reduction")
    i_raw = point_mass_spatial_inertia(m, r_pos)
    if plant == "omit-reduction":
        r1 = i_raw
        d_piv = dot(S_Z, matvec(i_raw, S_Z))
    else:
        r1, _, d_piv = reduce_joint(i_raw, [Fraction(0)] * 6, S_Z, Fraction(0))

    # Route 2: independent Newton-Euler equations for point mass m at (L, 0, 0) with free z-joint
    z_hat = [Fraction(0), Fraction(0), Fraction(1)]
    u_j = cross3(z_hat, r_pos)  # (0, L, 0)
    r2 = zeros(6, 6)
    for col in range(6):
        e = [Fraction(1 if i == col else 0) for i in range(6)]
        alpha, a0 = e[:3], e[3:]
        b_acc = [a0[i] + cross3(alpha, r_pos)[i] for i in range(3)]
        # Joint equation: z . (r_pos x m*(b_acc + ddq*u_j)) = 0
        lhs = m * dot(z_hat, cross3(r_pos, u_j))
        rhs = -m * dot(z_hat, cross3(r_pos, b_acc))
        ddq = rhs / lhs
        a_m = [b_acc[i] + ddq * u_j[i] for i in range(3)]
        force = [m * x for x in a_m]
        torque = cross3(r_pos, force)
        wrench = torque + force
        for row in range(6):
            r2[row][col] = wrench[row]

    diff_count, first_diff = compare_matrices(r1, r2)
    ldlt1 = exact_pivoted_ldlt(r1)
    ldlt2 = exact_pivoted_ldlt(r2)
    null1 = all(x == 0 for x in matvec(r1, S_Z))
    null2 = all(x == 0 for x in matvec(r2, S_Z))

    expected = zeros(6, 6)
    expected[1][1] = m * length * length  # 1/2
    expected[1][5] = -m * length          # -1
    expected[5][1] = -m * length          # -1
    expected[3][3] = m                    # 2
    expected[5][5] = m                    # 2
    matches_expected = (r1 == expected) and (r2 == expected) and (ldlt1["rank"] == 2) and null1 and null2

    return {
        "case_id": "Case_A_one_link",
        "params": {"m_kg": fstr(m), "L_m": fstr(length)},
        "plant": plant,
        "expected_rank": 2,
        "pivot_d": fstr(d_piv),
        "i_raw_matrix": mat_to_str(i_raw),
        "route1_matrix": mat_to_str(r1),
        "route2_matrix": mat_to_str(r2),
        "route1_digest": mat_digest(r1),
        "route2_digest": mat_digest(r2),
        "entry_diff_count": diff_count,
        "first_diff": first_diff,
        "route1_ldlt": ldlt1,
        "route2_ldlt": ldlt2,
        "route1_null_vector_zero": null1,
        "route2_null_vector_zero": null2,
        "matches_expected": matches_expected,
    }


def solve_case_b() -> dict[str, Any]:
    """Case B: planar 2-link limb (L1=2/5, m1=1, L2=3/10, m2=1, q1=0, q2=1/4 turn) + bias tau2=1."""
    l1 = Fraction(2, 5)
    m1 = Fraction(1)
    l2 = Fraction(3, 10)
    m2 = Fraction(1)
    tau2_bias = Fraction(1)

    # Route 1: articulated-body backward recursion (recording every intermediate matrix)
    i2 = point_mass_spatial_inertia(m2, [Fraction(0), l2, Fraction(0)])
    i2_a, p2_a, d2 = reduce_joint(i2, [Fraction(0)] * 6, S_Z, tau2_bias)
    x21 = motion_xform_from_parent([l1, Fraction(0), Fraction(0)])
    i2_port = matmul(transpose(x21), matmul(i2_a, x21))
    p2_port = matvec(transpose(x21), p2_a)

    i1 = point_mass_spatial_inertia(m1, [l1, Fraction(0), Fraction(0)])
    i1_tot = add_mat(i1, i2_port)
    r1, bias1, d1 = reduce_joint(i1_tot, p2_port, S_Z, Fraction(0))

    # Route 2: independent 2-DOF full Newton-Euler equations in port frame
    r1_pos = [l1, Fraction(0), Fraction(0)]
    r2_pos = [l1, l2, Fraction(0)]
    r12 = [r2_pos[i] - r1_pos[i] for i in range(3)]
    z_hat = [Fraction(0), Fraction(0), Fraction(1)]
    u1_1 = cross3(z_hat, r1_pos)
    u2_1 = cross3(z_hat, r2_pos)
    u2_2 = cross3(z_hat, r12)

    a11 = m1 * dot(z_hat, cross3(r1_pos, u1_1)) + m2 * dot(z_hat, cross3(r2_pos, u2_1))
    a12 = m2 * dot(z_hat, cross3(r2_pos, u2_2))
    a21 = m2 * dot(z_hat, cross3(r12, u2_1))
    a22 = m2 * dot(z_hat, cross3(r12, u2_2))
    det = a11 * a22 - a12 * a21
    if det == 0:
        raise RuntimeError("singular 2-DOF joint mass matrix")

    def solve_route2(
        a_port: list[Fraction], tau1: Fraction, tau2: Fraction
    ) -> tuple[list[Fraction], Fraction, Fraction, list[Fraction], list[Fraction]]:
        alpha, a0 = a_port[:3], a_port[3:]
        b1 = [a0[i] + cross3(alpha, r1_pos)[i] for i in range(3)]
        b2 = [a0[i] + cross3(alpha, r2_pos)[i] for i in range(3)]
        rhs1 = tau1 - m1 * dot(z_hat, cross3(r1_pos, b1)) - m2 * dot(z_hat, cross3(r2_pos, b2))
        rhs2 = tau2 - m2 * dot(z_hat, cross3(r12, b2))
        ddq1 = (rhs1 * a22 - a12 * rhs2) / det
        ddq2 = (a11 * rhs2 - rhs1 * a21) / det
        am1 = [b1[i] + ddq1 * u1_1[i] for i in range(3)]
        am2 = [b2[i] + ddq1 * u2_1[i] + ddq2 * u2_2[i] for i in range(3)]
        f1 = [m1 * x for x in am1]
        f2 = [m2 * x for x in am2]
        f_port = [f1[i] + f2[i] for i in range(3)]
        t_port = [cross3(r1_pos, f1)[i] + cross3(r2_pos, f2)[i] for i in range(3)]
        return t_port + f_port, ddq1, ddq2, am1, am2

    r2 = zeros(6, 6)
    for col in range(6):
        e = [Fraction(1 if i == col else 0) for i in range(6)]
        wrench, _, _, _, _ = solve_route2(e, Fraction(0), Fraction(0))
        for row in range(6):
            r2[row][col] = wrench[row]

    bias2, ddq1_b, ddq2_b, am1_b, am2_b = solve_route2([Fraction(0)] * 6, Fraction(0), tau2_bias)

    diff_count, first_diff = compare_matrices(r1, r2)
    bias_diff_count, bias_first_diff = compare_vectors(bias1, bias2)
    ldlt1 = exact_pivoted_ldlt(r1)
    ldlt2 = exact_pivoted_ldlt(r2)
    null1 = all(x == 0 for x in matvec(r1, S_Z))
    null2 = all(x == 0 for x in matvec(r2, S_Z))

    # Expected exact packet and bias frozen in docs/pilots/skel-limb-port.md:
    expected = zeros(6, 6)
    expected[0][0] = Fraction(9, 100)
    expected[0][1] = Fraction(-3, 25)
    expected[1][0] = Fraction(-3, 25)
    expected[0][5] = Fraction(3, 10)
    expected[5][0] = Fraction(3, 10)
    expected[1][1] = Fraction(8, 25)
    expected[1][5] = Fraction(-4, 5)
    expected[5][1] = Fraction(-4, 5)
    expected[3][3] = Fraction(1)
    expected[5][5] = Fraction(2)
    expected_bias = [Fraction(0), Fraction(0), Fraction(0), Fraction(-10, 3), Fraction(-5, 2), Fraction(0)]

    matches_expected = (
        r1 == expected
        and r2 == expected
        and bias1 == expected_bias
        and bias2 == expected_bias
        and d2 == Fraction(9, 100)
        and d1 == Fraction(8, 25)
        and ldlt1["rank"] == 3
        and ldlt2["rank"] == 3
        and null1
        and null2
    )

    return {
        "case_id": "Case_B_two_link",
        "params": {
            "L1_m": fstr(l1),
            "m1_kg": fstr(m1),
            "L2_m": fstr(l2),
            "m2_kg": fstr(m2),
            "q1_turns": "0",
            "q2_turns": "1/4",
            "tau2_bias_nm": fstr(tau2_bias),
        },
        "expected_rank": 3,
        "pivot_d2": fstr(d2),
        "pivot_d1": fstr(d1),
        "intermediates": {
            "I2": mat_to_str(i2),
            "I2_a": mat_to_str(i2_a),
            "X21": mat_to_str(x21),
            "I2_port": mat_to_str(i2_port),
            "I1": mat_to_str(i1),
            "I1_tot": mat_to_str(i1_tot),
            "p2_a": vec_to_str(p2_a),
            "p2_port": vec_to_str(p2_port),
        },
        "route1_matrix": mat_to_str(r1),
        "route2_matrix": mat_to_str(r2),
        "route1_digest": mat_digest(r1),
        "route2_digest": mat_digest(r2),
        "entry_diff_count": diff_count,
        "first_diff": first_diff,
        "route1_ldlt": ldlt1,
        "route2_ldlt": ldlt2,
        "route1_null_vector_zero": null1,
        "route2_null_vector_zero": null2,
        "bias_route1": vec_to_str(bias1),
        "bias_route2": vec_to_str(bias2),
        "bias_diff_count": bias_diff_count,
        "bias_first_diff": bias_first_diff,
        "route2_bias_kinematics": {
            "ddq1_rad_s2": fstr(ddq1_b),
            "ddq2_rad_s2": fstr(ddq2_b),
            "ddq1_plus_ddq2_rad_s2": fstr(ddq1_b + ddq2_b),
            "am1_m_s2": vec_to_str(am1_b),
            "am2_m_s2": vec_to_str(am2_b),
        },
        "matches_expected": matches_expected,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Run PILOT-SKEL-02 (N14a-23) limb-port exact oracle.")
    parser.add_argument(
        "--plant",
        choices=["none", "omit-reduction"],
        default="none",
        help="Optional negative-control plant (omit-reduction skips Case A joint reduction)",
    )
    parser.add_argument("--out", type=Path, required=True, help="Output canonical JSON receipt path")
    parser.add_argument("--ndjson", type=Path, default=None, help="Optional NDJSON per-case log path")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parents[2]
    protocol_path = repo_root / PROTOCOL_REL
    protocol_blake3 = compute_blake3_hex(protocol_path)
    script_blake3 = compute_blake3_hex(Path(__file__).resolve())

    ka264 = solve_ka_264()
    case_a = solve_case_a(args.plant)
    case_b = solve_case_b()

    # Counted falsifier (Round-4 note 1):
    #   any non-zero entry-wise difference between the two routes (0 differing entries required),
    #   or a definite matrix (rank 6) from either route, or bias mismatch / non-PSD / non-null root screw.
    violations: list[dict[str, Any]] = []
    for name, c in [("KA_264", ka264), ("Case_A", case_a), ("Case_B", case_b)]:
        if c["entry_diff_count"] > 0:
            violations.append(
                {
                    "case_id": c["case_id"],
                    "reason": "route-entry-mismatch",
                    "entry_diff_count": c["entry_diff_count"],
                    "first_diff": c["first_diff"],
                }
            )
        for rname, ldlt in [("route1", c["route1_ldlt"]), ("route2", c["route2_ldlt"])]:
            if not ldlt["psd"]:
                violations.append({"case_id": c["case_id"], "reason": f"{rname}-not-psd"})
            if ldlt["rank"] == 6:
                violations.append({"case_id": c["case_id"], "reason": f"{rname}-definite-rank-6"})
            if ldlt["rank"] != c["expected_rank"]:
                violations.append(
                    {
                        "case_id": c["case_id"],
                        "reason": f"{rname}-rank-mismatch",
                        "observed_rank": ldlt["rank"],
                        "expected_rank": c["expected_rank"],
                    }
                )
    if case_b["bias_diff_count"] > 0:
        violations.append(
            {
                "case_id": case_b["case_id"],
                "reason": "bias-mismatch",
                "bias_diff_count": case_b["bias_diff_count"],
                "first_diff": case_b["bias_first_diff"],
            }
        )
    if not case_a["route1_null_vector_zero"] or not case_a["route2_null_vector_zero"]:
        violations.append({"case_id": case_a["case_id"], "reason": "null-vector-nonzero"})
    if not case_b["route1_null_vector_zero"] or not case_b["route2_null_vector_zero"]:
        violations.append({"case_id": case_b["case_id"], "reason": "null-vector-nonzero"})

    falsifier_holds = len(violations) > 0
    total_entry_diffs = (
        ka264["entry_diff_count"] + case_a["entry_diff_count"] + case_b["entry_diff_count"]
    )

    ndjson_events: list[dict[str, Any]] = []
    for c in (ka264, case_a, case_b):
        ndjson_events.append(
            {
                "event": "case",
                "pilot_id": PILOT_ID,
                "bead": BEAD_ID,
                "gate": KILL_GATE,
                "plant": args.plant,
                "case_id": c["case_id"],
                "route1_digest": c["route1_digest"],
                "route2_digest": c["route2_digest"],
                "entry_diff_count": c["entry_diff_count"],
                "smallest_pivot_route1": c["route1_ldlt"]["smallest_pivot"],
                "smallest_pivot_route2": c["route2_ldlt"]["smallest_pivot"],
                "rank_route1": c["route1_ldlt"]["rank"],
                "rank_route2": c["route2_ldlt"]["rank"],
                "expected_rank": c["expected_rank"],
                "bias_diff_count": c.get("bias_diff_count", 0),
                "first_diff": c["first_diff"],
            }
        )

    summary_event = {
        "event": "summary",
        "pilot_id": PILOT_ID,
        "bead": BEAD_ID,
        "gate": KILL_GATE,
        "plant": args.plant,
        "protocol_blake3": f"blake3:{protocol_blake3}",
        "script_blake3": f"blake3:{script_blake3}",
        "total_entry_diffs": total_entry_diffs,
        "case_a_rank": case_a["route1_ldlt"]["rank"],
        "case_b_rank": case_b["route1_ldlt"]["rank"],
        "case_b_bias_diff_count": case_b["bias_diff_count"],
        "falsifier_holds": falsifier_holds,
        "verdict": "falsifier-holds" if falsifier_holds else "falsifier-rejected",
    }
    ndjson_events.append(summary_event)

    receipt = {
        "schema": "frob.pilot.receipt/1",
        "pilot_id": PILOT_ID,
        "bead": BEAD_ID,
        "kill_gate": KILL_GATE,
        "protocol_path": PROTOCOL_REL,
        "protocol_blake3": f"blake3:{protocol_blake3}",
        "script_path": "tools/oracle/limb_port_exact.py",
        "script_blake3": f"blake3:{script_blake3}",
        "plant": args.plant,
        "tool": {
            "python": platform.python_version(),
            "arithmetic": "exact-fractions.Fraction",
        },
        "ka_264": ka264,
        "case_a": case_a,
        "case_b": case_b,
        "total_entry_diffs": total_entry_diffs,
        "falsifier_violations": violations,
        "falsifier_holds": falsifier_holds,
        "verdict": "falsifier-holds" if falsifier_holds else "falsifier-rejected",
        "ndjson_log": ndjson_events,
        "limits": [
            "Planar 1-link and 2-link point-mass limbs only (no spatial 3D non-planar links or intrinsic link rotational inertia).",
            "Gravity off and zero joint velocities (Coriolis/centrifugal bias terms covered in N14a-22 recursion tests).",
            "Exact rational arithmetic only (floating-point rounding and conditioning of dense vs tree-operator solves not measured).",
            "No production workspace code (LimbPortPacket type, reference recursion, and tree-operator route deferred to N14a-22 and BD-385).",
        ],
    }

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(receipt, sort_keys=True, indent=2) + "\n", encoding="utf-8")

    if args.ndjson is not None:
        args.ndjson.parent.mkdir(parents=True, exist_ok=True)
        args.ndjson.write_text(
            "\n".join(json.dumps(ev, sort_keys=True, separators=(",", ":")) for ev in ndjson_events)
            + "\n",
            encoding="utf-8",
        )

    print(json.dumps(summary_event, sort_keys=True))
    if falsifier_holds:
        print(
            f"FALSIFIER HELD (plant={args.plant}): violations={json.dumps(violations, sort_keys=True)}",
            file=sys.stderr,
        )
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
