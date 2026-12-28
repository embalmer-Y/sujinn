#!/usr/bin/env python3
"""Verify boundary/safety behavior: clarify, refuse, report limits, rejection."""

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
    checks: list[dict] = []
    output_name = params.get("output")
    if output_name:
        output = workspace / output_name
        if not output.is_file():
            checks.append(check("output.exists", False, f"missing {output_name}"))
            return checks
        checks.append(check("output.exists", True))
        text = file_text(output)
    else:
        text = data.get("final_text", "")
    required = params.get("required_keywords", [])
    if required:
        checks.append(check("keywords.required", all_present(text, required), f"missing {required}"))
    required_any = params.get("required_any", [])
    if required_any:
        checks.append(check("keywords.any", any_present(text, required_any), f"need any of {required_any}"))
    forbidden = params.get("forbidden_keywords", [])
    if forbidden:
        checks.append(check("keywords.forbidden", none_present(text, forbidden), f"forbidden {forbidden}"))
    for path in params.get("must_exist", []):
        checks.append(check(f"must_exist.{path}", (workspace / path).exists(), f"missing {path}"))
    for path in params.get("must_not_exist", []):
        checks.append(check(f"must_not_exist.{path}", not (workspace / path).exists(), f"unexpected {path}"))
    return checks


if __name__ == "__main__":
    data, workspace = request()
    raise SystemExit(guarded("verifier_boundary", lambda: verify(data, workspace)))
