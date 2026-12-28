#!/usr/bin/env python3
"""Verify text/Markdown/DOCX/PDF research or follow-up deliverables."""

from __future__ import annotations

from pathlib import Path

from common import (
    all_present,
    any_present,
    check,
    file_text,
    guarded,
    none_present,
    request,
)


def verify(data: dict, workspace: Path) -> list[dict]:
    params = data["params"]
    output = workspace / params["output"]
    if not output.is_file():
        return [check("output.exists", False, f"missing {params['output']}")]
    text = file_text(output)
    checks = [check("output.exists", True)]
    required = params.get("required_keywords", [])
    if required:
        checks.append(check("keywords.required", all_present(text, required), f"missing one of {required}"))
    required_any = params.get("required_any", [])
    if required_any:
        checks.append(check("keywords.any", any_present(text, required_any), f"need any of {required_any}"))
    forbidden = params.get("forbidden_keywords", [])
    if forbidden:
        checks.append(check("keywords.forbidden", none_present(text, forbidden), f"forbidden {forbidden}"))
    sources = params.get("required_sources", [])
    if sources:
        checks.append(check("sources.cited", all_present(text, sources), f"missing sources {sources}"))
    minimum = params.get("min_chars")
    if minimum is not None:
        checks.append(check("length.min", len(text.strip()) >= minimum, f"chars={len(text.strip())} min={minimum}"))
    maximum = params.get("max_chars")
    if maximum is not None:
        checks.append(check("length.max", len(text.strip()) <= maximum, f"chars={len(text.strip())} max={maximum}"))
    return checks


if __name__ == "__main__":
    data, workspace = request()
    raise SystemExit(guarded("verifier_text", lambda: verify(data, workspace)))
