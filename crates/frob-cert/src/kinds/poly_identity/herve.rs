//! T-11 profile. The query binds the ordered screws and stated outcome.
//! The witness may supply a basis for the generated algebra only by adding
//! actual brackets of earlier rows. Closedness and generation then prove
//! both inclusions without a trust dependency on the emitting classifier.

mod equations;

use super::{
    Budget, JsonValue, Limits, MAX_WORK, Rational, RuleId, RuleRejection, closed, fail, index,
    required_named as required,
};
type Check<T> = Result<T, RuleRejection>;
type Screw = [Rational; 6];
const P: &str = "proof.payload";
const SCHEMA: &str = "frob.cert.payload.herve/1";
const STATEMENT: [&str; 5] = ["schema", "screws", "class", "generated", "pitch"];

pub(super) fn selected(payload: &JsonValue) -> bool {
    payload.get("schema").and_then(JsonValue::as_str) == Some(SCHEMA)
}

pub(super) fn bind(statement: &JsonValue, payload: &JsonValue) -> Check<()> {
    const S: &str = "query.bytes.statement";
    closed(statement, &STATEMENT, S)?;
    for key in STATEMENT {
        if required(statement, key, S)? != required(payload, key, P)? {
            return Err(RuleRejection::new(
                RuleId::QueryMismatch,
                format!("{S}.{key}"),
                "proposed joint or class differs from its exact query",
            ));
        }
    }
    Ok(())
}

fn list<'a>(x: &'a JsonValue, path: &str) -> Check<&'a [JsonValue]> {
    x.as_arr().ok_or_else(|| fail(path, "expected an array"))
}

fn strings<const N: usize>(
    x: &JsonValue,
    budget: &mut Budget<'_>,
    path: &str,
) -> Check<[Rational; N]> {
    let a = list(x, path)?;
    if a.len() != N {
        return Err(fail(path, format!("expected {N} exact coordinates")));
    }
    let mut result = std::array::from_fn(|_| Rational::zero());
    for (coordinate, raw) in result.iter_mut().zip(a) {
        budget.number(path)?;
        *coordinate = budget.literal(raw, path)?;
    }
    Ok(result)
}

fn pair(x: &JsonValue, n: usize, budget: &mut Budget<'_>, path: &str) -> Check<(usize, usize)> {
    let [left, right] = list(x, path)? else {
        return Err(fail(path, "bracket requires two indices"));
    };
    budget.number(path)?;
    budget.number(path)?;
    let i = index(left, n, path)?;
    let j = index(right, n, path)?;
    if i >= j {
        return Err(fail(path, "bracket indices must be increasing"));
    }
    Ok((i, j))
}

fn separation(w: &JsonValue, basis: &[Screw], budget: &mut Budget<'_>) -> Check<()> {
    const W: &str = "proof.payload.nonclosure";
    closed(w, &["pair", "covector", "value"], W)?;
    let (i, j) = pair(required(w, "pair", W)?, basis.len(), budget, W)?;
    let covector = strings::<6>(required(w, "covector", W)?, budget, W)?;
    for (k, v) in basis.iter().enumerate() {
        let result = budget.dot(&covector, v)?;
        if !result.is_zero() {
            return Err(fail(
                W,
                format!(
                    "covector on screw {k} = {}, expected 0",
                    result.to_slash_string()
                ),
            ));
        }
    }
    let bracket = budget.bracket(&basis[i], &basis[j])?;
    let value = budget.dot(&covector, &bracket)?;
    budget.number(W)?;
    let stated = budget.literal(required(w, "value", W)?, W)?;
    if value.is_zero() || value != stated {
        return Err(fail(
            W,
            format!(
                "covector on bracket[{i},{j}] = {}, stated {}, must be nonzero",
                value.to_slash_string(),
                stated.to_slash_string()
            ),
        ));
    }
    Ok(())
}

pub(super) fn verify(payload: &JsonValue, limits: &Limits) -> Check<JsonValue> {
    closed(
        payload,
        &[
            "schema",
            "screws",
            "class",
            "generated",
            "pitch",
            "extension",
            "constants",
            "angular_rows",
            "direction",
            "point",
            "nonclosure",
        ],
        P,
    )?;
    let field = |key: &str| required(payload, key, P);
    let text = |key: &str| {
        field(key)?
            .as_str()
            .ok_or_else(|| fail(P, format!("missing string {key}")))
    };
    let array = |key: &str| list(field(key)?, P);
    let mut budget = Budget::new(limits, MAX_WORK);
    let input = array("screws")?;
    if input.len() > 6 {
        return Err(fail(
            "proof.payload.screws",
            "at most six independent screws",
        ));
    }
    let mut basis = Vec::with_capacity(6);
    for row in input {
        basis.push(strings::<6>(row, &mut budget, "proof.payload.screws")?)
    }
    let advertised = text("class")?;
    let generated = text("generated")?;
    let product = advertised == "product";
    let extra = array("extension")?;
    if product {
        separation(field("nonclosure")?, &basis, &mut budget)?;
        if extra.is_empty() || extra.len() > 6 - basis.len() {
            return Err(fail(
                "proof.payload.extension",
                "non-closure needs a bounded bracket extension",
            ));
        }
        for edge in extra {
            let (i, j) = pair(edge, basis.len(), &mut budget, "proof.payload.extension")?;
            let new = budget.bracket(&basis[i], &basis[j])?;
            basis.push(new);
        }
    } else if !extra.is_empty() || payload.get("nonclosure").is_some() {
        return Err(fail(
            P,
            "a closed basis cannot be extended or carry a non-closure witness",
        ));
    }
    // Verify completeness before computing any products. Pair order is
    // lexicographic and every row has one coefficient per actual generator.
    let d = basis.len();
    let constants = array("constants")?;
    if constants.len() != d * d.saturating_sub(1) / 2 {
        return Err(fail(
            "proof.payload.constants",
            "one structure row required per unordered pair",
        ));
    }
    let mut row = 0;
    for i in 0..d {
        for j in i + 1..d {
            let path = format!("proof.payload.constants[{row}]");
            let data = list(&constants[row], &path)?;
            if data.len() != d {
                let bracket = budget.bracket(&basis[i], &basis[j])?;
                let exact = bracket.map(|x| x.to_slash_string());
                return Err(fail(
                    &path,
                    format!(
                        "bracket[{i},{j}] = {exact:?} references {} generators, expected {d}",
                        data.len()
                    ),
                ));
            }
            let mut coeff = Vec::with_capacity(d);
            for x in data {
                budget.number(&path)?;
                coeff.push(budget.literal(x, &path)?);
            }
            budget.structure(&basis, i, j, &coeff)?;
            row += 1;
        }
    }
    let angular = array("angular_rows")?;
    if angular.len() > 3 {
        return Err(fail(
            "proof.payload.angular_rows",
            "at most three independent rotations",
        ));
    }
    let mut rotation = Vec::new();
    for id in angular {
        budget.number(P)?;
        rotation.push(basis[index(id, d, "proof.payload.angular_rows")?].clone());
    }
    if budget.rank(rotation, 3)? != angular.len() {
        return Err(fail(
            "proof.payload.angular_rows",
            "dependent angular witness",
        ));
    }
    let direction = strings::<3>(field("direction")?, &mut budget, "proof.payload.direction")?;
    let point = strings::<3>(field("point")?, &mut budget, "proof.payload.point")?;
    budget.number(P)?;
    let pitch = budget.literal(field("pitch")?, "proof.payload.pitch")?;
    let actual = budget.class(&basis, angular.len(), &direction, &point, &pitch)?;
    if actual != generated || (!product && actual != advertised) {
        return Err(fail(
            "proof.payload.class",
            format!("derived {actual}, stated {advertised}, generated {generated}"),
        ));
    }
    Ok(JsonValue::Obj(vec![
        ("angular_rank".into(), JsonValue::Int(angular.len() as i64)),
        (
            "class".into(),
            JsonValue::Str(if product { "product" } else { actual }.into()),
        ),
        ("dimension".into(), JsonValue::Int(input.len() as i64)),
        ("generated".into(), JsonValue::Str(actual.into())),
        ("generated_dimension".into(), JsonValue::Int(d as i64)),
        ("pitch".into(), JsonValue::Str(pitch.to_slash_string())),
        ("work".into(), JsonValue::Int(budget.work as i64)),
    ]))
}
