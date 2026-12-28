#!/usr/bin/env python3
"""Unit checks for optional acceptance-table column normalizers."""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "eval" / "acceptance"))

from common import normalize_basename, normalize_date, normalize_number, table_checks  # noqa: E402


def main() -> None:
    assert normalize_number("6") == "6"
    assert normalize_number("6.00") == "6"
    assert normalize_number("6 CNY") == "6"
    assert normalize_number("CNY 6") == "6"
    assert normalize_number("¥6") == "6"
    assert normalize_number("1,234.50元") == "1234.5"
    assert normalize_number("not-a-number") == "not-a-number"

    assert normalize_basename("archive/2026-02/r4-a.pdf") == "r4-a.pdf"
    assert normalize_basename(r"archive\2026-02\r4-a.pdf") == "r4-a.pdf"
    assert normalize_basename("r4-a.pdf") == "r4-a.pdf"

    assert normalize_date("2026/03/02") == "2026-03-02"
    assert normalize_date("2026-03-02") == "2026-03-02"

    header = ["file", "date", "merchant", "category", "amount"]
    actual = [["archive/2026-02/r4-a.pdf", "2026-02-10", "北京地铁", "交通", "5 CNY"]]
    expected = [["r4-a.pdf", "2026-02-10", "北京地铁", "交通", "5"]]
    checks = table_checks(
        "manifest",
        header,
        actual,
        header,
        expected,
        False,
        {"file": "basename", "amount": "number"},
    )
    assert all(item["passed"] for item in checks), checks

    try:
        table_checks("manifest", header, actual, header, expected, False, {"nope": "number"})
    except RuntimeError:
        pass
    else:
        raise AssertionError("unknown normalized column should fail")

    print("normalizer checks passed")


if __name__ == "__main__":
    main()
