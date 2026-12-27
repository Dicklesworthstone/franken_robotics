"""Compare the combi twin's frozen F2861 prediction with ENERGY STAR's measured commercial-oven rows.

ENERGY STAR publishes per-model test results for certified commercial ovens as open dataset c8av-ccf7
(https://data.energystar.gov/resource/c8av-ccf7.json). The rows carry known defects, which are flagged before any
comparison: an input rate typed in watts in the kilowatt column, an input too small for the listed pan count, and
preheat times of 60 min (the length of a test period, not a preheat).

    python3 -I tools/kitchen_demo/energystar_combi.py --rows <c8av-ccf7 rows.json> \
        --prediction tools/kitchen_demo/combi_energystar_prediction.json --prediction-sha256 <frozen hash> \
        --frozen-commit <sha> --out tools/kitchen_demo/combi_energystar_parity.json

The result is a Parity row with status published-anchor: a simulated quantity compared with a figure published for
the same class of oven. It issues no band, and it is never a Reality claim.

A prediction frozen after the rows were fetched (a refit of the twin scored again on the same rows) is marked so: its
freeze shows the prediction was not edited after scoring, not that the rows were unknown when the model was refitted.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import sys
from datetime import datetime
from pathlib import Path

DATASET = "c8av-ccf7"
DATASET_URL = "https://data.energystar.gov/resource/c8av-ccf7.json"
# An entry above this in the kW column is a rating in watts: no listed oven draws a megawatt.
WATTS_TYPED_AS_KW = 1000.0
# A combination oven's elements must heat its pans: below this rating per steam pan the row is not credible.
MIN_KW_PER_PAN = 0.3
# F2861 preheats from a 75 F room to the set point. A listed 60 min is the test period's length, and no electric
# combi in the dataset needs more than half an hour.
MAX_PREHEAT_MIN = 30.0

QUANTITIES = {
    "convection_preheat_min": "convection_mode_pre_heat_time_min",
    "convection_idle_kw": "electric_oven_convection_mode_idle_energy_rate_kw",
    "convection_preheat_kwh": "electric_oven_convection_mode_pre_heat_energy_kwh",
    "steam_preheat_min": "steam_mode_pre_heat_time_min",
    "steam_idle_kw": "electric_oven_steam_mode_idle_energy_rate_kw",
}


def number(value) -> float | None:
    """A dataset cell as a float. Socrata serves some numeric columns as text."""
    if value is None:
        return None
    try:
        x = float(str(value).strip())
    except ValueError:
        return None
    return x if math.isfinite(x) else None


def normalize(row: dict) -> dict:
    """The row's oven class, rating, pan count and measured quantities, with every defect it carries."""
    flags: list[str] = []
    kw = number(row.get("input_rate_kw"))
    if kw is not None and kw <= 0.0:
        flags.append("input_rate_impossible")
        kw = None
    elif kw is not None and kw > WATTS_TYPED_AS_KW:
        kw /= 1000.0
        flags.append("input_rate_in_watts")
    pans = number(row.get("half_size_and_full_size_steam_pan_capacity"))
    if pans is not None and pans <= 0.0:
        flags.append("pan_capacity_impossible")
        pans = None
    if kw is not None and pans is not None and kw / pans < MIN_KW_PER_PAN:
        flags.append("input_rate_below_pan_load")
    values = {name: number(row.get(column)) for name, column in QUANTITIES.items()}
    for name in ("convection_preheat_min", "steam_preheat_min"):
        v = values[name]
        if v is not None and not 0.0 < v <= MAX_PREHEAT_MIN:
            flags.append(name + "_impossible")
            values[name] = None
    upper_kw = kw if kw is not None else math.inf
    for name in ("convection_idle_kw", "steam_idle_kw"):
        v = values[name]
        if v is not None and not 0.0 < v < upper_kw:
            flags.append(name + "_impossible")
            values[name] = None
    # Energy (kWh) over a credible preheat (<= MAX_PREHEAT_MIN = 30 min = 0.5 h) cannot exceed
    # rated power * 0.5 h plus 0.5 kWh for ENERGY STAR's whole-kWh reporting rounding.
    upper_kwh = kw * (MAX_PREHEAT_MIN / 60.0) + 0.5 if kw is not None else math.inf
    v = values["convection_preheat_kwh"]
    if v is not None and not 0.0 < v <= upper_kwh:
        flags.append("convection_preheat_kwh_impossible")
        values["convection_preheat_kwh"] = None
    return {
        "row_id": row.get(":id"),
        "pd_id": int(row["pd_id"]) if row.get("pd_id") is not None else None,
        "brand": row.get("brand_name"),
        "model": row.get("model_number"),
        "product_type": row.get("product_type"),
        "classification": row.get("oven_classification"),
        "fuel": row.get("heat_source_fuel_type"),
        "input_kw": kw,
        "pans": pans,
        "values": values,
        "flags": flags,
    }


def credible(n: dict) -> bool:
    return n["input_kw"] is not None and n["input_kw"] > 0.0 and "input_rate_below_pan_load" not in n["flags"]


def roll_in_class(rows: list[dict], kw_low: float, kw_high: float, pans: float) -> list[dict]:
    """Credible Type II (floor and roll-in) electric combination ovens of the given rating and pan count."""
    out = []
    for n in map(normalize, rows):
        if (n["product_type"] == "Combination" and str(n["classification"]).startswith("Type II")
                and n["fuel"] == "Electric" and credible(n) and kw_low <= n["input_kw"] <= kw_high
                and n["pans"] == pans):
            out.append(n)
    return out


def class_range(members: list[dict], name: str) -> dict | None:
    xs = sorted(m["values"][name] for m in members if m["values"][name] is not None)
    if not xs:
        return None
    return {"min": xs[0], "max": xs[-1], "models": len(xs), "distinct_values": len(set(xs))}


def position(x: float, r: dict | None) -> str:
    if r is None:
        return "no-data"
    return "below" if x < r["min"] else "above" if x > r["max"] else "within"


def predicted(prediction: dict) -> dict:
    p = prediction["prediction"]
    return {
        "convection_preheat_min": p["convection"]["preheatS"] / 60.0,
        "convection_idle_kw": p["convection"]["idleKw"],
        "convection_preheat_kwh": p["convection"]["preheatKwh"],
        "steam_preheat_min": p["steam"]["preheatS"] / 60.0,
        "steam_idle_kw": p["steam"]["idleKw"],
    }


def rows_known_at_freeze(frozen_at: str, fetched_at: str) -> bool:
    """Whether the rows were fetched before the prediction was frozen (both ISO 8601 times)."""
    frozen, fetched = (datetime.fromisoformat(t.replace("Z", "+00:00")) for t in (frozen_at, fetched_at))
    if frozen.tzinfo is None or fetched.tzinfo is None:
        raise ValueError("frozen_at and fetched_at must include timezone offsets")
    return fetched < frozen


def compare(prediction: dict, rows: list[dict], kw_low: float, kw_high: float) -> dict:
    """The Parity row: the frozen prediction beside the chosen model's measured row and its class's range."""
    pd_id, pans = prediction["energyStarPdId"], prediction["pans"]
    chosen = [n for n in map(normalize, rows) if n["pd_id"] == pd_id]
    if len(chosen) != 1:
        raise ValueError(f"ENERGY STAR id {pd_id} matches {len(chosen)} rows")
    row = chosen[0]
    if row["input_kw"] is None or abs(row["input_kw"] * 1000.0 - prediction["run"]["ratedW"]) > 1e-6 or row["pans"] != pans:
        raise ValueError(f"the twin ran at {prediction['run']['ratedW']} W, {pans} pans; the row lists "
                         f"{row['input_kw']} kW, {row['pans']} pans")
    members = roll_in_class(rows, kw_low, kw_high, pans)
    model = predicted(prediction)
    quantities = {}
    for name, x in model.items():
        measured = row["values"][name]
        r = class_range(members, name)
        quantities[name] = {
            "predicted": x,
            "measured": measured,
            "gap": None if measured is None else x - measured,
            "ratio": None if not measured else x / measured,
            "class": r,
            "class_position": position(x, r),
        }
    return {"row": row, "class_members": [m["pd_id"] for m in members], "quantities": quantities}


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--rows", type=Path, required=True)
    ap.add_argument("--prediction", type=Path, required=True)
    ap.add_argument("--prediction-sha256", required=True)
    ap.add_argument("--frozen-commit", required=True)
    ap.add_argument("--fetched-at", required=True)
    ap.add_argument("--kw-low", type=float, default=37.0)
    ap.add_argument("--kw-high", type=float, default=38.5)
    ap.add_argument("--out", type=Path, required=True)
    a = ap.parse_args(argv)
    frozen = a.prediction.read_bytes()
    digest = hashlib.sha256(frozen).hexdigest()
    if digest != a.prediction_sha256:
        raise SystemExit(f"prediction hash {digest} is not the frozen {a.prediction_sha256}")
    rows_bytes = a.rows.read_bytes()
    prediction = json.loads(frozen)
    result = compare(prediction, json.loads(rows_bytes), a.kw_low, a.kw_high)
    rows_known = rows_known_at_freeze(prediction["frozenAt"], a.fetched_at)
    record = {
        "schema": "frob-parity-row-v1",
        "reality": "published-anchor",
        "status": "Parity",
        "subject": "combi twin (FrankenSim Oven fitted to ASTM F2861 report 501322027.00-R0, scaled) behind the "
                   "kitchen meal panel's combi kW and kWh",
        "source": {"dataset": DATASET, "url": DATASET_URL, "fetched_at": a.fetched_at,
                   "rows_sha256": hashlib.sha256(rows_bytes).hexdigest()},
        "prediction": {"file": str(a.prediction), "sha256": digest, "frozen_commit": a.frozen_commit,
                       "frozen_at": prediction["frozenAt"], "twin_wasm_sha256": prediction["twin"]["wasmSha256"],
                       **({"twin_source": prediction["twin"]["source"]} if "source" in prediction["twin"] else {}),
                       **({"rows_known_at_freeze": True} if rows_known else {})},
        "class_filter": {"product_type": "Combination", "classification": "Type II", "fuel": "Electric",
                         "input_kw": [a.kw_low, a.kw_high], "steam_pans": prediction["pans"]},
        **result,
        "notes": [
            "The dataset lists convection preheat energy in whole kWh, so that row is compared to +/- 0.5 kWh.",
            "The twin's cavity is the commissary roll-in's 640 x 700 x 1680 mm; the dataset lists no cavity.",
            "Parity only: published test conditions are loose, and one listed model is not a calibration.",
            *(["These rows had been read before this prediction was frozen. The twin's parameters are fitted to its "
               "F2861 reference record alone, and no listed model is fitting data."] if rows_known else []),
        ],
    }
    a.out.write_text(json.dumps(record, indent=2, sort_keys=True) + "\n")
    print(json.dumps({name: {k: q[k] for k in ("predicted", "measured", "ratio", "class_position")}
                      for name, q in result["quantities"].items()}, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
