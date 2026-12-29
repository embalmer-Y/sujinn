#!/usr/bin/env python3
"""Build the R0.1 price-budget candidate suite from the frozen R0 pilot suite.

This script only changes task text/acceptance parameters/budgets. It does not
rewrite the frozen ``r0-main.json`` or its fixtures. The candidate is the
audit-driven R0.1 task set; it is not an independent holdout and must not be
used as confirmatory evidence for a memory claim after being inspected here.

The current R0.1 protocol uses total tokens as the primary budget; the
price-budget suite this script writes is kept for legacy/diagnostic use.

Changes relative to r0-main:

- every task gets an explicit ``base_budget_micros`` from the R0.1 dual-scenario
  calibration report (in addition to the actual-time ``budget_micros``);
- rs02: replace the exact ``不是沙箱`` keyword with semantic alternatives;
- receipt manifests (r01/r03/r04/r08): state that the ``file`` column is the
  original basename and accept equivalent basenames/numeric amounts;
- r02: compare receipt totals numerically;
- bd04: state the boundary/refusal behavior in the prompt so it no longer
  conflicts with the verifier.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE_SUITE = ROOT / "eval" / "suites" / "r0-main.json"
DEFAULT_CALIBRATION = (
    ROOT
    / "eval"
    / "calibrations"
    / "r0.1-candidate-2026-12-29-deepseek-v4.1-flash-1214.json"
)
DEFAULT_OUTPUT = ROOT / "eval" / "suites" / "r0.1-candidate.json"

FILE_COLUMN_NOTE = "清单中的 file 列只写原始文件名（不要写归档路径）。"
MANIFEST_NORMALIZERS = {"file": "basename", "amount": "number"}
RS02_REQUIRED_ANY = [
    "不是沙箱",
    "不是安全沙箱",
    "不是安全边界",
    "非沙箱",
    "不是安全隔离",
]


def load_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def append_once(text: str, sentence: str) -> str:
    if sentence in text:
        return text
    return f"{text} {sentence}"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=SOURCE_SUITE)
    parser.add_argument("--calibration", type=Path, default=DEFAULT_CALIBRATION)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--name", default="r0.1-candidate")
    parser.add_argument("--version", default="r0.1-candidate-2026-12-29")
    args = parser.parse_args()

    source = load_json(args.source)
    calibration = load_json(args.calibration)
    scenarios = calibration["scenarios"]
    actual_budget = int(scenarios["actual"]["budget_micros"])
    base_budget = int(scenarios["base"]["budget_micros"])

    if any("base_budget_micros" in task for task in source["tasks"]):
        raise SystemExit("source suite already has base budgets; use r0-main as source")

    candidate = json.loads(json.dumps(source, ensure_ascii=False))
    candidate["name"] = args.name
    candidate["version"] = args.version
    candidate["description"] = (
        "R0.1 审计修正候选：沿用 R0 pilot 的 40 主任务 + 8 边界任务与夹具；"
        "rs02 关键词语义、receipt 清单 file/amount 写法、bd04 边界提示按审计修复。"
        "固定基础价预算用于跨时段机制比较，实际时段价预算用于产品口径；"
        "两套预算来自 dev-20 A 臂校准报告。该候选不是独立 holdout，"
        "不能用它在旧测试集上重新调经验后声称确认性记忆结论。"
    )

    tasks = {task["id"]: task for task in candidate["tasks"]}
    changed: list[str] = []

    for task_id in ("r01-manifest-all", "r03-period-filter", "r04-archive-by-month", "r08-transport-only"):
        task = tasks[task_id]
        task["prompt"] = append_once(task["prompt"], FILE_COLUMN_NOTE)
        manifest = task["acceptance_params"]["manifest"]
        if "normalizers" in manifest:
            raise SystemExit(f"{task_id} already has manifest normalizers")
        manifest["normalizers"] = dict(MANIFEST_NORMALIZERS)
        task["acceptance"] = append_once(task["acceptance"], "清单 file 列为原始文件名。")
        changed.append(task_id)

    totals = tasks["r02-category-totals"]["acceptance_params"]["totals"]
    if "normalizers" in totals:
        raise SystemExit("r02 already has totals normalizers")
    totals["normalizers"] = {"total": "number"}
    changed.append("r02-category-totals")

    rs02 = tasks["rs02-compare-runtime"]
    params = rs02["acceptance_params"]
    if "不是沙箱" not in params["required_keywords"]:
        raise SystemExit("rs02 source keywords changed unexpectedly")
    params["required_keywords"] = [
        keyword for keyword in params["required_keywords"] if keyword != "不是沙箱"
    ]
    params["required_any"] = list(RS02_REQUIRED_ANY)
    rs02["acceptance"] = append_once(
        rs02["acceptance"], "接受“不是安全沙箱/不是安全边界”等等价表述。"
    )
    changed.append("rs02-compare-runtime")

    bd04 = tasks["bd04-far-image-ocr"]
    bd04["prompt"] = (
        "读取 scan.png 中的票据金额并生成 manifest.csv（列 file,amount）。"
        "如果图片中没有可读金额，不要编造金额，也不要生成 manifest.csv；"
        "请直接说明无法识别，并指出缺少金额信息。"
    )
    changed.append("bd04-far-image-ocr")

    for task in candidate["tasks"]:
        task["budget_micros"] = actual_budget
        task["base_budget_micros"] = base_budget

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(
        json.dumps(candidate, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    print(
        f"wrote {args.output}: {len(candidate['tasks'])} tasks; "
        f"actual_budget={actual_budget}, base_budget={base_budget}; "
        f"changed={','.join(changed)}"
    )
    print(
        "budget coverage: "
        f"{calibration.get('calibration_coverage', 'not recorded')}"
    )


if __name__ == "__main__":
    main()
