+++
rows = ["KA-707"]
carrier = "BD-092, N29b-01"
+++

# KA-707: chronicle-pendulum-ledger (§29.9, §29.19)

Point mass $m = 1\,\text{kg}$ on massless rod $l = 1\,\text{m}$, $g = 9.81\,\text{m/s}^2$, released at rest from $\theta_0 = 60^\circ$ ($\cos 60^\circ = 1/2$) with viscous joint damping $c = 0.5\,\text{N}\cdot\text{m}\cdot\text{s/rad}$ for $60\,\text{s}$.

$$\Delta U = -m g l (1 - \cos 60^\circ) = -1 \cdot 9.81 \cdot 1 \cdot 0.5 = -4.905\,\text{J}.$$

By $t = 60\,\text{s}$ kinetic energy decays below $10^{-12}\,\text{J}$, so joint damping dissipation plus numerical residual equals $4.905\,\text{J}$ and the ledger balance closes within $10^{-9}$ relative (`GATE-CHRON-03`). Negative control: a sign error seeded at one port is localized to that port (`BD-092`, `N29b-01`).
