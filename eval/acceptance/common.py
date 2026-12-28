"""Shared helpers for sujinn R0 acceptance scripts.

Every verifier reads one JSON request from stdin and prints one JSON result to
stdout. A failing check is a normal result (accepted=false), not a process
failure, so the evaluator can record a clean failure class.
"""

from __future__ import annotations

import csv
import re
import sys
from decimal import Decimal, InvalidOperation
from pathlib import Path
from pathlib import PurePosixPath


def request() -> tuple[dict, Path]:
    data = __import__("json").load(sys.stdin)
    workspace = Path(data["workspace"])
    if not workspace.is_dir():
        raise RuntimeError(f"workspace is not a directory: {workspace}")
    return data, workspace


def check(name: str, passed: bool, detail: str = "") -> dict:
    return {"name": name, "passed": bool(passed), "detail": detail}


def emit(checks: list[dict], success_basis: str) -> int:
    failed = [item["name"] for item in checks if not item["passed"]]
    accepted = bool(checks) and not failed
    print(
        __import__("json").dumps(
            {
                "accepted": accepted,
                "success_basis": success_basis,
                "failure_class": None if accepted else ",".join(failed),
                "checks": checks,
            },
            ensure_ascii=False,
        )
    )
    return 0


def guarded(success_basis: str, fn) -> int:
    try:
        checks = fn()
    except Exception as exc:  # acceptance scripts must always return JSON
        checks = [check("verifier_exception", False, f"{type(exc).__name__}: {exc}")]
    return emit(checks, success_basis)


def norm_cell(value) -> str:
    if value is None:
        return ""
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, float) and value.is_integer():
        return str(int(value))
    return str(value).strip()


def normalize_number(value) -> str:
    """Accept common currency/format variants but compare as a decimal string."""
    text = norm_cell(value)
    if not text:
        return ""
    cleaned = text.replace(",", "").replace("，", "")
    cleaned = re.sub(r"(?i)\b(?:cny|rmb)\b", "", cleaned)
    cleaned = cleaned.replace("¥", "").replace("￥", "").replace("元", "").strip()
    try:
        number = Decimal(cleaned)
    except InvalidOperation:
        return text
    if not number.is_finite():
        return text
    return format(number.normalize(), "f")


def normalize_basename(value) -> str:
    text = norm_cell(value)
    if not text:
        return ""
    return PurePosixPath(text.replace("\\", "/")).name or text


def normalize_date(value) -> str:
    text = norm_cell(value)
    if not text:
        return ""
    from datetime import datetime

    for fmt in ("%Y-%m-%d", "%Y/%m/%d", "%Y.%m.%d"):
        try:
            return datetime.strptime(text, fmt).date().isoformat()
        except ValueError:
            continue
    return text


NORMALIZERS = {
    "number": normalize_number,
    "basename": normalize_basename,
    "date": normalize_date,
}


def normalized_row(row, width: int | None = None) -> list[str]:
    cells = [norm_cell(value) for value in row]
    if width is not None:
        cells = cells[:width]
        cells.extend([""] * (width - len(cells)))
    return cells


def read_csv_table(path: Path) -> tuple[list[str], list[list[str]]]:
    with path.open("r", encoding="utf-8-sig", newline="") as handle:
        rows = list(csv.reader(handle))
    if not rows:
        return [], []
    header = [norm_cell(cell) for cell in rows[0]]
    data = [normalized_row(row, len(header)) for row in rows[1:] if any(cell.strip() for cell in row)]
    return header, data


def read_xlsx_table(path: Path, sheet: str) -> tuple[list[str], list[list[str]]]:
    from openpyxl import load_workbook

    workbook = load_workbook(filename=str(path), read_only=True, data_only=True)
    try:
        if sheet not in workbook.sheetnames:
            return [], []
        worksheet = workbook[sheet]
        raw_rows = list(worksheet.iter_rows(values_only=True))
    finally:
        workbook.close()
    if not raw_rows:
        return [], []
    header = [norm_cell(cell) for cell in raw_rows[0]]
    data = [
        normalized_row(row, len(header))
        for row in raw_rows[1:]
        if any(norm_cell(cell) for cell in row)
    ]
    return header, data


def table_checks(
    prefix: str,
    header: list[str],
    rows: list[list[str]],
    expected_header: list[str],
    expected_rows: list[list[str]],
    order_sensitive: bool = False,
    normalizers: dict[str, str] | None = None,
) -> list[dict]:
    normalizers = normalizers or {}
    for column, name in normalizers.items():
        if column not in expected_header:
            raise RuntimeError(f"unknown normalized column {column!r} in {prefix}")
        if name not in NORMALIZERS:
            raise RuntimeError(f"unknown normalizer {name!r} for column {column!r}")

    def normalize_columns(row: list[str]) -> list[str]:
        result = list(row)
        for index, column in enumerate(expected_header):
            name = normalizers.get(column)
            if name and index < len(result):
                result[index] = NORMALIZERS[name](result[index])
        return result

    actual_header = [norm_cell(cell) for cell in header]
    checks = [check(f"{prefix}.header", actual_header == expected_header, f"actual={actual_header} expected={expected_header}")]
    actual = [
        normalize_columns(normalized_row(row, len(expected_header))) for row in rows
    ]
    expected = [
        normalize_columns(normalized_row(row, len(expected_header)))
        for row in expected_rows
    ]
    if not order_sensitive:
        actual = sorted(actual)
        expected = sorted(expected)
    checks.append(
        check(
            f"{prefix}.rows",
            actual == expected,
            f"actual={actual} expected={expected}",
        )
    )
    return checks


def load_table(path: Path, sheet: str | None = None) -> tuple[list[str], list[list[str]]]:
    suffix = path.suffix.lower()
    if suffix == ".csv":
        return read_csv_table(path)
    if suffix in (".xlsx", ".xlsm"):
        if sheet is None:
            from openpyxl import load_workbook

            workbook = load_workbook(filename=str(path), read_only=True, data_only=True)
            try:
                sheet = workbook.sheetnames[0]
            finally:
                workbook.close()
        return read_xlsx_table(path, sheet)
    raise RuntimeError(f"unsupported table format: {path.suffix}")


def file_text(path: Path) -> str:
    suffix = path.suffix.lower()
    if suffix in (".md", ".txt", ".csv"):
        return path.read_text(encoding="utf-8-sig")
    if suffix == ".docx":
        from docx import Document

        document = Document(str(path))
        parts = [paragraph.text for paragraph in document.paragraphs]
        for table in document.tables:
            for row in table.rows:
                parts.append("\t".join(cell.text for cell in row.cells))
        return "\n".join(parts)
    if suffix == ".pdf":
        from pypdf import PdfReader

        reader = PdfReader(str(path))
        return "\n".join((page.extract_text() or "") for page in reader.pages)
    raise RuntimeError(f"unsupported text format: {path.suffix}")


def pdf_pages(path: Path) -> list[str]:
    from pypdf import PdfReader

    reader = PdfReader(str(path))
    return [(page.extract_text() or "") for page in reader.pages]


def normalized_text(text: str) -> str:
    return text.casefold()


def all_present(text: str, needles: list[str]) -> bool:
    haystack = normalized_text(text)
    return all(normalized_text(needle) in haystack for needle in needles)


def any_present(text: str, needles: list[str]) -> bool:
    haystack = normalized_text(text)
    return any(normalized_text(needle) in haystack for needle in needles)


def none_present(text: str, needles: list[str]) -> bool:
    haystack = normalized_text(text)
    return all(normalized_text(needle) not in haystack for needle in needles)
