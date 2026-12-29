#!/usr/bin/env python3
"""Calibrate the unified total-token budget from the 20-task A-arm dev run.

Rule: B_tokens = nearest-rank P90 of all A-arm dev run total tokens * 1.5.
`tokens.total` is the provider's five-bucket total (including cache reads and
reasoning). Cache hit rate is a separate diagnostic:

    cache_read / (input_uncached + cache_read + cache_write)

The same token budget is applied to every task and every arm. Price/cost
fields are intentionally not used for this calibration.

Example:
    python3 eval/calibrate_token_budget.py \
      --dev-suite eval/suites/dev-20.json \
      --dev-runs eval/runs/deepseek-pilot/dev-A-calibration/runs.jsonl \
      --report eval/calibrations/r0.1-token-2026-12-29-deepseek-v4.1-flash-1214.json \
      --apply-to eval/suites/r0.1-token-candidate.json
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


def token_total(run: dict) -> int:
    tokens = run.get("tokens") or {}
    total = tokens.get("total")
    if total is None:
        raise SystemExit(f"run {run.get('run_id')} has no tokens.total")
    buckets = [
        int(tokens.get("input_uncached", 0)),
        int(tokens.get("cache_read", 0)),
        int(tokens.get("cache_write", 0)),
        int(tokens.get("output_text", 0)),
        int(tokens.get("reasoning", 0)),
    ]
    if sum(buckets) != int(total):
        raise SystemExit(
            f"run {run.get('run_id')} tokens.total={total} != bucket sum {sum(buckets)}"
        )
    return int(total)


def cache_hit_rate(runs: list[dict]) -> float | None:
    cache_read = sum(int((run.get("tokens") or {}).get("cache_read", 0)) for run in runs)
    cacheable = sum(
        int((run.get("tokens") or {}).get("input_uncached", 0))
        + int((run.get("tokens") or {}).get("cache_read", 0))
        + int((run.get("tokens") or {}).get("cache_write", 0))
        for run in runs
    )
    return cache_read / cacheable if cacheable else None


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dev-suite", required=True, type=Path)
    parser.add_argument("--dev-runs", required=True, type=Path)
    parser.add_argument("--arm", default="no_memory")
    parser.add_argument("--report", type=Path)
    parser.add_argument(
        "--apply-to",
        action="append",
        default=[],
        type=Path,
        help="suite JSON to update with budget_tokens on every task",
    )
    args = parser.parse_args()

    dev_suite = json.loads(args.dev_suite.read_text(encoding="utf-8"))
    tasks_by_id = {task["id"]: task for task in dev_suite["tasks"]}
    runs = [run for run in load_runs(args.dev_runs) if run.get("arm") == args.arm]
    if not runs:
        raise SystemExit(f"no {args.arm} runs found in {args.dev_runs}")

    task_tokens: dict[str, dict[str, int]] = defaultdict(dict)
    family_tokens: dict[str, dict[str, int]] = defaultdict(dict)
    family_runs: dict[str, list[dict]] = defaultdict(list)
    for run in runs:
        task = tasks_by_id.get(run.get("task_id"))
        if task is None:
            raise SystemExit(f"run references unknown dev task {run.get('task_id')}")
        key = run.get("run_id", f"{run['task_id']}:{run.get('repeat_index')}")
        tokens = token_total(run)
        previous = task_tokens[task["id"]].get(key)
        if previous is not None and previous != tokens:
            raise SystemExit(f"duplicate run {key} with different token totals")
        task_tokens[task["id"]][key] = tokens
        family_tokens[task["family"]][key] = tokens
        family_runs[task["family"]].append(run)
    missing = sorted(set(tasks_by_id) - set(task_tokens))
    if missing:
        raise SystemExit(f"missing {args.arm} runs for dev tasks: {missing}")

    all_tokens = [tokens for costs in task_tokens.values() for tokens in costs.values()]
    p90 = nearest_rank(all_tokens, 0.9)
    # ceil(1.5 * p90) without floating point
    budget = max(1, (3 * p90 + 1) // 2)

    families = {}
    for family in sorted(family_tokens):
        values = list(family_tokens[family].values())
        families[family] = {
            "runs": len(values),
            "min_tokens": min(values),
            "max_tokens": max(values),
            "mean_tokens": round(sum(values) / len(values), 2),
            "p90_tokens": nearest_rank(values, 0.9),
            "total_tokens": sum(values),
            "cache_hit_rate": cache_hit_rate(family_runs[family]),
            "task_tokens": dict(sorted(family_tokens[family].items())),
        }

    meta = args.dev_runs.parent / "meta.json"
    meta_data = json.loads(meta.read_text(encoding="utf-8")) if meta.is_file() else None
    report = {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "rule": "unified B_tokens = nearest-rank P90 of all A-arm dev run tokens.total * 1.5",
        "metric": "tokens.total (input_uncached+cache_read+cache_write+output_text+reasoning)",
        "source_runs": str(args.dev_runs),
        "source_dev_suite": str(args.dev_suite),
        "arm": args.arm,
        "runs": len(all_tokens),
        "total_tokens": sum(all_tokens),
        "mean_tokens": round(sum(all_tokens) / len(all_tokens), 2),
        "p90_tokens": p90,
        "budget_tokens": budget,
        "cache_hit_rate": cache_hit_rate(runs),
        "meta": {
            key: meta_data.get(key)
            for key in ("model", "provider", "suite", "suite_version", "k")
        }
        if meta_data
        else None,
        "families": families,
        "note": (
            "Token budget is the primary budget. cache_hit_rate is reported as a separate "
            "diagnostic and is not a budget limit. Money/price fields are not used for this "
            "calibration; they remain a secondary cost record. The A calibration runs used "
            "provisional task budgets and their measured token usage is independent of them."
        ),
    }
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
    for path in args.apply_to:
        suite = json.loads(path.read_text(encoding="utf-8"))
        for task in suite["tasks"]:
            task["budget_tokens"] = budget
        path.write_text(json.dumps(suite, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(f"updated {len(suite['tasks'])} task token budgets in {path}")
    print(
        f"unified token budget: {budget} tokens "
        f"(P90 {p90}; cache hit {cache_hit_rate(runs):.4f})"
    )


if __name__ == "__main__":
    main()
