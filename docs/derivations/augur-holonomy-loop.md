+++
rows = ["KA-649"]
carrier = "N25c-42, N25c-43, N25c-44, N25c-45, N25d-39"
+++

# augur-holonomy-loop (KA-649)

- **KA-649** (`GATE-AUGUR-20`, `M6`, `DESIGN`): Differential-drive loop, half-track w, wheel radius rho, wheel angle delta -> Sideways displacement 4*w*(1 - cos(rho*delta/(2*w))); zero net yaw and advance; reversed loop gives the opposite. Control: none stated.
  - Derivation: DESIGN proposed tolerance (GATE-AUGUR-20): abs <= 1e-9 m host, <= 1e-8 m referee. DESIGN proposed control (N25-KA/N38b-33): orientation-blind loop integrator and small-angle 2*w*theta^2 at theta=1.
