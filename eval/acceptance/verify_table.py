#!/usr/bin/env python3
"""Verify CSV/XLSX table outputs: headers, rows, and optional multiple sheets."""

from __future__ import annotations

from pathlib import Path

from common import check, guarded, load_table, request, table_checks


def verify(data: dict, workspace: Path) -> list[dict]:
    params = data["params"]
    output = workspace / params["output"]
    if not output.is_file():
        return [check("output.exists", False, f"missing {params['output']}")]
    checks = [check("output.exists", True)]
    sheets = params.get("sheets")
    if sheets:
        from openpyxl import load_workbook

        workbook = load_workbook(filename=str(output), read_only=True, data_only=True)
        try:
            names = workbook.sheetnames
        finally:
            workbook.close()
        expected_names = list(sheets.keys())
        checks.append(
            check(
                "workbook.sheets",
                sorted(names) == sorted(expected_names),
                f"actual={names} expected={expected_names}",
            )
        )
        for name, spec in sheets.items():
            if name not in names:
                continue
            header, rows = load_table(output, name)
            checks.extend(
                table_checks(
                    f"sheet.{name}",
                    header,
                    rows,
                    spec["header"],
                    spec.get("rows", []),
                    spec.get("order_sensitive", False),
                    spec.get("normalizers"),
                )
            )
        return checks

    sheet = params.get("sheet")
    if output.suffix.lower() in (".xlsx", ".xlsm"):
        from openpyxl import load_workbook

        workbook = load_workbook(filename=str(output), read_only=True, data_only=True)
        try:
            names = workbook.sheetnames
        finally:
            workbook.close()
        expected_sheet = sheet or names[0]
        checks.append(
            check(
                "workbook.sheets",
                names == [expected_sheet] if params.get("exact_sheets", sheet is not None) else expected_sheet in names,
                f"actual={names} expected={expected_sheet}",
            )
        )
    header, rows = load_table(output, sheet)
    checks.extend(
        table_checks(
            "table",
            header,
            rows,
            params["header"],
            params.get("rows", []),
            params.get("order_sensitive", False),
            params.get("normalizers"),
        )
    )
    return checks


if __name__ == "__main__":
    data, workspace = request()
    raise SystemExit(guarded("verifier_table", lambda: verify(data, workspace)))
