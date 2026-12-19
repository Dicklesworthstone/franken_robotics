#![forbid(unsafe_code)]

//! KA-258. Match classes by words, then compare whole labelled rows.
//! The reference uses character formulas and trace-pairing elimination.
use frob_algebra::{
    SignedPermOp,
    blocks::{
        COEFFICIENT_BITS,
        Presentation::{self, *},
    },
    irreps::{Group, Projector},
};
use frob_core::json::{Json, Limits, Spanned, admit};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Write},
    path::Path,
    time::Instant,
};

fn name(shape: Presentation) -> String {
    match shape {
        Cyclic(n) => format!("C{n}"),
        Dihedral(n) => format!("D{n}"),
        CyclicTimesC2(n) => format!("C{n}xC2"),
        DihedralTimesC2(n) => format!("D{n}xC2"),
        Symmetric4 => "S4".into(),
        Quaternion8 => unreachable!(),
    }
}

fn number(x: &Spanned<'_>) -> usize {
    usize::try_from(x.as_int53().unwrap()).unwrap()
}

fn array<'a>(x: &'a Json<'a>, key: &str) -> &'a [Spanned<'a>] {
    x.get(key).unwrap().as_array().unwrap()
}

// A nontrivial line character whenever one exists. D1 and D2 already
// have signed natural reflections, so this twist also checks sign removal.
fn twisted(group: &Group, shape: Presentation) -> Vec<SignedPermOp> {
    let gens: Vec<_> = group
        .generators()
        .iter()
        .enumerate()
        .map(|(i, &j)| {
            let mut op = group.elements()[j].clone();
            let flip = match shape {
                Cyclic(n) => n.is_multiple_of(2),
                Dihedral(_) | DihedralTimesC2(_) | CyclicTimesC2(_) => i == 1,
                Symmetric4 => true,
                Quaternion8 => unreachable!(),
            };
            if flip {
                for s in &mut op.signs {
                    *s = -*s;
                }
            }
            op
        })
        .collect();
    group.extend(&gens).unwrap()
}

fn subsets(group: &Group) -> Vec<SignedPermOp> {
    let pairs: Vec<_> = (0..4)
        .flat_map(|i| (i + 1..4).map(move |j| (i, j)))
        .collect();
    group
        .elements()
        .iter()
        .map(|op| {
            let image = pairs
                .iter()
                .map(|&(i, j)| {
                    let (x, y) = (op.perm[i], op.perm[j]);
                    pairs
                        .iter()
                        .position(|&p| p == (x.min(y), x.max(y)))
                        .unwrap()
                })
                .collect();
            SignedPermOp::new(image, vec![1; 6]).unwrap()
        })
        .collect()
}

#[test]
fn character_table_matches_oracle_49_presentations() {
    let (groups, peak) = compare_tables(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    assert_eq!(groups, 49);
    assert!(peak > 0 && peak <= COEFFICIENT_BITS);
}

/// The standalone suite and KA-258 use the same labelled comparisons.
/// The tier caller supplies the root so an isolated replay uses its own oracles.
pub fn compare_tables(root: &Path) -> (usize, u32) {
    let mut totals = (0, 0, 0);
    let mut peak = 0;
    for shape in Presentation::gate_set() {
        let start = Instant::now();
        let family = name(shape);
        let path = format!("tests/fixtures/oracle/characters/{family}.json");
        let file = root.join(&path);
        let contents = fs::read(&file).unwrap_or_else(|e| panic!("{path} {e}"));
        let doc = admit(&contents, &Limits::default()).unwrap();
        let payload = doc.value().get("payload").unwrap();
        assert_eq!(
            payload.get("family").unwrap().as_str(),
            Some(family.as_str())
        );
        let group = Group::family(shape).unwrap();
        assert_eq!(
            group.order(),
            number(payload.get("order").unwrap()),
            "{path}"
        );
        assert_eq!(
            group.exponent(),
            number(payload.get("exponent").unwrap()),
            "{path}"
        );
        let table = group.characters().unwrap();
        table.verify().unwrap();
        let prime = table.splitting_prime();
        let eligible = |p: usize| {
            p * p > 4 * group.order()
                && (p - 1).is_multiple_of(group.exponent())
                && (2..p).all(|q| !p.is_multiple_of(q))
        };
        assert!(eligible(prime) && !(2..prime).any(eligible), "{path}");
        let mut columns = vec![];
        for (k, c) in array(payload, "classes").iter().enumerate() {
            let id = array(c, "word").iter().fold(0, |x, j| {
                usize::from(group.table()[group.generators()[number(j)]][x])
            });
            let col = group.class_map()[id];
            assert_eq!(number(c.get("index").unwrap()), k);
            assert_eq!(
                group.classes()[col].members.len(),
                number(c.get("size").unwrap()),
                "{path} class={k}"
            );
            assert!(!columns.contains(&col), "{path} repeated class={k}");
            columns.push(col);
        }
        assert_eq!(columns.len(), group.classes().len(), "{path}");
        let mut spaces = vec![
            ("natural", group.elements().to_vec()),
            ("signed", twisted(&group, shape)),
        ];
        if shape == Symmetric4 {
            spaces.push(("subsets", subsets(&group)));
        }
        let mut indexed = Vec::new();
        let rows = array(payload, "rows");
        let mut seen = BTreeSet::new();
        for row in rows {
            let values = array(row, "values");
            let label = row.get("label").unwrap().as_str().unwrap();
            assert_eq!(values.len(), columns.len(), "{path}, {label}");
            let (i, r) = table
                .rows()
                .iter()
                .enumerate()
                .find(|(_, r)| {
                    columns
                        .iter()
                        .zip(values)
                        .all(|(&col, v)| r.values[col].to_string() == v.as_str().unwrap())
                })
                .unwrap_or_else(|| {
                    let nearest = table
                        .rows()
                        .iter()
                        .min_by_key(|r| {
                            columns
                                .iter()
                                .zip(values)
                                .filter(|(col, v)| {
                                    r.values[**col].to_string() != v.as_str().unwrap()
                                })
                                .count()
                        })
                        .unwrap();
                    let k = columns
                        .iter()
                        .zip(values)
                        .position(|(&col, v)| {
                            nearest.values[col].to_string() != v.as_str().unwrap()
                        })
                        .unwrap();
                    panic!(
                        "{path} {label} class={k} expected={} got={}",
                        values[k].as_str().unwrap(),
                        nearest.values[columns[k]]
                    )
                });
            assert!(seen.insert(i), "{path} {label}");
            assert_eq!(
                r.degree,
                number(row.get("degree").unwrap()),
                "{path} {label}"
            );
            assert_eq!(
                i64::from(r.indicator),
                row.get("indicator").unwrap().as_int53().unwrap(),
                "{path} {label}"
            );
            indexed.push(i);
        }
        assert_eq!(seen.len(), group.classes().len());
        for (name, action) in &spaces {
            let m = table.multiplicities(action).unwrap();
            let mut ps = vec![];
            for (&i, row) in indexed.iter().zip(rows) {
                let want = array(row, name);
                let p = table.projector(action, i).unwrap();
                let actual = [m[i], p.rank().unwrap()];
                assert_eq!(
                    actual,
                    want.iter().map(number).collect::<Vec<_>>().as_slice(),
                    "{path} {name} row={i}"
                );
                assert!(p.product_is(&p, Some(&p)).unwrap());
                // A projector and its conjugate have identical rank and
                // idempotence. Check the label on every class via tr(rho P).
                for (&col, value) in columns.iter().zip(array(row, "values")) {
                    let representative = usize::from(group.classes()[col].members[0]);
                    let trace = p.trace_numerator(&action[representative]).unwrap();
                    let chi = &table.rows()[i].values[col];
                    let scale = (group.order() * m[i]) as i64;
                    // Canonical zero has a single coefficient, even for
                    // a character with many nonzero powers of z.
                    let expected = if scale == 0 {
                        vec![0]
                    } else {
                        chi.coefficients().iter().map(|v| v * scale).collect()
                    };
                    assert_eq!(
                        trace.coefficients(),
                        expected.as_slice(),
                        "{path} {name} row={i} class={col} expected {scale} * {} got {trace}",
                        value.as_str().unwrap()
                    );
                }
                for q in &ps {
                    assert!(p.product_is(q, None).unwrap());
                    assert!(q.product_is(&p, None).unwrap());
                }
                ps.push(p);
            }
            assert!(Projector::partition(&ps).unwrap(), "{path} {name}");
        }
        let bits = table.peak_coefficient_bits();
        peak = peak.max(bits);
        assert!(bits > 0 && bits <= COEFFICIENT_BITS);
        totals.0 += 1;
        totals.1 += columns.len();
        totals.2 += columns.len() * rows.len();
        writeln!(io::stdout().lock(),
            "character_oracle family={family} order={} classes={} prime={prime} peak_bits={bits} cap={COEFFICIENT_BITS} spaces={} entries={} wall_us={} path={path}",
            group.order(), columns.len(),spaces.len(),columns.len()*rows.len(),start.elapsed().as_micros()).unwrap();
    }
    assert_eq!(totals, (49, 437, 5325));
    (totals.0, peak)
}
