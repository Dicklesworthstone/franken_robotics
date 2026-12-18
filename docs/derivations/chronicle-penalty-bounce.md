+++
rows = ["KA-709"]
carrier = "N29b-02, N29a-22, N29b-03, N29b-04, N29b-06"
+++

# KA-709: chronicle-penalty-bounce (§29.9, §29.19)

An explicit penalty spring stepped near its stability limit returns more kinetic energy than was stored during penetration, raising `energy-created` and `contact-active`. Under the convex contact law, dissipation is non-negative by construction and raises neither flag (`GATE-CHRON-08`). Negative control: switching the created-energy audit off allows the bouncing policy to win.
