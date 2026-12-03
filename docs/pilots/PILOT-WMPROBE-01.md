# Pilot Protocol: Controlled Latent-Physics Decodability in Open-Weights Video World Models (`PILOT-WMPROBE-01`)

- **Pilot ID:** `PILOT-WMPROBE-01`
- **Mechanism:** latent-physics decodability above trivial baselines in the released model
- **Tier:** `F` (Frontier)
- **Owner:** §14.10
- **Pilot bead:** `UWM-02`
- **Work package:** `WP-83`
- **Milestone:** `M0`
- **Freeze date:** `2026-12-03`
- **Registration ledger sequence:** `0001`
- **Plan provenance:** §6.3, §14.10, §33.3, §38.5, `KA-266`

---

## 1. Frozen Machine-Readable Protocol Parameters

`wm.probe-latent --protocol docs/pilots/PILOT-WMPROBE-01.md` parses this fenced `toml` block directly and embeds the BLAKE3 digest of this entire file into its output and `frob.nexar.audit/1` export.

```toml
schema = "frob.wm.probe-protocol/1"
pilot_id = "PILOT-WMPROBE-01"
split_by = "drive"
label_timing = "window-mean"
interpolation = "linear"
alphas = ["0.01", "0.1", "1.0", "10.0", "100.0", "1000.0"]
bootstrap_b = 2000
bootstrap_seed = 42
shuffle_seed = 1592625137
shuffle_r2_max = "0.05"
stride_ratio_min = "1.5"
stride_ratio_max = "2.5"
shuffle_drop_min = "0.5"
context_ratio_tol = "0.15"
context_shuffle_drop_max = "0.10"
speed_floor_mps = "2.0"
yaw_rate_floor_rad_s = "0.05"
t1_promote_max = "0.05"
t1_retire_min = "0.25"
t1_max_rank_divisor = 10

[[prediction]]
variable = "v"
unit = "m/s"
depth_band = "middle"
min_delta_r2 = "0.05"

[[prediction]]
variable = "psi_dot"
unit = "rad/s"
depth_band = "early"
min_delta_r2 = "0.05"

[[prediction]]
variable = "kappa"
unit = "1/m"
depth_band = "middle"
min_delta_r2 = "0.03"

[[prediction]]
variable = "a_x"
unit = "m/s^2"
depth_band = "late"
min_delta_r2 = "0.03"

[[prediction]]
variable = "a_y"
unit = "m/s^2"
depth_band = "late"
min_delta_r2 = "0.03"
```

---

## 2. Pre-Registered Depth-Band & $\Delta R^2$ Predictions (Frozen Before First Live Run)

Layer depth is expressed as relative position $u = \text{idx} / \max(1, L - 1)$ across the manifest's ordered `taps.read` layers (early: $u \le 1/3$, middle: $1/3 < u < 2/3$, late: $u \ge 2/3$), so every prediction is stated without hard-coding a backbone layer count.

| Variable | Symbol | SI Unit | Predicted $l^*$ Band | Predicted $\Delta R^2$ Lower Bound | Rationale & Control Caveat |
|---|---|---|---|---:|---|
| Ego speed | $v$ | `m/s` | `middle` ($1/3 < u < 2/3$) | `+0.05` | Translational optical flow scaled by monocular ground-plane depth; if `backbone_cotrained_with_heads` is `yes` or `unknown`, decodability is tagged `head-supervised: decodability is not emergent`. |
| Yaw rate | $\dot\psi$ | `rad/s` | `early` ($u \le 1/3$) | `+0.05` | Rotational optical flow emerges in early spatiotemporal blocks; must exceed the 2-level Lucas–Kanade `flow` baseline with paired group-bootstrap 95% CI. |
| Path curvature | $\kappa$ | `1/m` | `middle` ($1/3 < u < 2/3$) | `+0.03` | Ratio $\dot\psi / v$ combines angular velocity and metric scale; must exceed `static-pix`, `static-wm`, `diff`, and `flow`. |
| Longitudinal accel | $a_x$ | `m/s^2` | `late` ($u \ge 2/3$) | `+0.03` | Second-order temporal derivative over the 16-frame window plus brake/pitch cues. |
| Lateral accel | $a_y$ | `m/s^2` | `late` ($u \ge 2/3$) | `+0.03` | Product $v \dot\psi$ (or $v^2 \kappa$); requires nonlinear composition of speed and yaw rate. |

Targets without physical ground truth on real dashcam clips ($\mu$, hidden mass, time-to-collision) are restricted to synthetic fixtures (`synthetic-only`) and refused with `FROB-REF-512` (`/targets/<name>`) on any `public` or `private:*` clip set.

---

## 3. Mandatory Controls

Every variable is evaluated with the same group split (`--split-by drive` default; `clip`, `device`, `geo-cell` supported; `train_groups ∩ test_groups = ∅`), train-only standardization, and validation-selected $\alpha^* \in \{10^{-2}, 10^{-1}, 1, 10, 10^2, 10^3\}$ and validation-selected layer $l^* = \arg\max_l R^2_{\text{val}}(l)$:

1. **Random-init backbone control:** same architecture initialized with seeded random weights (`init: random`, `init_seed`) via `worker.supports_random_init` (`FROB-REF-512` if absent; reported unavailable if `false`).
2. **Four trivial-feature baselines (pure Rust `f64`):** `static-pix` (32×18 grayscale thumbnail + 8-bin/channel histogram), `static-wm` (static window repeating the last frame `input.num_frames` times through the same backbone), `diff` (8×8 grid mean absolute consecutive frame difference, window mean + last pair), `flow` (two-level pyramidal Lucas–Kanade 8×8 grid `(u, v, |u|)` + global affine translation/divergence/curl). Primary reported quantity: $\Delta R^2 = R^2_{l^*} - \max_b R^2_b$ with paired 95% group-bootstrap CI ($B = 2000$, seed `42`) and simultaneous 95% max-statistic intervals over layers × variables.
3. **Temporal metamorphic control:** on held-out clips spanning $2\times$ the window length, evaluate $W_1$ (stride $s$), $W_2$ (same end frame at stride $2s$), and $W_{\text{sh}}$ (seeded non-identity frame permutation). Calibrate $\tilde{v} = a + b \hat{v}$ on validation groups. Compute $\rho_{\text{stride}} = \operatorname{median} \tilde{v}(W_2)/\tilde{v}(W_1)$ over held-out clips with $v > 2.0\ \text{m/s}$ ($|\dot\psi| > 0.05\ \text{rad/s}$) and $2v$ inside the train label range, plus shuffle drop $1 - R^2(\hat{v}(W_{\text{sh}}), v)/R^2(\hat{v}(W_1), v)$. Verdict: `temporal` iff $\rho_{\text{stride}} \in [1.5, 2.5]$ and shuffle drop $\ge 0.5$; `scene-context` iff $|\rho_{\text{stride}} - 1| < 0.15$ and shuffle drop $< 0.10$; `mixed` otherwise.
4. **Reliability noise ceiling:** per stratum from two independent redundant sensors as $\operatorname{cov}(y_a, y_b) / \operatorname{var}(y_a)$; strata where sensor noise correlates with scene flags (urban canyon, tunnel, low GPS quality) are tagged `ceiling-invalid`.
5. **Label timing & held-out hygiene:** targets files must declare `timing` (`window-mean` | `last-frame`) and `interpolation` (`linear` | `nearest`), else `FROB-REF-512`. If `lineage.example_clips_in_training` is `yes` or `unknown`, released example clips are strictly excluded from train/val/test held-out evaluation; if zero held-out clips remain, the report reads `not-run: no-held-out-clips` with no score.
6. **Shuffled-target null control (A/A):** deterministic Fisher–Yates shuffle (`seed = 0x5EED_C7F1`) on train targets must satisfy $R^2_{\text{shuf}} \le 0.05$.
7. **Tail Hypothesis T1 (held-out yaw Procrustes equivariance):** project onto top $k \le \max(1, N_{\text{train}} / 10)$ principal directions fit on train groups only, fit orthogonal Procrustes $R_\Delta$ on train groups only, and evaluate normalized residual strictly on held-out groups (`promote` if $< 0.05$, `retire` if $> 0.25$).

---

## 4. Falsifier, Ceiling, and Fallback

- **Falsifier:** no variable among $v, \dot\psi, \kappa, a_x, a_y$ has $\Delta R^2 > 0$ at the lower end of its simultaneous 95% interval at its validation-chosen layer $l^*$, **or** both $v$ and $\dot\psi$ read `scene-context` under the temporal metamorphic test.
- **Ceiling:** the per-variable reliability ratio $\operatorname{var}(y)/(\operatorname{var}(y) + \operatorname{var}(\varepsilon))$ computed from redundant sensor labels before the model is run (and `1.0` on exact synthetic fixtures); no real-world speed or safety claim is made above the label-noise ceiling.
- **Fallback (`tier = "S"`, `kill_gate = "to-register"`):** the partner audit bundle (`wm.export-audit`, schema `frob.nexar.audit/1`) ships with exact physics-lawfulness scores (`wm.audit-physics`) and the measured decodability + controls table, with no emergence claim.
- **Proposed kill-gate wording (`to-register`):** `trigger: the falsifier of PILOT-WMPROBE-01 holds on the released weights; fallback: the partner audit bundle ships physics-lawfulness scores and the measured decodability table, with no emergence claim`.
