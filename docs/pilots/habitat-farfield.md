# PILOT-FARFIELD-01 · far-field field reuse across forks

Frozen `2026-12-13` for `N19c-33`, `WP-73`, `§19.21`, `KILL-FARFIELD`, `GATE-HAB-15`.

> **Authority note on pilot identifier:** `registries/gates.toml` (`KILL-FARFIELD`,
> `reads = ["PILOT-FARFIELD-01", "GATE-HAB-15"]`) and
> `crates/frob-conformance/src/register/habitat.rs` register the canonical identifier
> `PILOT-FARFIELD-01`. Per `AGENTS.md`, the registry row supersedes the bead text's
> draft "set `C`" phrasing.

This Moonshot (`tier = "M"`) pilot gates the mechanism and gate beads `N19c-34`,
`N19c-35`, and `N19c-36` inside `WP-73`. The kill decisions `N19cp1-02` (stage A) and
`N19c-37` (stage B) are intentionally excluded from `gated_beads` so they close
whichever way the pilot falls.

## 1. Ceiling of the benefit (stated before any speed test)

Let $a$ be the share of a fork's compute spent on field tile updates, $d$ the dirty
fraction of tile updates recomputed in the fork, and $b$ the bookkeeping fraction
(forming `TileKey` hashes, store lookups, and hashing dirty outputs) divided by full
no-reuse fork time. A fork costs

$$C = (1 - a) + a \cdot d + b$$

of a full recomputation, with speedup factor $F = 1 / C$.

With every far tile clean ($d = 0$) and $b = 0.01$, the ceiling factor is
$1 / ((1 - a) + b)$:

| $a$ | $d$ | $b$ | Cost $C$ | Factor $F$ | Scope |
|---:|---:|---:|---:|---:|---|
| 0.95 | 0.02 | 0.01 | 0.079 | 12.7 | Living-field fork inside regime ($a \ge 0.8$) |
| 0.95 | 0.0421 | 0.01 | 0.100 (0.099995) | 10.0 | Threshold $d = (0.1 - 0.05 - 0.01)/0.95 = 0.0421$ |
| 0.90 | 0.02 | 0.01 | 0.128 | 7.8 | Living-field fork inside regime ($a \ge 0.8$) |
| 0.20 | 0.00 | 0.01 | 0.810 | 1.23 | Rejected whole-world claim (`CXH-C`, $a < 0.8$) |

At $d = 0, b = 0.01$: $a = 0.20 \Rightarrow 1/0.81 = 1.23$, $a = 0.80 \Rightarrow
1/0.21 = 4.76$ ($\approx 4.8$), $a = 0.95 \Rightarrow 1/0.06 = 16.7$.

**Scope restriction:** This ceiling applies **only** to forks of worlds with living
fields whose measured phase-ledger tile share satisfies $a \ge 0.8$. It does not apply
to first runs, whole-world reuse, or robot-centred scenes with small film patches
(where $a$ is small and no dirty fraction helps). Because this standalone pilot has no
rigid-body, contact, sensor, or controller solve, its measured $a$ is an upper bound
near $1$; eligibility of real living-world fixtures is decided separately against the
phase ledger at `KILL-FARFIELD` stage B (`N19c-37`).

## 2. Frozen fixture, discretization, and scale choice

All discretization and run-size choices below are frozen before execution and cannot be
changed after data are collected.

- **Tile grid:** $256 \times 256$ tiles ($65{,}536$ tiles total), indices
  $(t_x, t_y) \in [0, 255]^2$.
- **Cells per tile (registered scale choice per §6):** full §19.10.3 size,
  $16 \times 16 = 256$ cells per tile ($1{,}024$ bytes per tile at `u32` film quanta;
  $16{,}777{,}216$ cells across the full grid).
- **Substep horizon and fork count:** $4$ pre-fork setup substeps for the parent to
  establish active lubrication spreading, followed by a fork window of $K = 20$
  substeps (matching the worked stencil-cone horizon of §19.21: row cone $210$ and
  plane cone $10{,}660$). All $100$ forks (`fork_idx = 0..100`, drawn deterministically
  from `--seed 0x5eed0F21`) run in **both** the reuse arm and the no-reuse arm across
  all three variants.
- **Envelope compliance (`E0`):** The parent fork-window store is content-addressed by
  32-byte `BLAKE3` digest, so dry or unchanged tiles are stored once ($1{,}024$ bytes).
  Peak store bytes are logged explicitly against the $16\text{ GiB}$ `E0` cap; runtime
  runs single-threaded per arm on the host CPU inside the 1-hour `E0` wall cap.
- **Three variants:**
  1. **`two-room-dry` (falsifier arm 1):** Impermeable dividing wall along the vertical
     tile boundary between $t_x = 127$ and $t_x = 128$ for every $t_y$ except an open
     doorway $t_y \in [126, 130)$. Initial Room 1 spill on $t_x \in [116, 126),
     t_y \in [122, 134)$ at depth $400$ quanta; Room 2 ($t_x \ge 128$) starts dry ($0$
     quanta). A scripted robot contact patch starts at $(t_x = 120, t_y = 128)$ and
     moves within Room 1 ($t_x \le 125$), depositing and dragging film. Each fork
     alters the scripted path at fork substep $0$ (turn, stop, or speed up, selected
     deterministically by fork address).
  2. **`two-room-wet` (falsifier arm 2):** Identical wall, doorway, and Room 1 spill
     and robot path, plus an actively spreading spill in Room 2 on
     $t_x \in [180, 196), t_y \in [120, 136)$ at depth $500$ quanta. Room 2 evolves
     at every substep identically in parent and fork, exercising reuse of actively
     changing far-field tiles.
  3. **`open-plan` (diagnostic beside two-room; excluded from falsifier):** Dividing
     wall removed, with a continuous wet region $t_x \in [112, 144),
     t_y \in [112, 144)$ at depth $400$ quanta around the robot path so disturbances
     spread across $t_x = 128$ bounded only by the stencil cone.

## 3. Exact integer thin-film kernel and `TileKey`

- **Film state:** Exact integer film quanta $h \in \mathbb{Z}_{\ge 0}$ (`u32`,
  $1\text{ quantum} = 1\,\mu\text{m}$). Zero floating-point state enters any tile or
  digest, guaranteeing identical tile digests and identical $d$ across platforms.
- **Conservative finite-volume update:** Each interior and cross-tile non-wall face
  between adjacent cells $(h_L, h_R)$ evaluates:
  1. Gravity spreading in the lubrication limit with arithmetic-mean-of-cubes mobility
     $m = h_L^3 + h_R^3$ (`u64`):
     $$f_{\text{grav}} = \min\!\left(\left\lfloor \frac{m \cdot |h_L - h_R|}{2^{28}} \right\rfloor,\ \left\lfloor \frac{\max(h_L, h_R)}{8} \right\rfloor\right)$$
     directed from higher to lower $h$.
  2. Sliding-contact upwind transport across faces under an active contact patch with
     velocity $(v_x, v_y) \in \{-1, 0, +1\}^2$:
     $$f_{\text{adv}} = \min\!\left(\left\lfloor \frac{h_{\text{up}} \cdot |v|}{4} \right\rfloor,\ \left\lfloor \frac{h_{\text{up}}}{8} \right\rfloor\right)$$
     directed along the face velocity.
  3. Total face flux is clamped to $\lfloor h_{\text{src}} / 8 \rfloor$ and applied
     antisymmetrically ($F_{L \to R} = -F_{R \to L}$), guaranteeing $h \ge 0$ and exact
     volume conservation up to explicit paired contact-patch deposit/pickup events.
  4. Faces lying on the dividing wall ($t_x = 127 \mid 128$, $t_y \notin [126, 130)$)
     or domain boundary have identically zero flux.
- **Content digest and `TileKey`:**
  - `ContentDigest = BLAKE3(256 little-endian u32 cells)` ($1{,}024$ bytes).
  - `TileKey = BLAKE3(domain="frob.farfield.tilekey/1", field_kind=1u32, contract_ver=1u32, kernel_ver=1u32, substep_u32, center_digest, north_digest, south_digest, east_digest, west_digest, event_digest)`.
  - Boundary or wall-blocked neighbour slots carry fixed domain-separated sentinel
    digests (`WALL_SENTINEL` / `OOB_SENTINEL`).
  - `event_digest` hashes the deterministic event stream overlapping the tile at that
    substep (patch cells, velocity, deposit/pickup quanta, or no-op fixture overlap).

## 4. Falsifier, controls, and decision rule

The pilot records a **pass** (`verdict = "falsifier-rejected"`) iff **all** of the
following hold:

1. Pooled dirty fraction $d \le 0.0421$ ($4.21\%$) on **both** two-room variants
   (`two-room-dry` and `two-room-wet`).
2. Pooled bookkeeping fraction $b \le 0.05$ ($5.0\%$) on **both** two-room variants
   (`two-room-dry` and `two-room-wet`).
3. **Zero** tile digest mismatches across every tile, every substep, and all $100$
   forks in every variant (`digest_mismatches == 0`).
4. The dirty set never exceeds the exact stencil cone in any fork or substep.
5. All known answers, the null-fork check, `CXH-C` rejection, and all three planted
   negative controls pass:
   - `key-without-events` (omits `event_digest` from `TileKey`) produces
     `digest_mismatches > 0`.
   - `recompute-flags` (keys on "was recomputed" flags instead of content digests)
     fails to stop spreading after a content-preserving door/no-op event.
   - `key-without-stencil` (omits cardinal neighbour digests from `TileKey`) produces
     `digest_mismatches > 0` when film crosses a tile edge.

If any falsifier clause fails ($d > 4.21\%$, $b > 5\%$, or $\ge 1$ digest mismatch),
the pilot records `verdict = "falsifier-holds"`, the mechanism is not funded, and
`KILL-FARFIELD` stage A (`N19cp1-02`) fires with fallback *"full-replay forks, exact
and with no dependency tracking"*.
