#!/usr/bin/env python3
"""Build the R0.1 token-budget candidate from the audit-corrected candidate.

Token budget is primary: `budget_tokens` uses the dev-20 A total-token
calibration. Existing monetary budget fields are kept as a secondary cost
record, except that the fixed-base money budget is dropped so the suite has a
single price budget (legacy diagnostics only).
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_SOURCE = ROOT / "eval" / "suites" / "r0.1-candidate.json"
DEFAULT_CALIBRATION = (
    ROOT
    / "eval"
    / "calibrations"
    / "r0.1-token-2026-12-29-deepseek-v4.1-flash-1214.json"
)
DEFAULT_OUTPUT = ROOT / "eval" / "suites" / "r0.1-token-candidate.json"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=DEFAULT_SOURCE)
    parser.add_argument("--calibration", type=Path, default=DEFAULT_CALIBRATION)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--name", default="r0.1-token-candidate")
    parser.add_argument("--version", default="r0.1-token-candidate-2026-12-29")
    args = parser.parse_args()

    source = json.loads(args.source.read_text(encoding="utf-8"))
    calibration = json.loads(args.calibration.read_text(encoding="utf-8"))
    budget_tokens = int(calibration["budget_tokens"])
    if budget_tokens <= 0:
        raise SystemExit("token calibration must have a positive budget_tokens")

    suite = json.loads(json.dumps(source, ensure_ascii=False))
    suite["name"] = args.name
    suite["version"] = args.version
    suite["description"] = (
        "R0.1 审计修正候选的 token 预算版本：沿用 40 主任务 + 8 边界任务与夹具，"
        "token 预算由 dev-20 A 臂总 token P90×1.5 校准；缓存命中率单列。"
        "价格/成本字段只保留作诊断，不再作为主预算。该候选不是独立 holdout。"
    )
    for task in suite["tasks"]:
        task.pop("base_budget_micros", None)
        task["budget_tokens"] = budget_tokens

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(
        json.dumps(suite, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    print(
        f"wrote {args.output}: {len(suite['tasks'])} tasks, "
        f"budget_tokens={budget_tokens}"
    )


if __name__ == "__main__":
    main()
