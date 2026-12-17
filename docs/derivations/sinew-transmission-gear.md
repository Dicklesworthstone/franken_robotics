+++
[[row]]
id = "KA-320"
carrier = "N15a-17, N15a-18"
tests = ["frob-actuate::back_driven_values_ka320 (N15a-17)", "frob-actuate::gear_back_driven_exact (N15a-18)"]

[[row]]
id = "KA-323"
carrier = "N15a-18"
tests = ["frob-actuate::po_sinew_03_identity (N15a-18)", "frob-actuate::po_sinew_03_wrong_sign_rejected (N15a-18)"]
+++

# Four-Quadrant Gear Loss and Ideal Gear Law (PO-SINEW-03)

## Four-Quadrant Back-Driven Gear (KA-320)

Given gear ratio $N = 10$, back-driving efficiency $\eta_b = 0.8$, and external load driving the
joint at $\tau_{\text{joint}} = 10\text{ N}\cdot\text{m}$ and $\omega_{\text{joint}} = 1\text{ rad/s}$:

- Mechanical power entering from the load: $P_{\text{in}} = 10 \times 1 = 10\text{ W}$.
- Motor angular velocity: $\omega_{\text{motor}} = N\,\omega_{\text{joint}} = 10\text{ rad/s}$.
- Four-quadrant back-driving torque: $\tau_{\text{motor}} = \eta_b\,\tau_{\text{joint}}/N = 0.8 \times 10 / 10 = 0.8\text{ N}\cdot\text{m}$.
- Power arriving at motor shaft: $P_{\text{out}} = 0.8 \times 10 = 8\text{ W}$; dissipation $P_{\text{loss}} = 10 - 8 = 2\text{ W} \ge 0$.
- **Negative control (single multiplier in all quadrants, `BD-074:mutant-gear-single-eta`):**
  Applying $\tau_{\text{joint}} = \eta N \tau_{\text{motor}}$ in reverse gives
  $\tau_{\text{motor}} = 10/(0.8 \times 10) = 1.25\text{ N}\cdot\text{m}$ and $P_{\text{out}} = 12.5\text{ W}$,
  creating $2.5\text{ W}$ out of nothing; refused under `FROB-REF-130`.

## Ideal Gear Law (KA-323, PO-SINEW-03)

For a lossless transformer of ratio $r$ connecting effort/flow pairs $(e_1, f_1)$ and $(e_2, f_2)$:

$$f_2 = r\,f_1, \qquad e_1 = -r\,e_2 \implies e_1\,f_1 + e_2\,f_2 = (-r\,e_2)\,f_1 + e_2\,(r\,f_1) = 0.$$

Negative control (`N15a-18:mutant-gear-law-wrong-sign`): $e_1 = +r\,e_2$ leaves $2\,r\,e_2\,f_1 \ne 0$.

## Error Budget

- Exact rational/polynomial identities on host (`GATE-SINEW-08`, G1/G0 · host).
