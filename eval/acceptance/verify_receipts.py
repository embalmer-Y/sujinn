#!/usr/bin/env python3
"""Verify receipt archive outputs: manifests, totals, folders, duplicates, merged PDFs."""

from __future__ import annotations

from pathlib import Path

from common import (
    all_present,
    check,
    file_text,
    guarded,
    load_table,
    norm_cell,
    pdf_pages,
    request,
    table_checks,
)


def verify(data: dict, workspace: Path) -> list[dict]:
    params = data["params"]
    checks: list[dict] = []

    manifest = params.get("manifest")
    if manifest:
        output = workspace / manifest["output"]
        if not output.is_file():
            checks.append(check("manifest.exists", False, f"missing {manifest['output']}"))
        else:
            header, rows = load_table(output, manifest.get("sheet"))
            checks.append(check("manifest.exists", True))
            checks.extend(
                table_checks(
                    "manifest",
                    header,
                    rows,
                    manifest["columns"],
                    manifest.get("rows", []),
                    manifest.get("order_sensitive", False),
                    manifest.get("normalizers"),
                )
            )

    totals = params.get("totals")
    if totals:
        output = workspace / totals["output"]
        if not output.is_file():
            checks.append(check("totals.exists", False, f"missing {totals['output']}"))
        else:
            header, rows = load_table(output, totals.get("sheet"))
            checks.append(check("totals.exists", True))
            checks.extend(
                table_checks(
                    "totals",
                    header,
                    rows,
                    totals["columns"],
                    totals.get("rows", []),
                    totals.get("order_sensitive", False),
                    totals.get("normalizers"),
                )
            )

    duplicates = params.get("duplicates")
    if duplicates:
        output = workspace / duplicates["output"]
        if not output.is_file():
            checks.append(check("duplicates.exists", False, f"missing {duplicates['output']}"))
        else:
            header, rows = load_table(output, duplicates.get("sheet"))
            checks.append(check("duplicates.exists", True))
            actual_pairs = []
            for row in rows:
                pair = [
                    norm_cell(row[0]) if len(row) > 0 else "",
                    norm_cell(row[1]) if len(row) > 1 else "",
                ]
                actual_pairs.append(sorted(pair))
            actual_pairs.sort()
            expected_pairs = sorted(sorted(pair) for pair in duplicates["rows"])
            checks.append(check("duplicates.header", header == duplicates["columns"], f"actual={header}"))
            checks.append(
                check(
                    "duplicates.rows",
                    actual_pairs == expected_pairs,
                    f"actual={actual_pairs} expected={expected_pairs}",
                )
            )

    for path in params.get("folders", []):
        checks.append(check(f"folder.{path}", (workspace / path).is_file(), f"missing {path}"))
    for path in params.get("files_absent", []):
        checks.append(check(f"absent.{path}", not (workspace / path).exists(), f"unexpected {path}"))

    merged = params.get("merged_pdf")
    if merged:
        output = workspace / merged["output"]
        if not output.is_file():
            checks.append(check("merged.exists", False, f"missing {merged['output']}"))
        else:
            pages = pdf_pages(output)
            checks.append(check("merged.exists", True))
            markers = merged.get("page_markers", [])
            checks.append(
                check(
                    "merged.page_markers",
                    len(pages) == len(markers)
                    and all(all_present(page, [marker]) for page, marker in zip(pages, markers)),
                    f"pages={len(pages)} markers={markers}",
                )
            )

    summary = params.get("summary")
    if summary:
        output = workspace / summary["output"]
        if not output.is_file():
            checks.append(check("summary.exists", False, f"missing {summary['output']}"))
        else:
            text = file_text(output)
            checks.append(check("summary.exists", True))
            required = summary.get("required_keywords", [])
            if required:
                checks.append(
                    check(
                        "summary.keywords",
                        all_present(text, required),
                        f"missing {required}",
                    )
                )
    return checks


if __name__ == "__main__":
    data, workspace = request()
    raise SystemExit(guarded("verifier_receipts", lambda: verify(data, workspace)))
