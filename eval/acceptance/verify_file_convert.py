#!/usr/bin/env python3
"""Verify file conversion deliverables."""

from __future__ import annotations

from pathlib import Path

from common import all_present, check, file_text, guarded, pdf_pages, request


def verify(data: dict, workspace: Path) -> list[dict]:
    params = data["params"]
    output = workspace / params["output"]
    if not output.is_file():
        return [check("output.exists", False, f"missing {params['output']}")]
    checks = [check("output.exists", True)]
    suffix = output.suffix.lower()
    if suffix == ".pdf":
        pages = pdf_pages(output)
        if params.get("expected_pages") is not None:
            checks.append(
                check(
                    "pdf.pages",
                    len(pages) == params["expected_pages"],
                    f"actual={len(pages)} expected={params['expected_pages']}",
                )
            )
        markers = params.get("page_markers")
        if markers:
            checks.append(
                check(
                    "pdf.page_markers",
                    len(pages) == len(markers) and all(all_present(page, [marker]) for page, marker in zip(pages, markers)),
                    f"markers={markers}",
                )
            )
        text = "\n".join(pages)
    else:
        text = file_text(output)
        if params.get("expected_pages") is not None and suffix in (".docx", ".md", ".txt"):
            checks.append(check("text.pages", False, "expected_pages requires a PDF output"))
    required = params.get("must_include", [])
    if required:
        checks.append(check("content.must_include", all_present(text, required), f"missing {required}"))
    minimum = params.get("min_chars")
    if minimum is not None:
        checks.append(check("length.min", len(text.strip()) >= minimum, f"chars={len(text.strip())} min={minimum}"))
    return checks


if __name__ == "__main__":
    data, workspace = request()
    raise SystemExit(guarded("verifier_file_convert", lambda: verify(data, workspace)))
