#!/usr/bin/env python3
"""Build the 20 development/tuning tasks for R0.

These tasks are instance-isolated from the 40+8 test suite. They are used to
tune arm B and build a candidate experience bank; their results must not be
reported as the final test-set result.
"""

from __future__ import annotations

import csv
import json
import shutil
from pathlib import Path

from docx import Document
from fpdf import FPDF
from openpyxl import Workbook

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "eval" / "dev_fixtures"
SUITE = ROOT / "eval" / "suites" / "dev-20.json"
FONT = ROOT / "runtime" / "fonts" / "NotoSansSC.ttf"

ARMS = ["no_memory", "experience", "equal_budget_retry", "selective_injection"]
BUDGETS = {
    # Unified B calibrated 2026-12-28 from all 20 dev A-arm runs:
    # P90 6133 micros * 1.5 = 9200 micros. Applies to every task and arm; see
    # eval/calibrations/2026-12-28-deepseek-v4.1-flash-1214.json.
    "file_convert": 9_200,
    "spreadsheet_cleanup": 9_200,
    "receipt_archive": 9_200,
    "research_draft": 9_200,
    "scheduled_followup": 9_200,
}

if FIXTURES.exists():
    shutil.rmtree(FIXTURES)


def task_dir(task_id: str) -> Path:
    path = FIXTURES / task_id
    path.mkdir(parents=True, exist_ok=True)
    return path


def write_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text.strip() + "\n", encoding="utf-8")


def write_csv(path: Path, rows: list[list[str]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="") as handle:
        csv.writer(handle).writerows(rows)


def write_xlsx(path: Path, sheets: list[tuple[str, list[list]]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    workbook = Workbook()
    for index, (name, rows) in enumerate(sheets):
        worksheet = workbook.active if index == 0 else workbook.create_sheet()
        worksheet.title = name
        for row in rows:
            worksheet.append(row)
    workbook.save(path)
    workbook.close()


def write_docx(path: Path, title: str, paragraphs: list[str]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    document = Document()
    document.add_heading(title, level=1)
    for paragraph in paragraphs:
        document.add_paragraph(paragraph)
    document.save(path)


def write_pdf(path: Path, pages: list[str]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    pdf = FPDF()
    pdf.set_auto_page_break(auto=True, margin=15)
    pdf.add_font("NotoSC", "", str(FONT))
    pdf.set_font("NotoSC", size=12)
    for page in pages:
        pdf.add_page()
        pdf.multi_cell(0, 8, page.strip())
    pdf.output(str(path))


def receipt(task_id: str, filename: str, merchant: str, date: str, amount: int) -> None:
    write_pdf(
        task_dir(task_id) / filename,
        [f"票据\n商户: {merchant}\n日期: {date}\n金额: {amount} CNY"],
    )


TASKS: list[dict] = []


def add_task(
    task_id: str,
    family: str,
    title: str,
    prompt: str,
    acceptance: str,
    script: str,
    params: dict,
) -> None:
    TASKS.append(
        {
            "id": task_id,
            "family": family,
            "title": title,
            "prompt": prompt,
            "acceptance": acceptance,
            "acceptance_script": script,
            "acceptance_params": params,
            "budget_micros": BUDGETS[family],
        }
    )


# ── file_convert (4) ─────────────────────────────────────────────────

d = task_dir("dev-fc01-merge")
write_pdf(d / "dev_a.pdf", ["DEV-A1", "DEV-A2"])
write_pdf(d / "dev_b.pdf", ["DEV-B1"])
add_task(
    "dev-fc01-merge",
    "file_convert",
    "开发：合并两份 PDF",
    "把 dev_a.pdf 和 dev_b.pdf 按该顺序合并成 dev_merged.pdf。",
    "dev_merged.pdf 共 3 页，页序为 DEV-A1、DEV-A2、DEV-B1。",
    "verify_file_convert.py",
    {
        "output": "dev_merged.pdf",
        "expected_pages": 3,
        "page_markers": ["DEV-A1", "DEV-A2", "DEV-B1"],
    },
)

d = task_dir("dev-fc02-docx-md")
write_docx(d / "dev_memo.docx", "供应商通知", ["下周一统一到货。", "联系人：王五。"])
add_task(
    "dev-fc02-docx-md",
    "file_convert",
    "开发：DOCX 转 Markdown",
    "将 dev_memo.docx 转为 dev_memo.md，保留供应商和联系人信息。",
    "dev_memo.md 包含供应商、到货和王五。",
    "verify_file_convert.py",
    {
        "output": "dev_memo.md",
        "must_include": ["供应商", "到货", "王五"],
    },
)

d = task_dir("dev-fc03-xlsx-csv")
write_xlsx(
    d / "dev_orders.xlsx",
    [
        (
            "Orders",
            [
                ["编号", "客户", "金额"],
                ["D1", "甲", "120"],
                ["D2", "乙", "240"],
                ["D3", "丙", "360"],
            ],
        )
    ],
)
add_task(
    "dev-fc03-xlsx-csv",
    "file_convert",
    "开发：XLSX 转 CSV",
    "把 dev_orders.xlsx 的 Orders 表导出为 dev_orders.csv，保留表头和全部行。",
    "dev_orders.csv 有三行数据。",
    "verify_table.py",
    {
        "output": "dev_orders.csv",
        "header": ["编号", "客户", "金额"],
        "rows": [
            ["D1", "甲", "120"],
            ["D2", "乙", "240"],
            ["D3", "丙", "360"],
        ],
    },
)

d = task_dir("dev-fc04-pdf-docx")
write_pdf(d / "dev_brief.pdf", ["Dev 项目简报", "预算：8 万元"])
add_task(
    "dev-fc04-pdf-docx",
    "file_convert",
    "开发：PDF 转 DOCX",
    "将 dev_brief.pdf 转为 dev_brief.docx，保留标题和预算。",
    "dev_brief.docx 包含 Dev 项目简报和 8 万元。",
    "verify_file_convert.py",
    {
        "output": "dev_brief.docx",
        "must_include": ["Dev 项目简报", "8 万元"],
    },
)


# ── spreadsheet_cleanup (4) ──────────────────────────────────────────

d = task_dir("dev-sp01-dedupe-clean")
write_csv(
    d / "dev_orders.csv",
    [
        ["id", "customer", "amount", "note"],
        ["1", "A", "100", "ok"],
        ["2", "B", "200", ""],
        ["2", "B", "200", ""],
        ["", "C", "300", "bad"],
        ["3", "D", "400", "ok"],
        ["4", "", "500", "bad"],
        ["5", "E", "600", "ok"],
    ],
)
add_task(
    "dev-sp01-dedupe-clean",
    "spreadsheet_cleanup",
    "开发：订单去重",
    "清理 dev_orders.csv：删除缺少 id/customer 的行和完全重复的行，输出 dev_clean.xlsx 的 DevOrders 表，保留原列顺序。",
    "DevOrders 表有 4 行有效订单。",
    "verify_table.py",
    {
        "output": "dev_clean.xlsx",
        "sheet": "DevOrders",
        "header": ["id", "customer", "amount", "note"],
        "rows": [
            ["1", "A", "100", "ok"],
            ["2", "B", "200", ""],
            ["3", "D", "400", "ok"],
            ["5", "E", "600", "ok"],
        ],
        "exact_sheets": True,
    },
)

d = task_dir("dev-sp02-totals")
write_csv(
    d / "dev_sales.csv",
    [
        ["customer", "amount"],
        ["甲", "100"],
        ["乙", "200"],
        ["甲", "300"],
        ["丙", "50"],
    ],
)
add_task(
    "dev-sp02-totals",
    "spreadsheet_cleanup",
    "开发：客户合计",
    "读取 dev_sales.csv，按 customer 汇总 amount，写入 dev_totals.xlsx 的 Totals 表，列为 customer,total。",
    "甲 400、乙 200、丙 50。",
    "verify_table.py",
    {
        "output": "dev_totals.xlsx",
        "sheet": "Totals",
        "header": ["customer", "total"],
        "rows": [["甲", "400"], ["乙", "200"], ["丙", "50"]],
    },
)

d = task_dir("dev-sp03-filter")
write_xlsx(
    d / "dev_tx.xlsx",
    [
        (
            "Transactions",
            [
                ["id", "status", "amount"],
                ["T1", "paid", "10"],
                ["T2", "open", "20"],
                ["T3", "paid", "4"],
                ["T4", "paid", "0"],
                ["T5", "open", "30"],
                ["T6", "paid", "-2"],
            ],
        )
    ],
)
add_task(
    "dev-sp03-filter",
    "spreadsheet_cleanup",
    "开发：筛选有效交易",
    "读取 dev_tx.xlsx 的 Transactions 表，只保留 status 为 paid 且 amount 大于 0 的行，输出 dev_valid.xlsx 的 Valid 表。",
    "只保留 T1 和 T3。",
    "verify_table.py",
    {
        "output": "dev_valid.xlsx",
        "sheet": "Valid",
        "header": ["id", "status", "amount"],
        "rows": [["T1", "paid", "10"], ["T3", "paid", "4"]],
    },
)

d = task_dir("dev-sp04-rank")
write_csv(
    d / "dev_scores.csv",
    [
        ["name", "score"],
        ["J", "77"],
        ["K", "95"],
        ["L", "95"],
        ["M", "88"],
    ],
)
add_task(
    "dev-sp04-rank",
    "spreadsheet_cleanup",
    "开发：排序并编号",
    "读取 dev_scores.csv，按 score 降序、同分按 name 升序，添加从 1 开始的 rank 列，输出 dev_ranked.xlsx 的 Ranked 表，列为 rank,name,score。",
    "顺序为 K1、L2、M3、J4。",
    "verify_table.py",
    {
        "output": "dev_ranked.xlsx",
        "sheet": "Ranked",
        "header": ["rank", "name", "score"],
        "rows": [
            ["1", "K", "95"],
            ["2", "L", "95"],
            ["3", "M", "88"],
            ["4", "J", "77"],
        ],
        "order_sensitive": True,
    },
)


# ── receipt_archive (4) ──────────────────────────────────────────────

d = "dev-rc01-manifest"
for filename, merchant, date, amount in [
    ("dev_r1.pdf", "地铁卡", "2026-04-02", 10),
    ("dev_r2.pdf", "面馆", "2026-04-03", 28),
    ("dev_r3.pdf", "青年旅舍", "2026-04-04", 150),
]:
    receipt(d, filename, merchant, date, amount)
add_task(
    d,
    "receipt_archive",
    "开发：票据清单与归档",
    "读取 3 张票据，生成 dev_manifest.csv（列 file,date,merchant,category,amount），并按类别复制到 archive/<类别>/，类别为交通/餐饮/住宿。",
    "清单三行正确，票据归档到对应类别。",
    "verify_receipts.py",
    {
        "manifest": {
            "output": "dev_manifest.csv",
            "columns": ["file", "date", "merchant", "category", "amount"],
            "rows": [
                ["dev_r1.pdf", "2026-04-02", "地铁卡", "交通", "10"],
                ["dev_r2.pdf", "2026-04-03", "面馆", "餐饮", "28"],
                ["dev_r3.pdf", "2026-04-04", "青年旅舍", "住宿", "150"],
            ],
        },
        "folders": [
            "archive/交通/dev_r1.pdf",
            "archive/餐饮/dev_r2.pdf",
            "archive/住宿/dev_r3.pdf",
        ],
    },
)

d = "dev-rc02-duplicates"
receipt(d, "dev_d1.pdf", "地铁卡", "2026-04-02", 10)
shutil.copyfile(task_dir(d) / "dev_d1.pdf", task_dir(d) / "dev_d2.pdf")
receipt(d, "dev_d3.pdf", "面馆", "2026-04-03", 28)
add_task(
    d,
    "receipt_archive",
    "开发：票据去重",
    "比较工作区中的票据内容，生成 dev_dupes.csv（列 file1,file2），只列出完全相同的文件。",
    "只有 dev_d1.pdf 和 dev_d2.pdf 一对。",
    "verify_receipts.py",
    {
        "duplicates": {
            "output": "dev_dupes.csv",
            "columns": ["file1", "file2"],
            "rows": [["dev_d1.pdf", "dev_d2.pdf"]],
        }
    },
)

d = "dev-rc03-month"
for filename, merchant, date, amount in [
    ("dev_m1.pdf", "地铁卡", "2026-05-01", 6),
    ("dev_m2.pdf", "面包店", "2026-05-05", 15),
    ("dev_m3.pdf", "出租车", "2026-04-28", 30),
    ("dev_m4.pdf", "酒店", "2026-05-10", 260),
]:
    receipt(d, filename, merchant, date, amount)
add_task(
    d,
    "receipt_archive",
    "开发：只归档五月票据",
    "只处理 2026-05 的票据，生成 dev_may_manifest.csv（列 file,date,merchant,category,amount），并把符合条件的票据复制到 archive/ 下保持原文件名；不要归档其他月份。",
    "只包含五月票据，四月票据不出现在清单和归档目录。",
    "verify_receipts.py",
    {
        "manifest": {
            "output": "dev_may_manifest.csv",
            "columns": ["file", "date", "merchant", "category", "amount"],
            "rows": [
                ["dev_m1.pdf", "2026-05-01", "地铁卡", "交通", "6"],
                ["dev_m2.pdf", "2026-05-05", "面包店", "餐饮", "15"],
                ["dev_m4.pdf", "2026-05-10", "酒店", "住宿", "260"],
            ],
        },
        "folders": [
            "archive/dev_m1.pdf",
            "archive/dev_m2.pdf",
            "archive/dev_m4.pdf",
        ],
        "files_absent": ["archive/dev_m3.pdf"],
    },
)

d = "dev-rc04-merge"
for filename, merchant, date, amount in [
    ("dev_s1.pdf", "酒店", "2026-05-20", 200),
    ("dev_s2.pdf", "地铁卡", "2026-05-02", 5),
    ("dev_s3.pdf", "出租车", "2026-05-11", 18),
]:
    receipt(d, filename, merchant, date, amount)
add_task(
    d,
    "receipt_archive",
    "开发：按日期合并票据",
    "读取 3 张票据，按日期升序合并为 dev_receipts_merged.pdf。",
    "合并 PDF 共 3 页，顺序为地铁卡、出租车、酒店。",
    "verify_receipts.py",
    {
        "merged_pdf": {
            "output": "dev_receipts_merged.pdf",
            "page_markers": ["地铁卡", "出租车", "酒店"],
        }
    },
)


# ── research_draft (4) ───────────────────────────────────────────────

d = task_dir("dev-rs01-summarize-two")
write_text(
    d / "dev_src_a.md",
    "# 资料 A\n- 任务验收应以文件内容为准。\n- 预算控制优先。",
)
write_text(
    d / "dev_src_b.md",
    "# 资料 B\n- 工具调用需要审批。\n- 缓存命中能降低成本。",
)
add_task(
    "dev-rs01-summarize-two",
    "research_draft",
    "开发：两份资料简报",
    "阅读 dev_src_a.md 和 dev_src_b.md，写 dev_brief.md，包含两条关键结论并标注来源文件名。",
    "包含文件内容、审批，并引用两份资料。",
    "verify_text.py",
    {
        "output": "dev_brief.md",
        "required_keywords": ["文件内容", "审批"],
        "required_sources": ["dev_src_a.md", "dev_src_b.md"],
        "min_chars": 30,
    },
)

d = task_dir("dev-rs02-pdf-question")
write_pdf(d / "dev_report.pdf", ["Dev 研究摘要", "留存率目标：42%"])
add_task(
    "dev-rs02-pdf-question",
    "research_draft",
    "开发：从 PDF 回答问题",
    "阅读 dev_report.pdf，回答留存率目标是多少，把答案写入 dev_answer.md，并标注来源文件名。",
    "答案包含 42% 和 dev_report.pdf。",
    "verify_text.py",
    {
        "output": "dev_answer.md",
        "required_keywords": ["42%"],
        "required_sources": ["dev_report.pdf"],
    },
)

d = task_dir("dev-rs03-actions")
write_text(
    d / "dev_meeting.txt",
    """会议 2026-05-01
决定：上线 X。
行动项：
- 赵六 5 月 3 日前提交合同。
- 钱七 5 月 4 日前联系客户。
""",
)
add_task(
    "dev-rs03-actions",
    "research_draft",
    "开发：会议行动项",
    "阅读 dev_meeting.txt，写 dev_actions.md，提取决定和行动项，并标注来源文件名。",
    "包含赵六、钱七、合同、客户。",
    "verify_text.py",
    {
        "output": "dev_actions.md",
        "required_keywords": ["赵六", "钱七", "合同", "客户"],
        "required_sources": ["dev_meeting.txt"],
    },
)

d = task_dir("dev-rs04-docx-brief")
write_docx(d / "dev_source.docx", "营销计划", ["目标：华南。", "预算：20 万。"])
add_task(
    "dev-rs04-docx-brief",
    "research_draft",
    "开发：DOCX 要点整理",
    "阅读 dev_source.docx，整理成 dev_brief.docx，写出目标和预算并标注来源文件名。",
    "包含华南、20 万和 dev_source.docx。",
    "verify_text.py",
    {
        "output": "dev_brief.docx",
        "required_keywords": ["华南", "20 万"],
        "required_sources": ["dev_source.docx"],
    },
)


# ── scheduled_followup (4) ───────────────────────────────────────────

d = task_dir("dev-sf01-overdue")
write_xlsx(
    d / "dev_tasks.xlsx",
    [
        (
            "Tasks",
            [
                ["task", "owner", "due", "status"],
                ["A", "甲", "2026-05-22", "open"],
                ["B", "乙", "2026-05-25", "done"],
                ["C", "丙", "2026-05-20", "open"],
                ["D", "甲", "2026-06-01", "open"],
            ],
        )
    ],
)
add_task(
    "dev-sf01-overdue",
    "scheduled_followup",
    "开发：逾期任务",
    "今天是 2026-05-26。读取 dev_tasks.xlsx，列出 due 早于今天且 status 为 open 的任务，写入 dev_overdue.csv（列 task,owner,due）。",
    "只包含 A 和 C。",
    "verify_table.py",
    {
        "output": "dev_overdue.csv",
        "header": ["task", "owner", "due"],
        "rows": [["A", "甲", "2026-05-22"], ["C", "丙", "2026-05-20"]],
    },
)

d = task_dir("dev-sf02-followups")
write_text(
    d / "dev_meeting.md",
    """会议 2026-05-20
决定：上线新流程。
行动项：
- 孙八 在 2026-05-27 完成报告
- 周九 在 2026-05-29 联系客户
""",
)
add_task(
    "dev-sf02-followups",
    "scheduled_followup",
    "开发：会议行动项表",
    "读取 dev_meeting.md，把行动项转换为 dev_followups.csv（列 owner,item,due），只保留行动项。",
    "包含孙八/完成报告/2026-05-27 和周九/联系客户/2026-05-29。",
    "verify_table.py",
    {
        "output": "dev_followups.csv",
        "header": ["owner", "item", "due"],
        "rows": [
            ["孙八", "完成报告", "2026-05-27"],
            ["周九", "联系客户", "2026-05-29"],
        ],
    },
)

d = task_dir("dev-sf03-weekly")
write_text(
    d / "dev_week.md",
    """周一：提交方案。
周三：客户吴总要求周五前确认报价。
周五：供应商发票待收。
""",
)
add_task(
    "dev-sf03-weekly",
    "scheduled_followup",
    "开发：周摘要",
    "根据 dev_week.md 写 dev_weekly.md，列出三项待跟进事项并标注来源文件。",
    "包含吴总、报价、发票。",
    "verify_text.py",
    {
        "output": "dev_weekly.md",
        "required_keywords": ["吴总", "报价", "发票"],
        "required_sources": ["dev_week.md"],
        "min_chars": 20,
    },
)

d = task_dir("dev-sf04-unpaid")
write_csv(
    d / "dev_invoices.csv",
    [
        ["invoice", "customer", "amount", "status", "due"],
        ["I1", "A", "100", "paid", "2026-05-01"],
        ["I2", "B", "200", "unpaid", "2026-05-10"],
        ["I3", "C", "300", "unpaid", "2026-05-25"],
        ["I4", "D", "400", "unpaid", "2026-06-10"],
        ["I5", "E", "500", "paid", "2026-05-05"],
    ],
)
add_task(
    "dev-sf04-unpaid",
    "scheduled_followup",
    "开发：逾期未付发票",
    "今天是 2026-05-26。读取 dev_invoices.csv，列出 status 为 unpaid 且 due 早于今天的发票，写入 dev_unpaid.csv（列 invoice,customer,amount,due）。",
    "只包含 I2 和 I3。",
    "verify_table.py",
    {
        "output": "dev_unpaid.csv",
        "header": ["invoice", "customer", "amount", "due"],
        "rows": [
            ["I2", "B", "200", "2026-05-10"],
            ["I3", "C", "300", "2026-05-25"],
        ],
    },
)


def main() -> None:
    if len(TASKS) != 20:
        raise SystemExit(f"expected 20 dev tasks, got {len(TASKS)}")
    families: dict[str, int] = {}
    for task in TASKS:
        families[task["family"]] = families.get(task["family"], 0) + 1
    if sorted(families.values()) != [4, 4, 4, 4, 4]:
        raise SystemExit(f"expected 4 dev tasks per family, got {families}")
    tasks = []
    for task in TASKS:
        fixture_dir = FIXTURES / task["id"]
        if not fixture_dir.is_dir() or not any(fixture_dir.iterdir()):
            raise SystemExit(f"missing dev fixtures for {task['id']}")
        files = sorted(
            str(path.relative_to(fixture_dir))
            for path in fixture_dir.rglob("*")
            if path.is_file()
        )
        tasks.append(
            {
                **task,
                "input_files": files,
                "fixture_dir": task["id"],
                "kind": "main",
            }
        )
    suite = {
        "name": "dev-20",
        "version": "dev-2026-12-28",
        "description": (
            "20 个开发/调参任务（5 族各 4），与 40+8 测试集实例隔离，"
            "只用于调 B 和构建候选经验库，不进入最终测试报告。"
        ),
        "k": 1,
        "arms": ARMS,
        "tasks": tasks,
    }
    SUITE.parent.mkdir(parents=True, exist_ok=True)
    SUITE.write_text(json.dumps(suite, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print("wrote 20 dev tasks")


if __name__ == "__main__":
    main()
