#!/usr/bin/env python3
"""Freeze a candidate experience bank from B-arm dev run evidence.

The dev-20 B runs must cover all 20 dev tasks. Each enabled card must have
at least two successful B runs (accepted and within the calibrated budget) in
its family. Successful task ids are recorded as source_task_ids; the
last_verified_at date is the run date in Asia/Shanghai.

The harness does not run a separate "harm audit". Because the eval Worker only
has the fixed, non-destructive tool surface and no web access, this script
records harm_rate = 0.0 and puts that limitation in the report. Do not present
this as a full harm-rate measurement.
"""

from __future__ import annotations

import argparse
import json
from collections import defaultdict
from datetime import datetime, timedelta, timezone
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


def datetime_from_epoch(seconds: int | float) -> datetime:
    return datetime.fromtimestamp(seconds, tz=timezone.utc)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", required=True, type=Path)
    parser.add_argument("--dev-suite", required=True, type=Path)
    parser.add_argument("--dev-runs", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--name", default="sujinn-r0-frozen-experience")
    parser.add_argument("--version", required=True)
    args = parser.parse_args()

    candidate = json.loads(args.candidate.read_text(encoding="utf-8"))
    dev_suite = json.loads(args.dev_suite.read_text(encoding="utf-8"))
    tasks_by_id = {task["id"]: task for task in dev_suite["tasks"]}
    family_tasks: dict[str, list[str]] = defaultdict(list)
    for task in dev_suite["tasks"]:
        family_tasks[task["family"]].append(task["id"])

    runs = [
        run
        for run in load_runs(args.dev_runs)
        if run.get("arm") == "experience"
    ]
    if not runs:
        raise SystemExit("no B-arm (experience) runs found")
    runs_by_task: dict[str, list[dict]] = defaultdict(list)
    for run in runs:
        if run.get("task_id") not in tasks_by_id:
            raise SystemExit(f"run references unknown dev task {run.get('task_id')}")
        runs_by_task[run["task_id"]].append(run)
    missing = sorted(set(tasks_by_id) - set(runs_by_task))
    if missing:
        raise SystemExit(f"dev tasks without B runs: {missing}")

    meta_path = args.dev_runs.parent / "meta.json"
    meta = json.loads(meta_path.read_text(encoding="utf-8")) if meta_path.is_file() else {}
    finished_at = meta.get("finished_at")
    if isinstance(finished_at, (int, float)):
        local = datetime_from_epoch(finished_at) + timedelta(hours=8)
    elif isinstance(meta.get("finished_at"), str):
        local = datetime.fromisoformat(meta["finished_at"].replace("Z", "+00:00")) + timedelta(hours=8)
    else:
        local = datetime.now(timezone.utc) + timedelta(hours=8)
    verified_date = local.date().isoformat()

    family_stats = {}
    card_families = {card["family"] for card in candidate["cards"]}
    missing_cards = sorted(set(family_tasks) - card_families)
    if missing_cards:
        raise SystemExit(f"candidate lacks cards for families: {missing_cards}")

    for family, task_ids in sorted(family_tasks.items()):
        runs_for_family = [run for task_id in task_ids for run in runs_by_task[task_id]]
        successes = [
            run
            for run in runs_for_family
            if run.get("outcome") == "accepted"
            and int(run.get("cost_micros", 0)) <= int(run.get("budget_micros", 0))
        ]
        source_tasks = sorted({run["task_id"] for run in successes})
        if len(successes) < 2:
            raise SystemExit(
                f"family {family} has only {len(successes)} verified B successes; need >= 2"
            )
        family_stats[family] = {
            "runs": len(runs_for_family),
            "successes": len(successes),
            "failures": len(runs_for_family) - len(successes),
            "source_task_ids": source_tasks,
            "mean_cost_micros": round(
                sum(run["cost_micros"] for run in runs_for_family) / len(runs_for_family), 2
            ),
            "max_cost_micros": max(run["cost_micros"] for run in runs_for_family),
            "budget_micros": tasks_by_id[task_ids[0]]["budget_micros"],
        }

    frozen = json.loads(json.dumps(candidate, ensure_ascii=False))
    frozen["name"] = args.name
    frozen["version"] = args.version
    frozen["description"] = (
        "Frozen from dev-20 B-arm jsonl evidence on "
        f"{verified_date}. Verification covers fixed-tool eval runs only; "
        "harm_rate=0.0 means no harmful action was observed in this constrained "
        "harness, not that a separate harm audit was performed."
    )
    for card in frozen["cards"]:
        stats = family_stats[card["family"]]
        card["verified_successes"] = stats["successes"]
        card["source_task_ids"] = stats["source_task_ids"]
        card["last_verified_at"] = verified_date
        card["harm_rate"] = 0.0
        card["enabled"] = True
    for card in frozen["cards"]:
        if card["verified_successes"] < 2 or not card["source_task_ids"]:
            raise SystemExit(f"frozen card {card['id']} is not valid")
        if card["harm_rate"] >= 0.05:
            raise SystemExit(f"frozen card {card['id']} has excessive harm_rate")
        if not card["last_verified_at"]:
            raise SystemExit(f"frozen card {card['id']} lacks last_verified_at")

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(
        json.dumps(frozen, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    report = {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "candidate": str(args.candidate),
        "dev_suite": str(args.dev_suite),
        "dev_runs": str(args.dev_runs),
        "frozen_bank": str(args.out),
        "verified_date": verified_date,
        "meta": {
            key: meta.get(key)
            for key in ("model", "provider", "price_table", "suite", "suite_version", "k")
        }
        if meta
        else None,
        "families": family_stats,
        "caveats": [
            "harm_rate=0.0 is based on the constrained fixed-tool harness and absence of observed harmful actions; it is not a separate harm audit.",
            "verified_successes counts accepted B runs within the calibrated task budget.",
            "Experience cards were curated from workflow/template knowledge before the B run; this is an initial seed bank, not an automatically extracted trajectory bank.",
        ],
    }
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(
            json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
    print(f"wrote frozen bank {args.out}")
    print(json.dumps(family_stats, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
