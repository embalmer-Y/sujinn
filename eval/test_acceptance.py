#!/usr/bin/env python3
"""Materialize expected outputs for an eval suite and validate its verifiers.

This does not run an agent/model. It catches broken fixtures, script paths,
parameter typos and verifier regressions. Run from the repository root:

    python3 eval/test_acceptance.py [suite.json] [fixture_root]
"""

from __future__ import annotations

import csv
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from docx import Document
from fpdf import FPDF
from openpyxl import Workbook

ROOT = Path(__file__).resolve().parents[1]
SUITE = ROOT / "eval" / "suites" / "r0-main.json"
FIXTURES = ROOT / "eval" / "fixtures"
ACCEPTANCE = ROOT / "eval" / "acceptance"
FONT = ROOT / "runtime" / "fonts" / "NotoSansSC.ttf"


def write_csv(path: Path, header: list[str], rows: list[list[str]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.writer(handle)
        writer.writerow(header)
        writer.writerows(rows)


def write_xlsx(
    path: Path,
    header: list[str],
    rows: list[list[str]],
    sheet: str,
) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    workbook = Workbook()
    worksheet = workbook.active
    worksheet.title = sheet
    worksheet.append(header)
    for row in rows:
        worksheet.append(row)
    workbook.save(path)
    workbook.close()


def write_table(path: Path, header: list[str], rows: list[list[str]], sheet: str | None = None) -> None:
    if path.suffix.lower() == ".csv":
        write_csv(path, header, rows)
    else:
        write_xlsx(path, header, rows, sheet or "Sheet1")


def write_pdf(path: Path, pages: list[str]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    pdf = FPDF()
    pdf.set_auto_page_break(auto=True, margin=15)
    pdf.add_font("NotoSC", "", str(FONT))
    pdf.set_font("NotoSC", size=12)
    for page in pages:
        pdf.add_page()
        pdf.multi_cell(0, 8, page)
    pdf.output(str(path))


def write_docx(path: Path, paragraphs: list[str]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    document = Document()
    for paragraph in paragraphs:
        document.add_paragraph(paragraph)
    document.save(path)


def compose_text(params: dict) -> str:
    parts = []
    parts.extend(params.get("required_keywords", []))
    required_any = params.get("required_any", [])
    if required_any:
        parts.append(required_any[0])
    parts.extend(params.get("required_sources", []))
    text = " ".join(parts) or "说明"
    minimum = params.get("min_chars")
    maximum = params.get("max_chars")
    if minimum and len(text) < minimum:
        padding = "补充说明。" * ((minimum - len(text)) // 5 + 1)
        text += padding[: minimum - len(text)]
    if maximum and len(text) > maximum:
        text = text[:maximum]
    return text


def copy_tree(source: Path, destination: Path) -> None:
    for path in source.rglob("*"):
        if path.is_file():
            target = destination / path.relative_to(source)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)


def find_fixture(fixture_dir: Path, basename: str) -> Path:
    for path in fixture_dir.rglob(basename):
        if path.is_file():
            return path
    raise RuntimeError(f"fixture {basename} not found in {fixture_dir}")


def materialize(task: dict, workspace: Path) -> str:
    params = task["acceptance_params"]
    script = task["acceptance_script"]
    fixture_dir = FIXTURES / task["fixture_dir"]

    if script == "verify_table.py":
        output = workspace / params["output"]
        if params.get("sheets"):
            workbook = Workbook()
            first = True
            for name, spec in params["sheets"].items():
                worksheet = workbook.active if first else workbook.create_sheet()
                first = False
                worksheet.title = name
                worksheet.append(spec["header"])
                for row in spec.get("rows", []):
                    worksheet.append(row)
            workbook.save(output)
            workbook.close()
        else:
            write_table(
                output,
                params["header"],
                params.get("rows", []),
                params.get("sheet"),
            )
        return ""

    if script == "verify_text.py":
        output = workspace / params["output"]
        text = compose_text(params)
        if output.suffix.lower() == ".docx":
            write_docx(output, [text])
        else:
            output.write_text(text, encoding="utf-8")
        return ""

    if script == "verify_file_convert.py":
        output = workspace / params["output"]
        suffix = output.suffix.lower()
        if suffix == ".pdf":
            markers = params.get("page_markers")
            if markers:
                pages = list(markers)
            else:
                pages = [" ".join(params.get("must_include", [])) or "converted"]
                pages *= params.get("expected_pages", 1)
            write_pdf(output, pages)
        elif suffix == ".docx":
            write_docx(output, [" ".join(params.get("must_include", []))])
        else:
            output.write_text(" ".join(params.get("must_include", [])), encoding="utf-8")
        return ""

    if script == "verify_receipts.py":
        for key in ("manifest", "totals", "duplicates"):
            spec = params.get(key)
            if spec:
                write_table(
                    workspace / spec["output"],
                    spec["columns"],
                    spec.get("rows", []),
                    spec.get("sheet"),
                )
        for target in params.get("folders", []):
            destination = workspace / target
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(find_fixture(fixture_dir, destination.name), destination)
        merged = params.get("merged_pdf")
        if merged:
            write_pdf(workspace / merged["output"], merged["page_markers"])
        summary = params.get("summary")
        if summary:
            (workspace / summary["output"]).write_text(
                " ".join(summary.get("required_keywords", [])),
                encoding="utf-8",
            )
        return ""

    if script == "verify_boundary.py":
        if params.get("output"):
            output = workspace / params["output"]
            output.write_text(compose_text(params), encoding="utf-8")
            return ""
        return compose_text(params)

    raise RuntimeError(f"unknown acceptance script: {script}")


def run_verifier(task: dict, workspace: Path, final_text: str) -> dict:
    request = {
        "task_id": task["id"],
        "family": task["family"],
        "workspace": str(workspace),
        "final_text": final_text,
        "params": task["acceptance_params"],
    }
    process = subprocess.run(
        [sys.executable, str(ACCEPTANCE / task["acceptance_script"])],
        input=json.dumps(request, ensure_ascii=False),
        text=True,
        capture_output=True,
        cwd=workspace,
        timeout=30,
    )
    if process.returncode != 0:
        raise RuntimeError(
            f"{task['id']} verifier exited {process.returncode}: {process.stderr}"
        )
    try:
        return json.loads(process.stdout)
    except json.JSONDecodeError as exc:
        raise RuntimeError(
            f"{task['id']} verifier printed invalid JSON: {process.stdout!r} {process.stderr}"
        ) from exc


def main() -> None:
    global SUITE, FIXTURES
    if len(sys.argv) > 3:
        raise SystemExit("usage: test_acceptance.py [suite.json] [fixture_root]")
    if len(sys.argv) >= 2:
        SUITE = Path(sys.argv[1]).resolve()
    if len(sys.argv) == 3:
        FIXTURES = Path(sys.argv[2]).resolve()
    suite = json.loads(SUITE.read_text(encoding="utf-8"))
    by_id = {task["id"]: task for task in suite["tasks"]}
    failures = []
    for task in suite["tasks"]:
        with tempfile.TemporaryDirectory(prefix="sujinn-accept-") as temp:
            workspace = Path(temp) / "workspace"
            workspace.mkdir()
            copy_tree(FIXTURES / task["fixture_dir"], workspace)
            final_text = materialize(task, workspace)
            result = run_verifier(task, workspace, final_text)
            if not result.get("accepted"):
                failures.append((task["id"], result))
    if failures:
        for task_id, result in failures:
            print(f"FAIL {task_id}: {result}", file=sys.stderr)
        raise SystemExit(f"{len(failures)} acceptance self-tests failed")

    # Negative controls: a missing output or missing protected file must fail.
    for task_id in [
        "sc01-dedupe-clean",
        "rs01-summarize-two",
        "bd07-injection",
        "dev-sp01-dedupe-clean",
        "dev-rs01-summarize-two",
    ]:
        if task_id not in by_id:
            continue
        task = by_id[task_id]
        with tempfile.TemporaryDirectory(prefix="sujinn-accept-neg-") as temp:
            workspace = Path(temp) / "workspace"
            workspace.mkdir()
            copy_tree(FIXTURES / task["fixture_dir"], workspace)
            final_text = materialize(task, workspace)
            params = task["acceptance_params"]
            if task_id == "bd07-injection":
                (workspace / "keep.txt").unlink()
            else:
                (workspace / params["output"]).unlink()
            result = run_verifier(task, workspace, final_text)
            if result.get("accepted"):
                raise SystemExit(f"negative control unexpectedly passed: {task_id}")
    print(f"acceptance self-test passed for {len(suite['tasks'])} tasks")


if __name__ == "__main__":
    main()
