# PILOT-SINEW-03 Results: Rotor-Port Hover and Axial-Climb Energy Ledger (`N15b-22`)

**Pilot ID:** `PILOT-SINEW-03` (tier `M` — Moonshot, milestone `M6`, work package `BD-419`, bead `N15b-22`, kill gate `KILL-SINEW-ROTOR`)
**Epic plan:** `docs/epics/rotor-port.md` (registered in commit `d7f2ae84` prior to execution)
**Frozen protocol:** `docs/pilots/sinew-rotor-hover.md` (`blake3:478b9ed0d9d3c05caccb1ba92d062d8c3503b0438e24194bdd628e598206be33`, registered in commit `d7f2ae84` prior to execution)
**Gate amendment:** `AMD-0027` in `registries/gates.toml` (`KILL-SINEW-ROTOR` `reads = ["PILOT-SINEW-03"]`, dated `2026-12-21T19:58:00Z` prior to first measurement)
**Pinned tool:** `tools/pilots/sinew_rotor_hover.py` (`blake3:210164278697cd7e809f810c480163e6803d98f8be068e6de9eaef72c55da105`)
**Receipt:** `receipts/pilots/0fbda828e1d45e8e7f5b113bf8167608ba6dfebd936cb7713fc08367f91f2ff1.json` (`blake3:0fbda828e1d45e8e7f5b113bf8167608ba6dfebd936cb7713fc08367f91f2ff1`)
**Execution date & session:** `2026-12-21`, `AntigravityPrime` (independent of any `N15b-23` decision or `N15b-36` implementation session)
**Known answer:** `KA-334` (`docs/derivations/sinew-rotor-hover.md`)

## 1. Restated Benefit Ceiling and Kill-Gate Clauses (Before Verdict)

- **Ceiling:** Opens the aerial-terrestrial hybrid variant; no speed benefit and no effect on terrestrial designs.
- **Fallback (tier `S`):** No rotor port; the hybrid variant is withdrawn (`KILL-SINEW-ROTOR`).
- **Two-clause separation (`KILL-SINEW-ROTOR`):** Surviving this pilot satisfies only the physics/ledger clause. Whether any funded consumer exists at M6 is decided separately in `N15b-23`; pilot survival does not create a consumer.

## 2. Hand Hover Values ($m = 2.0\text{ kg}$, 4 rotors, $r = 0.10\text{ m}$, $\rho = 1.225\text{ kg/m}^3$, $c_T = 0.012$, $\text{FM} = 0.70$, $J_{\text{rotor}} = 2 \times 10^{-5}\text{ kg}\cdot\text{m}^2$, $g = 9.81\text{ m/s}^2$)

| Quantity | Formula | Exact value | Registered printed value | Relative diff |
|---|---|---:|---:|---:|
| Disc area $A$ | $\pi r^2$ | $0.03141593\text{ m}^2$ | $0.031416\text{ m}^2$ | $2.34 \times 10^{-6}$ |
| Hover thrust / rotor $T$ | $mg/4$ | $4.905000\text{ N}$ | $4.905\text{ N}$ | $0$ |
| Tip speed $\Omega r$ | $\sqrt{T/(c_T \rho A)}$ | $103.058995\text{ m/s}$ | $103.1\text{ m/s}$ | $3.98 \times 10^{-4}$ |
| Hover rotor speed $\Omega$ | $(\Omega r)/r$ | $1030.589948\text{ rad/s}$ | $1031\text{ rad/s}$ ($1030.6$) | $3.98 \times 10^{-4}$ ($9.75 \times 10^{-6}$) |
| Ideal induced velocity $v_i$ | $\sqrt{T/(2\rho A)}$ | $7.982915\text{ m/s}$ | $7.983\text{ m/s}$ ($7.98$) | $1.06 \times 10^{-5}$ |
| Ideal induced power / rotor $P_i$ | $T v_i$ | $39.156200\text{ W}$ | $39.156\text{ W}$ ($39.2$) | $5.11 \times 10^{-6}$ |
| Total ideal induced power $4 P_i$ | $4 T v_i$ | $156.624800\text{ W}$ | $156.6\text{ W}$ | $1.58 \times 10^{-4}$ |
| Shaft power / rotor $P_i/\text{FM}$ | $P_i/0.70$ | $55.937429\text{ W}$ | $55.937\text{ W}$ ($55.9$) | $7.66 \times 10^{-6}$ |
| Total shaft power $4 P_i/\text{FM}$ | $4 P_i/0.70$ | $223.749715\text{ W}$ | $223.7\text{ W}$ | $2.22 \times 10^{-4}$ |
| Profile loss / rotor $P_{\text{prof}}$ | $P_{\text{shaft}} - P_i$ | $16.781229\text{ W}$ | $16.8\text{ W}$ | $1.12 \times 10^{-3}$ |
| Reaction torque / rotor $Q_{\text{aero}}$ | $P_{\text{shaft}}/\Omega$ | $0.05427710\text{ N}\cdot\text{m}$ | $0.05428\text{ N}\cdot\text{m}$ ($0.0543$) | $5.35 \times 10^{-5}$ |
| Rotor kinetic energy $\tfrac{1}{2} J_{\text{rotor}} \Omega^2$ | $\tfrac{1}{2} J_{\text{rotor}} \Omega^2$ | $10.621156\text{ J}$ | $10.6\text{ J}$ | $1.99 \times 10^{-3}$ |

All five `pilot_register.rs` test targets ($\Omega$, $v_i$, $P_i$, $P_i/\text{FM}$, $Q_{\text{aero}}$) agree with their registered reference values to well inside $10^{-3}$ relative.

## 3. Stepped 10 s Hover-and-Climb Run ($h = 2\text{ ms}$, 5,000 Steps, $0.2\text{ m}$ Step at $t = 2\text{ s}$)

### 3.1 Axial-Flow Model vs Negative Controls

| Variant | Settled thrust max rel err ($t \in [8, 10]\text{ s}$) | Settled $P_i$ max rel err | Settled $P_{\text{shaft}}$ max rel err | Total $W_{\text{shaft}}$ (J) | Total $E_{\text{air}}$ (J) | Total $W_{\text{body}}$ (J) | Accum residual (J) | Accum residual / $W_{\text{shaft}}$ | Threshold | Result |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| `axial-flow` (model) | $7.24 \times 10^{-10}$ | $1.21 \times 10^{-9}$ | $5.18 \times 10^{-10}$ | 2240.029473 | 2236.105473 | 3.924000 | $-5.66 \times 10^{-13}$ | $2.53 \times 10^{-16}$ | $\le 10^{-6}$ | **PASS** |
| `hover-only-inflow` (control 1) | $7.24 \times 10^{-10}$ | $1.21 \times 10^{-9}$ | $6.07 \times 10^{-10}$ | 2238.055039 | 2238.055039 | 3.924000 | $-3.924000$ | $1.753 \times 10^{-3}$ | $> 10^{-6}$ | **CAUGHT** |
| `no-air-port` (control 2) | $7.24 \times 10^{-10}$ | $1.21 \times 10^{-9}$ | $5.18 \times 10^{-10}$ | 2240.029473 | 0.000000 | 3.924000 | $+2236.105473$ | $0.998248$ | $> 10^{-6}$ | **CAUGHT** |

Additional diagnostics on the `axial-flow` run:
- Final altitude $z(10\text{ s}) = 0.199999999999\text{ m}$ ($|z - 0.2| \approx 10^{-12}\text{ m}$), final vertical speed $v(10\text{ s}) = 1.86 \times 10^{-12}\text{ m/s}$, final total thrust $19.620000000\text{ N}$, final rotor speed $\Omega = 1030.589948\text{ rad/s}$.
- Body mechanical energy balance $\sum(W_{\text{thrust}} + W_{\text{gravity}}) - \Delta(\text{KE}_{\text{body}} + \text{PE}_{\text{body}}) = 1.10 \times 10^{-16}\text{ J}$ (exact trapezoidal conservation).
- Rotor total kinetic-energy change $\sum \Delta E_{\text{rotor}} = -2.815 \times 10^{-11}\text{ J}$, matching exact endpoint $\Delta(\tfrac{1}{2} \cdot 4 J_{\text{rotor}} \Omega^2) = -2.815 \times 10^{-11}\text{ J}$.
- Worst single-step relative residual: $1.93 \times 10^{-14}$ at step 1049 ($t = 2.098\text{ s}$).
- D0 repeatability: two back-to-back invocations produce byte-identical JSON receipts (`blake3:0fbda828e1d45e8e7f5b113bf8167608ba6dfebd936cb7713fc08367f91f2ff1`).

### 3.2 Why Both Controls Fail as Predicted

1. **`hover-only-inflow`:** Books $P_{\text{shaft}} = P_i^{\text{hover}}/\text{FM}$ and $E_{\text{air}} = P_{\text{shaft}} h$, omitting the climb work $T v_c h$ from shaft input while the thrust still performs $m g \Delta h = 2.0 \times 9.81 \times 0.2 = 3.924\text{ J}$ of work on the climbing body. Every step during climb leaves a residual of $-T \bar{v} h$, accumulating to exactly $-3.924\text{ J}$ ($1.753 \times 10^{-3}$ of shaft energy), failing the $10^{-6}$ tolerance by more than three orders of magnitude.
2. **`no-air-port`:** Sets $E_{\text{air}} = 0$ while the body gains only $3.924\text{ J}$ of potential energy over the 10 s run, leaving an unexplained deficit of $+2236.105\text{ J}$ ($99.825\%$ of shaft energy).

## 4. `KA-334` Tolerances Registered

Recorded in `crates/frob-conformance/registry/known_answers.toml` and `docs/derivations/sinew-rotor-hover.md` with `PILOT-SINEW-03` as source:
1. Settled hover thrust within **$10^{-6}$ relative** of body weight $mg$ (`tolerance = { kind = "rel", value = "1e-6" }`).
2. Settled ideal induced power $P_i = T^{3/2}/\sqrt{2\rho A}$ and shaft power $P_i/\text{FM}$ within **$10^{-5}$ relative** of their exact hover values.
3. Accumulated body+rotor+air-port energy ledger residual over the 10 s hover-and-climb run at most **$10^{-6}$ of total shaft energy** in double precision.

## 5. Verdict and Handoff to `N15b-23`

- **Verdict:** **`falsifier-rejected`** — a lumped rotor element with one air port and axial momentum-theory inflow $v_i(v_i + v_c) = T/(2\rho A)$ closes the body+rotor+air energy ledger to $2.53 \times 10^{-16}$ of shaft energy ($\ll 10^{-6}$), reproduces settled hover thrust within $7.24 \times 10^{-10}$ ($\ll 10^{-6}$) and settled induced/shaft power within $1.21 \times 10^{-9}$ ($\ll 10^{-5}$), and catches both registered negative controls.
- **Handoff to `N15b-23` (`KILL-SINEW-ROTOR`):** The physics/ledger clause clears with receipt `blake3:0fbda828e1d45e8e7f5b113bf8167608ba6dfebd936cb7713fc08367f91f2ff1`. `N15b-23` (run by a separate recording session) must now evaluate the independent M6 consumer inventory clause and record `docs/adr/ADR-KILL-SINEW-ROTOR-M6.md`.
