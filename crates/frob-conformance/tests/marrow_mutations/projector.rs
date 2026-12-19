//! M8. Omitting conjugation exchanges two rank-one summands. The
//! idempotence and partition checks below survive precisely that error.
use super::Cell;
use frob_algebra::{
    blocks::Presentation,
    irreps::{Group, Projector},
};
use frob_core::json::{Limits, admit};

fn oracle(n: usize, data: &[u8]) -> Vec<String> {
    let doc = admit(data, &Limits::default()).unwrap();
    let payload = doc.value().get("payload").unwrap();
    assert_eq!(payload.get("order").unwrap().as_int53().unwrap(), n as i64);
    let rows = payload.get("rows").unwrap().as_array().unwrap();
    let line = rows
        .iter()
        .find(|r| r.get("label").unwrap().as_str() == Some("r1.0"))
        .unwrap();
    let chi = line.get("values").unwrap().as_array().unwrap();
    // The analytical oracle labels classes by powers of the cycle.
    // Column j maps to i by rotation i-j. Its inverse is rotation j-i.
    let classes = payload.get("classes").unwrap().as_array().unwrap();
    assert_eq!((classes.len(), chi.len()), (n, n));
    for (i, c) in classes.iter().enumerate() {
        let word = c.get("word").unwrap().as_array().unwrap();
        assert_eq!(word.len(), i);
        assert!(word.iter().all(|x| x.as_int53().unwrap() == 0));
    }
    (0..n * n)
        .map(|k| chi[(k % n + n - k / n) % n].as_str().unwrap().to_owned())
        .collect()
}

pub(super) fn m8(project: super::Project) -> Vec<Cell> {
    let mut cells = Vec::new();
    for (n, bytes, [trace, mode, label, idem, sum]) in [
        (
            3,
            include_bytes!("../../../../tests/fixtures/oracle/characters/C3.json").as_slice(),
            [
                "C3-trace",
                "C3-mode",
                "C3-labelled",
                "C3-idempotence",
                "C3-partition",
            ],
        ),
        (
            5,
            include_bytes!("../../../../tests/fixtures/oracle/characters/C5.json").as_slice(),
            [
                "C5-trace",
                "C5-mode",
                "C5-labelled",
                "C5-idempotence",
                "C5-partition",
            ],
        ),
        (
            7,
            include_bytes!("../../../../tests/fixtures/oracle/characters/C7.json").as_slice(),
            [
                "C7-trace",
                "C7-mode",
                "C7-labelled",
                "C7-idempotence",
                "C7-partition",
            ],
        ),
    ] {
        let g = Group::family(Presentation::Cyclic(n)).unwrap();
        let table = g.characters().unwrap();
        let cycle = g.generators()[0];
        let class = g.class_map()[cycle];
        let row = table
            .rows()
            .iter()
            .position(|r| r.values[class].to_string() == "z")
            .unwrap();
        let ps: Vec<_> = (0..n)
            .map(|i| project(&table, g.elements(), i).unwrap())
            .collect();
        let p = &ps[row];
        let expected: Vec<_> = table.rows()[row].values[class]
            .coefficients()
            .iter()
            .map(|&v| v * n as i64)
            .collect();
        let got = p.trace_numerator(&g.elements()[cycle]).unwrap();
        cells.push(
            Cell::exact(trace, expected, got.coefficients().to_vec()).source("character-trace"),
        );
        cells.push(Cell::exact(mode, true, p.fixes_fourier_mode(1).unwrap()).source("eigenvector"));
        let matrix: Vec<_> = (0..n * n)
            .map(|k| {
                p.numerator(k / n, k % n)
                    .map_or_else(|| "0".to_owned(), ToString::to_string)
            })
            .collect();
        cells.push(
            Cell::exact(label, (n, oracle(n, bytes)), (p.denominator(), matrix))
                .source("labelled-oracle"),
        );
        cells.push(Cell::exact(idem, true, p.product_is(p, Some(p)).unwrap()).blind());
        cells.push(Cell::exact(sum, true, Projector::partition(&ps).unwrap()).blind());
    }
    cells
}
