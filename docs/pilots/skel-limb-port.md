# Pilot Protocol and Exact Hand Sheets: Limb Port Interface (`PILOT-SKEL-02`)

- **Pilot ID:** `PILOT-SKEL-02`
- **Mechanism:** limb port interface: `LimbPortPacket` (`frontier-limb-port`, §14.15)
- **Tier:** `F` (Frontier)
- **Owner:** §14.15
- **Pilot bead:** `N14a-23`
- **Gated beads:** `N14a-22` (`LimbPortPacket` type and reference recursion; built if and only if the tree-operator route is also funded)
- **Work package:** `WP-72`
- **Milestone:** `M5`
- **Kill gate:** `KILL-SKEL-PORT`
- **Freeze date:** `2026-12-03`
- **Registration ledger sequence:** `0001`
- **Oracle tool:** `tools/oracle/limb_port_exact.py` (standalone exact rational Python script outside the Cargo workspace; exact SHA/BLAKE3 recorded in the committed receipt)
- **Plan provenance:** §14.15, §0.7, §38.5; KA-264, CX-129; Round-4 note 1

---

## 1. Frozen Machine-Readable Protocol Parameters & Counted Falsifier

```toml
schema = "frob.skel.limb-port-pilot-protocol/1"
pilot_id = "PILOT-SKEL-02"
bead = "N14a-23"
kill_gate = "KILL-SKEL-PORT"
oracle_script = "tools/oracle/limb_port_exact.py"
falsifier = "any non-zero entry-wise difference between the two routes (0 differing entries required), or a definite matrix (rank 6) from either route"
ceiling_statement = "enables the tree-operator route above the dense range; no benefit inside it"
ceiling_value = "none on speed"
ka_264_expected_diag = ["0", "1", "1", "1", "1", "1"]
case_a_m_kg = "2"
case_a_l_m = "1/2"
case_a_expected_rank = 2
case_b_l1_m = "2/5"
case_b_m1_kg = "1"
case_b_l2_m = "3/10"
case_b_m2_kg = "1"
case_b_q1_turns = "0"
case_b_q2_turns = "1/4"
case_b_expected_d2 = "9/100"
case_b_expected_d1 = "8/25"
case_b_expected_rank = 3
case_b_bias_tau2_nm = "1"
case_b_expected_bias = ["0", "0", "0", "-10/3", "-5/2", "0"]
negative_control_plant = "omit-reduction"
```

### Stated Benefit Ceiling (Frozen Before Measurement)

Enables the tree-operator route above the dense range; no benefit inside it (`ceiling.value = "none on speed"`). The packet removes no work from a dense solve; it only lets limbs be reduced where the dense mass matrix is too large (§14.15, Round-4 note 1).

### Verdict Rule (Fixed Before Measurement)

- **Pass (`falsifier-rejected`):** In both Case A and Case B, Route 1 (articulated-body backward recursion) and Route 2 (full Newton-Euler equations with solved joint accelerations) agree entry for entry (`0` differing entries out of `36`), both port inertia matrices are symmetric positive semidefinite and singular (rank `2` in Case A, rank `3` in Case B, never rank `6`) with the root joint screw $s_1$ in their null space, and the Case B bias wrenches at $\tau_2 = 1\text{ N}\cdot\text{m}$ agree exactly on `(0, 0, 0; -10/3, -5/2, 0)`.
- **Fail (`falsifier-holds`):** Any non-zero entry-wise difference between the two routes (`> 0` differing entries), or a definite matrix (`rank == 6`) from either route, or a bias mismatch.

---

## 2. Spatial Conventions

- Spatial twist (velocity / acceleration): $\xi = (\omega, v) \in \mathbb{R}^6$, angular part first (`wx, wy, wz, vx, vy, vz`).
- Spatial wrench: $f = (\tau, F) \in \mathbb{R}^6$, torque first, force second.
- Cross-product matrix $\hat{c}$ for $c = (c_x, c_y, c_z)$:
  $$\hat{c} = \begin{bmatrix} 0 & -c_z & c_y \\ c_z & 0 & -c_x \\ -c_y & c_x & 0 \end{bmatrix}, \qquad \hat{c}^\top = -\hat{c}.$$
- Spatial inertia about frame origin for a point mass $m$ at $c$ (zero intrinsic rotational inertia):
  $$I = \begin{bmatrix} m \hat{c}^\top \hat{c} & m \hat{c} \\ m \hat{c}^\top & m I_3 \end{bmatrix}.$$
- Motion transform from parent frame $1$ to child frame $2$ displaced by $r_{12}$ (aligned axes):
  $$X_{2 \leftarrow 1} = \begin{bmatrix} I_3 & 0 \\ -\hat{r}_{12} & I_3 \end{bmatrix}, \qquad I_{2,\text{in }1}^a = X_{2 \leftarrow 1}^\top I_2^a X_{2 \leftarrow 1}, \qquad p_{2,\text{in }1}^a = X_{2 \leftarrow 1}^\top p_2^a.$$
- Joint reduction for a revolute joint with motion subspace $s$ and applied torque $\tau$:
  $$D = s^\top I s, \qquad I^a = I - \frac{(I s)(I s)^\top}{D}, \qquad p^a = p + \frac{I s}{D}(\tau - s^\top p).$$
- Gravity off; all velocities zero.

---

## 3. Line-1 Warm-Up: Identity Fixture (`KA-264`)

A unit-inertia body $I = I_6 = \mathrm{diag}(1, 1, 1, 1, 1, 1)$ attached to a revolute joint about $x$ ($s = (1, 0, 0; 0, 0, 0)$) at the port:

- **Route 1 (recursion):** $I s = (1, 0, 0; 0, 0, 0)$, $D = s^\top I s = 1$, hence $I^a = I_6 - e_0 e_0^\top = \mathrm{diag}(0, 1, 1, 1, 1, 1)$.
- **Route 2 (direct equations):** For port spatial acceleration $a = (\alpha_x, \alpha_y, \alpha_z, a_x, a_y, a_z)$ and zero joint torque $\tau_x = 0$, the joint equation $\alpha_x + \ddot{q} = 0$ gives $\ddot{q} = -\alpha_x$, zeroing the port $x$-torque while every other axis reacts with unit inertia $\implies \mathrm{diag}(0, 1, 1, 1, 1, 1)$.
- **Properties:** Symmetric, exact pivoted $LDL^\top$ pivots `(1, 1, 1, 1, 1, 0)`, rank `5` (singular, not rank 6), $I^a s = 0$.

---

## 4. Case A: Single-Link Planar Limb (`CX-129`)

Point mass $m$ at $c = (L, 0, 0)$ on a revolute joint about $z$ at the port (`s = (0, 0, 1; 0, 0, 0)`). Evaluated both symbolically and at exact rationals $m = 2\text{ kg}$, $L = 1/2\text{ m}$ ($m L^2 = 1/2$, $m L = 1$).

### Case A — Route 1 (Articulated-Body Recursion)

Unreduced spatial inertia $I_{\text{raw}}$ at the port ($m = 2, L = 1/2$):

```text
I_raw =
  [   0,   0,   0,   0,   0,   0 ]   (wx)
  [   0, 1/2,   0,   0,   0,  -1 ]   (wy)
  [   0,   0, 1/2,   0,   1,   0 ]   (wz)
  [   0,   0,   0,   2,   0,   0 ]   (vx)
  [   0,   0,   1,   0,   2,   0 ]   (vy)
  [   0,  -1,   0,   0,   0,   2 ]   (vz)
```

Reduction by $s = (0, 0, 1; 0, 0, 0)$:
- $I_{\text{raw}} s = (0, 0, m L^2; 0, m L, 0) = (0, 0, 1/2; 0, 1, 0)$.
- $D = s^\top I_{\text{raw}} s = m L^2 = 1/2$.
- Subtracting $(I_{\text{raw}} s)(I_{\text{raw}} s)^\top / D$ eliminates the `(wz, wz) = 1/2`, `(wz, vy) = (vy, wz) = 1`, and `(vy, vy) = 2` entries:

```text
I_A^(1) =
  [   0,   0,   0,   0,   0,   0 ]   (wx)
  [   0, 1/2,   0,   0,   0,  -1 ]   (wy)
  [   0,   0,   0,   0,   0,   0 ]   (wz)
  [   0,   0,   0,   2,   0,   0 ]   (vx)
  [   0,   0,   0,   0,   0,   0 ]   (vy)
  [   0,  -1,   0,   0,   0,   2 ]   (vz)
```

The five non-zero entries match the closed form: `(wy, wy) = m L^2 = 1/2`, `(wy, vz) = (vz, wy) = -m L = -1`, `(vx, vx) = m = 2`, `(vz, vz) = m = 2`.

### Case A — Route 2 (Full Newton-Euler Equations)

For port spatial acceleration $a = (\alpha, a_0)$ and free joint acceleration $\ddot{q}$ about $\hat{z}$:
- $a_m = a_0 + (\alpha + \ddot{q}\hat{z}) \times (L, 0, 0) = (a_{0,x},\ a_{0,y} + L(\alpha_z + \ddot{q}),\ a_{0,z} - L\alpha_y)$.
- Zero joint torque $\tau_z = m L (a_{0,y} + L(\alpha_z + \ddot{q})) = 0 \implies \ddot{q} = -\alpha_z - a_{0,y}/L$.
- Substituting $\ddot{q}$ gives $a_m = (a_{0,x},\ 0,\ a_{0,z} - L\alpha_y)$, hence $F_{\text{port}} = (m a_{0,x},\ 0,\ m(a_{0,z} - L\alpha_y))$ and $\tau_{\text{port}} = (L, 0, 0) \times F_{\text{port}} = (0,\ -m L(a_{0,z} - L\alpha_y),\ 0)$.
- Reading the 6 unit accelerations reproduces `I_A^(2) == I_A^(1)` with `0` differing entries.

### Case A — Semidefinite, Null-Vector, Rank, and Planted Control (`omit-reduction`)

- **Exact pivoted $LDL^\top$:** permutation `[vx, vz, wz, wx, vy, wy]`, exact pivots `(2, 2, 0, 0, 0, 0)`, all $\ge 0$, **rank `2`** (proving `CX-129`: singular, positive semidefinite).
- **Null vector:** $I_A s = (0, 0, 0, 0, 0, 0)$.
- **Planted negative control (`--plant omit-reduction`):** Omitting the joint-reduction step returns `I_raw` with exact pivots `(2, 2, 2, 0, 0, 0)`, **rank `3`**, and non-zero resistance `(wz, wz) = 1/2` about the joint axis; comparing against Route 2 (`rank 2`, `(wz, wz) = 0`) fails with `4` differing entries (`(wz, wz)`, `(wz, vy)`, `(vy, wz)`, `(vy, vy)`), tripping the falsifier.

---

## 5. Case B: Planar Two-Link Limb (The Plan's Pilot)

Parameters in exact rationals: $L_1 = 2/5\text{ m}$, $m_1 = 1\text{ kg}$ at $(2/5, 0, 0)$; $L_2 = 3/10\text{ m}$, $m_2 = 1\text{ kg}$ at $(2/5, 3/10, 0)$; $q_1 = 0$, $q_2 = 1/4\text{ turn}$ ($+90^\circ$); joints 1 and 2 revolute about $z$ (`s_1 = s_2 = (0, 0, 1; 0, 0, 0)`).

### Case B — Route 1 (Articulated-Body Backward Recursion, Every Intermediate Matrix)

**Step 1 — Link 2 spatial inertia at Joint 2** ($c_2 = (0, 3/10, 0)$ relative to Joint 2):

```text
I_2 =
  [ 9/100,     0,     0,     0,     0,  3/10 ]
  [     0,     0,     0,     0,     0,     0 ]
  [     0,     0, 9/100, -3/10,     0,     0 ]
  [     0,     0, -3/10,     1,     0,     0 ]
  [     0,     0,     0,     0,     1,     0 ]
  [  3/10,     0,     0,     0,     0,     1 ]
```

**Step 2 — Reduce Link 2 by Joint 2 (`s_2 = (0, 0, 1; 0, 0, 0)`):**
- $I_2 s_2 = (0, 0, 9/100; -3/10, 0, 0)$.
- Intermediate pivot: **$D_2 = s_2^\top I_2 s_2 = 9/100\text{ kg}\cdot\text{m}^2$**.
- Articulated inertia $I_2^a = I_2 - (I_2 s_2)(I_2 s_2)^\top / D_2$:

```text
I_2^a =
  [ 9/100,     0,     0,     0,     0,  3/10 ]
  [     0,     0,     0,     0,     0,     0 ]
  [     0,     0,     0,     0,     0,     0 ]
  [     0,     0,     0,     0,     0,     0 ]
  [     0,     0,     0,     0,     1,     0 ]
  [  3/10,     0,     0,     0,     0,     1 ]
```

- Bias wrench at Joint 2 for $\tau_2 = 1\text{ N}\cdot\text{m}$: $p_2^a = (I_2 s_2 / D_2) \tau_2 = (0, 0, 1; -10/3, 0, 0)$.

**Step 3 — Transform $I_2^a$ and $p_2^a$ from Joint 2 back to Joint 1 / port** ($r_{12} = (2/5, 0, 0)$):

```text
X_{2<-1} =
  [    1,    0,    0,    0,    0,    0 ]
  [    0,    1,    0,    0,    0,    0 ]
  [    0,    0,    1,    0,    0,    0 ]
  [    0,    0,    0,    1,    0,    0 ]
  [    0,    0,  2/5,    0,    1,    0 ]
  [    0, -2/5,    0,    0,    0,    1 ]

I_{2,port}^a = X_{2<-1}^T * I_2^a * X_{2<-1} =
  [ 9/100, -3/25,     0,     0,     0,  3/10 ]
  [ -3/25,  4/25,     0,     0,     0,  -2/5 ]
  [     0,     0,  4/25,     0,   2/5,     0 ]
  [     0,     0,     0,     0,     0,     0 ]
  [     0,     0,   2/5,     0,     1,     0 ]
  [  3/10,  -2/5,     0,     0,     0,     1 ]
```

- Transformed bias wrench at Joint 1: $p_{2,\text{port}}^a = X_{2\leftarrow 1}^\top p_2^a = (0, 0, 1; -10/3, 0, 0)$.

**Step 4 — Add Link 1 inertia at Joint 1** ($c_1 = (2/5, 0, 0)$, $m_1 = 1\text{ kg}$):

```text
I_1 =
  [     0,     0,     0,     0,     0,     0 ]
  [     0,  4/25,     0,     0,     0,  -2/5 ]
  [     0,     0,  4/25,     0,   2/5,     0 ]
  [     0,     0,     0,     1,     0,     0 ]
  [     0,     0,   2/5,     0,     1,     0 ]
  [     0,  -2/5,     0,     0,     0,     1 ]

I_1^{tot} = I_1 + I_{2,port}^a =
  [ 9/100, -3/25,     0,     0,     0,  3/10 ]
  [ -3/25,  8/25,     0,     0,     0,  -4/5 ]
  [     0,     0,  8/25,     0,   4/5,     0 ]
  [     0,     0,     0,     1,     0,     0 ]
  [     0,     0,   4/5,     0,     2,     0 ]
  [  3/10,  -4/5,     0,     0,     0,     2 ]
```

**Step 5 — Reduce by Joint 1 (`s_1 = (0, 0, 1; 0, 0, 0)`) to obtain the port packet:**
- $I_1^{\text{tot}} s_1 = (0, 0, 8/25; 0, 4/5, 0)$.
- Intermediate pivot: **$D_1 = s_1^\top I_1^{\text{tot}} s_1 = 8/25\text{ kg}\cdot\text{m}^2$**.
- Final port articulated inertia $I_B^{(1)} = I_1^{\text{tot}} - (I_1^{\text{tot}} s_1)(I_1^{\text{tot}} s_1)^\top / D_1$:

```text
I_B^(1) =
  [ 9/100, -3/25,     0,     0,     0,  3/10 ]   (wx)
  [ -3/25,  8/25,     0,     0,     0,  -4/5 ]   (wy)
  [     0,     0,     0,     0,     0,     0 ]   (wz)
  [     0,     0,     0,     1,     0,     0 ]   (vx)
  [     0,     0,     0,     0,     0,     0 ]   (vy)
  [  3/10,  -4/5,     0,     0,     0,     2 ]   (vz)
```

- Final port bias wrench at $\tau_1 = 0, \tau_2 = 1\text{ N}\cdot\text{m}$:
  $$p_B^{(1)} = p_{2,\text{port}}^a + \frac{I_1^{\text{tot}} s_1}{D_1}(0 - 1) = (0, 0, 1; -10/3, 0, 0) - (0, 0, 1; 0, 5/2, 0) = (0, 0, 0; -10/3, -5/2, 0).$$

### Case B — Route 2 (Full 2-DOF Newton-Euler Equations)

Mass positions in the port frame: $r_1 = (2/5, 0, 0)$, $r_2 = (2/5, 3/10, 0)$, $r_{12} = (0, 3/10, 0)$.
For prescribed port spatial acceleration $a = (\alpha, a_0)$ and joint accelerations $(\ddot{q}_1, \ddot{q}_2)$:
- $a_{m_1} = a_0 + (\alpha + \ddot{q}_1 \hat{z}) \times r_1$.
- $a_{m_2} = a_0 + (\alpha + \ddot{q}_1 \hat{z}) \times r_2 + \ddot{q}_2 \hat{z} \times r_{12}$.
- Joint torque system $A \ddot{q} = \tau - b(a)$:
  - $A_{11} = \|r_1\|^2 + \|r_2\|^2 = 4/25 + (4/25 + 9/100) = 41/100$,
  - $A_{12} = A_{21} = r_2 \cdot r_{12} = 9/100$,
  - $A_{22} = \|r_{12}\|^2 = 9/100$,
  - $\det(A) = (41/100)(9/100) - (9/100)^2 = (32/100)(9/100) = 18/625$.
- Solving for each of the 6 unit accelerations with $\tau_1 = \tau_2 = 0$ and summing $F_{\text{port}} = F_1 + F_2$, $\tau_{\text{port}} = r_1 \times F_1 + r_2 \times F_2$ yields `I_B^(2) == I_B^(1)` with **`0` differing entries** out of `36`.
- Solving at $a = 0, \tau_1 = 0, \tau_2 = 1\text{ N}\cdot\text{m}$ gives:
  - $\ddot{q}_1 = -25/8\text{ rad/s}^2$, $\ddot{q}_2 = 1025/72\text{ rad/s}^2$, $\ddot{q}_1 + \ddot{q}_2 = 100/9\text{ rad/s}^2$,
  - $a_{m_1} = (0, -5/4, 0)\text{ m/s}^2$, $a_{m_2} = (-10/3, -5/4, 0)\text{ m/s}^2$,
  - $p_B^{(2)} = (0, 0, 0; -10/3, -5/2, 0) == p_B^{(1)}$ exact.

### Case B — Semidefinite, Null-Vector, and Rank Verification

- **Symmetry:** $I_B = I_B^\top$ exact.
- **Exact pivoted $LDL^\top$:** permutation `[vz, vx, wx, wy, vy, wz]`, exact pivots `(2, 1, 9/200, 0, 0, 0)`, all $\ge 0$, smallest pivot `0`, **rank `3`** (5 from two point masses minus 2 free revolute joints).
- **Null vector:** $I_B s_1 = (0, 0, 0, 0, 0, 0)$.

---

## 6. Handoff Fixture for `N14a-22` (`two_link_pilot_values`)

The following exact rational values are handed directly to `N14a-22` as its `two_link_pilot_values` unit-test fixture:

- `L1 = 2/5 m`, `m1 = 1 kg`, `L2 = 3/10 m`, `m2 = 1 kg`, `q1 = 0`, `q2 = pi/2` (`1/4` turn).
- Intermediate pivots: `D2 = 9/100`, `D1 = 8/25`.
- Upper-triangle non-zero entries of `I_port`: `(wx, wx) = 9/100`, `(wx, wy) = -3/25`, `(wx, vz) = 3/10`, `(wy, wy) = 8/25`, `(wy, vz) = -4/5`, `(vx, vx) = 1`, `(vz, vz) = 2`.
- Exact pivoted $LDL^\top$ pivots: `(2, 1, 9/200, 0, 0, 0)`; `rank = 3`; `I_port * s1 = 0`.
- Bias wrench at `tau1 = 0, tau2 = 1 N*m, a = 0`: `(0, 0, 0; -10/3, -5/2, 0)`.

---

## 7. Explicit Scope Limits (What This Pilot Does Not Do)

- Planar 1-link and 2-link point-mass limbs only (no spatial 3D non-planar links or non-zero link rotational inertias).
- Gravity off and zero joint velocities (Coriolis/centrifugal bias terms are covered by the full recursion tests in `N14a-22`).
- Floating-point rounding and conditioning of dense vs tree-operator solves are not measured here (exact rational arithmetic only).
- No production workspace code (`LimbPortPacket`, `frob-model` recursion, and tree-operator route are deferred to `N14a-22` and `BD-385`).
