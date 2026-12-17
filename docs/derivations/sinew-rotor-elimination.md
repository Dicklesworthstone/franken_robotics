+++
[[row]]
id = "KA-303"
carrier = "N15b-08, N15b-37"
tests = ["frob-actuate::schur_one_rotor_exact (N15b-08)", "frob-actuate::factor_size_quadruped (N15b-08)", "scripts/e2e/sinew_joint_rows.sh (N15b-37)"]
+++

# Closed-Form Schur Complement Rotor Elimination (PO-SINEW-02)

## Model

Consider a system with $n$ link velocities $v_l$ (18 on a floating-base quadruped) and $m$ explicit
rotor velocities $v_r$ (12 for twelve backlash joints) coupled through unilateral tooth rows with
active stiffnesses $g_i$ and ratios $N_i$ (`N15b-08`).

The coupled block linear system is:

$$\begin{pmatrix} H_{ll} + \sum_i g_i\,e_i e_i^\top & -\sum_i \frac{g_i}{N_i}\,e_i u_i^\top \\ -\sum_i \frac{g_i}{N_i}\,u_i e_i^\top & D_r \end{pmatrix} \begin{pmatrix} \Delta v_l \\ \Delta v_r \end{pmatrix} = \begin{pmatrix} r_l \\ r_r \end{pmatrix},$$

where $D_r = \operatorname{diag}(d_i)$ is strictly diagonal with $d_i = J_{r,i} + h\,b_i + s_i + g_i/N_i^2 > 0$.

## Exact Schur Complement Identity (KA-303)

Eliminating $\Delta v_r = D_r^{-1}(r_r + \sum_i (g_i/N_i)\,u_i\,\Delta v_{l,i})$ produces the
reduced $n \times n$ link system:

$$S\,\Delta v_l = r_l + \sum_i \frac{g_i}{N_i\,d_i}\,r_{r,i}\,e_i, \qquad S = H_{ll} + \sum_i \left(g_i - \frac{g_i^2}{N_i^2\,d_i}\right) e_i e_i^\top.$$

1. **Exactness:** In rational arithmetic, solving $S\,\Delta v_l$ and back-substituting $\Delta v_r$
   is algebraically identical to the full $(n+m) \times (n+m)$ solve.
2. **Rigid limit:** As $g_i \to \infty$ with $b_i = s_i = 0$,
   $g_i - g_i^2/(N_i^2(J_{r,i} + g_i/N_i^2)) = \frac{g_i\,J_{r,i}}{J_{r,i} + g_i/N_i^2} \to N_i^2 J_{r,i}$.
3. **Factor size:** On the 12-backlash quadruped, $S$ has dimension $n = 18$ (identical to zero
   backlash joints, not $n + m = 30$).

## Error Budget and Negative Control

- Tolerance: `to set` (`GATE-SINEW-09`, M2, exact rational on small cases; round-off tolerance on
  $10^4$ random cases set by `N15b-08`/`N15b-37`).
- Negative controls: `N15b-08:mutant-eliminate-drop-rhs` and `N15b-08:mutant-eliminate-drop-schur`.
