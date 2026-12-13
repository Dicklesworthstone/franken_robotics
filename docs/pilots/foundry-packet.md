# PILOT-FOUNDRY-02 · build packet export, four-format geometry parity, and independent verification

Frozen 2026-12-13 for `N31b-09`, `WP-71`, §31.12, §31.10, §31.19 (pilot table row 3), `KILL-PACKET`, `GATE-FOUNDRY-09`, `GATE-FOUNDRY-10`.
This pilot gates `N31a-26`, `N31a-27`, `N31a-28`, `N31a-29`, `N31a-34`, `N31a-35`, `N31a-36`, `N31a-37`, `N31a-39`, `N31a-40`, `N31a-41`, `N31a-42`, `N31a-43`, `BD-405`, `BD-407`, and `BD-408` individually.
`N31b-19` decides `KILL-PACKET` at M5.

No geometry file, packet directory, or measurement run has been executed before this
protocol is committed and hashed into `crates/frob-conformance/registry/pilots.toml`.

## 1. Frozen Parts

1. **Made part (`tube-256`):** a faceted circular hollow tube centered about its centroid `(0, 0, 0)` with axis along `+z`:
   - Outer radius $r_o = 0.015\text{ m}$ ($15\text{ mm}$), inner radius $r_i = 0.013\text{ m}$ ($13\text{ mm}$), wall thickness $w = r_o - r_i = 0.002\text{ m}$ ($2\text{ mm}$).
   - Length $L = 0.20\text{ m}$ ($z \in [-0.10, +0.10]\text{ m}$).
   - Angular discretization: $N = 256$ equal sectors ($\theta_k = 2\pi k / 256$, $k = 0 \dots 255$).
   - Material density $\rho = 2{,}700\text{ kg/m}^3$ (aluminium), process `cnc-3axis`.
   - Topology: $V = 4 \times 256 = 1{,}024$ vertices, $F = 8 \times 256 = 2{,}048$ outward-oriented triangles, $E = 3{,}072$ edges, Euler characteristic $\chi = V - E + F = 0$ (closed 2-manifold of genus 1).
   - Analytic faceted prism cross-section area:
     $$A_{\text{fac}} = \frac{N}{2}\sin\!\left(\frac{2\pi}{N}\right)\left(r_o^2 - r_i^2\right) = 1.7591152605223528 \times 10^{-4}\text{ m}^2 \approx 1.75912 \times 10^{-4}\text{ m}^2.$$
   - Analytic faceted prism volume and mass:
     $$V_{\text{fac}} = A_{\text{fac}} L = 3.5182305210447056 \times 10^{-5}\text{ m}^3,\quad m_{\text{fac}} = \rho V_{\text{fac}} = 0.09499222406820705\text{ kg} \approx 0.094992\text{ kg}.$$
   - Smooth-tube plausibility values: $m_{\text{smooth}} \approx 0.0950\text{ kg}$, axial inertia $I_{zz,\text{smooth}} \approx 1.87 \times 10^{-5}\text{ kg}\cdot\text{m}^2$, transverse inertia $I_{xx,\text{smooth}} = I_{yy,\text{smooth}} \approx 3.26 \times 10^{-4}\text{ kg}\cdot\text{m}^2$.
   - Export frame: vertices are constructed in natural double precision (`f64`) about the part centroid `(0, 0, 0)` (not pre-rounded to `f32`), so binary STL and GLB single-precision truncation is measured directly against the $10^{-6}$ cross-export threshold.

2. **Purchased part (`act-01`):**
   - One rotary actuator referenced strictly by component card identifier `CARD-ACT-PILOT-01`, quantity `1`, with **no price** field anywhere in the card or packet.
   - Because `registries/cards/` holds zero `.fcard` entries prior to `BD-069` (`registries/cards/README.md`), the pilot registers a schema-valid `frob.card/1` actuator card fixture (`tools/pilots/foundry_packet/cards/CARD-ACT-PILOT-01.fcard`, validated against `schemas/registries/card.schema.json`) that the independent verifier resolves by ID.

## 2. Seven-Step Procedure Against Sibling Libraries (`fs-io`, `fs-rep-mesh`, `fs-fab`)

1. **Mesh validity (Step 1):** check the made part's mesh (`Soup`) with `fs_rep_mesh::assess_quality`, `fs_rep_mesh::HalfEdgeMesh::from_triangles`, and `fs_io::quarantine::promote` (`max_hole_edges = 0`): watertight (`boundary_edges == 0`), manifold (`nonmanifold_edges == 0`, half-edge build succeeds), outward-oriented (`orientation_conflicts == 0`, `outward_oriented == true`).
2. **STL, 3MF, and GLB export and read-back (Step 2):**
   - Write binary STL with `fs_io::stl::write_stl`; read back with `fs_io::stl::read_stl`.
   - Write 3MF with `fs_io::export_3mf`. Because `fs_io::export_3mf` hardcodes `unit="millimeter"` without scaling metre input (`frankensim/crates/fs-io/src/export.rs:109`), the writer passes the mesh scaled by $1{,}000$ (metres $\to$ millimetres) so the file's geometry matches its declared unit, and the reader parses the STORED-ZIP/XML `3D/3dmodel.model` and converts back to SI metres by the declared `unit` attribute.
   - Write GLB with `fs_io::export_glb` (glTF 2.0 metres, `f32` `VEC3` positions, `u32` indices); read back by parsing the GLB JSON + BIN chunks.
   - Recompute triangle count and signed volume for each file.
3. **STEP syntax write, parse, decode, and bit-exact re-emit (Step 3):**
   - Construct the syntax-level ISO 10303-21 `StepDocument` (`CONFIG_CONTROL_DESIGN`, dense IDs: $V$ `CARTESIAN_POINT`, $F$ triples of `POLY_LOOP`/`FACE_OUTER_BOUND`/`FACE`, 1 `CLOSED_SHELL`, 1 `FACETED_BREP`; total instances $N = 3F + V + 2 = 7{,}170$).
   - Serialize with `fs_io::write_step_with_limits` (default `StepLimits`), parse with `fs_io::parse_step_with_limits`, decode with `fs_io::decode_faceted_brep_with_limits` (default `StepFacetedLimits`), verify closedness/manifoldness via `fs_io::import_faceted_brep`, and re-emit with `fs_io::export_decoded_faceted_brep_with_limits`.
   - Independently parse and decode the re-emitted STEP bytes and assert every coordinate IEEE-754 bit pattern and every triangle vertex index replays identically to the model.
4. **Mass properties (Step 4):** compute exact polyhedral mass $m$, centre of mass $\mathbf{c}$, and $3 \times 3$ centroidal inertia tensor $\mathbf{I}$ by signed tetrahedron decomposition from the model mesh and from each of the four exported files (`stl`, `3mf`, `glb`, `step`).
   - Comparison metrics against threshold $10^{-6}$:
     - Mass: $|m_{\text{file}} - m_{\text{model}}| / m_{\text{model}}$.
     - Centre of mass: $\|\mathbf{c}_{\text{file}} - \mathbf{c}_{\text{model}}\|_2 / \max(\|\mathbf{c}_{\text{model}}\|_2, L_{\text{ref}})$ with $L_{\text{ref}} = L = 0.20\text{ m}$ (also recording absolute $\|\Delta \mathbf{c}\|_2$ in metres, since $\mathbf{c}_{\text{model}} = (0, 0, 0)$).
     - Inertia tensor: for each diagonal entry $I_{aa}$ ($a \in \{x, y, z\}$), $|I_{aa,\text{file}} - I_{aa,\text{model}}| / I_{aa,\text{model}}$; for each off-diagonal entry $I_{ab}$ ($a \neq b$, zero at nominal), $|I_{ab,\text{file}} - I_{ab,\text{model}}| / I_{zz,\text{model}}$.
     - Overall `mass_rel_diff_max` is the maximum of these metrics across all four files and `mass.json`.
5. **Manufacturability report (Step 5):** evaluate the made part against sibling `fs_fab::check_all`:
   - `fs_fab::min_feature_size(1.0)` against the $2.0\text{ mm}$ wall thickness (margin $+1.0\text{ mm}$).
   - `fs_fab::cnc_tool_radius(3.0)` against the $13.0\text{ mm}$ internal bore radius (margin $+10.0\text{ mm}$).
6. **Minimal pilot packet directory (Step 6):** written into a scratch directory (labelled `pilot_artifact: true`, never placed in any store of real packets):
   - `manifest.json` (`schema: "frob.build/1"`, identities, four no-authorization flags `execution_authorized`, `hardware_safety_signoff`, `sim_to_real_certified`, `fabrication_released` all literal `false`, `reality: "no-claim"`, `review: "no-claim"`, `units: "SI"`, `exploratory: false`, `pilot_artifact: true`, sorted `files` table with plain BLAKE3 hex and byte size for every other file).
   - `parts.json`, `geometry/tube-256.{stl,3mf,glb,step}`, `mass.json`, `tolerances.json` (1 feature), `harness.json` (1 net with 2 ends), `schedule.json` (1 joint referencing `CARD-ACT-PILOT-01`), `fab.json`.
   - Every JSON section carries the four no-authorization flags (`false`) in its header.
7. **Separate independent verification script (Step 7):** a standalone Python script (`tools/pilots/foundry_packet/verify_packet.py`, sharing zero code with the Rust writer) recomputes every file's BLAKE3 digest itself, enforces all four no-authorization flags (`false`) in `manifest.json` and every JSON section, verifies `reality == "no-claim"`, `review == "no-claim"`, `units == "SI"`, confirms no unlisted or missing files exist, resolves `CARD-ACT-PILOT-01` against the card directory and confirms no price field appears, verifies the harness net has 2 ends and the schedule joint references a resolved actuator card, parses all four geometry files independently from raw bytes, and compares triangle counts and mass/CoM/inertia against `mass.json` and the analytic model within $10^{-6}$.

## 3. Falsifier, Controls, and Decision Rule

- **Falsifier:** any cross-export mismatch (mass, centre of mass, or inertia differing by more than $10^{-6}$ relative among the model, `mass.json`, and the four geometry files; or any triangle count differing from $2{,}048$) OR any failed round trip (STEP replay refuses, or any mesh format fails read-back or validity checks).
- **Controls (all five must pass before accepting any verdict):**
  1. *Known answer (tetrahedron STEP):* regular/unit tetrahedron ($V = 4, F = 4$) through Step 3 produces exactly $3(4) + 4 + 2 = 18$ STEP instances and a bit-exact replay.
  2. *Potency — open shell:* removing one triangle from the mesh is refused at Step 1 (mesh validity / quarantine promotion) and at Step 3 (`import_faceted_brep` rejects open shell with `BoundaryEdge`).
  3. *Potency — flipped coordinate bit:* flipping one IEEE-754 bit (1 ULP) of one `CARTESIAN_POINT` coordinate after the STEP write makes the bit-exact replay check refuse with a coordinate-bit mismatch.
  4. *Potency — mutated authorization flag:* a scratch copy of the packet with `fabrication_released: true` in `manifest.json` is rejected by the separate independent verification script (`verify_packet.py`).
  5. *Potency — millimetre STL unit error:* an STL of the same tube written in millimetres (coordinates scaled $\times 10^3$) is rejected by Step 7 (`verify_packet.py`) with reported volume ratio $10^9$ (within $10^{-5}$ relative of $10^9$).
- **Determinism:** a second independent run into a second scratch directory must produce byte-identical files (identical BLAKE3 digests for every file in the packet, including `manifest.json`).
- **Verdict mapping (`frob.gauntlet.pilot/1`):**
  - `falsifier-rejected` iff all 7 steps succeed, `mass_rel_diff_max <= 1e-6`, every format has `2048` triangles, STEP has `7170` instances with `replay_bit_exact == true`, determinism matches byte for byte, and all 5 controls pass.
  - `falsifier-holds` if any cross-export mismatch $> 10^{-6}$ or any round-trip failure occurs (consequence recorded: the reduced packet — parts list, mass properties, and STL only, with STEP and harness deferred — is the fallback plan under `KILL-PACKET`).
- **Ceiling:** no time claim. The pilot shows whether a two-part packet can be produced and independently verified against sibling libraries; it claims no authoring-time or runtime speedup.
- **Tool:** standalone Rust pilot writer `tools/pilots/foundry_packet` linked directly against pinned sibling `frankensim` (`472fde6211d854e4d2c56ba8c234ccd973d9b19a`: `fs-io`, `fs-rep-mesh`, `fs-fab`, `fs-geom`, `fs-exec`, `fs-blake3`), paired with independent verifier `tools/pilots/foundry_packet/verify_packet.py` and driven by `scripts/pilots/foundry_packet.sh`.
