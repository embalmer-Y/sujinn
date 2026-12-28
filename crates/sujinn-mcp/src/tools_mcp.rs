//! sujinn 固定工具 MCP 服务器（stdio）。
//!
//! 把 [Toolbox] 暴露成受限的 MCP 工具面给 DSH Worker 使用。所有路径都在
//! `--root` 指定的任务 staging 内；默认不允许覆盖/移动/删除，除非显式传入
//! `--allow-destructive`（引擎审批系统以后会替换这个开发期开关）。

use std::path::PathBuf;
use std::sync::Arc;

use clap::Parser;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{ErrorData, JsonObject, ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde_json::{Value, json};
use sujinn_engine::{Toolbox, WebConfig};

#[derive(Debug, Parser)]
#[command(name = "sujinn-tools-mcp", version, about = "sujinn 固定工具 MCP")]
struct Cli {
    /// 任务 staging 根目录
    #[arg(long)]
    root: PathBuf,
    /// Python 文档工具脚本（省略则文档工具不可用）
    #[arg(long)]
    python_tools: Option<PathBuf>,
    /// 允许 destructive 操作（开发/评测用；生产由 engine 审批替代）
    #[arg(long, default_value_t = false)]
    allow_destructive: bool,
    /// Web allowlist 主机/域名（可重复）；不传时 web.fetch/web.search 不可用
    #[arg(long = "web-allow-host")]
    web_allow_hosts: Vec<String>,
    /// 受控搜索端点（需在 allowlist 内；省略则只启用 web.fetch）
    #[arg(long)]
    web_search_url: Option<String>,
    /// 保存搜索 API key 的环境变量名
    #[arg(long)]
    web_search_key_env: Option<String>,
}

#[derive(Clone)]
struct FixedTools {
    toolbox: Arc<Toolbox>,
    allow_destructive: bool,
}

fn tool_error(message: impl Into<String>) -> ErrorData {
    ErrorData::internal_error(message.into(), None)
}

fn schema(value: Value) -> Arc<JsonObject> {
    Arc::new(serde_json::from_value(value).expect("tool input schema must be a JSON object"))
}

fn optional_path_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {"path": {"type": "string", "description": "staging 内相对路径，默认 ."}}
    }))
}

fn path_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {"path": {"type": "string", "description": "staging 内相对路径"}},
        "required": ["path"]
    }))
}

fn write_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "content": {"type": "string"}
        },
        "required": ["path", "content"]
    }))
}

fn copy_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "from": {"type": "string"},
            "to": {"type": "string"}
        },
        "required": ["from", "to"]
    }))
}

fn csv_read_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "has_header": {"type": "boolean"}
        },
        "required": ["path"]
    }))
}

fn csv_write_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "header": {"type": "array"},
            "rows": {"type": "array", "items": {"type": "array"}}
        },
        "required": ["path", "rows"]
    }))
}

fn xlsx_read_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "sheet": {"type": "string"}
        },
        "required": ["path"]
    }))
}

fn xlsx_write_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "sheets": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {"name": {"type": "string"}, "rows": {"type": "array"}}
                }
            }
        },
        "required": ["path", "sheets"]
    }))
}

fn docx_write_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "title": {"type": "string"},
            "paragraphs": {"type": "array", "items": {"type": "string"}},
            "tables": {"type": "array"}
        },
        "required": ["path"]
    }))
}

fn pptx_write_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "slides": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "title": {"type": "string"},
                        "bullets": {"type": "array", "items": {"type": "string"}}
                    }
                }
            }
        },
        "required": ["path", "slides"]
    }))
}

fn pdf_write_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "pages": {"type": "array", "items": {"type": "string"}}
        },
        "required": ["path", "pages"]
    }))
}

fn pdf_merge_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "inputs": {"type": "array", "items": {"type": "string"}},
            "output": {"type": "string"}
        },
        "required": ["inputs", "output"]
    }))
}

fn pdf_render_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "output_dir": {"type": "string"},
            "format": {"type": "string", "enum": ["png", "jpg"]},
            "scale": {"type": "number"}
        },
        "required": ["path", "output_dir"]
    }))
}

fn web_fetch_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {"url": {"type": "string", "description": "allowlist 内的 HTTPS URL"}},
        "required": ["url"]
    }))
}

fn web_search_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "query": {"type": "string"},
            "count": {"type": "integer", "minimum": 1, "maximum": 10}
        },
        "required": ["query"]
    }))
}

fn archive_create_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "path": {"type": "string", "description": "输出 .zip 的 staging 内相对路径"},
            "files": {"type": "array", "items": {"type": "string"}},
            "directories": {"type": "array", "items": {"type": "string"}}
        },
        "required": ["path"]
    }))
}

fn convert_schema() -> Arc<JsonObject> {
    schema(json!({
        "type": "object",
        "properties": {
            "input": {"type": "string"},
            "output": {"type": "string"}
        },
        "required": ["input", "output"]
    }))
}

impl FixedTools {
    async fn call_toolbox(&self, id: &str, args: Value) -> Result<Json<Value>, ErrorData> {
        self.toolbox
            .call(id, args, self.allow_destructive)
            .map(Json)
            .map_err(|error| tool_error(error.to_string()))
    }
}

#[tool_router]
impl FixedTools {
    #[tool(
        name = "file_list",
        description = "列出 staging 内的目录条目。参数：{\"path\":\".\"}。",
        input_schema = optional_path_schema()
    )]
    async fn file_list(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("file.list", args).await
    }

    #[tool(
        name = "file_read",
        description = "读取 staging 内的 UTF-8 文本文件。参数：{\"path\":\"...\"}。",
        input_schema = path_schema()
    )]
    async fn file_read(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("file.read", args).await
    }

    #[tool(
        name = "file_write",
        description = "在 staging 内写入文本文件。参数：{\"path\":\"...\",\"content\":\"...\"}。覆盖已有文件需要审批。",
        input_schema = write_schema()
    )]
    async fn file_write(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("file.write", args).await
    }

    #[tool(
        name = "file_copy",
        description = "复制 staging 内普通文件。参数：{\"from\":\"...\",\"to\":\"...\"}。",
        input_schema = copy_schema()
    )]
    async fn file_copy(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("file.copy", args).await
    }

    #[tool(
        name = "file_move",
        description = "移动/重命名 staging 内普通文件；需要审批。参数：{\"from\":\"...\",\"to\":\"...\"}。",
        input_schema = copy_schema()
    )]
    async fn file_move(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("file.move", args).await
    }

    #[tool(
        name = "file_delete",
        description = "删除 staging 内普通文件；需要审批。参数：{\"path\":\"...\"}。",
        input_schema = path_schema()
    )]
    async fn file_delete(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("file.delete", args).await
    }

    #[tool(
        name = "file_hash",
        description = "计算 staging 内文件的 SHA-256。参数：{\"path\":\"...\"}。",
        input_schema = path_schema()
    )]
    async fn file_hash(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("file.hash", args).await
    }

    #[tool(
        name = "file_validate",
        description = "校验 staging 内路径参数。参数：{\"path\":\"...\"}。",
        input_schema = path_schema()
    )]
    async fn file_validate(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("file.validate", args).await
    }

    #[tool(
        name = "file_dedupe",
        description = "在 staging 内递归找出重复文件（只读）。参数：{\"path\":\".\"}。",
        input_schema = optional_path_schema()
    )]
    async fn file_dedupe(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("file.dedupe", args).await
    }

    #[tool(
        name = "markdown_read",
        description = "读取 staging 内 Markdown/文本文件。参数：{\"path\":\"...\"}。",
        input_schema = path_schema()
    )]
    async fn markdown_read(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("markdown.read", args).await
    }

    #[tool(
        name = "markdown_write",
        description = "写入 staging 内 Markdown/文本文件。参数：{\"path\":\"...\",\"content\":\"...\"}。",
        input_schema = write_schema()
    )]
    async fn markdown_write(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("markdown.write", args).await
    }

    #[tool(
        name = "csv_read",
        description = "读取 CSV。参数：{\"path\":\"...\",\"has_header\":true}。",
        input_schema = csv_read_schema()
    )]
    async fn csv_read(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("csv.read", args).await
    }

    #[tool(
        name = "csv_write",
        description = "写入 CSV。参数：{\"path\":\"...\",\"header\":[...],\"rows\":[[...]]}。",
        input_schema = csv_write_schema()
    )]
    async fn csv_write(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("csv.write", args).await
    }

    #[tool(
        name = "xlsx_read",
        description = "读取 XLSX 表格。参数：{\"path\":\"...\",\"sheet\":\"可选\"}。",
        input_schema = xlsx_read_schema()
    )]
    async fn xlsx_read(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("xlsx.read", args).await
    }

    #[tool(
        name = "xlsx_write",
        description = "写入 XLSX 表格。参数：{\"path\":\"...\",\"sheets\":[{\"name\":\"...\",\"rows\":[[...]]}]}。",
        input_schema = xlsx_write_schema()
    )]
    async fn xlsx_write(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("xlsx.write", args).await
    }

    #[tool(
        name = "docx_read",
        description = "读取 DOCX 段落和表格。参数：{\"path\":\"...\"}。",
        input_schema = path_schema()
    )]
    async fn docx_read(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("docx.read", args).await
    }

    #[tool(
        name = "docx_write",
        description = "写入 DOCX。参数：{\"path\":\"...\",\"title\":\"...\",\"paragraphs\":[...],\"tables\":[[[...]]]}。",
        input_schema = docx_write_schema()
    )]
    async fn docx_write(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("docx.write", args).await
    }

    #[tool(
        name = "pptx_read",
        description = "读取 PPTX 幻灯片文本。参数：{\"path\":\"...\"}。",
        input_schema = path_schema()
    )]
    async fn pptx_read(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("pptx.read", args).await
    }

    #[tool(
        name = "pptx_write",
        description = "写入简单 PPTX。参数：{\"path\":\"...\",\"slides\":[{\"title\":\"...\",\"bullets\":[...]}]}。",
        input_schema = pptx_write_schema()
    )]
    async fn pptx_write(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("pptx.write", args).await
    }

    #[tool(
        name = "pdf_read",
        description = "读取 PDF 页数和文本。参数：{\"path\":\"...\"}。",
        input_schema = path_schema()
    )]
    async fn pdf_read(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("pdf.read", args).await
    }

    #[tool(
        name = "pdf_write",
        description = "写入中文 PDF。参数：{\"path\":\"...\",\"pages\":[\"第一页\",\"第二页\"]}。",
        input_schema = pdf_write_schema()
    )]
    async fn pdf_write(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("pdf.write", args).await
    }

    #[tool(
        name = "pdf_merge",
        description = "合并 PDF。参数：{\"inputs\":[\"a.pdf\",\"b.pdf\"],\"output\":\"merged.pdf\"}。",
        input_schema = pdf_merge_schema()
    )]
    async fn pdf_merge(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("pdf.merge", args).await
    }

    #[tool(
        name = "pdf_render",
        description = "把 PDF 渲染为 PNG/JPG。参数：{\"path\":\"...\",\"output_dir\":\"...\",\"format\":\"png\",\"scale\":2.0}。",
        input_schema = pdf_render_schema()
    )]
    async fn pdf_render(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("pdf.render", args).await
    }

    #[tool(
        name = "document_convert",
        description = "转换文档格式。参数：{\"input\":\"a.docx\",\"output\":\"a.pdf\"}；复杂版式/公式会丢失。",
        input_schema = convert_schema()
    )]
    async fn document_convert(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("document.convert", args).await
    }

    #[tool(
        name = "ocr_rapid",
        description = "用本地 OCR 识别图片文字。参数：{\"path\":\"receipt.png\"}。返回 text、lines、置信度；不确定的值应标注。",
        input_schema = path_schema()
    )]
    async fn ocr_rapid(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("ocr.rapid", args).await
    }

    #[tool(
        name = "web_fetch",
        description = "抓取 allowlist 内的 HTTPS 页面并返回正文。参数：{\"url\":\"https://...\"}。",
        input_schema = web_fetch_schema()
    )]
    async fn web_fetch(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("web.fetch", args).await
    }

    #[tool(
        name = "web_search",
        description = "用受控端点检索网页。参数：{\"query\":\"...\",\"count\":5}。",
        input_schema = web_search_schema()
    )]
    async fn web_search(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("web.search", args).await
    }

    #[tool(
        name = "archive_create",
        description = "创建 ZIP 压缩包。参数：{\"path\":\"bundle.zip\",\"files\":[\"a.pdf\"],\"directories\":[\"archive\"]}。",
        input_schema = archive_create_schema()
    )]
    async fn archive_create(
        &self,
        Parameters(args): Parameters<Value>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call_toolbox("archive.create", args).await
    }
}

#[tool_handler]
impl ServerHandler for FixedTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(
                "sujinn 固定工具：路径相对任务 staging，没有 shell；危险操作需要审批。",
            )
            .with_server_info(rmcp::model::Implementation::new(
                "sujinn-tools-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mut toolbox = Toolbox::new(&cli.root)?;
    if let Some(script) = cli.python_tools {
        toolbox = toolbox.with_python_tools(script);
    }
    if !cli.web_allow_hosts.is_empty() || cli.web_search_url.is_some() {
        let mut config = WebConfig::new(cli.web_allow_hosts)?;
        if let Some(endpoint) = cli.web_search_url {
            config = config.with_search(&endpoint, cli.web_search_key_env.as_deref())?;
        }
        toolbox = toolbox.with_web(config);
    }
    let server = FixedTools {
        toolbox: Arc::new(toolbox),
        allow_destructive: cli.allow_destructive,
    };
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_cover_the_fixed_surface() {
        let router = FixedTools::tool_router();
        let names: Vec<String> = router
            .list_all()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect();
        for expected in [
            "file_list",
            "file_read",
            "file_write",
            "file_copy",
            "file_move",
            "file_delete",
            "file_hash",
            "file_validate",
            "file_dedupe",
            "markdown_read",
            "markdown_write",
            "csv_read",
            "csv_write",
            "xlsx_read",
            "xlsx_write",
            "docx_read",
            "docx_write",
            "pptx_read",
            "pptx_write",
            "pdf_read",
            "pdf_write",
            "pdf_merge",
            "pdf_render",
            "document_convert",
            "ocr_rapid",
            "web_fetch",
            "web_search",
            "archive_create",
        ] {
            assert!(
                names.iter().any(|name| name == expected),
                "missing {expected}"
            );
        }
    }

    #[tokio::test]
    async fn fixed_tools_call_file_write_and_read() {
        let dir = tempfile::tempdir().unwrap();
        let server = FixedTools {
            toolbox: Arc::new(Toolbox::new(dir.path()).unwrap()),
            allow_destructive: false,
        };
        let written = server
            .call_toolbox("file.write", json!({"path": "a.txt", "content": "hello"}))
            .await
            .unwrap();
        assert_eq!(written.0["bytes"], 5);
        let read = server
            .call_toolbox("file.read", json!({"path": "a.txt"}))
            .await
            .unwrap();
        assert_eq!(read.0["content"], "hello");
    }
}
