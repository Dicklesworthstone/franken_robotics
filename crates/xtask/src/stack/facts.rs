//! `stale-fact`: every sibling fact must be recorded at the revision the lock pins (RC2-04).
//!
//! `crates/frob-conformance/registry/sibling_facts.toml` records what each sibling looked like
//! when a fact was read (`read.rev`). A pin move that leaves those reads behind is how the plan
//! kept designing around FrankenSim's 21-contact limit after the pin had 256. `check-stack`
//! compares the text of each `read.rev` with the lock's `git_rev` for that sibling; reading the
//! sibling itself is the probe's job (`frob-conformance`'s `sibling_facts check`).
//!
//! Pure: no sibling is opened, nothing is written.

use std::collections::BTreeMap;

use frob_core::registry::toml::{self, Value as TomlValue};

/// Repository-relative path of the fact registry.
pub const FACTS_REL: &str = "crates/frob-conformance/registry/sibling_facts.toml";

/// Shortest `read.rev` accepted as naming a commit.
const MIN_REV_LEN: usize = 7;

/// One fact that `check-stack` does not accept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleFact {
    /// `SF-…` id, or the registry path when the file itself cannot be read.
    pub fact: String,
    pub repo: String,
    pub line: Option<u32>,
    /// `stale-fact` (read at another revision) or `not-read` (no pin to compare with, or no
    /// revision recorded).
    pub kind: &'static str,
    pub message: String,
}

/// Compare every fact's `read.rev` with `pins` (sibling name → the lock's `git_rev`, `None` when
/// the lock row has no commit). A registry that is absent gives nothing to compare; one that
/// does not parse, or a row without `repo` or `read.rev`, is `not-read`, never a pass.
#[must_use]
pub fn stale_facts(
    registry: Option<&[u8]>,
    pins: &BTreeMap<String, Option<String>>,
) -> Vec<StaleFact> {
    let Some(bytes) = registry else {
        return Vec::new();
    };
    let not_read = |fact: String, repo: String, line: Option<u32>, message: String| StaleFact {
        fact,
        repo,
        line,
        kind: "not-read",
        message,
    };
    let tbl = match toml::parse(bytes) {
        Ok(t) => t,
        Err(e) => {
            return vec![not_read(
                FACTS_REL.to_owned(),
                String::new(),
                None,
                format!("not-read: `{FACTS_REL}` does not parse: {e}"),
            )];
        }
    };
    let Some(rows) = tbl.get("fact").and_then(TomlValue::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows {
        let line = Some(row.line);
        let Some(t) = row.value.as_table() else {
            out.push(not_read(
                FACTS_REL.to_owned(),
                String::new(),
                line,
                "not-read: a `[[fact]]` entry is not a table".to_owned(),
            ));
            continue;
        };
        let id = t
            .get("id")
            .and_then(TomlValue::as_str)
            .unwrap_or("?")
            .to_owned();
        let Some(repo) = t.get("repo").and_then(TomlValue::as_str) else {
            out.push(not_read(
                id.clone(),
                String::new(),
                line,
                format!("not-read: `{id}` names no repo"),
            ));
            continue;
        };
        let rev = t
            .get("read")
            .and_then(TomlValue::as_table)
            .and_then(|r| r.get("rev"))
            .and_then(TomlValue::as_str)
            .unwrap_or("");
        let pin = match pins.get(repo) {
            Some(Some(pin)) => pin,
            Some(None) => {
                out.push(not_read(
                    id.clone(),
                    repo.to_owned(),
                    line,
                    format!("not-read: `{id}` reads `{repo}`, whose lock row pins no commit"),
                ));
                continue;
            }
            None => {
                out.push(not_read(
                    id.clone(),
                    repo.to_owned(),
                    line,
                    format!("not-read: `{id}` reads `{repo}`, which has no lock row"),
                ));
                continue;
            }
        };
        if rev.len() < MIN_REV_LEN || !rev.bytes().all(|b| b.is_ascii_hexdigit()) {
            out.push(not_read(
                id.clone(),
                repo.to_owned(),
                line,
                format!("not-read: `{id}` records `{rev}`, not a commit of at least {MIN_REV_LEN} hex digits"),
            ));
        } else if !pin.starts_with(rev) {
            out.push(StaleFact {
                fact: id.clone(),
                repo: repo.to_owned(),
                line,
                kind: "stale-fact",
                message: format!(
                    "stale-fact: `{id}` was read at `{repo}` `{rev}`, but the lock pins `{pin}`"
                ),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIN: &str = "a6633996dbf760bef8ff164f0538180fd8b51eb8";

    fn pins() -> BTreeMap<String, Option<String>> {
        BTreeMap::from([
            ("frankensim".to_owned(), Some(PIN.to_owned())),
            ("franken_threed".to_owned(), None),
        ])
    }

    fn fact(id: &str, repo: &str, rev: &str) -> String {
        format!(
            "[[fact]]\nid = \"{id}\"\nrepo = \"{repo}\"\nkind = \"constant\"\npath = \"a.rs\"\n\
             read = {{ value = \"256\", date = \"2026-12-21\", rev = \"{rev}\" }}\n\n"
        )
    }

    fn registry(rows: &[String]) -> Vec<u8> {
        format!("schema = \"frob.sibling-facts/1\"\n\n{}", rows.concat()).into_bytes()
    }

    #[test]
    fn facts_read_at_the_pin_are_clean() {
        let reg = registry(&[
            fact("SF-FSIM-007", "frankensim", "a6633996dbf7"),
            fact("SF-FSIM-002", "frankensim", PIN),
        ]);
        assert_eq!(stale_facts(Some(&reg), &pins()), Vec::new());
    }

    #[test]
    fn a_fact_read_at_another_revision_is_stale() {
        let reg = registry(&[
            fact("SF-FSIM-001", "frankensim", "a6633996dbf7"),
            fact("SF-FSIM-007", "frankensim", "483d09c682f2"),
        ]);
        let found = stale_facts(Some(&reg), &pins());
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, "stale-fact");
        assert_eq!(found[0].fact, "SF-FSIM-007");
        assert_eq!(found[0].repo, "frankensim");
        assert!(found[0].message.contains("483d09c682f2") && found[0].message.contains(PIN));
        assert_eq!(found[0].line, Some(10));
    }

    #[test]
    fn a_fact_with_nothing_to_compare_is_not_read_never_a_pass() {
        let reg = registry(&[
            fact("SF-F3D-001", "franken_threed", "879821489621"),
            fact("SF-X-001", "no_such_sibling", "879821489621"),
            fact("SF-FSIM-003", "frankensim", "a66"),
            fact("SF-FSIM-004", "frankensim", "not-a-rev"),
        ]);
        let found = stale_facts(Some(&reg), &pins());
        let kinds: Vec<_> = found.iter().map(|f| (f.fact.as_str(), f.kind)).collect();
        assert_eq!(
            kinds,
            [
                ("SF-F3D-001", "not-read"),
                ("SF-X-001", "not-read"),
                ("SF-FSIM-003", "not-read"),
                ("SF-FSIM-004", "not-read"),
            ]
        );
        let broken = stale_facts(Some(b"[[fact]\n"), &pins());
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].kind, "not-read");
    }

    #[test]
    fn an_absent_registry_has_nothing_to_compare() {
        assert_eq!(stale_facts(None, &pins()), Vec::new());
    }
}
