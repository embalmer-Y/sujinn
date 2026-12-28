#!/usr/bin/env python3
"""sujinn R0 document tools.

Invoked by the Rust Toolbox with:
    python3 doc_tools.py <tool> <task-root> <approved:0|1>
and a JSON argument object on stdin.

All paths are relative to the task root. The script rejects absolute paths,
`..`, symlinks, excessive depth, and undocumented tools. It prints one JSON
envelope: {"ok": true, "result": ...} or {"ok": false, "error": {...}}.
"""

from __future__ import annotations

import csv
import io
import json
import os
import shutil
import sys
import zipfile
from pathlib import Path

MAX_DEPTH = 32
MAX_CSV_ROWS = 5000
MAX_XLSX_ROWS = 5000
MAX_OCR_PIXELS = 50_000_000
MAX_OCR_SIDE = 12_000
MAX_OCR_BYTES = 50 * 1024 * 1024
OCR_IMAGE_SUFFIXES = {".png", ".jpg", ".jpeg", ".webp", ".bmp", ".tif", ".tiff"}
MAX_ARCHIVE_ENTRIES = 5000
MAX_ARCHIVE_MEMBER_BYTES = 200 * 1024 * 1024
MAX_ARCHIVE_TOTAL_BYTES = 500 * 1024 * 1024


class ToolFailure(Exception):
    def __init__(self, kind: str, message: str):
        super().__init__(message)
        self.kind = kind
        self.message = message


def fail(kind: str, message: str) -> None:
    raise ToolFailure(kind, message)


def jsonable(value):
    if value is None or isinstance(value, (str, int, float, bool)):
        return value
    return str(value)


def require_str(args: dict, key: str) -> str:
    value = args.get(key)
    if not isinstance(value, str) or not value.strip():
        fail("invalid_input", f"{key} must be a non-empty string")
    return value


def safe_path(root: Path, raw, *, must_exist: bool = False) -> Path:
    if not isinstance(raw, str) or not raw.strip():
        fail("invalid_path", "path must not be empty")
    path = Path(raw)
    if path.is_absolute():
        fail("invalid_path", f"absolute path is not allowed: {raw}")
    parts = []
    for part in path.parts:
        if part in ("", "."):
            continue
        if part == "..":
            fail("invalid_path", f"path escapes task workspace: {raw}")
        parts.append(part)
    if len(parts) > MAX_DEPTH:
        fail("limit_exceeded", f"path depth exceeds {MAX_DEPTH}")
    current = root
    for part in parts:
        current = current / part
        if current.is_symlink():
            fail("invalid_path", f"symlink is not allowed: {raw}")
    if must_exist and not current.exists():
        fail("not_found", f"file not found: {raw}")
    return current


def ensure_parent(root: Path, path: Path) -> None:
    if path == root:
        return
    parent = path.parent
    if parent == root:
        return
    current = root
    for part in parent.relative_to(root).parts:
        current = current / part
        if current.is_symlink():
            fail("invalid_path", f"symlink is not allowed: {part}")
        if current.exists():
            if not current.is_dir():
                fail("invalid_input", f"parent is not a directory: {part}")
        else:
            current.mkdir()


def ensure_dir(root: Path, path: Path) -> None:
    if path.exists():
        if path.is_symlink():
            fail("invalid_path", "symlink is not allowed")
        if not path.is_dir():
            fail("invalid_input", "output_dir is not a directory")
        return
    ensure_parent(root, path)
    path.mkdir()


def require_file(path: Path, raw: str) -> None:
    if not path.exists():
        fail("not_found", f"file not found: {raw}")
    if path.is_symlink():
        fail("invalid_path", f"symlink is not allowed: {raw}")
    if not path.is_file():
        fail("unsupported", f"not a regular file: {raw}")


def check_overwrite(path: Path, approved: bool, tool: str) -> None:
    if path.is_symlink():
        fail("invalid_path", f"symlink is not allowed: {path.name}")
    if path.exists():
        if path.is_dir():
            fail("invalid_input", f"target is a directory: {path.name}")
        if not approved:
            fail("approval_required", f"{tool} would overwrite {path.name}")


def normalize_rows(raw_rows) -> list[list]:
    if not isinstance(raw_rows, list):
        fail("invalid_input", "rows must be a list of lists")
    rows = []
    for row in raw_rows:
        if not isinstance(row, list):
            fail("invalid_input", "each row must be a list")
        rows.append(
            [cell if cell is None or isinstance(cell, (str, int, float, bool)) else str(cell) for cell in row]
        )
    return rows


def csv_read(args: dict, root: Path, approved: bool):
    raw = require_str(args, "path")
    path = safe_path(root, raw, must_exist=True)
    require_file(path, raw)
    has_header = bool(args.get("has_header", True))
    try:
        with path.open("r", encoding="utf-8-sig", newline="") as handle:
            reader = csv.reader(handle)
            header = [str(cell) for cell in next(reader, [])] if has_header else []
            rows: list[list[str]] = []
            truncated = False
            for row in reader:
                if len(rows) >= MAX_CSV_ROWS:
                    truncated = True
                    break
                rows.append([str(cell) for cell in row])
    except UnicodeDecodeError:
        fail("unsupported", "CSV is not UTF-8")
    return {
        "path": raw,
        "has_header": has_header,
        "header": header,
        "rows": rows,
        "row_count": len(rows),
        "truncated": truncated,
    }


def csv_write(args: dict, root: Path, approved: bool):
    path = safe_path(root, require_str(args, "path"))
    check_overwrite(path, approved, "csv.write")
    rows = normalize_rows(args.get("rows", []))
    header = args.get("header")
    header = normalize_rows([header])[0] if header is not None else None
    ensure_parent(root, path)
    with path.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.writer(handle)
        if header is not None:
            writer.writerow(header)
        writer.writerows(rows)
    return {
        "path": args["path"],
        "rows": len(rows),
        "bytes": path.stat().st_size,
    }


def xlsx_read(args: dict, root: Path, approved: bool):
    from openpyxl import load_workbook

    raw = require_str(args, "path")
    path = safe_path(root, raw, must_exist=True)
    require_file(path, raw)
    workbook = load_workbook(filename=str(path), read_only=True, data_only=True)
    try:
        requested = args.get("sheet")
        if requested is not None and requested not in workbook.sheetnames:
            fail("not_found", f"sheet not found: {requested}")
        names = [requested] if requested is not None else list(workbook.sheetnames)
        sheets = []
        for name in names:
            worksheet = workbook[name]
            rows = []
            truncated = False
            for row in worksheet.iter_rows(values_only=True):
                if len(rows) >= MAX_XLSX_ROWS:
                    truncated = True
                    break
                rows.append([jsonable(value) for value in row])
            sheets.append({"name": name, "rows": rows, "truncated": truncated})
        return {
            "path": raw,
            "sheet_count": len(workbook.sheetnames),
            "sheets": sheets,
        }
    finally:
        workbook.close()


def xlsx_write(args: dict, root: Path, approved: bool):
    from openpyxl import Workbook

    raw = require_str(args, "path")
    path = safe_path(root, raw)
    check_overwrite(path, approved, "xlsx.write")
    specs = args.get("sheets")
    if not isinstance(specs, list) or not specs:
        fail("invalid_input", "sheets must be a non-empty list")
    ensure_parent(root, path)
    workbook = Workbook()
    for index, spec in enumerate(specs):
        if not isinstance(spec, dict):
            fail("invalid_input", "each sheet must be an object")
        name = spec.get("name") or f"Sheet{index + 1}"
        rows = normalize_rows(spec.get("rows", []))
        worksheet = workbook.active if index == 0 else workbook.create_sheet()
        worksheet.title = str(name)
        for row in rows:
            worksheet.append(row)
    workbook.save(str(path))
    workbook.close()
    return {"path": raw, "sheets": len(specs)}


def docx_read(args: dict, root: Path, approved: bool):
    from docx import Document

    raw = require_str(args, "path")
    path = safe_path(root, raw, must_exist=True)
    require_file(path, raw)
    document = Document(str(path))
    paragraphs = [paragraph.text for paragraph in document.paragraphs]
    tables = [
        [[cell.text for cell in row.cells] for row in table.rows]
        for table in document.tables
    ]
    return {
        "path": raw,
        "paragraphs": paragraphs,
        "paragraph_count": len(paragraphs),
        "tables": tables,
    }


def docx_write(args: dict, root: Path, approved: bool):
    from docx import Document

    raw = require_str(args, "path")
    path = safe_path(root, raw)
    check_overwrite(path, approved, "docx.write")
    ensure_parent(root, path)
    document = Document()
    title = args.get("title")
    if isinstance(title, str) and title.strip():
        document.add_heading(title, level=1)
    paragraphs = args.get("paragraphs", [])
    if not isinstance(paragraphs, list):
        fail("invalid_input", "paragraphs must be a list")
    for paragraph in paragraphs:
        document.add_paragraph(str(paragraph))
    tables = args.get("tables", [])
    if not isinstance(tables, list):
        fail("invalid_input", "tables must be a list")
    for table_spec in tables:
        table_rows = normalize_rows(table_spec)
        if not table_rows:
            continue
        columns = max(len(row) for row in table_rows)
        if columns == 0:
            continue
        table = document.add_table(rows=len(table_rows), cols=columns)
        for row_index, row in enumerate(table_rows):
            for column_index, value in enumerate(row):
                table.cell(row_index, column_index).text = str(value)
    document.save(str(path))
    return {
        "path": raw,
        "paragraphs": len(paragraphs),
        "tables": len(tables),
    }


def pptx_read(args: dict, root: Path, approved: bool):
    from pptx import Presentation

    raw = require_str(args, "path")
    path = safe_path(root, raw, must_exist=True)
    require_file(path, raw)
    presentation = Presentation(str(path))
    slides = []
    for index, slide in enumerate(presentation.slides, start=1):
        texts = []
        for shape in slide.shapes:
            if getattr(shape, "has_text_frame", False):
                texts.append(shape.text_frame.text)
        slides.append({"index": index, "texts": texts})
    return {
        "path": raw,
        "slide_count": len(presentation.slides),
        "slides": slides,
    }


def pptx_write(args: dict, root: Path, approved: bool):
    from pptx import Presentation

    raw = require_str(args, "path")
    path = safe_path(root, raw)
    check_overwrite(path, approved, "pptx.write")
    specs = args.get("slides")
    if not isinstance(specs, list) or not specs:
        fail("invalid_input", "slides must be a non-empty list")
    ensure_parent(root, path)
    presentation = Presentation()
    layout = presentation.slide_layouts[1]
    for spec in specs:
        if not isinstance(spec, dict):
            fail("invalid_input", "each slide must be an object")
        slide = presentation.slides.add_slide(layout)
        title = spec.get("title", "")
        if slide.shapes.title is not None:
            slide.shapes.title.text = str(title)
        bullets = spec.get("bullets", [])
        if not isinstance(bullets, list):
            fail("invalid_input", "bullets must be a list")
        body = slide.placeholders[1]
        text_frame = body.text_frame
        text_frame.text = str(bullets[0]) if bullets else ""
        for bullet in bullets[1:]:
            text_frame.add_paragraph().text = str(bullet)
    presentation.save(str(path))
    return {"path": raw, "slides": len(specs)}


def pdf_read(args: dict, root: Path, approved: bool):
    from pypdf import PdfReader

    raw = require_str(args, "path")
    path = safe_path(root, raw, must_exist=True)
    require_file(path, raw)
    reader = PdfReader(str(path))
    if reader.is_encrypted:
        fail("unsupported", "encrypted PDF is not supported")
    pages = []
    for index, page in enumerate(reader.pages, start=1):
        try:
            text = page.extract_text() or ""
        except Exception:
            text = ""
        pages.append({"index": index, "text": text})
    return {"path": raw, "page_count": len(reader.pages), "pages": pages}


def pdf_write(args: dict, root: Path, approved: bool):
    from fpdf import FPDF

    raw = require_str(args, "path")
    path = safe_path(root, raw)
    check_overwrite(path, approved, "pdf.write")
    pages = args.get("pages")
    if not isinstance(pages, list) or not pages:
        fail("invalid_input", "pages must be a non-empty list of strings")
    for page in pages:
        if not isinstance(page, str):
            fail("invalid_input", "each page must be a string")
    ensure_parent(root, path)
    font_path = Path(__file__).resolve().parent.parent / "fonts" / "NotoSansSC.ttf"
    if not font_path.is_file():
        fail("unsupported", "NotoSansSC.ttf is missing from runtime/fonts")
    pdf = FPDF()
    pdf.set_auto_page_break(auto=True, margin=15)
    pdf.add_font("NotoSC", "", str(font_path))
    pdf.set_font("NotoSC", size=12)
    for page in pages:
        pdf.add_page()
        if page:
            pdf.multi_cell(0, 8, page)
    pdf.output(str(path))
    return {
        "path": raw,
        "input_pages": len(pages),
        "page_count": pdf.page_no(),
        "bytes": path.stat().st_size,
    }


def pdf_merge(args: dict, root: Path, approved: bool):
    from pypdf import PdfReader, PdfWriter

    inputs = args.get("inputs")
    if not isinstance(inputs, list) or not inputs:
        fail("invalid_input", "inputs must be a non-empty list")
    input_paths = []
    for raw in inputs:
        path = safe_path(root, raw, must_exist=True)
        require_file(path, raw)
        input_paths.append(path)
    output = safe_path(root, require_str(args, "output"))
    check_overwrite(output, approved, "pdf.merge")
    for input_path in input_paths:
        if output.exists() and os.path.samefile(output, input_path):
            fail("invalid_input", "output must differ from inputs")
    ensure_parent(root, output)
    writer = PdfWriter()
    for input_path in input_paths:
        reader = PdfReader(str(input_path))
        if reader.is_encrypted:
            fail("unsupported", "encrypted PDF is not supported")
        for page in reader.pages:
            writer.add_page(page)
    writer.write(str(output))
    return {
        "output": args["output"],
        "input_count": len(input_paths),
        "page_count": len(writer.pages),
    }


def pdf_render(args: dict, root: Path, approved: bool):
    import pypdfium2 as pdfium

    raw = require_str(args, "path")
    path = safe_path(root, raw, must_exist=True)
    require_file(path, raw)
    output_dir = safe_path(root, require_str(args, "output_dir"))
    if output_dir.exists():
        if output_dir.is_symlink():
            fail("invalid_path", "output_dir is a symlink")
        if not output_dir.is_dir():
            fail("invalid_input", "output_dir is not a directory")
    else:
        ensure_dir(root, output_dir)
    fmt = str(args.get("format", "png")).lower()
    if fmt == "jpeg":
        fmt = "jpg"
    if fmt not in ("png", "jpg"):
        fail("invalid_input", "format must be png or jpg")
    scale = float(args.get("scale", 2.0))
    if not 0.1 <= scale <= 10.0:
        fail("invalid_input", "scale must be between 0.1 and 10")

    document = pdfium.PdfDocument(str(path))
    try:
        page_count = len(document)
        targets = [
            output_dir / f"page-{index:04d}.{fmt}" for index in range(1, page_count + 1)
        ]
        for target in targets:
            if target.is_symlink():
                fail("invalid_path", f"symlink is not allowed: {target.name}")
            if target.exists() and not approved:
                fail("approval_required", f"pdf.render would overwrite {target.name}")
        files = []
        for index, target in enumerate(targets):
            page = document[index]
            bitmap = page.render(scale=scale)
            image = bitmap.to_pil()
            if fmt == "jpg":
                image = image.convert("RGB")
            image.save(str(target), format="JPEG" if fmt == "jpg" else "PNG")
            bitmap.close()
            page.close()
            files.append(str(target.relative_to(root)))
        return {
            "path": raw,
            "output_dir": args["output_dir"],
            "page_count": page_count,
            "files": files,
        }
    finally:
        document.close()


def _table_text(rows) -> str:
    return "\n".join(
        "\t".join("" if cell is None else str(cell) for cell in row) for row in rows
    )


def _csv_text(header, rows) -> str:
    buffer = io.StringIO()
    writer = csv.writer(buffer)
    if header:
        writer.writerow(header)
    writer.writerows(rows)
    return buffer.getvalue()


def document_convert(args: dict, root: Path, approved: bool):
    input_raw = require_str(args, "input")
    output_raw = require_str(args, "output")
    source = safe_path(root, input_raw, must_exist=True)
    require_file(source, input_raw)
    target = safe_path(root, output_raw)
    check_overwrite(target, approved, "document.convert")
    if source.resolve() == target.resolve():
        fail("invalid_input", "output must differ from input")

    source_format = source.suffix.lower().lstrip(".")
    target_format = target.suffix.lower().lstrip(".")
    supported_formats = {"pdf", "docx", "xlsx", "pptx", "csv", "md", "txt"}
    if source_format not in supported_formats or target_format not in supported_formats:
        fail(
            "unsupported",
            f"unsupported conversion: {source_format} -> {target_format}",
        )
    ensure_parent(root, target)
    if source_format == target_format:
        shutil.copyfile(source, target)
        return {
            "input": input_raw,
            "output": output_raw,
            "source_format": source_format,
            "target_format": target_format,
            "mode": "copied",
        }

    pages: list[str] = []
    paragraphs: list[str] = []
    tables: list[list[list]] = []
    sheets: list[dict] = []
    text = ""

    if source_format == "pdf":
        data = pdf_read({"path": input_raw}, root, True)
        pages = [page["text"] for page in data["pages"]]
        paragraphs = [page for page in pages if page.strip()]
        text = "\n\n".join(pages)
    elif source_format == "docx":
        data = docx_read({"path": input_raw}, root, True)
        paragraphs = data["paragraphs"]
        tables = data["tables"]
        text = "\n".join(paragraphs)
        if tables:
            text += "\n\n" + "\n\n".join(_table_text(table) for table in tables)
    elif source_format == "xlsx":
        data = xlsx_read({"path": input_raw}, root, True)
        sheets = data["sheets"]
        tables = [sheet["rows"] for sheet in sheets]
        pages = [
            f"## {sheet['name']}\n{_table_text(sheet['rows'])}"
            for sheet in sheets
        ]
        paragraphs = [f"## {sheet['name']}" for sheet in sheets]
        text = "\n\n".join(pages)
    elif source_format == "pptx":
        data = pptx_read({"path": input_raw}, root, True)
        slides = []
        for slide in data["slides"]:
            slide_text = "\n".join(slide["texts"])
            pages.append(slide_text)
            paragraphs.append(slide_text)
            slides.append(slide)
        text = "\n\n".join(pages)
    elif source_format == "csv":
        data = csv_read({"path": input_raw}, root, True)
        header = data["header"]
        rows = data["rows"]
        table = ([header] if header else []) + rows
        tables = [table]
        sheets = [{"name": "Sheet1", "rows": table}]
        text = _csv_text(header, rows)
        pages = [text]
    else:
        try:
            text = source.read_text(encoding="utf-8-sig")
        except UnicodeDecodeError:
            fail("unsupported", "text source is not UTF-8")
        pages = [text]
        paragraphs = [line for line in text.splitlines() if line.strip()]

    if target_format in ("txt", "md"):
        target.write_text(text, encoding="utf-8")
    elif target_format == "pdf":
        pdf_pages = pages or ([text] if text else [])
        if not pdf_pages:
            fail("unsupported", "source has no text for PDF")
        pdf_write({"path": output_raw, "pages": pdf_pages}, root, True)
    elif target_format == "docx":
        doc_paragraphs = paragraphs or ([text] if text else [])
        if not doc_paragraphs and not tables:
            fail("unsupported", "source has no content for DOCX")
        docx_write(
            {
                "path": output_raw,
                "paragraphs": doc_paragraphs,
                "tables": tables,
            },
            root,
            True,
        )
    elif target_format == "xlsx":
        if not sheets:
            if tables:
                sheets = [
                    {"name": f"Table {index + 1}", "rows": table}
                    for index, table in enumerate(tables)
                ]
            elif text:
                lines = text.splitlines() or [text]
                sheets = [{"name": "Sheet1", "rows": [[line] for line in lines]}]
        if not sheets:
            fail("unsupported", "source has no content for XLSX")
        xlsx_write({"path": output_raw, "sheets": sheets}, root, True)
    elif target_format == "pptx":
        if pages:
            slides = [
                {
                    "title": f"Page {index + 1}",
                    "bullets": [line for line in page.splitlines() if line.strip()],
                }
                for index, page in enumerate(pages)
            ]
        else:
            items = paragraphs or ([text] if text else [])
            slides = [
                {"title": "Converted document", "bullets": items[index : index + 8]}
                for index in range(0, len(items), 8)
            ]
        if not slides:
            fail("unsupported", "source has no content for PPTX")
        pptx_write({"path": output_raw, "slides": slides}, root, True)
    elif target_format == "csv":
        if not tables:
            fail("unsupported", "source has no table for CSV")
        csv_write({"path": output_raw, "rows": tables[0]}, root, True)
    else:
        fail("unsupported", f"unsupported target format: {target_format}")

    return {
        "input": input_raw,
        "output": output_raw,
        "source_format": source_format,
        "target_format": target_format,
        "mode": "converted",
    }


def ocr_rapid(args: dict, root: Path, approved: bool) -> dict:
    """Run local OCR on a staging image and return lines with confidences."""
    raw = require_str(args, "path")
    path = safe_path(root, raw, must_exist=True)
    if not path.is_file():
        fail("invalid_input", f"not a regular file: {raw}")
    if path.suffix.lower() not in OCR_IMAGE_SUFFIXES:
        fail(
            "unsupported",
            "ocr.rapid accepts images only; render PDF pages first with pdf.render",
        )
    if path.stat().st_size > MAX_OCR_BYTES:
        fail("limit_exceeded", f"image is larger than {MAX_OCR_BYTES} bytes")
    try:
        from PIL import Image
    except Exception as exc:
        fail("unavailable", f"Pillow is not available: {exc}")
    with Image.open(path) as image:
        width, height = image.size
    if width <= 0 or height <= 0:
        fail("invalid_input", "image has no pixels")
    if max(width, height) > MAX_OCR_SIDE or width * height > MAX_OCR_PIXELS:
        fail("limit_exceeded", "image dimensions are too large for OCR")
    try:
        from rapidocr import RapidOCR
    except Exception as exc:
        fail("unavailable", f"RapidOCR is not available: {type(exc).__name__}: {exc}")
    try:
        result = RapidOCR()(str(path))
    except Exception as exc:
        fail("unsupported", f"OCR failed: {type(exc).__name__}: {exc}")
    texts = getattr(result, "txts", None)
    scores = getattr(result, "scores", None)
    boxes = getattr(result, "boxes", None)
    if texts is None:
        texts = ()
    if scores is None:
        scores = ()
    if boxes is None:
        boxes = ()
    lines = []
    for text, score, box in zip(texts, scores, boxes):
        points = []
        for point in box:
            points.append([round(float(point[0]), 2), round(float(point[1]), 2)])
        lines.append(
            {
                "text": str(text),
                "confidence": round(float(score), 4),
                "box": points,
            }
        )
    if len(lines) > 2000:
        fail("limit_exceeded", "OCR produced more than 2000 lines")
    mean_confidence = (
        round(sum(line["confidence"] for line in lines) / len(lines), 4)
        if lines
        else None
    )
    return {
        "path": raw,
        "width": width,
        "height": height,
        "text": "\n".join(line["text"] for line in lines),
        "lines": lines,
        "line_count": len(lines),
        "mean_confidence": mean_confidence,
    }


def archive_create(args: dict, root: Path, approved: bool) -> dict:
    """Create a zip inside staging from selected files/directories."""
    raw_output = require_str(args, "path")
    output = safe_path(root, raw_output)
    if output.suffix.lower() != ".zip":
        fail("unsupported", "archive.create output must end with .zip")
    check_overwrite(output, approved, "archive.create")
    raw_files = args.get("files", [])
    raw_directories = args.get("directories", [])
    if not isinstance(raw_files, list) or any(not isinstance(item, str) for item in raw_files):
        fail("invalid_input", "files must be a list of paths")
    if not isinstance(raw_directories, list) or any(
        not isinstance(item, str) for item in raw_directories
    ):
        fail("invalid_input", "directories must be a list of paths")
    if not raw_files and not raw_directories:
        fail("invalid_input", "archive.create needs files or directories")

    output_resolved = output.resolve()
    entries: list[tuple[Path, str]] = []
    seen: set[str] = set()
    total_bytes = 0

    def add(source: Path, raw: str) -> None:
        nonlocal total_bytes
        require_file(source, raw)
        if source.resolve() == output_resolved:
            return
        if len(entries) >= MAX_ARCHIVE_ENTRIES:
            fail("limit_exceeded", f"archive has more than {MAX_ARCHIVE_ENTRIES} files")
        size = source.stat().st_size
        if size > MAX_ARCHIVE_MEMBER_BYTES:
            fail("limit_exceeded", f"archive member is too large: {raw}")
        total_bytes += size
        if total_bytes > MAX_ARCHIVE_TOTAL_BYTES:
            fail("limit_exceeded", "archive uncompressed size limit exceeded")
        arcname = source.relative_to(root).as_posix()
        if arcname in seen:
            return
        seen.add(arcname)
        entries.append((source, arcname))

    for raw in raw_files:
        add(safe_path(root, raw, must_exist=True), raw)
    for raw in raw_directories:
        directory = safe_path(root, raw, must_exist=True)
        if directory.is_symlink():
            fail("invalid_path", f"symlink is not allowed: {raw}")
        if not directory.is_dir():
            fail("invalid_input", f"not a directory: {raw}")
        stack = [directory]
        while stack:
            current = stack.pop()
            for child in sorted(current.iterdir(), key=lambda item: item.name):
                if child.is_symlink():
                    fail("invalid_path", f"symlink is not allowed: {child}")
                if child.is_dir():
                    stack.append(child)
                elif child.is_file():
                    add(child, str(child.relative_to(root)))
                else:
                    fail("unsupported", f"unsupported archive entry: {child}")
    if not entries:
        fail("invalid_input", "archive.create found no files to add")

    ensure_parent(root, output)
    with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for source, arcname in entries:
            archive.write(source, arcname)
    return {
        "path": raw_output,
        "entries": len(entries),
        "bytes": output.stat().st_size,
    }


TOOLS = {
    "csv.read": csv_read,
    "csv.write": csv_write,
    "xlsx.read": xlsx_read,
    "xlsx.write": xlsx_write,
    "docx.read": docx_read,
    "docx.write": docx_write,
    "pptx.read": pptx_read,
    "pptx.write": pptx_write,
    "pdf.read": pdf_read,
    "pdf.write": pdf_write,
    "pdf.merge": pdf_merge,
    "pdf.render": pdf_render,
    "document.convert": document_convert,
    "ocr.rapid": ocr_rapid,
    "archive.create": archive_create,
}


def emit_error(kind: str, message: str) -> None:
    print(
        json.dumps(
            {"ok": False, "error": {"kind": kind, "message": message}},
            ensure_ascii=False,
        )
    )


def main() -> int:
    if len(sys.argv) != 4:
        emit_error("invalid_input", "usage: doc_tools.py TOOL ROOT APPROVED")
        return 2
    tool = sys.argv[1]
    root = Path(sys.argv[2]).resolve()
    approved = sys.argv[3] in ("1", "true", "True")
    if not root.is_dir():
        emit_error("invalid_path", f"root is not a directory: {root}")
        return 2
    try:
        raw = sys.stdin.read()
        args = json.loads(raw) if raw.strip() else {}
        if not isinstance(args, dict):
            fail("invalid_input", "arguments must be an object")
        handler = TOOLS.get(tool)
        if handler is None:
            fail("unsupported", f"unknown document tool: {tool}")
        result = handler(args, root, approved)
    except ToolFailure as exc:
        emit_error(exc.kind, exc.message)
        return 1
    except Exception as exc:  # dependency/parse failure should still be a JSON error
        emit_error("error", f"{type(exc).__name__}: {exc}")
        return 1
    print(json.dumps({"ok": True, "result": result}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
