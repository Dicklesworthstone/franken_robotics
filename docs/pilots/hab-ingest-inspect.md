# PILOT-HAB-03 — Real-Place Ingestion (Twin-Package Lane): Pre-Inspection Checklist (`N19c-01`)

- **Pilot ID:** `PILOT-HAB-03`
- **Bead:** `N19c-01` (`WP-32`, Milestone `M3`, Tier `[F]` Frontier)
- **Mechanism & tier:** Real-place ingestion, twin-package lane (`frob-scene`, §19.13, Frontier `[F]`)
- **Gated beads:** `["N19c-02", "N19c-03", "N19c-04", "N19c-05", "N19c-07", "BD-398"]` (excludes surveyed proxy `N19c-06`, kill/open decisions `N19c-08..N19c-10`, the drone lane `N33c-25`, and the dressing lane `N19a-40`)
- **Kill gate:** `KILL-INGEST`
- **Fallback (named before inspection, tier `[S]`):** Tape-measure survey authored in the interior grammar with every surveyed dimension recorded as `measured`, labelled as a proxy (`N19c-06`, `KILL-INGEST`)
- **Ceiling (computed before inspection):** `none on decision time` — no effect on decision time; it is the precondition for any Reality claim about one particular real place (North-Star scenario "your own kitchen", §19.13).
- **Status at freeze:** Registered before any real twin package is opened (`ledger_seq = "0001"`, frozen `2026-12-13`). Any post-registration edit voids the pilot.
- **Tool:** Standalone zero-dependency host inspector `tools/pilots/ingest_inspect` (`cargo run --manifest-path tools/pilots/ingest_inspect/Cargo.toml -- <package> --checklist docs/pilots/hab-ingest-inspect.md --json`, `site = "host"`).
- **Privacy rule:** The real twin package remains inside the private root; no private geometry, imagery, coordinates, or paths outside the package's relative manifest keys ever enter the repository or logs (digests, ratios, and checklist verdicts only).

---

## 1. Frozen Seven-Item Inspection Checklist

Every item is answered strictly from the package's files alone with one verdict in `{present, partial, ambiguous, absent}` and the package-relative path and field where it was found (`present` without a path is rejected):

1. **Geometry (`geometry`):** A GLB or mesh with stable feature identifiers (e.g., `hhm_feature_id`), stated units and axis convention, and triangle counts.
2. **Landmarks (`landmarks`, REQUIRED):** At least four labelled 3-D landmarks with coordinates in a stated frame. Compute tetrahedron volume `V = |det[B - A, C - A, D - A]| / 6` and maximum pairwise separation `L`. Passes iff `V >= 0.01 * L^3` (prevents reflection degeneracy `KA-429`, `CX-184`, `CX-185`). Fewer than four landmarks yields `absent` and records `"fewer than four landmarks"`.
3. **Scale witness (`scale_witness`, REQUIRED):** Object or measured baseline, true size, measured size in capture, and stated uncertainty, determining the highest supportable scale label in `{relative-only, estimated, witnessed, surveyed}` (e.g., `0.800 m` true, `0.796 m` measured, `+/- 0.004 m` uncertainty supports `witnessed`; absent witness supports at most `estimated`).
4. **Coverage or confidence (`coverage`, REQUIRED):** Per-region or per-surface coverage/confidence field allowing unobserved undersides and occluded volumes to be marked `unknown` instead of free or solid.
5. **Handedness and up axis (`handedness_and_up_axis`):** Explicitly stated handedness and up-axis convention of the export (e.g., glTF right-handed `+Y` up vs `+Z` up). If unstated by the package files, verdict is `ambiguous`, never `present`.
6. **Articulation (`articulation`, optional):** Hinge axes and motion limits for doors and drawers, if present.
7. **Privacy metadata (`privacy`, optional):** Whether the package explicitly marks itself private (the imported pack is treated as private regardless).

---

## 2. Frozen Falsifier and Decision Rule (Fail-Closed)

- **Required items:** `landmarks`, `scale_witness`, `coverage`.
- **`falsifier-rejected` (`recommendation = "importer-first"`):** All three required items have verdict `present` with non-empty inspected paths, `V / L^3 >= 0.01`, and scale label `witnessed` or `surveyed`. Importer work (`N19c-02..N19c-05`, `N19c-07`, `BD-398`) proceeds on the package as the import contract (`OPEN-HAB-5`).
- **`falsifier-holds` (`recommendation = "upstream-first"`):** Any required item is `absent`, `partial`, or `ambiguous` (fail-closed). The importer is NOT funded on this lane; the first deliverable is upstream work item `FD-FSS-01` (`franken_surveillance_system`: add missing landmarks, scale witness, or coverage), and the interim posture is the surveyed proxy (`N19c-06`). A later re-inspection of a package from a landed `FD-FSS-01` appends a new `[[pilot.result]]`.
- **Class:** Inspection of one package, not a measurement of product code; a second package with a different capture style may differ.
