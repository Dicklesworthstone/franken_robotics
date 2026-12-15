+++
[[row]]
id = "KA-539"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "fleet_scene_regeneration_scene_id (BD-370)"]
carrier = "BD-370"
+++

# Cross-Machine Scene Regeneration Identity (`spark-scene-regeneration`, KA-539)

- **Authority:** §21.17, §21.23, Appendix M.20, `N21-KA` Note 7.
- **Gate:** `GATE-SPARK-13` (M4).
- **Classification:** `DESIGN`.

## Specification

Regenerating a scene on the peer machine (Linux `trj` vs macOS M5 Ultra) from its deterministic recipe and seed produces the exact same content-addressed `SceneId` (`G5` determinism on `host`).

## Negative control

Plant `N21c-31:spark.generator-constant`: altering one constant inside the scene generator changes `SceneId` and must be caught at `GATE-SPARK-13`.
