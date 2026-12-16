use frob_verbs::envelope::Tree;
use frob_verbs::registry::{VerbEntry, cli_path, parse_arguments};

type ArgumentError = (String, &'static str);

pub fn locate<'a>(entries: &'a [VerbEntry], args: &[String]) -> Option<(&'a VerbEntry, usize)> {
    entries
        .iter()
        .filter_map(|entry| {
            let path = cli_path(entry.name);
            args.get(..path.len())
                .is_some_and(|prefix| prefix.iter().map(String::as_str).eq(path.iter().copied()))
                .then_some((entry, path.len()))
        })
        .max_by_key(|&(_, len)| len)
}

pub fn parse(entry: &VerbEntry, schema: &Tree, args: &[String]) -> Result<Tree, ArgumentError> {
    parse_arguments(schema, &entry.common_properties(), args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use frob_verbs::registry::lookup;

    #[test]
    fn locate_prefers_longest_matching_verb_prefix() {
        let base = *lookup("doctor").unwrap();
        let short = VerbEntry {
            name: "alpha",
            ..base
        };
        let long = VerbEntry {
            name: "alpha.beta",
            ..base
        };
        // Registry order places shorter prefixes before longer extensions.
        let entries = [short, long];
        let args = vec!["alpha".into(), "beta".into(), "arg".into()];
        let (matched, consumed) = locate(&entries, &args).expect("should match longest verb");
        assert_eq!(matched.name, "alpha.beta");
        assert_eq!(consumed, 2);

        let short_args = vec!["alpha".into(), "other".into()];
        let (matched_short, consumed_short) =
            locate(&entries, &short_args).expect("should fall back to shorter verb");
        assert_eq!(matched_short.name, "alpha");
        assert_eq!(consumed_short, 1);
    }

    #[test]
    fn cli_parses_all_registered_positional_forms() {
        let entry = lookup("doctor").unwrap();
        for schema in [
            r#"{"x-frob-cli":{"positional":["section"]},"properties":{"section":{"type":"string","x-frob-positional":true}}}"#,
            r#"{"x-frob-positionals":["section"],"properties":{"section":{"type":"string"}}}"#,
            r#"{"properties":{"section":{"type":"string","x-frob-positional":true}}}"#,
        ] {
            let doc = Tree::parse(schema.as_bytes()).unwrap();
            let parsed = parse(entry, &doc, &["stack".into()]).unwrap();
            assert_eq!(parsed.get("section").and_then(Tree::as_str), Some("stack"));
        }
    }
}
