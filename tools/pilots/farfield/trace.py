"""Stream the pilot measurements into the E2E command's hashed NDJSON capture."""

import json
import sys
from datetime import datetime, timezone


def measurements(report, run_id):
    common = {
        "script": "pilot_farfield",
        "bead": report["bead"],
        "run_id": run_id,
        "seed": report["seed"],
        "protocol_blake3": report["protocol_blake3"],
        "subsample": "all",
    }
    mismatches = violations = comparisons = 0
    for key in ("two_room_dry", "two_room_wet", "open_plan"):
        variant = report[key]
        name = variant["variant"]
        shape = tuple(variant[k] for k in (
            "tiles_x", "tiles_y", "cells_per_tile", "substeps", "num_forks"
        ))
        if (name != key.replace("_", "-") or variant["plant"] != "none"
                or shape != (256, 256, 256, 20, 100) or len(variant["forks"]) != 100):
            raise ValueError(f"{key}: expected the full registered pilot")
        variant_meta = dict(common, variant=name, cells_per_tile=variant["cells_per_tile"])
        dirty = errors = outside = 0
        for index, fork in enumerate(variant["forks"]):
            samples = fork["substep_samples"]
            where = f"{name} fork {index}"
            if fork["fork_idx"] != index or len(samples) != variant["substeps"]:
                raise ValueError(f"{where}: missing or out-of-order measurements")
            if fork["total_tile_updates"] != variant["tiles_x"] * variant["tiles_y"] * len(samples):
                raise ValueError(f"{where}: incomplete tile coverage")
            diff = fork["first_mismatch"]
            if (diff is not None) != (fork["digest_mismatches"] > 0):
                raise ValueError(f"{where}: missing or spurious first mismatch")
            if diff is not None and (diff["reuse"] == diff["no_reuse"]
                    or not 0 <= diff["substep"] < len(samples)
                    or not 0 <= diff["tile_x"] < variant["tiles_x"]
                    or not 0 <= diff["tile_y"] < variant["tiles_y"]):
                raise ValueError(f"{where}: invalid first mismatch")
            row = {k: v for k, v in fork.items() if k != "substep_samples"}
            yield dict(variant_meta, step="fork", event="metric", **row)
            observed = 0
            for k, sample in enumerate(samples):
                if sample["substep"] != k:
                    raise ValueError(f"{where}: expected substep {k}")
                if sample["dirty_tiles"] > sample["cone_tiles"] and not fork["cone_violations"]:
                    raise ValueError(f"{where} substep {k}: unreported cone violation")
                observed += sample["dirty_tiles"]
                yield dict(variant_meta, step="substep", event="metric", fork_idx=index,
                           fork_address=fork["fork_address"], **sample)
            if observed != fork["dirty_tile_updates"]:
                raise ValueError(f"{where}: inconsistent dirty count")
            dirty += observed
            errors += fork["digest_mismatches"]
            outside += fork["cone_violations"]
            comparisons += fork["total_tile_updates"]
        if (dirty, errors, outside) != (variant["total_dirty_updates"],
                                        variant["total_mismatches"],
                                        variant["total_cone_violations"]):
            raise ValueError(f"{name}: fork totals disagree with the report")
        mismatches += errors
        violations += outside
        yield dict(variant_meta, step="variant", event="metric", pooled_a=variant["pooled_a"],
                   pooled_d=variant["pooled_d"], pooled_b=variant["pooled_b"],
                   peak_store_bytes=variant["peak_store_bytes"])
    if (mismatches, violations) != (report["total_mismatches"], report["total_cone_violations"]):
        raise ValueError("variant totals disagree with the report")
    summary = {k: report[k] for k in (
        "two_room_pooled_a", "two_room_pooled_d", "two_room_pooled_b",
        "falsifier_max_dirty_fraction", "falsifier_max_bookkeeping_fraction",
        "total_mismatches", "total_cone_violations", "peak_store_bytes",
        "e0_memory_limit_bytes", "offending_quantities", "verdict",
    )}
    yield dict(common, variant="all", cells_per_tile=256, step="metrics", event="summary",
               tile_comparisons=comparisons, **summary)


if __name__ == "__main__":
    with open(sys.argv[1], encoding="utf-8") as source:
        data = json.load(source)
    for measurement in measurements(data, sys.argv[2]):
        measurement["ts"] = datetime.now(timezone.utc).isoformat(timespec="milliseconds")
        print(json.dumps(measurement, allow_nan=False, separators=(",", ":")))
