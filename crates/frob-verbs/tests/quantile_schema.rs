#![deny(unsafe_code)]

//! Validates `$defs.QuantileInterval` in `crates/frob-verbs/schemas/frob.envelope.1.json`
//! using `frob-verbs`'s real JSON Schema engine (`N35-21`).

use frob_verbs::envelope::{ENVELOPE_SCHEMA_JSON, Schema, Tree, base_schema};

fn quantile_interval_schema() -> Schema {
    let env_tree = Tree::parse(ENVELOPE_SCHEMA_JSON.as_bytes()).expect("parse envelope schema");
    let defs = env_tree
        .get("$defs")
        .expect("envelope schema has $defs")
        .clone();
    let wrapper = Tree::Obj(vec![
        (
            "$ref".to_owned(),
            Tree::Str("#/$defs/QuantileInterval".to_owned()),
        ),
        ("$defs".to_owned(), defs),
    ]);
    Schema::compile(wrapper).expect("compile QuantileInterval schema from frob.envelope.1.json")
}

#[test]
fn base_envelope_schema_compiles_with_quantile_interval_def() {
    let _ = base_schema().expect("frob.envelope/1 compiles with QuantileInterval $def");
    let _ = quantile_interval_schema();
}

#[test]
fn quantile_schema_two_shapes() {
    let schema = quantile_interval_schema();

    // Shape 1: Hist14 quantile (minimal 5 fields and full 6 fields with excluded_non_finite).
    let hist14_min =
        Tree::parse(br#"{"lower":3,"upper":3.0625,"bin":4112,"rank":"2","n":"4"}"#).expect("parse");
    schema
        .validate(&hist14_min)
        .expect("Hist14 quantile must validate");

    let hist14_full = Tree::parse(
        br#"{"lower":3,"upper":3.0625,"bin":4112,"rank":"2","n":"4","excluded_non_finite":"2"}"#,
    )
    .expect("parse");
    schema
        .validate(&hist14_full)
        .expect("Hist14 quantile with excluded_non_finite must validate");

    // Shape 2: Channel-histogram quantile (N29a-13 / N29a-15), both normal and overflow.
    let channel_none = Tree::parse(
        br#"{"p":"19/20","rank":"77824000","interval":["12.155","12.475"],"bin":["1216","1247"],"count_in_bin":"912004","exact":false,"overflow":"none"}"#,
    )
    .expect("parse");
    schema
        .validate(&channel_none)
        .expect("channel quantile (overflow: none) must validate");

    let channel_over = Tree::parse(
        br#"{"p":"19/20","rank":"77824000","interval":["167772.155",null],"bin":["16777216",null],"count_in_bin":"5","exact":false,"overflow":"over"}"#,
    )
    .expect("parse");
    schema
        .validate(&channel_over)
        .expect("channel quantile (overflow: over) must validate");

    let channel_under = Tree::parse(
        br#"{"p":"1/20","rank":"1","interval":[null,"-167772.155"],"bin":[null,"-16777216"],"count_in_bin":"5","exact":false,"overflow":"under"}"#,
    )
    .expect("parse");
    schema
        .validate(&channel_under)
        .expect("channel quantile (overflow: under) must validate");

    // Negative controls: scalar, single-bound object without overflow, and null bound without overflow.
    let scalar = Tree::parse(b"41.7").expect("parse");
    assert!(
        schema.validate(&scalar).is_err(),
        "scalar 41.7 must fail QuantileInterval schema"
    );

    let one_bound = Tree::parse(br#"{"lower":3.0}"#).expect("parse");
    assert!(
        schema.validate(&one_bound).is_err(),
        "single-bound object without overflow must fail QuantileInterval schema"
    );

    let channel_null_no_overflow = Tree::parse(
        br#"{"p":"19/20","rank":"77824000","interval":["12.155",null],"bin":["1216","1247"],"count_in_bin":"912004","exact":false,"overflow":"none"}"#,
    )
    .expect("parse");
    assert!(
        schema.validate(&channel_null_no_overflow).is_err(),
        "null bound with overflow: none must fail QuantileInterval schema"
    );

    let channel_both_null = Tree::parse(
        br#"{"p":"19/20","rank":"77824000","interval":[null,null],"bin":[null,null],"count_in_bin":"5","exact":false,"overflow":"over"}"#,
    )
    .expect("parse");
    assert!(
        schema.validate(&channel_both_null).is_err(),
        "[null, null] interval must fail QuantileInterval schema"
    );
}
