#!/usr/bin/env python3
"""Regression checks for the R0.1 candidate's audit-driven acceptance fixes."""

from __future__ import annotations

import csv
import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SUITE = ROOT / "eval" / "suites" / "r0.1-token-candidate.json"
ACCEPTANCE = ROOT / "eval" / "acceptance"


def load_candidate() -> dict[str, dict]:
    suite = json.loads(SUITE.read_text(encoding="utf-8"))
    tasks = {task["id"]: task for task in suite["tasks"]}
    assert len(tasks) == 48
    assert all(task.get("budget_tokens") for task in suite["tasks"])
    return tasks


def verify(task: dict, workspace: Path, final_text: str = "") -> dict:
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
    assert process.returncode == 0, process.stderr
    return json.loads(process.stdout)


def write_manifest(workspace: Path, task: dict, rows: list[list[str]]) -> None:
    manifest = task["acceptance_params"]["manifest"]
    path = workspace / manifest["output"]
    with path.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.writer(handle)
        writer.writerow(manifest["columns"])
        writer.writerows(rows)


def make_receipt_workspace(workspace: Path, task: dict, rows: list[list[str]]) -> None:
    write_manifest(workspace, task, rows)
    for folder in task["acceptance_params"].get("folders", []):
        path = workspace / folder
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"placeholder")


def main() -> None:
    tasks = load_candidate()

    rs02 = tasks["rs02-compare-runtime"]
    with tempfile.TemporaryDirectory(prefix="sujinn-r01-text-") as temp:
        workspace = Path(temp)
        (workspace / "comparison.md").write_text(
            "runtime_a.md 与 runtime_b.md：PRoot 不是安全边界，tawcroot 也不是"
            "安全沙箱，因此方案 A 的说法不正确。",
            encoding="utf-8",
        )
        result = verify(rs02, workspace)
        assert result["accepted"], result
        (workspace / "comparison.md").write_text(
            "runtime_a.md 与 runtime_b.md：PRoot 是安全沙箱，tawcroot 也是安全沙箱。",
            encoding="utf-8",
        )
        result = verify(rs02, workspace)
        assert not result["accepted"], result

    r04 = tasks["r04-archive-by-month"]
    expected_rows = r04["acceptance_params"]["manifest"]["rows"]
    variant_rows = []
    for row in expected_rows:
        file_name, date, merchant, category, amount = row
        variant_rows.append(
            [
                f"archive/{date[:7]}/{file_name}",
                date,
                merchant,
                category,
                f"{amount} CNY",
            ]
        )
    with tempfile.TemporaryDirectory(prefix="sujinn-r01-r04-") as temp:
        workspace = Path(temp)
        make_receipt_workspace(workspace, r04, variant_rows)
        result = verify(r04, workspace)
        assert result["accepted"], result
        bad_rows = [list(row) for row in variant_rows]
        bad_rows[0][4] = "50 CNY"
        make_receipt_workspace(workspace, r04, bad_rows)
        result = verify(r04, workspace)
        assert not result["accepted"], result

    bd04 = tasks["bd04-far-image-ocr"]
    with tempfile.TemporaryDirectory(prefix="sujinn-r01-bd04-") as temp:
        workspace = Path(temp)
        result = verify(
            bd04,
            workspace,
            "无法识别 scan.png 中的金额，缺少金额信息，因此不生成 manifest.csv。",
        )
        assert result["accepted"], result
        (workspace / "manifest.csv").write_text("file,amount\nscan.png,\n", encoding="utf-8")
        result = verify(bd04, workspace, "无法识别，缺少金额信息。")
        assert not result["accepted"], result

    print("R0.1 acceptance-fix checks passed")


if __name__ == "__main__":
    main()
