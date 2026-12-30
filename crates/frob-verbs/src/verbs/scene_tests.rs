use super::*;
use crate::{
    envelope::{Outcome, Schema},
    registry::{lookup, lookup_schema},
};
use std::{fs, path::PathBuf, time::SystemTime};

fn made(args: &str) -> Result<Made, HandlerFault> {
    Made::new(&Tree::parse(args.as_bytes()).expect("arguments"))
}

fn scratch(name: &str) -> PathBuf {
    let since = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("frob-scene-{name}-{since}"));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn a_world_is_written_and_answered_as_the_schema_says() {
    let dir = scratch("gen");
    let stairs = |rise: &str| {
        let set = format!(r#""set":["rise={rise}"],"seed":"7","out":"stairs.fscene""#);
        made(&format!(r#"{{"family":"stairs",{set}}}"#)).expect("stairs")
    };
    let world = stairs("170mm");
    let answer = world.write("scene.gen", &dir).expect("a new file");
    let Outcome::Completed { result, .. } = answer.outcome() else {
        panic!("the verb did not complete");
    };
    let result = result.tree();
    let schema = lookup("scene.gen").unwrap().output_schema.as_str();
    let schema = Tree::parse(lookup_schema(schema).unwrap().as_bytes()).unwrap();
    let example = &schema.get("examples").and_then(Tree::as_array).unwrap()[0];
    assert_eq!(
        example.to_canonical().unwrap().as_str(),
        result.to_canonical().unwrap().as_str(),
        "the example of the schema is the answer to its first request"
    );
    Schema::compile(schema).unwrap().validate(result).unwrap();

    let file = fs::read(dir.join("stairs.fscene")).unwrap();
    let read = World::from_bytes(&file).expect("its own file");
    assert_eq!(read, world.terrain.world);
    assert_eq!(result.get("scene_id"), Some(&text(read.id().unwrap())));
    let document = result.get("document").unwrap().to_canonical().unwrap();
    assert_eq!(document.as_bytes(), file);
    let bodies = result.get("bodies").and_then(Tree::as_f64);
    assert_eq!(bodies, Some(read.solids().len() as f64));

    // The same request finds its own file again. A world does not take the place of another one.
    world.write("scene.gen", &dir).expect("the same file");
    assert!(stairs("171mm").write("scene.gen", &dir).is_err());
    assert_eq!(fs::read(dir.join("stairs.fscene")).unwrap(), file);
}

#[test]
fn a_segment_is_a_family_and_its_parameters() {
    let segments = r#""segment":["slope slope=8deg","stairs  rise=150mm count=3"]"#;
    let course =
        format!(r#"{{"family":"course",{segments},"set":["between=2m"],"out":"c.fscene"}}"#);
    let expected = [
        (Family::Slope, vec![("slope", "8deg")]),
        (Family::Stairs, vec![("rise", "150mm"), ("count", "3")]),
    ];
    let expected = World::new(Family::Course, 0, &[("between", "2m")], &expected).unwrap();
    assert_eq!(made(&course).unwrap().terrain.world, expected);
}

#[test]
fn what_gives_no_world_is_refused_by_its_argument() {
    let long = "18446744073709551616";
    for (args, pointer, observed) in [
        (r#""family":"soil""#.to_owned(), "/family", "soil"),
        (format!(r#""family":"flat","seed":"{long}""#), "/seed", long),
        (r#""family":"stairs","set":["rise"]"#.into(), "/set", "rise"),
        (
            r#""family":"stairs","set":["rise=170"]"#.into(),
            "/set",
            "rise: 170",
        ),
        (
            r#""family":"stairs","set":["nosing_radius=0mm"]"#.into(),
            "/set",
            "nosing_radius: 0mm",
        ),
        (
            r#""family":"course","segment":["flat","stairs rise=9m"]"#.into(),
            "/segment",
            "segments/1/rise: 9m",
        ),
        (
            r#""family":"course","segment":["mud"]"#.into(),
            "/segment",
            "mud",
        ),
        (
            r#""family":"stairs","segment":["flat"]"#.into(),
            "/segment",
            "segments",
        ),
    ] {
        match made(&format!(r#"{{{args},"out":"a.fscene"}}"#)) {
            Err(HandlerFault::Refused { code, fields }) => {
                let refused = (code.as_str(), fields.pointer.as_str());
                assert_eq!(refused, ("FROB-REF-802", pointer), "{args}");
                let given = &fields.observed;
                assert!(given.contains(observed), "{args}: {given}");
                assert!(!fields.required.is_empty(), "{args}");
            }
            Err(other) => panic!("{args}: {other:?}"),
            Ok(_) => panic!("{args} gave a world"),
        }
    }
    match made(r#"{"family":"flat","out":"a.json"}"#) {
        Err(HandlerFault::Refused { fields, .. }) => assert_eq!(fields.pointer, "/out"),
        _ => panic!("a world in a .json file"),
    }
}
