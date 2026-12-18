+++
rows = ["KA-990"]
carrier = "N14b-33"
+++

# Skeleton Known Answer `KA-990` (`skel-ka-990-welded-fold-inertia`)

- **Section:** §14.17
- **Owner gate:** GATE-SKEL-11
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** N14b-33

## Case and Truth

- **Case:** Fold of welded child: parent 2 kg (0.02*I at origin) + child 1 kg (0.01*I at (0.3, 0, 0) m)
- **Truth:** Mass 3 kg; CoM (0.1, 0, 0) m; inertia diag(0.03, 0.12, 0.12) at origin and diag(0.03, 0.09, 0.09) kg*m^2 at combined CoM
- **Negative control:** Adding inertias without parallel-axis offset gives 0.03*I (wrong by 0.09 kg*m^2 on two axes); dropping child gives 2 kg (N14b-33)

## Derivation

Exact rational parallel-axis fold: $M = 2 + 1 = 3\,\text{kg}$, $x_c = (2\cdot 0 + 1\cdot 0.3)/3 = 0.1\,\text{m}$; about origin $I_y = I_z = 0.02 + 0.01 + 1(0.3)^2 = 0.12\,\text{kg}\cdot\text{m}^2$, $I_x = 0.03$; about combined CoM $I_y = I_z = 0.12 - 3(0.1)^2 = 0.09\,\text{kg}\cdot\text{m}^2$.
