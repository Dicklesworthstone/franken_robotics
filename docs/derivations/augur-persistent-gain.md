+++
rows = ["KA-630"]
carrier = "N25a-03, N25a-02, N25d-37"
+++

# augur-persistent-gain (KA-630)

- **KA-630** (`GATE-AUGUR-02`, `M1`, `DESIGN`): Persistent gain: out-and-back with g in {1, 2} -> Net 0 with a fixed gain; {-1, 0, 1} when the gain is resampled. Control: Resampling a declared-persistent parameter (world.persistence) (N25a-03, N25a-02).
  - Derivation: Fixed gain: g - g = 0; resampled gain: g_1 - g_2 in {-1, 0, 1}.
