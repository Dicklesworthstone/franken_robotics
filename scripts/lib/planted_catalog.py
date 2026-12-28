"""Shared planted-defect catalog and control-state audit helper (`RC2-43`).

Mirrors `crates/frob-conformance/src/control_runner/mutation.rs` and
`crates/frob-conformance/src/counterexamples/seeder.rs` (Step 3.5) so E2E
audits check control `state` in both directions from one source of truth:

- A `mutation` control must be `runnable` if and only if its catalogue row is
  not already an obligation AND its resolved `(crate, defect)` is declared in
  `crates/<crate>/src/planted.rs` (under `planted`) or as an explicit Cargo
  feature in `crates/<crate>/Cargo.toml` (or routed to an annex workspace).
  Otherwise its `state` must be `obligation`.
- A non-mutation control (`planted-input`, `planted-design`, `planted-world`,
  `a-a`) must be `runnable` if and only if its catalogue row is not already an
  obligation AND its fixture exists in the workspace (when workspace fixture
  checking is enabled). Otherwise its `state` must be `obligation`.

Never accepts both states: a missing plant marked `runnable` and a planted
defect left as `obligation` both fail.
"""

from __future__ import annotations

import pathlib
import re
import tomllib
from dataclasses import dataclass
from typing import Mapping

DEFAULT_REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]

_META_FEATURES = frozenset(
    {
        "default",
        "planted",
        "conformance",
        "gauntlet-mutations",
        "test-support",
        "testkit",
    }
)

_SHORTCUT_TARGET_PREFIXES = (
    "frob_conformance::fixtures::shortcuts::shortcut_",
    "frob-conformance::fixtures::shortcuts::shortcut_",
)
_SHORTCUT_FIXTURE_DIRS = (
    pathlib.Path("tests/fixtures/mission/shortcuts"),
    pathlib.Path("crates/frob-conformance/tests/fixtures/mission/shortcuts"),
)

_LAW_PATH_RE = re.compile(r"^crates/([^/]+)/tests/(laws_c\d+)\.rs(?:::(.+))?$")
_LAW_MOD_RE = re.compile(r"^([a-zA-Z0-9_-]+)::tests::(laws_c\d+)(?:::(.+))?$")


@dataclass(frozen=True)
class PlantedCrateCatalog:
    """Parsed `pub const CATALOG` from one crate's `src/planted.rs`."""

    crate_name: str
    ids: frozenset[str]
    aliases: Mapping[str, str]

    def resolve(self, defect_id: str) -> str | None:
        if defect_id in self.ids:
            return defect_id
        target = self.aliases.get(defect_id)
        if target is not None and target in self.ids:
            return target
        return None

    def contains(self, defect_id: str) -> bool:
        return self.resolve(defect_id) is not None


def _strip_rust_comments(raw: str) -> str:
    """Strip Rust `//` line comments and nested `/* ... */` block comments while preserving literals."""
    out: list[str] = []
    i = 0
    n = len(raw)
    while i < n:
        ch = raw[i]
        # Line comment
        if ch == "/" and i + 1 < n and raw[i + 1] == "/":
            nl = raw.find("\n", i + 2)
            if nl < 0:
                break
            out.append("\n")
            i = nl + 1
            continue
        # Nested block comment
        if ch == "/" and i + 1 < n and raw[i + 1] == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if raw[i] == "/" and i + 1 < n and raw[i + 1] == "*":
                    depth += 1
                    i += 2
                elif raw[i] == "*" and i + 1 < n and raw[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    if raw[i] == "\n":
                        out.append("\n")
                    i += 1
            out.append(" ")
            continue
        # Raw string literal: r#"..."#, br#"..."#, cr#"..."#
        if ch in ("r", "b", "c") and (i == 0 or not (raw[i - 1].isalnum() or raw[i - 1] == "_")):
            j = i + 1 if ch == "r" else (i + 2 if i + 1 < n and raw[i + 1] == "r" else -1)
            if j != -1:
                hashes = 0
                while j < n and raw[j] == "#":
                    hashes += 1
                    j += 1
                if j < n and raw[j] == '"':
                    end_delim = '"' + ("#" * hashes)
                    end = raw.find(end_delim, j + 1)
                    if end < 0:
                        out.append(raw[i:])
                        break
                    out.append(raw[i : end + len(end_delim)])
                    i = end + len(end_delim)
                    continue
        # Regular string literal
        if ch == '"':
            j = i + 1
            while j < n:
                if raw[j] == "\\" and j + 1 < n:
                    j += 2
                elif raw[j] == '"':
                    j += 1
                    break
                else:
                    j += 1
            out.append(raw[i:j])
            i = j
            continue
        # Char literal (distinguished from lifetimes `'a`)
        if ch == "'" and i + 2 < n:
            if raw[i + 1] == "\\":
                end = raw.find("'", i + 3)
                if end != -1 and end - i <= 12:
                    out.append(raw[i : end + 1])
                    i = end + 1
                    continue
            elif raw[i + 2] == "'":
                out.append(raw[i : i + 3])
                i += 3
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def _extract_bracket_slices(src: str) -> list[str]:
    slices: list[str] = []
    in_str = False
    esc = False
    depth = 0
    start: int | None = None
    prev_non_ws = ""
    for i, ch in enumerate(src):
        if esc:
            esc = False
        elif in_str:
            if ch == "\\":
                esc = True
            elif ch == '"':
                in_str = False
        elif ch == '"':
            in_str = True
        elif ch == "[":
            if depth == 0 and prev_non_ws == "&":
                start = i + 1
            depth += 1
        elif ch == "]":
            depth = max(0, depth - 1)
            if depth == 0 and start is not None:
                slices.append(src[start:i])
                start = None
        elif ch == ";" and depth == 0 and slices:
            break
        if not ch.isspace():
            prev_non_ws = ch
    return slices


def _extract_quoted_strings(slice_text: str) -> list[str]:
    out: list[str] = []
    i = 0
    n = len(slice_text)
    while i < n:
        if slice_text[i] == '"':
            i += 1
            buf: list[str] = []
            while i < n:
                ch = slice_text[i]
                if ch == "\\" and i + 1 < n:
                    buf.append(slice_text[i + 1])
                    i += 2
                elif ch == '"':
                    i += 1
                    break
                else:
                    buf.append(ch)
                    i += 1
            out.append("".join(buf))
        else:
            i += 1
    return out


def parse_planted_catalog_rs(raw: str, crate_name: str) -> PlantedCrateCatalog:
    """Parse `pub const CATALOG` from a crate's `src/planted.rs` source text."""
    cleaned = _strip_rust_comments(raw)
    cat_pos = cleaned.find("pub const CATALOG")
    if cat_pos < 0:
        raise ValueError(f"{crate_name}: missing `pub const CATALOG` declaration")
    arrays = _extract_bracket_slices(cleaned[cat_pos:])
    if len(arrays) < 2:
        raise ValueError(
            f"{crate_name}: expected `ids: &[...]` and `aliases: &[...]` slices in CATALOG"
        )
    ids = frozenset(_extract_quoted_strings(arrays[0]))
    alias_strings = _extract_quoted_strings(arrays[1])
    if len(alias_strings) % 2 != 0:
        raise ValueError(f"{crate_name}: odd number of strings in CATALOG aliases slice")
    aliases: dict[str, str] = {}
    for i in range(0, len(alias_strings), 2):
        alias_name, target = alias_strings[i], alias_strings[i + 1]
        if target not in ids:
            raise ValueError(
                f"{crate_name}: alias `{alias_name}` targets unknown defect `{target}`"
            )
        aliases[alias_name] = target
    return PlantedCrateCatalog(crate_name=crate_name, ids=ids, aliases=aliases)


def detect_annex_workspace(target: str) -> str | None:
    """Mirror `control_runner::detect_annex_workspace` for annex targets."""
    trimmed = target.strip()
    if trimmed.startswith("annex:"):
        rest = trimmed[len("annex:") :]
        ws = rest.split("::", 1)[0].split(":", 1)[0].strip()
        if ws:
            return ws
    head = trimmed.split("::", 1)[0].split("/", 1)[0].strip()
    if head in ("spark", "frob-spark") or head.startswith("frob-spark-"):
        return "spark"
    return None


def resolve_mutation_crate_and_feature(
    ctrl: Mapping[str, object],
) -> tuple[str, str] | None:
    """Mirror `mutation.rs::resolve_crate_and_feature`."""
    raw_feat = str(ctrl.get("feature") or "").strip()
    if not raw_feat:
        return None
    if "/" in raw_feat:
        c, f = raw_feat.split("/", 1)
        cn = c.strip().replace("_", "-")
        fnm = f.strip()
        if not cn or not fnm:
            return None
        return (cn, fnm)

    target = str(ctrl.get("target") or "").strip()
    seed = str(ctrl.get("seed") or "").strip()

    if target == "SPEC-C-12:cx-037" and raw_feat == "cx-037":
        return ("frob-design", raw_feat)

    if (
        seed == "CX-200"
        and raw_feat == "sched-every-13th"
        and target.startswith("frob-sensorium clock contract (BD-078)")
    ):
        return ("frob-sense", raw_feat)
    if (seed, raw_feat, target) in {
        ("CX-368", "normalizer-in-segment", "the observation normalizer"),
        ("CX-372", "chol-scale-by-ten", "the diagonal scaling K-scale"),
    }:
        return ("frob-conformance", raw_feat)
    if (seed, raw_feat, target) == (
        "CX-371",
        "sequential-stream",
        "the stream keying of frob-core",
    ):
        return ("frob-core", raw_feat)
    if (seed, raw_feat, target) == (
        "KA-613",
        "nc-0399",
        "N24b-01:eval-preanalyze-power",
    ):
        return ("frob-conformance", raw_feat)

    m_law = _LAW_PATH_RE.match(target) or _LAW_MOD_RE.match(target)
    if m_law:
        return (m_law.group(1).strip().replace("_", "-"), raw_feat)

    head = target.split("::", 1)[0].strip().replace("_", "-")
    if not head or ":" in head:
        return None
    return (head, raw_feat)


class PlantedCatalogIndex:
    """Cached index of crate manifests, `src/planted.rs` catalogs, and workspace fixtures."""

    def __init__(
        self,
        root: pathlib.Path,
        catalogs: Mapping[str, PlantedCrateCatalog],
        manifest_features: Mapping[str, frozenset[str]],
    ) -> None:
        self.root = root
        self.catalogs = dict(catalogs)
        self.manifest_features = dict(manifest_features)
        self._shortcut_files: dict[str, pathlib.Path] | None = None

    @classmethod
    def load(cls, root: pathlib.Path) -> PlantedCatalogIndex:
        root = pathlib.Path(root)
        catalogs: dict[str, PlantedCrateCatalog] = {}
        manifest_features: dict[str, frozenset[str]] = {}
        crates_dir = root / "crates"
        if crates_dir.is_dir():
            for crate_dir in sorted(crates_dir.iterdir()):
                if not crate_dir.is_dir():
                    continue
                crate_name = crate_dir.name
                manifest = crate_dir / "Cargo.toml"
                if manifest.is_file():
                    doc = tomllib.loads(manifest.read_text(encoding="utf-8"))
                    feats = doc.get("features", {})
                    if isinstance(feats, dict):
                        manifest_features[crate_name] = frozenset(feats.keys())
                planted_rs = crate_dir / "src" / "planted.rs"
                if planted_rs.is_file():
                    catalogs[crate_name] = parse_planted_catalog_rs(
                        planted_rs.read_text(encoding="utf-8"), crate_name
                    )
        return cls(root=root, catalogs=catalogs, manifest_features=manifest_features)

    @classmethod
    def for_roots(
        cls,
        audit_root: pathlib.Path,
        fallback_repo_root: pathlib.Path | None = None,
    ) -> PlantedCatalogIndex:
        """Load catalogs from `audit_root` when it contains crate catalogs/manifests,
        otherwise fall back to `fallback_repo_root` (for registry-only scratch trees)."""
        audit_root = pathlib.Path(audit_root)
        crates_dir = audit_root / "crates"
        has_local_crates = crates_dir.is_dir() and (
            any(crates_dir.glob("*/src/planted.rs"))
            or any(crates_dir.glob("*/Cargo.toml"))
        )
        if has_local_crates or fallback_repo_root is None:
            return cls.load(audit_root)
        return cls.load(pathlib.Path(fallback_repo_root))

    def is_mutation_plantable(self, ctrl: Mapping[str, object]) -> bool:
        """True iff `ctrl` names an annex target, an explicit Cargo feature defect, or
        a defect id/alias declared in `crates/<crate>/src/planted.rs`."""
        target = str(ctrl.get("target") or "").strip()
        if detect_annex_workspace(target) is not None:
            return True
        resolved = resolve_mutation_crate_and_feature(ctrl)
        if resolved is None:
            return False
        crate_name, defect_id = resolved
        declared = self.manifest_features.get(crate_name, frozenset())
        if defect_id in declared and defect_id not in _META_FEATURES:
            return True
        cat = self.catalogs.get(crate_name)
        if cat is None:
            return False
        # Require `planted` in Cargo.toml when a manifest is present; allow
        # synthetic test trees that only stage `crates/<crate>/src/planted.rs`.
        if crate_name in self.manifest_features and "planted" not in declared:
            return False
        return cat.contains(defect_id)

    def _shortcut_number(self, target: str) -> str | None:
        for pfx in _SHORTCUT_TARGET_PREFIXES:
            if target.startswith(pfx):
                return target[len(pfx) :]
        return None

    def _shortcut_file_exists(self, target: str) -> bool:
        number = self._shortcut_number(target)
        if number is None:
            return False
        if self._shortcut_files is None:
            mapping: dict[str, pathlib.Path] = {}
            for rel_dir in _SHORTCUT_FIXTURE_DIRS:
                sdir = self.root / rel_dir
                if sdir.is_dir():
                    for p in sorted(sdir.glob("*.json")):
                        stem = p.stem
                        prefix = stem.split("-", 1)[0]
                        mapping.setdefault(prefix, p)
            self._shortcut_files = mapping
        path = self._shortcut_files.get(number)
        return path is not None and path.is_file()

    def _fixture_file_exists(self, fx: str) -> bool:
        trimmed = fx.strip()
        if not trimmed or trimmed.startswith("/") or "\\" in trimmed:
            return False
        if ".." in pathlib.PurePosixPath(trimmed).parts:
            return False
        root_res = self.root.resolve()
        for base in (self.root, self.root / "crates/frob-conformance"):
            cand = (base / trimmed).resolve()
            if cand.is_relative_to(root_res) and cand.is_file():
                return True
        return False

    def is_non_mutation_plantable(self, ctrl: Mapping[str, object]) -> bool:
        """Mirror `seeder.rs::control_is_plantable_in_workspace` for non-mutation controls."""
        target = str(ctrl.get("target") or "").strip()
        if detect_annex_workspace(target) is not None:
            return True
        if self._shortcut_number(target) is not None:
            return self._shortcut_file_exists(target)
        fixture = str(ctrl.get("fixture") or "").strip()
        return self._fixture_file_exists(fixture)

    def expected_mutation_state(
        self,
        ctrl: Mapping[str, object],
        *,
        catalogue_obligation: bool = False,
    ) -> str:
        """Return `"runnable"` iff `!catalogue_obligation` and the mutation is in a
        planted-defect catalog (or compile-time feature exception); `"obligation"` otherwise."""
        if catalogue_obligation:
            return "obligation"
        return "runnable" if self.is_mutation_plantable(ctrl) else "obligation"

    def expected_control_state(
        self,
        ctrl: Mapping[str, object],
        *,
        catalogue_obligation: bool = False,
        check_non_mutation_fixtures: bool = True,
    ) -> str:
        """Return the exact expected `controls.toml` state (`"runnable"` or `"obligation"`)."""
        kind = str(ctrl.get("kind") or "").strip()
        if kind == "mutation":
            return self.expected_mutation_state(
                ctrl, catalogue_obligation=catalogue_obligation
            )
        if catalogue_obligation:
            return "obligation"
        if not check_non_mutation_fixtures:
            return "runnable"
        return "runnable" if self.is_non_mutation_plantable(ctrl) else "obligation"

    def check_control_state(
        self,
        ctrl: Mapping[str, object],
        *,
        catalogue_obligation: bool = False,
        check_non_mutation_fixtures: bool = True,
    ) -> tuple[bool, str, str]:
        """Check `ctrl`'s `state` in both directions. Returns `(ok, actual, expected)`."""
        actual = str(ctrl.get("state") or "runnable").strip()
        expected = self.expected_control_state(
            ctrl,
            catalogue_obligation=catalogue_obligation,
            check_non_mutation_fixtures=check_non_mutation_fixtures,
        )
        return (actual == expected, actual, expected)


def resolve_planted_env_spec(
    target: str,
    feature: str,
    seed: str = "",
) -> tuple[str, str] | None:
    """Resolve `(crate_name, defect_id)` for `FROB_PLANTED=<crate>/<defect_id>`."""
    return resolve_mutation_crate_and_feature(
        {"target": target, "feature": feature, "seed": seed}
    )
