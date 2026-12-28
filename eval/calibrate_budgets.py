#!/usr/bin/env python3
"""Calibrate the unified per-task budget from the 20-task A-arm dev run.

Rule (docs/eval-standard-v1.md §3.2 and
docs/research/deep-02-rigor-and-evaluation.md §4.4):
B = nearest-rank P90 of the no-memory (A-arm) dev run costs * 1.5.
The same B is applied to every task and every arm. The 20 dev tasks are the
budget-calibration set; the 40+8 test set is not used for calibration.

Example:
    python3 eval/calibrate_budgets.py \
      --dev-suite eval/suites/dev-20.json \
      --dev-runs eval/runs/.../dev-A-calibration/runs.jsonl \
      --report eval/calibrations/2026-12-28-deepseek-v4.1-flash-1214.json \
      --apply-to eval/suites/dev-20.json \
      --apply-to eval/suites/r0-main.json
"""

from __future__ import annotations

import argparse
import json
import math
from collections import defaultdict
from datetime import datetime, timezone
from pathlib import Path


def load_runs(path: Path) -> list[dict]:
    runs = []
    for line_number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        try:
            runs.append(json.loads(line))
        except json.JSONDecodeError as exc:
            raise SystemExit(f"{path}:{line_number}: invalid JSON: {exc}") from exc
    return runs


def nearest_rank(values: list[int], percentile: float) -> int:
    ordered = sorted(values)
    rank = max(1, math.ceil(percentile * len(ordered)))
    return ordered[rank - 1]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dev-suite", required=True, type=Path)
    parser.add_argument("--dev-runs", required=True, type=Path)
    parser.add_argument("--arm", default="no_memory", help="arm used for budget calibration")
    parser.add_argument("--report", type=Path)
    parser.add_argument(
        "--apply-to",
        action="append",
        default=[],
        type=Path,
        help="suite JSON to update with the calibrated unified budget",
    )
    args = parser.parse_args()

    dev_suite = json.loads(args.dev_suite.read_text(encoding="utf-8"))
    tasks_by_id = {task["id"]: task for task in dev_suite["tasks"]}
    family_tasks: dict[str, list[str]] = defaultdict(list)
    for task in dev_suite["tasks"]:
        family_tasks[task["family"]].append(task["id"])

    runs = [run for run in load_runs(args.dev_runs) if run.get("arm") == args.arm]
    if not runs:
        raise SystemExit(f"no {args.arm} runs found in {args.dev_runs}")

    task_costs: dict[str, dict[str, int]] = defaultdict(dict)
    family_costs: dict[str, dict[str, int]] = defaultdict(dict)
    for run in runs:
        task = tasks_by_id.get(run.get("task_id"))
        if task is None:
            raise SystemExit(f"run references unknown dev task {run.get('task_id')}")
        key = run.get("run_id", f"{run['task_id']}:{run.get('repeat_index')}")
        cost = int(run["cost_micros"])
        previous = task_costs[task["id"]].get(key)
        if previous is not None and previous != cost:
            raise SystemExit(f"duplicate run {key} with different costs")
        task_costs[task["id"]][key] = cost
        family_costs[task["family"]][key] = cost
    missing = sorted(set(tasks_by_id) - set(task_costs))
    if missing:
        raise SystemExit(f"missing {args.arm} runs for dev tasks: {missing}")

    all_costs = [cost for costs in task_costs.values() for cost in costs.values()]
    p90 = nearest_rank(all_costs, 0.9)
    # ceil(1.5 * p90) without floating point
    budget = max(1, (3 * p90 + 1) // 2)

    families = {}
    for family in sorted(family_costs):
        costs = list(family_costs[family].values())
        families[family] = {
            "runs": len(costs),
            "min": min(costs),
            "max": max(costs),
            "mean": round(sum(costs) / len(costs), 2),
            "p90": nearest_rank(costs, 0.9),
            "task_costs": dict(sorted(family_costs[family].items())),
        }

    meta = args.dev_runs.parent / "meta.json"
    meta_data = json.loads(meta.read_text(encoding="utf-8")) if meta.is_file() else None
    report = {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "rule": "unified B = nearest-rank P90 of all A-arm dev run costs * 1.5",
        "source_runs": str(args.dev_runs),
        "source_dev_suite": str(args.dev_suite),
        "arm": args.arm,
        "runs": len(all_costs),
        "p90_cost_micros": p90,
        "budget_micros": budget,
        "meta": {
            key: meta_data.get(key)
            for key in ("model", "provider", "price_table", "suite", "suite_version", "k")
        }
        if meta_data
        else None,
        "families": families,
        "note": (
            "The A calibration runs were executed with provisional task budgets; "
            "budget does not affect the A-arm measured cost. The calibrated unified "
            "budget is written to all tasks and applies to all arms."
        ),
    }
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
    for path_text in args.apply_to:
        path = path_text
        suite = json.loads(path.read_text(encoding="utf-8"))
        changed = 0
        for task in suite["tasks"]:
            task["budget_micros"] = budget
            changed += 1
        path.write_text(json.dumps(suite, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(f"updated {changed} task budgets in {path}")
    print(f"unified budget: {budget} micros (CNY {budget / 1_000_000:.6f})")


if __name__ == "__main__":
    main()
