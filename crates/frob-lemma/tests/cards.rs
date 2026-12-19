//! A producer-side check independent of the standalone verifier. Expand
//! the emitted query over Z, retaining each power and its coefficient.
use frob_core::json::{Json, Limits, admit};
use frob_lemma::bundle::rigid::RigidCard;
use std::collections::BTreeMap;

type Powers = [u8; 32];
type Poly = BTreeMap<Powers, i64>;

fn at<'a, 'b>(v: &'a Json<'b>, k: &str) -> &'a Json<'b> {
    &v.get(k).unwrap_or_else(|| panic!("missing {k}")).value
}
fn sum(mut a: Poly, b: &Poly, multiplier: i64) -> Poly {
    for (&key, value) in b {
        *a.entry(key).or_default() += multiplier * value;
    }
    a.retain(|_, v| *v != 0);
    a
}

fn multiply(a: &Poly, b: &Poly) -> Poly {
    let mut out = Poly::new();
    for (x, p) in a {
        for (y, q) in b {
            let z = std::array::from_fn(|i| x[i] + y[i]);
            *out.entry(z).or_default() += p * q;
        }
    }
    out.retain(|_, v| *v != 0);
    out
}

fn normal_form(statement: &Json<'_>, side: &str) -> Poly {
    let vars = at(statement, "variables").as_array().unwrap();
    let expr = at(statement, side);
    let mut polys: Vec<Poly> = Vec::new();
    for node in at(expr, "nodes").as_array().unwrap() {
        let v = &node.value;
        let op = at(v, "op").as_str().unwrap();
        let term = match op {
            "var" => {
                let name = at(v, "name").as_str().unwrap();
                let i = vars
                    .iter()
                    .position(|x| x.value.as_str() == Some(name))
                    .unwrap();
                let mut powers = [0; 32];
                powers[i] = 1;
                Poly::from([(powers, 1)])
            }
            "const" => {
                let c = at(v, "value").as_str().unwrap().parse::<i64>().unwrap();
                Poly::from([([0; 32], c)])
            }
            "neg" => sum(
                Poly::new(),
                &polys[at(v, "arg").as_int53().unwrap() as usize],
                -1,
            ),
            "sum" | "product" => {
                let mut iter = at(v, "args")
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|n| &polys[n.as_int53().unwrap() as usize]);
                let init = iter.next().unwrap().clone();
                iter.fold(init, |prev, next| {
                    if op == "sum" {
                        sum(prev, next, 1)
                    } else {
                        multiply(&prev, next)
                    }
                })
            }
            other => panic!("unexpected polynomial operation {other}"),
        };
        polys.push(term);
    }
    polys[at(expr, "root").as_int53().unwrap() as usize].clone()
}

fn expand(card: RigidCard) -> (Poly, Poly) {
    let bundle = card.write().unwrap();
    let query = admit(&bundle.query_bytes, &Limits::default()).unwrap();
    let statement = at(query.value(), "statement");
    (normal_form(statement, "lhs"), normal_form(statement, "rhs"))
}

fn residual(card: RigidCard) -> Poly {
    let (x, y) = expand(card);
    sum(x, &y, -1)
}

// Unit coordinates in the specimen's declared order. Unlisted entries
// are zero, including any other output probes.
fn evaluate(poly: &Poly, ones: &[usize]) -> i64 {
    poly.iter()
        .filter(|(key, _)| {
            key.iter()
                .enumerate()
                .all(|(i, &power)| power == 0 || ones.contains(&i))
        })
        .map(|(_, coefficient)| *coefficient)
        .sum()
}

fn specimen(card: RigidCard, expected: &[u8]) {
    let written = card.write().unwrap();
    assert_eq!(written.bundle_bytes, expected, "{} drifted", card.stem());
    let doc = admit(&written.bundle_bytes, &Limits::default()).unwrap();
    let query = at(doc.value(), "query");
    assert_eq!(
        at(query, "bytes").as_str().unwrap().as_bytes(),
        written.query_bytes
    );
    assert_eq!(
        at(query, "blake3").as_str().unwrap(),
        written.query_digest.to_hex()
    );
    assert_eq!(
        at(at(doc.value(), "lineage"), "merkle_root")
            .as_str()
            .unwrap(),
        written.merkle_root.to_hex()
    );
    let auth = at(doc.value(), "authorization");
    for flag in [
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
    ] {
        assert_eq!(at(auth, flag).as_bool(), Some(false));
    }
}

#[path = "cards/t04.rs"]
mod t04;
#[path = "cards/t05.rs"]
mod t05;
#[path = "cards/t11.rs"]
mod t11;
#[path = "cards/t16.rs"]
mod t16;
