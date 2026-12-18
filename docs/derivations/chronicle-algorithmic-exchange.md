+++
rows = ["KA-946", "KA-947", "KA-948"]
carrier = "N29b-20, N29b-21, N29b-22, N29b-23, N29b-24"
+++

# Chronicle Algorithmic Exchange vs Constitutive Dissipation (§29.22, KA-946 to KA-948)

Common parameters (binary-exact): $m = 1\,\text{kg}$, $g = 8\,\text{m/s}^2$, duration $4\,\text{s}$, rates $32\,\text{Hz}$, $64\,\text{Hz}$, and $2{,}000\,\text{Hz}$.

- **KA-946 (resting block):** Constitutive dissipation is $0\,\text{J}$ and heat is $0\,\text{K}$ at every rate. Constraint-side algorithmic exchange $-\frac{1}{2} m (g h)^2 / h = -\frac{1}{2} m g^2 h$: $-1\,\text{J/s}$ at $32\,\text{Hz}$, $-0.5\,\text{J/s}$ at $64\,\text{Hz}$, $-0.016\,\text{J/s}$ at $2{,}000\,\text{Hz}$ (predictor side cancels identically). Feeding algorithmic exchange into a $1\,\text{J/K}$ thermal node warms it by $4\,\text{K}$ at $32\,\text{Hz}$ and $2\,\text{K}$ at $64\,\text{Hz}$ over $4\,\text{s}$.
- **KA-947 (sliding block):** Steady sliding at $v = 1\,\text{m/s}$ on $\mu = 0.5$ under $4\,\text{N}$ push dissipates $\mu m g v = 0.5 \cdot 1 \cdot 8 \cdot 1 = 4\,\text{W}$ ($16\,\text{J}$ over $4\,\text{s}$) identically across step sizes.
- **KA-948 (plastic drop):** Normal impact at $v_n = 2\,\text{m/s}$, $e = 0$ dissipates $\frac{1}{2} m (1 - e^2) v_n^2 = 2\,\text{J}$ booked once in the located event interval with $0$ algorithmic exchange on the event.
