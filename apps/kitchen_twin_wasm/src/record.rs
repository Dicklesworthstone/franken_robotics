//! Reading FrankenSim's measured appliance records and material cards.

use fs_scenario::kitchen::{JsonValue, parse_canonical_json};

/// Parse a FrankenSim reference record.
///
/// # Errors
/// The text is not canonical JSON.
pub fn parse(name: &str, text: &str) -> Result<JsonValue, String> {
    parse_canonical_json(text).map_err(|e| format!("{name}: {e}"))
}

/// The value at a dotted `path` of a record.
///
/// # Errors
/// The record lacks the path.
pub fn rec_value<'a>(record: &'a JsonValue, path: &str) -> Result<&'a JsonValue, String> {
    let mut v = record;
    for key in path.split('.') {
        v = match v {
            JsonValue::Object(m) => m.get(key).ok_or_else(|| format!("the record lacks {path}"))?,
            _ => return Err(format!("the record lacks {path}")),
        };
    }
    Ok(v)
}

/// The number at a dotted `path` of a record.
///
/// # Errors
/// The record lacks the path, or it is not a finite number.
pub fn rec_num(record: &JsonValue, path: &str) -> Result<f64, String> {
    match rec_value(record, path)? {
        JsonValue::Number(x) if x.is_finite() => Ok(*x),
        _ => Err(format!("the record's {path} is not a number")),
    }
}

/// Three numbers at a dotted `path` of a record.
///
/// # Errors
/// The record lacks the path, or it is not three numbers.
pub fn rec_triple(record: &JsonValue, path: &str) -> Result<[f64; 3], String> {
    match rec_value(record, path)? {
        JsonValue::Array(a) => match a.as_slice() {
            [JsonValue::Number(x), JsonValue::Number(y), JsonValue::Number(z)] => Ok([*x, *y, *z]),
            _ => Err(format!("the record's {path} is not three numbers")),
        },
        _ => Err(format!("the record's {path} is not an array")),
    }
}

/// Two numbers at a dotted `path` of a record.
///
/// # Errors
/// The record lacks the path, or it is not two numbers.
pub fn rec_pair(record: &JsonValue, path: &str) -> Result<[f64; 2], String> {
    match rec_value(record, path)? {
        JsonValue::Array(a) => match a.as_slice() {
            [JsonValue::Number(x), JsonValue::Number(y)] => Ok([*x, *y]),
            _ => Err(format!("the record's {path} is not two numbers")),
        },
        _ => Err(format!("the record's {path} is not an array")),
    }
}

/// A scalar of a FrankenSim matdb `properties.tsv` card: the row `scalar … <name> <value> <unit>`
/// (name in the fourth column), read as FrankenSim's grades read it.
///
/// # Errors
/// The card lacks the scalar, or its unit is not `unit`.
pub fn card_scalar(card: &str, text: &str, name: &str, unit: &str) -> Result<f64, String> {
    let row = text
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .find(|c| c.len() >= 6 && c[0] == "scalar" && c[3] == name)
        .ok_or_else(|| format!("{card} lacks {name}"))?;
    if row[5] != unit {
        return Err(format!("{card} {name} is in {}, not {unit}", row[5]));
    }
    row[4].parse::<f64>().map_err(|e| format!("{card} {name}: {e}"))
}

/// Steel of FrankenSim's griddle grade (`steel-1018-onlinemetals-reference`): conductivity
/// [W/(m K)], density [kg/m^3], specific heat [J/(kg K)].
pub const STEEL_CARD: &str = include_str!(
    "../../../../frankensim/data/matdb/seed-v1/steel-1018-onlinemetals-reference/properties.tsv"
);

/// The griddle steel's conductivity, density and specific heat.
///
/// # Errors
/// The card lacks a scalar.
pub fn steel() -> Result<(f64, f64, f64), String> {
    let c = "steel-1018-onlinemetals-reference";
    Ok((
        card_scalar(c, STEEL_CARD, "thermal_conductivity", "W/m/K")?,
        card_scalar(c, STEEL_CARD, "density", "kg/m3")?,
        card_scalar(c, STEEL_CARD, "specific_heat_capacity", "J/kg/K")?,
    ))
}
