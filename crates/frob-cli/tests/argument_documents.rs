//! Argument documents cross the real process boundary, including failures
//! that must precede resolution, work allocation and dispatch.
use frob_verbs::envelope::{Tree, check_stream};
use std::{path::PathBuf, process::Command};

fn run(tokens: &[&str], status: u8) -> Tree {
    let output = Command::new(env!("CARGO_BIN_EXE_frob"))
        .env_remove("FROB_SESSION")
        .env_remove("FROB_DISPATCH")
        .current_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(tokens)
        .args(["--json", "--no-daemon"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(i32::from(status)), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let wire = check_stream(&output.stdout).unwrap();
    assert_eq!(wire.envelope.exit().code(), status);
    let envelope = wire.envelope.tree().clone();
    assert!(envelope.get("job").is_none());
    envelope
}

fn refused(tokens: &[&str], code: &str) -> Tree {
    let env = run(tokens, 3);
    let r = env.get("refusal").unwrap();
    assert_eq!(r.get("code").and_then(Tree::as_str), Some(code), "{env:?}");
    r.clone()
}

#[test]
fn algebra_requests_agree_across_flags_and_documents() {
    let reference = run(&["algebra", "irreps", "C3", "--rep", "permutation:3"], 0);
    assert_eq!(
        reference
            .get("result")
            .unwrap()
            .get("free_parameters")
            .unwrap()
            .as_int53(),
        Some(3)
    );
    for tokens in [
        vec![
            "algebra",
            "irreps",
            "--args",
            r#"{"family":"C3","rep":"permutation:3"}"#,
        ],
        vec![
            "algebra",
            "irreps",
            r#"--args={"family":"C3"}"#,
            "--rep",
            "permutation:3",
        ],
    ] {
        let got = run(&tokens, 0);
        assert_eq!(got.get("result"), reference.get("result"));
        assert_eq!(got.get("evidence"), reference.get("evidence"));
    }
}

#[test]
fn file_and_inline_refusals_agree() {
    for (file, content, code) in [
        (
            "tests/fixtures/irreps/q8_regular.json",
            include_str!("../../../tests/fixtures/irreps/q8_regular.json"),
            "FROB-REF-214",
        ),
        (
            "tests/fixtures/irreps/oversize.json",
            include_str!("../../../tests/fixtures/irreps/oversize.json"),
            "FROB-REF-215",
        ),
    ] {
        let a = refused(&["algebra", "irreps", "--args-file", file], code);
        let b = refused(&["algebra", "irreps", "--args", content], code);
        assert_eq!(a, b);
    }
}

#[test]
fn invalid_argument_bytes_and_collisions_are_never_merged() {
    let dup = refused(
        &[
            "algebra",
            "irreps",
            "--args",
            r#"{"family":"C3","fam\u0069ly":"C4"}"#,
        ],
        "FROB-REF-802",
    );
    assert_eq!(
        dup.get("detail").and_then(Tree::as_str),
        Some("duplicate-member-name")
    );
    assert_eq!(
        dup.get("observed").and_then(Tree::as_str),
        Some("duplicate-member:family")
    );
    assert_eq!(dup.get("pointer").and_then(Tree::as_str), Some("/family"));
    for (raw, pointer) in [
        (r#"{"a/b":[{"x~y":1,"x\u007ey":2}]}"#, "/a~1b/0/x~0y"),
        (r#"{"a":{"":0,"":1}}"#, "/a/"),
        (r#"{"x":{"x":0,"x":1}}"#, "/x/x"),
    ] {
        let error = refused(&["algebra", "irreps", "--args", raw], "FROB-REF-802");
        assert_eq!(
            error.get("pointer").and_then(Tree::as_str),
            Some(pointer),
            "{error:?}"
        );
        assert_eq!(
            error.get("detail").and_then(Tree::as_str),
            Some("duplicate-member-name")
        );
    }
    for tokens in [
        vec!["--args", "{"],
        vec!["--args", "[]"],
        vec!["--args", "{}", "--args", "{}"],
        vec!["--args", r#"{"family":"C3"}"#, "--family", "C4"],
        vec!["C4", r#"--args={"family":"C3"}"#],
        vec!["--args-file", "tests/fixtures"],
        vec!["--args-file"],
        vec!["--args-file=tests/fixtures/irreps/missing-request.json"],
        vec![
            "--args-file",
            "tests/fixtures/irreps/oversize.json",
            "--args",
            "{}",
        ],
    ] {
        let mut command = vec!["algebra", "irreps"];
        command.extend(tokens);
        let r = refused(&command, "FROB-REF-802");
        assert!(r.get("detail").is_none());
    }
    refused(
        &["unknown-verb", "--args-file", "tests/fixtures"],
        "FROB-REF-801",
    );
}
