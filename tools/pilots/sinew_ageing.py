#!/usr/bin/env python3
"""PILOT-SINEW-04. Extract one published curve and build its formula spreadsheet."""

from __future__ import annotations

import argparse
import csv
import hashlib
import hmac
import io
import json
import re
import subprocess
import sys
import tomllib
import xml.etree.ElementTree as ET
import zipfile
import zlib
from dataclasses import dataclass
from decimal import Decimal as D, localcontext
from pathlib import Path
from xml.sax.saxutils import escape, quoteattr

PILOT = "PILOT-SINEW-04"
CELL = "cell_eocv2_P043_1_S11_C04.csv"
ZIP_MD5 = "f104826467bd846d2f71b4bd7d517b0c"
MEMBER_SHA256 = "c16a2f8cd04124fa253e06b14f2df7efed94817a87b1bf22518032ea0ef9adc8"
CELL_SHA256 = "b9bfb9eb4845c1e0dbc18e7c4d601f9a389ef09d48f25344e370c518b8cf10a9"
PROTOCOL = "docs/pilots/sinew-ageing.md"
REGISTRY = "crates/frob-conformance/registry/pilots.toml"
RAW = (
    "num_cycles_checkup", "timestamp_s", "total_q_chg_sum_Ah",
    "total_q_dischg_sum_Ah", "cap_aged_est_Ah",
)
DERIVED = ("days", "throughput_Ah", "measured", "calendar", "cycling", "predicted", "error")
LIMIT = D("0.10")
NOMINAL = D("3")
START = D("1665593100")


def digest(path: Path) -> str:
    value = subprocess.check_output(
        ["b3sum", "--no-names", str(path)], text=True, timeout=30
    ).strip()
    if len(value) != 64 or not all(c in "0123456789abcdef" for c in value):
        raise ValueError(f"malformed digest for {path}")
    return f"blake3:{value}"


def registration(root: Path) -> dict:
    with (root / REGISTRY).open("rb") as f:
        record, = (p for p in tomllib.load(f)["pilot"] if p["id"] == PILOT)
    protocol = record["protocol"]
    if (
        record["bead"] != "N15b-15" or record["gated_beads"] != ["N15b-17"]
        or record["work_package"] != "WP-33" or record["tier"] != "F"
        or record["fallback"]["kill_gate"] != "KILL-SINEW-AGE"
        or record["falsifier"] != "largest error above 10% of the published end-of-curve fade"
        or record["status"] not in ("registered", "running", "falsifier-holds", "falsifier-rejected")
        or not protocol["frozen"] or protocol["ledger_seq"] != "0001" or protocol["path"] != PROTOCOL
        or not hmac.compare_digest(protocol["blake3"], digest(root / PROTOCOL))
        or record["tool"]["name"] != "tools/pilots/sinew_ageing.py"
        or not hmac.compare_digest(record["tool"]["pin"], digest(Path(__file__)))
    ):
        raise ValueError("registration, protocol or tool changed")
    return record


def extract(archive: Path) -> str:
    """Read the pinned ZIP member range, the extracted cell or the publisher's ZIP."""
    if archive.stat().st_size == 115253:
        member = archive.read_bytes()
        if not hmac.compare_digest(hashlib.sha256(member).hexdigest(), MEMBER_SHA256):
            raise ValueError("incorrect ZIP member range")
        # Pinned local ZIP header (30 bytes), 29-byte filename, raw DEFLATE stream.
        data = zlib.decompress(member[59:], -15)
        if zlib.crc32(data) != 0x9ABCB295:
            raise ValueError("cell differs from the ZIP central directory")
    elif archive.name == CELL:
        if archive.stat().st_size != 543304:
            raise ValueError("incorrect cell size")
        data = archive.read_bytes()
    else:
        with archive.open("rb") as stream:
            if not hmac.compare_digest(hashlib.file_digest(stream, "md5").hexdigest(), ZIP_MD5):
                raise ValueError("cell_eocv2.zip does not match the RADAR manifest")
        with zipfile.ZipFile(archive) as z:
            entry, = (p for p in z.infolist() if Path(p.filename).name == CELL)
            data = z.read(entry)
    if not hmac.compare_digest(hashlib.sha256(data).hexdigest(), CELL_SHA256):
        raise ValueError("cell data differ from the registered source")
    return extract_rows(io.StringIO(data.decode("utf-8-sig"), newline=""))


def extract_rows(data) -> str:
    reader = csv.DictReader(data, delimiter=";", strict=True)
    for key in ("cyc_condition", "cyc_charged", *RAW):
        if (reader.fieldnames or []).count(key) != 1:
            raise ValueError(f"expected one column named {key}")
    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(RAW)
    for row in reader:
        if (
            None in row or None in row.values() or row["cyc_condition"] not in ("0", "1", "2")
            or row["cyc_charged"] not in ("0", "1")
        ):
            raise ValueError(f"invalid cycle record at line {reader.line_num}")
        if row["cyc_condition"] == "2" and row["cyc_charged"] == "0":
            writer.writerow([row[k] for k in RAW])
    source = out.getvalue()
    samples(source)
    return source


def samples(source: str) -> list[tuple[D, ...]]:
    """Retain each eligible measurement without resampling or extrapolation."""
    rows = csv.reader(io.StringIO(source), strict=True)
    if tuple(next(rows, ())) != RAW:
        raise ValueError("expected the registered five measurement columns")
    previous = None
    result = []
    for line, fields in enumerate(rows, start=2):
        if (
            len(fields) != len(RAW) or not fields[0].isdecimal()
            or not all(re.fullmatch(r"[0-9]{1,16}(?:\.[0-9]{1,24})?", s) for s in fields)
        ):
            raise ValueError(f"invalid measurement at line {line}")
        values = tuple(map(D, fields))
        check, timestamp, charge, discharge, capacity = values
        if timestamp < START or capacity <= 0:
            raise ValueError(f"invalid units or counter at line {line}")
        if previous and (
            check <= previous[0] or timestamp <= previous[1]
            or charge < previous[2] or discharge < previous[3]
        ):
            raise ValueError(f"duplicate or reversed measurement at line {line}")
        previous = values
        if capacity > D("0.80") * NOMINAL:
            result.append(values)
    if len(result) < 2 or result[-1][-1] >= NOMINAL:
        raise ValueError("need two eligible check-ups and positive final fade")
    return result


@dataclass(frozen=True)
class Coefficients:
    calendar: D
    cycling: D


# Rotas et al. (2026), §§3.2.2 and 3.2.3, in the order shown on Inputs.
INPUTS = (
    ("T", D("298.15"), "Cell temperature (K)"),
    ("s", D(1), "Assumed state of charge (100% = 1)"),
    ("C", D(1), "Mean C-rate"),
    ("Q0", NOMINAL, "Nominal capacity (Ah)"),
    ("Start", START, "Experiment start (Unix seconds)"),
    ("a", D("0.00000001398"), "Cycling, quadratic in T"),
    ("b", D("-0.00001131"), "Cycling, linear in T"),
    ("c", D("0.002239"), "Cycling, constant"),
    ("d", D("-0.02033"), "Rate exponent, slope"),
    ("e", D("7.106"), "Rate exponent, intercept"),
    ("f", D("0.4634"), "Calendar scale"),
    ("g", D("0.4917"), "SoC exponent"),
    ("h", D("-1416"), "Numerator of h/T (K)"),
)


def coefficients(inputs: tuple) -> Coefficients:
    temp, soc, rate, nominal, start, a, b, c, d, e, f, g, h = (v for _, v, _ in inputs)
    if nominal != NOMINAL or start != START:
        raise ValueError("experiment origin or capacity changed")
    return Coefficients(
        f * (g * soc + h / temp).exp(),
        (a * temp**2 + b * temp + c) * ((d * temp + e) * rate).exp(),
    )


@dataclass(frozen=True)
class Point:
    raw: tuple[D, ...]
    days: D
    throughput: D
    measured: D
    calendar: D
    cycling: D

    @property
    def predicted(self) -> D:
        return self.calendar + self.cycling

    @property
    def error(self) -> D:
        return abs(self.predicted - self.measured)

    def values(self) -> tuple[D, ...]:
        return (*self.raw, self.days, self.throughput, self.measured,
                self.calendar, self.cycling, self.predicted, self.error)


def curve(data: list[tuple[D, ...]], k: Coefficients) -> list[Point]:
    points = []
    for raw in data:
        _, timestamp, charge, discharge, capacity = raw
        days = (timestamp - START) / 86400
        throughput = charge + discharge
        points.append(Point(raw, days, throughput, 1 - capacity / NOMINAL,
                            k.calendar * days.sqrt(), k.cycling * throughput))
    return points


def perturb(k: Coefficients, last: Point) -> tuple[str, Coefficients]:
    factor = D("1.30") if last.predicted >= last.measured else D("0.70")
    if last.calendar >= last.cycling:
        return "calendar", Coefficients(k.calendar * factor, k.cycling)
    return "cycling", Coefficients(k.calendar, k.cycling * factor)


def summary(points: list[Point]) -> dict:
    end = points[-1].measured
    threshold = LIMIT * end
    worst = max(points, key=lambda p: p.error)
    first = next((int(p.raw[0]) for p in points if p.error > threshold), None)
    return {
        "count": len(points),
        "threshold": str(threshold),
        "statistic": str(worst.error / end),
        "worst": int(worst.raw[0]),
        "first_over": first,
        "verdict": "falsifier-rejected" if first is None else "falsifier-holds",
    }


MIME = "application/vnd.oasis.opendocument.spreadsheet"
ODF = "urn:oasis:names:tc:opendocument:xmlns:"
OFFICE = f"{{{ODF}office:1.0}}"
TABLE = f"{{{ODF}table:1.0}}"


def number(value: D) -> str:
    # No scientific notation in the export. Keep all measured decimal digits.
    return format(value, "f")


def cell(value: str | D, formula: str = "", style: str = "") -> str:
    attrs = ""
    if formula:
        attrs += " table:formula=" + quoteattr("of:=" + formula)
    if style:
        attrs += " table:style-name=" + quoteattr(style)
    if isinstance(value, D):
        text = number(value)
        attrs += f' office:value-type="float" office:value="{text}"'
    else:
        text = escape(value)
        attrs += ' office:value-type="string"'
    return f"<table:table-cell{attrs}><text:p>{text}</text:p></table:table-cell>"


def row(*cells: str) -> str:
    return "<table:table-row>" + "".join(cells) + "</table:table-row>"


def sheet(name: str, widths: tuple[str, ...], rows: list[str]) -> str:
    columns = "".join(f'<table:table-column table:style-name="{w}"/>' for w in widths)
    return f'<table:table table:name="{name}">{columns}{"".join(rows)}</table:table>'


def spreadsheet(points: list[Point], inputs_data: tuple, k: Coefficients) -> bytes:
    """OpenFormula references the raw rows and the visible coefficient cells."""
    headers = ("Check-up", "Unix seconds", "Charge (Ah)", "Discharge (Ah)", "Capacity (Ah)",
               "Days", "Total Ah", "Measured", "Calendar", "Cycling", "Predicted", "Abs error")
    rows = [row(*(cell(h, style="Heading") for h in headers))]
    for i, point in enumerate(points, 2):
        formulas = (
            f"([.B{i}]-[$Inputs.$B$6])/86400",
            f"[.C{i}]+[.D{i}]",
            f"1-[.E{i}]/[$Inputs.$B$5]",
            f"[$Inputs.$B$15]*SQRT([.F{i}])",
            f"[$Inputs.$B$16]*[.G{i}]",
            f"[.I{i}]+[.J{i}]",
            f"ABS([.K{i}]-[.H{i}])",
        )
        rows.append(row(*(cell(x, style="Source") for x in point.raw),
                        *(cell(x, f) for x, f in zip(point.values()[5:], formulas, strict=True))))
    last = len(points) + 1
    result = summary(points)
    inputs = [row(*(cell(x, style="Heading") for x in ("PILOT-SINEW-04", "Value", "LG HG2 · P043_1 · 25 °C · 1C / 1C")))]
    inputs.extend(row(cell(label), cell(val, style="Source"), cell(note)) for label, val, note in inputs_data)
    inputs.extend([
        row(cell("k_cal"), cell(k.calendar, "[.B12]*EXP([.B13]*[.B3]+[.B14]/[.B2])"),
            cell("Calendar fade per square root day")),
        row(cell("k_cyc"), cell(k.cycling, "([.B7]*[.B2]^2+[.B8]*[.B2]+[.B9])*EXP(([.B10]*[.B2]+[.B11])*[.B4])"),
            cell("Cycling fade per Ah")),
        row(cell("Limit"), cell(LIMIT), cell("Fraction of terminal measured fade")),
        row(cell("Statistic"), cell(D(result["statistic"]), f"MAX([$Curve.L2:.L{last}])/[$Curve.H{last}]"),
            cell("Maximum absolute error / terminal fade")),
        row(cell("Verdict"), cell(result["verdict"], 'IF([.B18]>[.B17];"falsifier-holds";"falsifier-rejected")', "Heading"),
            cell("Applies only to this cell and condition")),
        row(cell("Coefficients"), cell("Rotas et al. (2026)"), cell("doi.org/10.3390/batteries12020063")),
        row(cell("Data · CC BY 4.0"), cell("Luh & Blank (2024)"), cell("doi.org/10.35097/1947 · selected discharge check-ups")),
        row(cell("Reading the curve"), cell("1 = 100%"), cell("Blue cells contain inputs. Fade and error are fractions.")),
    ])
    styles = "".join(
        f'<style:style style:name="{key}" style:family="table-column">'
        f'<style:table-column-properties style:column-width="{width}cm"/></style:style>'
        for key, width in (("Name", 4.4), ("Value", 5.7), ("Notes", 13), ("Data", 4.2))
    )
    styles += (
        '<style:style style:name="Heading" style:family="table-cell">'
        '<style:table-cell-properties fo:background-color="#12364a"/>'
        '<style:text-properties fo:color="#ffffff" fo:font-weight="bold"/></style:style>'
        '<style:style style:name="Source" style:family="table-cell">'
        '<style:table-cell-properties fo:background-color="#e3f3fa"/>'
        '<style:text-properties fo:color="#174d71"/></style:style>'
    )
    namespaces = " ".join(
        f'xmlns:{prefix}="{ODF}{kind}:1.0"' for prefix, kind in (
            ("office", "office"), ("table", "table"), ("text", "text"), ("style", "style"),
            ("fo", "xsl-fo-compatible"),
        )
    )
    namespaces += f' xmlns:of="{ODF}of:1.2"'
    document = (
        f'<office:document-content {namespaces} office:version="1.3">'
        f'<office:automatic-styles>{styles}</office:automatic-styles>'
        '<office:body><office:spreadsheet>'
        + sheet("Inputs", ("Name", "Value", "Notes"), inputs)
        + sheet("Curve", ("Data",) * len(headers), rows)
        + '</office:spreadsheet></office:body></office:document-content>'
    )
    manifest = (
        f'<manifest:manifest xmlns:manifest="{ODF}manifest:1.0" manifest:version="1.3">'
        f'<manifest:file-entry manifest:full-path="/" manifest:media-type="{MIME}" manifest:version="1.3"/>'
        '<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>'
        '</manifest:manifest>'
    )
    # A fixed timestamp and uncompressed entries give byte-stable archives.
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        for path, body in (("mimetype", MIME), ("content.xml", document), ("META-INF/manifest.xml", manifest)):
            info = zipfile.ZipInfo(path, (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            z.writestr(info, body.encode())
    return out.getvalue()


def export_curve(workbook: bytes) -> bytes:
    """Export the cached values of the spreadsheet's Curve sheet."""
    with zipfile.ZipFile(io.BytesIO(workbook)) as z:
        root = ET.fromstring(z.read("content.xml"))
    table, = (t for t in root.iter(TABLE + "table") if t.get(TABLE + "name") == "Curve")
    rows = table.findall(TABLE + "table-row")
    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(RAW + DERIVED)
    for r in rows[1:]:
        cells = r.findall(TABLE + "table-cell")
        if len(cells) != len(RAW + DERIVED):
            raise ValueError("incomplete spreadsheet row")
        writer.writerow([c.attrib[OFFICE + "value"] for c in cells])
    return out.getvalue().encode()


def evaluate(source: str, inputs: tuple) -> tuple[dict, dict[str, bytes]]:
    data = samples(source)
    k = coefficients(inputs)
    points = curve(data, k)
    dominant, changed = perturb(k, points[-1])
    control = curve(data, changed)
    result = summary(points)
    result["control"] = {
        **summary(control),
        "term": dominant,
        "endpoint_error": str(control[-1].error),
        "endpoint_shift": str(abs(control[-1].predicted - points[-1].predicted)),
    }
    result["points"] = [
        dict(zip(RAW + DERIVED, map(number, p.values()), strict=True)) for p in points
    ]
    book = spreadsheet(points, inputs, k)
    return result, {
        "sinew-ageing-source.csv": source.encode(),
        "sinew-ageing.ods": book,
        "sinew-ageing.csv": export_curve(book),
    }


def files_at(directory: Path, files: dict[str, bytes], *, create: bool) -> dict[str, str]:
    paths = {name: directory / name for name in files}
    if create:
        if any(p.exists() for p in paths.values()):
            raise FileExistsError(f"{directory} already contains a pilot file")
        directory.mkdir(parents=True, exist_ok=True)
        for name, path in paths.items():
            with path.open("xb") as f:
                f.write(files[name])
    else:
        for name, path in paths.items():
            if path.read_bytes() != files[name]:
                raise ValueError(f"recomputed bytes differ for {name}")
    return {name: digest(path) for name, path in paths.items()}


def registered_values(report: dict) -> list[dict[str, str]]:
    """All observed vs published pairs, followed by the decision and control."""
    return [
        {
            "name": f"checkup_{p['num_cycles_checkup']}_fade",
            "observed": p["predicted"], "expected": p["measured"], "kind": "bound",
        }
        for p in report["points"]
    ] + [
        {"name": "max_error_over_terminal_fade", "observed": report["statistic"],
         "expected": "<= 0.10", "kind": "bound"},
        {"name": "dominant-coefficient-30pct", "observed": report["control"]["statistic"],
         "expected": "> 0.10", "kind": "bound"},
    ]


def receipt_bytes(report: dict) -> bytes:
    text = json.dumps(report, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return (text + "\n").encode()


def check_record(root: Path, registration_row: dict, report: dict) -> None:
    """A successful replay must refer to the committed measurement and its inputs."""
    result, = registration_row["result"]
    protocol = registration_row["protocol"]
    if (
        not hmac.compare_digest(result["protocol_blake3"], protocol["blake3"])
        or result["ledger_seq"] != "0002" or result["site"] != "host" or result["synthetic"] is not False
        or result["date"] < protocol["frozen"]
        or result["verdict"] != report["verdict"]
        or registration_row["status"] != report["verdict"]
    ):
        raise ValueError("registration order, protocol or verdict mismatch")
    if result["values"] != registered_values(report):
        raise ValueError("registered observations differ from recomputed values")
    receipt = result["receipt"]
    if not re.fullmatch(r"blake3:[0-9a-f]{64}", receipt):
        raise ValueError("invalid receipt name")
    key = receipt.removeprefix("blake3:")
    path = root / "receipts/pilots" / (key + ".json")
    if not hmac.compare_digest(digest(path), receipt) or path.read_bytes() != receipt_bytes(report):
        raise ValueError("receipt differs from recomputed evidence")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True, dest="command")
    build = commands.add_parser("build", help="Extract a verified source into a new output set")
    build.add_argument("archive", type=Path)
    build.add_argument("destination", type=Path)
    commands.add_parser("verify", help="Recompute the committed record without writing files")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[2]
    record = registration(root)
    create = args.command == "build"
    directory = args.destination if create else root / "docs/pilots"
    source = extract(args.archive) if create else (directory / "sinew-ageing-source.csv").read_bytes().decode()
    with localcontext() as context:
        context.prec = 42
        report, files = evaluate(source, INPUTS)
    report["pilot"] = PILOT
    report["source_sha256"] = CELL_SHA256
    report["protocol_blake3"] = record["protocol"]["blake3"]
    report["tool_blake3"] = record["tool"]["pin"]
    report["files"] = files_at(directory, files, create=create)
    if not create:
        check_record(root, record, report)
    sys.stdout.buffer.write(receipt_bytes(report))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ArithmeticError, ValueError, KeyError, csv.Error, zipfile.BadZipFile,
            subprocess.SubprocessError, zlib.error) as error:
        sys.exit(f"{PILOT}: {error}")
