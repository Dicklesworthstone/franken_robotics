# ADR-DEC-N34-27: Schema-Named Files Beyond the Thirteen Canonical Formats (`formats` vs `records`)

- **ID:** `ADR-DEC-N34-27`
- **Status:** `accepted (2026-12-21)`
- **Governing bead:** `N34-27` (`frob-n34-27-jik2`)
- **Downstream impact:** 2,478 open beads
- **First milestone:** `M0` / `M1`
- **Plan references:** `ADR-WS-03`, `registries/formats.toml`, `GATE-WS-02`

## Context & Verified Ground Truth

1. `registries/formats.toml` registers exactly **13 canonical artifact formats** (`.fbot`, `.fmodule`, `.fcard`, `.fscene`, `.fclear`, `.ftask`, `.fmission`, `.fenergy`, `.fskill`, `.fmcw`, `.frun`, `.fbuild`, `.frobcert`), each with one owner crate, one canonical parser, `GATE-WS-02` round-trip/version/owner-routing refusals, and content-addressed artifact identity.
2. Chapters also produce schema-named JSON/TOML files outside those 13 (e.g., `frob.stack-receipt/1`, `frob.fingerprint/1`, `frob.review/1`, `frob.ground.protocol/1`, `frob.plan/1`, `frob.registration/1`, `frob.scene.edit/1`, `frob.scene.survey/1`, `frob.task.overlay/1`, `frob.group.element/1`, `frob.study.manifest/1`, `frob.fork.children/1`, `frob.scene.grid/1`, `frob.scene.recipe/1`, `frob.sense.calib.edges/1`, `frob.shield.subsystem/1`, `frob.core-table/1`).

## Recommended Decision

**Keep `registries/formats.toml` strictly at the 13 canonical artifact formats; classify all other schema-named documents as `records` (fail-closed default) unless promoted by a dedicated ADR.**

- **Format (registered in `registries/formats.toml`):** Cross-subsystem exchanged artifacts cited by content digest across runs (`GATE-WS-02` applies in full; owner-routing & view-is-not-identity refusals enforced).
- **Record (default for schema-named files outside the 13):** Canonical JSON or TOML validated against a committed schema under `schemas/<schema>.json`, written via `frob-core::canon`, carrying explicit `schema = "frob.<name>/<ver>"`, NOT hashed as an artifact format in `formats.toml`.
- **Promotion criterion:** A record is promoted to `registries/formats.toml` ONLY if two or more subsystems cite it by immutable artifact identity across independent runs AND an ADR adds its owner, parser, and `GATE-WS-02` row.

## Fail-Closed Interim Posture (Until Owner Ratification)

No chapter adds ad-hoc rows to `registries/formats.toml` or bypasses `schemas/` validation; every schema-named non-format file defaults to `record` with strict schema validation and zero silent identity hashing.

## Alternatives Excluded

- **Register every schema-named file as a format:** Inflates `formats.toml` and `GATE-WS-02` from 13 to 30+ formats, forcing full artifact-store plumbing onto ephemeral CLI path inputs (`--grid`, `--edit`, `--overlay`).
- **Allow unschematized ad-hoc JSON/TOML files:** Breaks `ADR-WS-03` canonical-writer and version-refusal invariants.

## Enforced by

- `xtask check-generated` (`format_and_verb_schemas`, `schemas/` orphan check).
- `GATE-WS-02` format registry conformance tests.

## Revisit when

- Any milestone exit introduces a new cross-run content-addressed artifact cited by multiple subsystems.

## Ratification (2026-12-21)

**Accepted as recommended: thirteen formats, and every other schema-named file is a record.** The project owner delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21.
