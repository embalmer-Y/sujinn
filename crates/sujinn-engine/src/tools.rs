//! 固定工具：先实现文件类工具，全部限制在任务 staging 内。
//!
//! 约束来自 design-v2 §3.2/§4.3/§7：
//! - 不接受绝对路径、`..`、符号链接；
//! - 所有路径解析到 [Toolbox] 的 root 内；
//! - 创建新文件/复制到新路径不需要审批；覆盖、移动、删除必须显式审批；
//! - 大小、深度、条目数有上限。
//!
//! 文档/表格/OCR 工具通过 Python 子进程桥接；Web 工具走本地 allowlist 策略
//! （原生网络代理后续接入）。工具面统一为可测试、可供 MCP 适配层调用的
//! JSON 接口。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("approval required: {0}")]
    ApprovalRequired(&'static str),
    #[error("invalid tool input: {0}")]
    InvalidInput(String),
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    #[error("unsupported file type: {0}")]
    Unsupported(String),
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    #[error("tool unavailable: {0}")]
    Unavailable(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type ToolResult<T> = std::result::Result<T, ToolError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    Never,
    WhenOverwriting,
    Always,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ToolSpec {
    pub id: &'static str,
    pub description: &'static str,
    pub approval: ApprovalPolicy,
}

/// 已实现的固定工具。模板 allowlist 中尚未实现的文档/OCR/Web 工具不在其中。
pub const TOOL_SPECS: &[ToolSpec] = &[
    ToolSpec {
        id: "file.list",
        description: "列出 staging 内一个目录的条目",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "file.read",
        description: "读取 staging 内的 UTF-8 文本文件",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "file.write",
        description: "在 staging 内写入文本文件，可创建目录",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "file.copy",
        description: "复制 staging 内的普通文件",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "file.move",
        description: "移动/重命名 staging 内的普通文件",
        approval: ApprovalPolicy::Always,
    },
    ToolSpec {
        id: "file.delete",
        description: "删除 staging 内的普通文件",
        approval: ApprovalPolicy::Always,
    },
    ToolSpec {
        id: "file.hash",
        description: "计算 staging 内文件的 SHA-256",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "file.validate",
        description: "校验 staging 内路径参数并返回存在性/类型",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "file.dedupe",
        description: "递归查找 staging 内内容重复的普通文件（只读）",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "markdown.read",
        description: "读取 staging 内的 Markdown/文本文件",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "markdown.write",
        description: "在 staging 内写入 Markdown/文本文件",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "csv.read",
        description: "读取 staging 内的 UTF-8 CSV，返回表头和行",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "csv.write",
        description: "在 staging 内写入 CSV",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "xlsx.read",
        description: "读取 staging 内的 XLSX 表",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "xlsx.write",
        description: "在 staging 内写入 XLSX 表",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "docx.read",
        description: "读取 staging 内的 DOCX 段落和表格",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "docx.write",
        description: "在 staging 内写入 DOCX 段落和表格",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "pptx.read",
        description: "读取 staging 内的 PPTX 幻灯片文本",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "pptx.write",
        description: "在 staging 内写入简单 PPTX 幻灯片",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "pdf.read",
        description: "读取 staging 内 PDF 的页数与文本",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "pdf.write",
        description: "在 staging 内创建含中文的简单 PDF",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "pdf.merge",
        description: "合并 staging 内多个 PDF",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "pdf.render",
        description: "把 staging 内 PDF 渲染为 PNG/JPG",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "document.convert",
        description: "在 staging 内转换 PDF/DOCX/XLSX/PPTX/CSV/MD/TXT 文档",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "ocr.rapid",
        description: "用本地 OCR 识别 staging 内图片，返回文字、置信度和坐标",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "web.search",
        description: "通过配置的受控搜索端点检索网页，结果限于 allowlist 主机",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "web.fetch",
        description: "抓取 allowlist 主机上的 HTTPS 文本页面，返回提取后的正文",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "archive.create",
        description: "把 staging 内选定的文件/目录打成 ZIP 压缩包",
        approval: ApprovalPolicy::WhenOverwriting,
    },
];

/// 需要 Python 文档工具运行时的工具 id。
pub const PYTHON_TOOL_IDS: &[&str] = &[
    "csv.read",
    "csv.write",
    "xlsx.read",
    "xlsx.write",
    "docx.read",
    "docx.write",
    "pptx.read",
    "pptx.write",
    "pdf.read",
    "pdf.write",
    "pdf.merge",
    "pdf.render",
    "document.convert",
    "ocr.rapid",
    "archive.create",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolLimits {
    /// 单次文本读取上限。
    pub max_read_bytes: u64,
    /// 单文件/写入/复制/hash 上限。
    pub max_file_bytes: u64,
    /// list/dedupe 一次处理的目录条目上限。
    pub max_entries: usize,
    /// 路径/递归深度上限。
    pub max_depth: usize,
}

impl Default for ToolLimits {
    fn default() -> Self {
        Self {
            max_read_bytes: 10 * 1024 * 1024,
            max_file_bytes: 200 * 1024 * 1024,
            max_entries: 10_000,
            max_depth: 32,
        }
    }
}

/// 一个任务的 staging 文件工具面。
#[derive(Debug, Clone)]
pub struct Toolbox {
    root: PathBuf,
    limits: ToolLimits,
    python: Option<PythonRunner>,
    web: Option<crate::web::WebTools>,
}

#[derive(Debug, Deserialize)]
struct ListArgs {
    #[serde(default = "root_path")]
    path: String,
}

#[derive(Debug, Deserialize)]
struct DedupeArgs {
    #[serde(default = "root_path")]
    path: String,
}

#[derive(Debug, Deserialize)]
struct PathArgs {
    path: String,
}

#[derive(Debug, Deserialize)]
struct WriteArgs {
    path: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct CopyArgs {
    from: String,
    to: String,
}

#[derive(Debug, Deserialize)]
struct WebFetchArgs {
    url: String,
}

#[derive(Debug, Deserialize)]
struct WebSearchArgs {
    query: String,
    #[serde(default)]
    count: Option<usize>,
}

fn root_path() -> String {
    ".".to_string()
}

#[derive(Debug, Clone)]
struct PythonRunner {
    python: PathBuf,
    script: PathBuf,
}

#[derive(Debug, Deserialize)]
struct PythonEnvelope {
    ok: bool,
    #[serde(default)]
    result: Value,
    #[serde(default)]
    error: Option<PythonError>,
}

#[derive(Debug, Deserialize)]
struct PythonError {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    message: String,
}

impl PythonRunner {
    fn new(script: PathBuf) -> Self {
        Self {
            python: resolve_program("python3"),
            script,
        }
    }

    fn call(&self, tool: &str, root: &Path, args: Value, approved: bool) -> ToolResult<Value> {
        let input = serde_json::to_vec(&args)?;
        let mut command = Command::new(&self.python);
        command
            .arg(&self.script)
            .arg(tool)
            .arg(root)
            .arg(if approved { "1" } else { "0" })
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        command
            .env("LANG", "C.UTF-8")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONDONTWRITEBYTECODE", "1");
        let mut child = command.spawn().map_err(|error| {
            ToolError::Unavailable(format!("cannot start Python document tools: {error}"))
        })?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&input)?;
        }
        let output = child.wait_with_output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let envelope: PythonEnvelope = serde_json::from_str(stdout.trim()).map_err(|error| {
            let stderr = String::from_utf8_lossy(&output.stderr);
            ToolError::Unavailable(format!(
                "document tool returned invalid JSON ({error}); stderr: {}",
                stderr.trim()
            ))
        })?;
        if envelope.ok {
            return Ok(envelope.result);
        }
        let error = envelope.error.unwrap_or(PythonError {
            kind: "error".into(),
            message: "document tool failed without error details".into(),
        });
        Err(map_python_error(&error))
    }
}

fn map_python_error(error: &PythonError) -> ToolError {
    match error.kind.as_str() {
        "approval_required" => ToolError::ApprovalRequired("document tool"),
        "invalid_input" => ToolError::InvalidInput(error.message.clone()),
        "invalid_path" => ToolError::InvalidPath(error.message.clone()),
        "not_found" => ToolError::NotFound(error.message.clone()),
        "limit_exceeded" => ToolError::LimitExceeded(error.message.clone()),
        "unsupported" => ToolError::Unsupported(error.message.clone()),
        _ => ToolError::Unavailable(format!(
            "{}: {}",
            if error.kind.is_empty() {
                "document tool error"
            } else {
                error.kind.as_str()
            },
            error.message
        )),
    }
}

fn resolve_program(program: &str) -> PathBuf {
    if program.contains(std::path::MAIN_SEPARATOR) {
        return PathBuf::from(program);
    }
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            let candidate = directory.join(program);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from(program)
}

impl Toolbox {
    pub fn new(root: impl AsRef<Path>) -> ToolResult<Self> {
        let root = root.as_ref();
        fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err(ToolError::InvalidInput(format!(
                "tool root is not a directory: {}",
                root.display()
            )));
        }
        Ok(Self {
            root,
            limits: ToolLimits::default(),
            python: None,
            web: None,
        })
    }

    pub fn with_limits(mut self, limits: ToolLimits) -> Self {
        self.limits = limits;
        self
    }

    /// 配置 Python 文档工具脚本；未配置时文档工具返回不可用。
    pub fn with_python_tools(mut self, script: impl Into<PathBuf>) -> Self {
        self.python = Some(PythonRunner::new(script.into()));
        self
    }

    /// 配置受控 Web 访问；未调用时 web.fetch/web.search 不可用。
    pub fn with_web(mut self, config: crate::web::WebConfig) -> Self {
        self.web = Some(crate::web::WebTools::new(config));
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn call(&self, tool: &str, args: Value, approved: bool) -> ToolResult<Value> {
        match tool {
            "file.list" => {
                let args: ListArgs = serde_json::from_value(args)?;
                self.list(&args.path)
            }
            "file.read" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.read(&args.path)
            }
            "file.write" => {
                let args: WriteArgs = serde_json::from_value(args)?;
                self.write(&args.path, args.content.as_bytes(), approved)
            }
            "file.copy" => {
                let args: CopyArgs = serde_json::from_value(args)?;
                self.copy(&args.from, &args.to, approved)
            }
            "file.move" => {
                let args: CopyArgs = serde_json::from_value(args)?;
                self.move_file(&args.from, &args.to, approved)
            }
            "file.delete" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.delete(&args.path, approved)
            }
            "file.hash" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.hash(&args.path)
            }
            "file.validate" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.validate(&args.path)
            }
            "file.dedupe" => {
                let args: DedupeArgs = serde_json::from_value(args)?;
                self.dedupe(&args.path)
            }
            "markdown.read" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.read(&args.path)
            }
            "markdown.write" => {
                let args: WriteArgs = serde_json::from_value(args)?;
                self.write(&args.path, args.content.as_bytes(), approved)
            }
            "web.fetch" => {
                let args: WebFetchArgs = serde_json::from_value(args)?;
                self.web
                    .as_ref()
                    .ok_or_else(|| {
                        ToolError::Unavailable("web tools are not configured for this task".into())
                    })?
                    .fetch(&args.url)
            }
            "web.search" => {
                let args: WebSearchArgs = serde_json::from_value(args)?;
                self.web
                    .as_ref()
                    .ok_or_else(|| {
                        ToolError::Unavailable("web tools are not configured for this task".into())
                    })?
                    .search(&args.query, args.count)
            }
            other if PYTHON_TOOL_IDS.contains(&other) => {
                let runner = self.python.as_ref().ok_or_else(|| {
                    ToolError::Unavailable(format!(
                        "{other} requires the Python document tools runtime"
                    ))
                })?;
                runner.call(other, &self.root, args, approved)
            }
            other => Err(ToolError::UnknownTool(other.to_string())),
        }
    }

    /// 解析 staging 内相对路径；拒绝绝对路径、`..`、符号链接和过深路径。
    fn resolve(&self, raw: &str) -> ToolResult<PathBuf> {
        if raw.trim().is_empty() {
            return Err(ToolError::InvalidPath("path must not be empty".into()));
        }
        let path = Path::new(raw);
        if path.is_absolute() {
            return Err(ToolError::InvalidPath(format!(
                "absolute path is not allowed: {raw}"
            )));
        }
        let mut resolved = self.root.clone();
        let mut depth = 0usize;
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::Normal(part) => {
                    depth += 1;
                    if depth > self.limits.max_depth {
                        return Err(ToolError::LimitExceeded(format!(
                            "path depth exceeds {}",
                            self.limits.max_depth
                        )));
                    }
                    resolved.push(part);
                    match fs::symlink_metadata(&resolved) {
                        Ok(meta) if meta.file_type().is_symlink() => {
                            return Err(ToolError::InvalidPath(format!(
                                "symlink is not allowed: {}",
                                self.relative(&resolved)
                            )));
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(ToolError::InvalidPath(format!(
                        "path escapes task workspace: {raw}"
                    )));
                }
            }
        }
        Ok(resolved)
    }

    fn ensure_parent(&self, target: &Path) -> ToolResult<()> {
        let parent = target
            .parent()
            .ok_or_else(|| ToolError::InvalidInput("target has no parent".into()))?;
        if parent == self.root {
            return Ok(());
        }
        let relative = parent
            .strip_prefix(&self.root)
            .map_err(|_| ToolError::InvalidPath("target escapes task workspace".into()))?;
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(part) = component else {
                return Err(ToolError::InvalidPath(
                    "target parent contains non-normal component".into(),
                ));
            };
            current.push(part);
            match fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(ToolError::InvalidPath(format!(
                        "symlink is not allowed: {}",
                        self.relative(&current)
                    )));
                }
                Ok(meta) if !meta.is_dir() => {
                    return Err(ToolError::InvalidInput(format!(
                        "parent is not a directory: {}",
                        self.relative(&current)
                    )));
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir(&current)?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/")
    }

    fn list(&self, raw_path: &str) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_dir() {
            return Err(ToolError::InvalidInput(format!(
                "not a directory: {raw_path}"
            )));
        }
        let mut entries = Vec::new();
        for entry in fs::read_dir(&path)? {
            if entries.len() >= self.limits.max_entries {
                return Err(ToolError::LimitExceeded(format!(
                    "directory has more than {} entries",
                    self.limits.max_entries
                )));
            }
            let entry = entry?;
            let full = entry.path();
            let file_type = entry.file_type()?;
            let kind = if file_type.is_symlink() {
                "symlink"
            } else if file_type.is_dir() {
                "dir"
            } else {
                "file"
            };
            let bytes = if kind == "file" {
                Some(fs::symlink_metadata(&full)?.len())
            } else {
                None
            };
            entries.push(json!({
                "name": entry.file_name().to_string_lossy(),
                "path": self.relative(&full),
                "kind": kind,
                "bytes": bytes,
            }));
        }
        entries.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        Ok(json!({
            "path": self.relative(&path),
            "entries": entries,
        }))
    }

    fn read(&self, raw_path: &str) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "not a regular file: {raw_path}"
            )));
        }
        if meta.len() > self.limits.max_read_bytes {
            return Err(ToolError::LimitExceeded(format!(
                "file is {} bytes, max read is {}",
                meta.len(),
                self.limits.max_read_bytes
            )));
        }
        let bytes = fs::read(&path)?;
        let content = String::from_utf8(bytes).map_err(|_| {
            ToolError::Unsupported("file is not UTF-8 text; use a document tool".into())
        })?;
        let length = content.len();
        Ok(json!({
            "path": self.relative(&path),
            "bytes": length,
            "content": content,
        }))
    }

    fn write(&self, raw_path: &str, bytes: &[u8], approved: bool) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        if path == self.root {
            return Err(ToolError::InvalidPath("cannot write to root".into()));
        }
        if bytes.len() as u64 > self.limits.max_file_bytes {
            return Err(ToolError::LimitExceeded(format!(
                "write is {} bytes, max file is {}",
                bytes.len(),
                self.limits.max_file_bytes
            )));
        }
        let existing = fs::symlink_metadata(&path).ok();
        if let Some(meta) = &existing {
            if meta.file_type().is_symlink() {
                return Err(ToolError::InvalidPath(format!(
                    "symlink is not allowed: {raw_path}"
                )));
            }
            if meta.is_dir() {
                return Err(ToolError::InvalidInput(format!(
                    "target is a directory: {raw_path}"
                )));
            }
            if !approved {
                return Err(ToolError::ApprovalRequired("file.write"));
            }
        }
        self.ensure_parent(&path)?;
        fs::write(&path, bytes)?;
        Ok(json!({
            "path": self.relative(&path),
            "bytes": bytes.len(),
            "overwritten": existing.is_some(),
        }))
    }

    fn copy(&self, from_raw: &str, to_raw: &str, approved: bool) -> ToolResult<Value> {
        let from = self.resolve(from_raw)?;
        let to = self.resolve(to_raw)?;
        let from_meta = fs::symlink_metadata(&from)?;
        if !from_meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "source is not a regular file: {from_raw}"
            )));
        }
        if from_meta.len() > self.limits.max_file_bytes {
            return Err(ToolError::LimitExceeded(format!(
                "source is {} bytes, max file is {}",
                from_meta.len(),
                self.limits.max_file_bytes
            )));
        }
        let existing = fs::symlink_metadata(&to).ok();
        if let Some(meta) = &existing {
            if meta.file_type().is_symlink() {
                return Err(ToolError::InvalidPath(format!(
                    "symlink is not allowed: {to_raw}"
                )));
            }
            if meta.is_dir() {
                return Err(ToolError::InvalidInput(format!(
                    "target is a directory: {to_raw}"
                )));
            }
            if !approved {
                return Err(ToolError::ApprovalRequired("file.copy"));
            }
        }
        self.ensure_parent(&to)?;
        let bytes = fs::copy(&from, &to)?;
        Ok(json!({
            "from": self.relative(&from),
            "to": self.relative(&to),
            "bytes": bytes,
            "overwritten": existing.is_some(),
        }))
    }

    fn move_file(&self, from_raw: &str, to_raw: &str, approved: bool) -> ToolResult<Value> {
        if !approved {
            return Err(ToolError::ApprovalRequired("file.move"));
        }
        let from = self.resolve(from_raw)?;
        let to = self.resolve(to_raw)?;
        if from == self.root || to == self.root {
            return Err(ToolError::InvalidPath("cannot move root".into()));
        }
        let from_meta = fs::symlink_metadata(&from)?;
        if !from_meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "source is not a regular file: {from_raw}"
            )));
        }
        if let Ok(meta) = fs::symlink_metadata(&to)
            && meta.is_dir()
        {
            return Err(ToolError::InvalidInput(format!(
                "target is a directory: {to_raw}"
            )));
        }
        self.ensure_parent(&to)?;
        fs::rename(&from, &to)?;
        Ok(json!({
            "from": self.relative(&from),
            "to": self.relative(&to),
        }))
    }

    fn delete(&self, raw_path: &str, approved: bool) -> ToolResult<Value> {
        if !approved {
            return Err(ToolError::ApprovalRequired("file.delete"));
        }
        let path = self.resolve(raw_path)?;
        if path == self.root {
            return Err(ToolError::InvalidPath("cannot delete root".into()));
        }
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "only regular files can be deleted: {raw_path}"
            )));
        }
        fs::remove_file(&path)?;
        Ok(json!({
            "path": self.relative(&path),
            "deleted": true,
        }))
    }

    fn hash(&self, raw_path: &str) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "not a regular file: {raw_path}"
            )));
        }
        let sha256 = sha256_file(&path, self.limits.max_file_bytes)?;
        Ok(json!({
            "path": self.relative(&path),
            "sha256": sha256,
            "bytes": meta.len(),
        }))
    }

    fn validate(&self, raw_path: &str) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&path).ok();
        let (exists, kind, bytes) = match &meta {
            Some(meta) if meta.is_dir() => (true, "dir", None),
            Some(meta) if meta.is_file() => (true, "file", Some(meta.len())),
            Some(_) => (true, "other", None),
            None => (false, "missing", None),
        };
        Ok(json!({
            "path": self.relative(&path),
            "valid": true,
            "exists": exists,
            "kind": kind,
            "bytes": bytes,
        }))
    }

    fn dedupe(&self, raw_path: &str) -> ToolResult<Value> {
        let root = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&root)?;
        if !meta.is_dir() {
            return Err(ToolError::InvalidInput(format!(
                "not a directory: {raw_path}"
            )));
        }
        let mut scanned = 0usize;
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((directory, depth)) = stack.pop() {
            for entry in fs::read_dir(&directory)? {
                scanned += 1;
                if scanned > self.limits.max_entries {
                    return Err(ToolError::LimitExceeded(format!(
                        "directory tree has more than {} entries",
                        self.limits.max_entries
                    )));
                }
                let entry = entry?;
                let file_type = entry.file_type()?;
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    if depth + 1 > self.limits.max_depth {
                        return Err(ToolError::LimitExceeded(format!(
                            "directory depth exceeds {}",
                            self.limits.max_depth
                        )));
                    }
                    stack.push((entry.path(), depth + 1));
                } else if file_type.is_file() {
                    let path = entry.path();
                    let sha256 = sha256_file(&path, self.limits.max_file_bytes)?;
                    groups.entry(sha256).or_default().push(self.relative(&path));
                }
            }
        }
        let duplicates: Vec<Value> = groups
            .into_iter()
            .filter(|(_, files)| files.len() > 1)
            .map(|(sha256, files)| json!({"sha256": sha256, "files": files}))
            .collect();
        Ok(json!({
            "path": self.relative(&root),
            "scanned_files": scanned,
            "duplicates": duplicates,
        }))
    }
}

fn sha256_file(path: &Path, max_bytes: u64) -> ToolResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > max_bytes {
            return Err(ToolError::LimitExceeded(format!(
                "file exceeds max size {max_bytes}"
            )));
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(root: &Path) -> Toolbox {
        Toolbox::new(root).unwrap()
    }

    #[test]
    fn lists_reads_writes_hashes_and_copies() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());

        let written = toolbox
            .call(
                "file.write",
                json!({"path": "notes/a.txt", "content": "hello"}),
                false,
            )
            .unwrap();
        assert_eq!(written["bytes"], 5);
        assert_eq!(written["overwritten"], false);

        let read = toolbox
            .call("file.read", json!({"path": "notes/a.txt"}), false)
            .unwrap();
        assert_eq!(read["content"], "hello");

        let listed = toolbox
            .call("file.list", json!({"path": "notes"}), false)
            .unwrap();
        assert_eq!(listed["entries"].as_array().unwrap().len(), 1);
        assert_eq!(listed["entries"][0]["name"], "a.txt");

        let hash = toolbox
            .call("file.hash", json!({"path": "notes/a.txt"}), false)
            .unwrap();
        assert_eq!(hash["sha256"].as_str().unwrap().len(), 64);

        toolbox
            .call(
                "file.copy",
                json!({"from": "notes/a.txt", "to": "notes/b.txt"}),
                false,
            )
            .unwrap();
        let copied = toolbox
            .call("file.read", json!({"path": "notes/b.txt"}), false)
            .unwrap();
        assert_eq!(copied["content"], "hello");

        let validated = toolbox
            .call("file.validate", json!({"path": "notes/b.txt"}), false)
            .unwrap();
        assert_eq!(validated["valid"], true);
        assert_eq!(validated["kind"], "file");
    }

    #[test]
    fn overwrite_move_and_delete_need_approval() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        toolbox
            .call(
                "file.write",
                json!({"path": "a.txt", "content": "one"}),
                false,
            )
            .unwrap();
        let error = toolbox
            .call(
                "file.write",
                json!({"path": "a.txt", "content": "two"}),
                false,
            )
            .unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired("file.write")));

        toolbox
            .call(
                "file.write",
                json!({"path": "a.txt", "content": "two"}),
                true,
            )
            .unwrap();

        let error = toolbox
            .call("file.move", json!({"from": "a.txt", "to": "b.txt"}), false)
            .unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired("file.move")));
        toolbox
            .call("file.move", json!({"from": "a.txt", "to": "b.txt"}), true)
            .unwrap();

        let error = toolbox
            .call("file.delete", json!({"path": "b.txt"}), false)
            .unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired("file.delete")));
        toolbox
            .call("file.delete", json!({"path": "b.txt"}), true)
            .unwrap();
    }

    #[test]
    fn rejects_path_traversal_and_absolute_paths() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        for path in ["../outside.txt", "/etc/passwd", "a/../../outside.txt"] {
            let error = toolbox
                .call("file.read", json!({"path": path}), false)
                .unwrap_err();
            assert!(
                matches!(error, ToolError::InvalidPath(_)),
                "{path}: {error}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_components() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        toolbox
            .call(
                "file.write",
                json!({"path": "real.txt", "content": "x"}),
                false,
            )
            .unwrap();
        symlink(dir.path().join("real.txt"), dir.path().join("link.txt")).unwrap();
        let error = toolbox
            .call("file.read", json!({"path": "link.txt"}), false)
            .unwrap_err();
        assert!(matches!(error, ToolError::InvalidPath(_)));
        let listed = toolbox
            .call("file.list", json!({"path": "."}), false)
            .unwrap();
        assert!(
            listed["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["kind"] == "symlink")
        );
    }

    #[test]
    fn enforces_limits() {
        let dir = tempfile::tempdir().unwrap();
        let limits = ToolLimits {
            max_file_bytes: 4,
            max_read_bytes: 4,
            max_entries: 10,
            max_depth: 4,
        };
        let toolbox = tools(dir.path()).with_limits(limits);
        let error = toolbox
            .call(
                "file.write",
                json!({"path": "too-long.txt", "content": "12345"}),
                false,
            )
            .unwrap_err();
        assert!(matches!(error, ToolError::LimitExceeded(_)));
    }

    #[test]
    fn dedupe_finds_duplicate_content() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        for (path, content) in [
            ("a.txt", "same"),
            ("sub/b.txt", "same"),
            ("c.txt", "different"),
        ] {
            toolbox
                .call(
                    "file.write",
                    json!({"path": path, "content": content}),
                    false,
                )
                .unwrap();
        }
        let result = toolbox
            .call("file.dedupe", json!({"path": "."}), false)
            .unwrap();
        let duplicates = result["duplicates"].as_array().unwrap();
        assert_eq!(duplicates.len(), 1);
        assert_eq!(duplicates[0]["files"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn markdown_tools_use_text_semantics() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        toolbox
            .call(
                "markdown.write",
                json!({"path": "brief.md", "content": "# 标题"}),
                false,
            )
            .unwrap();
        let read = toolbox
            .call("markdown.read", json!({"path": "brief.md"}), false)
            .unwrap();
        assert_eq!(read["content"], "# 标题");
    }

    #[test]
    fn unknown_tool_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        let error = toolbox.call("shell", json!({}), false).unwrap_err();
        assert!(matches!(error, ToolError::UnknownTool(_)));
    }

    fn python_tools(root: &Path) -> Toolbox {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/python/doc_tools.py");
        Toolbox::new(root).unwrap().with_python_tools(script)
    }

    fn create_blank_pdf(root: &Path, name: &str, pages: usize) {
        let script = r#"
import sys
from pypdf import PdfWriter
writer = PdfWriter()
for _ in range(int(sys.argv[2])):
    writer.add_blank_page(width=200, height=200)
with open(sys.argv[1], "wb") as handle:
    writer.write(handle)
"#;
        let status = std::process::Command::new("python3")
            .arg("-c")
            .arg(script)
            .arg(root.join(name))
            .arg(pages.to_string())
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn csv_tools_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = python_tools(dir.path());
        let written = toolbox
            .call(
                "csv.write",
                json!({
                    "path": "orders.csv",
                    "header": ["name", "amount"],
                    "rows": [["A", 1], ["B", 2]]
                }),
                false,
            )
            .unwrap();
        assert_eq!(written["rows"], 2);

        let read = toolbox
            .call("csv.read", json!({"path": "orders.csv"}), false)
            .unwrap();
        assert_eq!(read["header"], json!(["name", "amount"]));
        assert_eq!(read["rows"], json!([["A", "1"], ["B", "2"]]));
    }

    #[test]
    fn xlsx_tools_roundtrip_and_require_overwrite_approval() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = python_tools(dir.path());
        let args = json!({
            "path": "book.xlsx",
            "sheets": [{
                "name": "Data",
                "rows": [["name", "amount"], ["A", 1], ["B", 2]]
            }]
        });
        toolbox.call("xlsx.write", args.clone(), false).unwrap();
        let read = toolbox
            .call(
                "xlsx.read",
                json!({"path": "book.xlsx", "sheet": "Data"}),
                false,
            )
            .unwrap();
        assert_eq!(read["sheets"][0]["name"], "Data");
        assert_eq!(read["sheets"][0]["rows"][1][1], 1);

        let error = toolbox.call("xlsx.write", args, false).unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired(_)));
    }

    #[test]
    fn docx_and_pptx_tools_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = python_tools(dir.path());
        toolbox
            .call(
                "docx.write",
                json!({
                    "path": "note.docx",
                    "title": "标题",
                    "paragraphs": ["第一段"],
                    "tables": [[["A", "B"], ["1", "2"]]]
                }),
                false,
            )
            .unwrap();
        let docx = toolbox
            .call("docx.read", json!({"path": "note.docx"}), false)
            .unwrap();
        assert!(
            docx["paragraphs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|text| text == "第一段")
        );
        assert_eq!(docx["tables"][0][1][0], "1");

        toolbox
            .call(
                "pptx.write",
                json!({
                    "path": "deck.pptx",
                    "slides": [{"title": "标题", "bullets": ["一", "二"]}]
                }),
                false,
            )
            .unwrap();
        let pptx = toolbox
            .call("pptx.read", json!({"path": "deck.pptx"}), false)
            .unwrap();
        assert_eq!(pptx["slide_count"], 1);
        let texts = pptx["slides"][0]["texts"].as_array().unwrap();
        assert!(
            texts
                .iter()
                .any(|text| text.as_str().unwrap_or("").contains("一"))
        );
        assert!(
            texts
                .iter()
                .any(|text| text.as_str().unwrap_or("").contains("二"))
        );
    }

    #[test]
    fn pdf_read_merge_and_render() {
        let dir = tempfile::tempdir().unwrap();
        create_blank_pdf(dir.path(), "a.pdf", 2);
        create_blank_pdf(dir.path(), "b.pdf", 1);
        let toolbox = python_tools(dir.path());

        let read = toolbox
            .call("pdf.read", json!({"path": "a.pdf"}), false)
            .unwrap();
        assert_eq!(read["page_count"], 2);

        let merged = toolbox
            .call(
                "pdf.merge",
                json!({"inputs": ["a.pdf", "b.pdf"], "output": "merged.pdf"}),
                false,
            )
            .unwrap();
        assert_eq!(merged["page_count"], 3);

        let rendered = toolbox
            .call(
                "pdf.render",
                json!({"path": "a.pdf", "output_dir": "pages"}),
                false,
            )
            .unwrap();
        assert_eq!(rendered["page_count"], 2);
        assert_eq!(rendered["files"].as_array().unwrap().len(), 2);
        assert!(dir.path().join("pages/page-0001.png").is_file());
    }

    #[test]
    fn pdf_write_supports_chinese_text() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = python_tools(dir.path());
        let args = json!({
            "path": "report.pdf",
            "pages": ["票据归档报告", "第二页"]
        });
        let written = toolbox.call("pdf.write", args.clone(), false).unwrap();
        assert_eq!(written["input_pages"], 2);
        assert_eq!(written["page_count"], 2);

        let read = toolbox
            .call("pdf.read", json!({"path": "report.pdf"}), false)
            .unwrap();
        assert_eq!(read["page_count"], 2);
        let text = read["pages"][0]["text"].as_str().unwrap();
        assert!(text.contains("票据归档"));

        let error = toolbox.call("pdf.write", args, false).unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired(_)));
    }

    #[test]
    fn document_convert_handles_text_and_table_formats() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = python_tools(dir.path());

        toolbox
            .call(
                "docx.write",
                json!({
                    "path": "note.docx",
                    "paragraphs": ["票据归档说明"]
                }),
                false,
            )
            .unwrap();
        toolbox
            .call(
                "document.convert",
                json!({"input": "note.docx", "output": "note.pdf"}),
                false,
            )
            .unwrap();
        let pdf = toolbox
            .call("pdf.read", json!({"path": "note.pdf"}), false)
            .unwrap();
        assert!(pdf["pages"][0]["text"].as_str().unwrap().contains("票据"));

        toolbox
            .call(
                "xlsx.write",
                json!({
                    "path": "book.xlsx",
                    "sheets": [{
                        "name": "Orders",
                        "rows": [["name", "amount"], ["A", 1], ["B", 2]]
                    }]
                }),
                false,
            )
            .unwrap();
        toolbox
            .call(
                "document.convert",
                json!({"input": "book.xlsx", "output": "orders.csv"}),
                false,
            )
            .unwrap();
        let csv = toolbox
            .call("csv.read", json!({"path": "orders.csv"}), false)
            .unwrap();
        assert_eq!(csv["rows"][1], json!(["B", "2"]));

        toolbox
            .call(
                "document.convert",
                json!({"input": "orders.csv", "output": "roundtrip.xlsx"}),
                false,
            )
            .unwrap();
        let xlsx = toolbox
            .call("xlsx.read", json!({"path": "roundtrip.xlsx"}), false)
            .unwrap();
        assert_eq!(xlsx["sheets"][0]["rows"][0][0], "name");
    }

    #[test]
    fn python_tools_are_unavailable_without_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        let error = toolbox
            .call("csv.read", json!({"path": "orders.csv"}), false)
            .unwrap_err();
        assert!(matches!(error, ToolError::Unavailable(_)));
    }

    #[test]
    fn ocr_rapid_reads_a_chinese_receipt_image() {
        let dir = tempfile::tempdir().unwrap();
        let font = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/fonts/NotoSansSC.ttf");
        let script = r#"
import sys
from PIL import Image, ImageDraw, ImageFont
font = ImageFont.truetype(sys.argv[2], 36)
image = Image.new("RGB", (640, 240), "white")
draw = ImageDraw.Draw(image)
draw.text((30, 40), "票据", fill="black", font=font)
draw.text((30, 110), "商户: 北京地铁", fill="black", font=font)
draw.text((30, 170), "金额: 6 CNY", fill="black", font=font)
image.save(sys.argv[1])
"#;
        let status = Command::new("python3")
            .arg("-c")
            .arg(script)
            .arg(dir.path().join("receipt.png"))
            .arg(&font)
            .status()
            .unwrap();
        assert!(status.success());

        let toolbox = python_tools(dir.path());
        let result = toolbox
            .call("ocr.rapid", json!({"path": "receipt.png"}), false)
            .unwrap();
        let text = result["text"].as_str().unwrap();
        assert!(text.contains("北京地铁"), "{text}");
        assert!(text.contains("6"), "{text}");
        assert!(result["line_count"].as_u64().unwrap() >= 2);
        assert!(result["mean_confidence"].as_f64().unwrap() > 0.5);
    }

    #[test]
    fn archive_create_bundles_files_and_requires_overwrite_approval() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = python_tools(dir.path());
        toolbox
            .call(
                "file.write",
                json!({"path": "a.txt", "content": "A"}),
                false,
            )
            .unwrap();
        toolbox
            .call(
                "file.write",
                json!({"path": "dir/b.txt", "content": "B"}),
                false,
            )
            .unwrap();
        let result = toolbox
            .call(
                "archive.create",
                json!({
                    "path": "bundle.zip",
                    "files": ["a.txt"],
                    "directories": ["dir"]
                }),
                false,
            )
            .unwrap();
        assert_eq!(result["entries"], 2);
        assert!(result["bytes"].as_u64().unwrap() > 0);

        let script = r#"
import json, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as archive:
    print(json.dumps(sorted(archive.namelist())))
"#;
        let output = Command::new("python3")
            .arg("-c")
            .arg(script)
            .arg(dir.path().join("bundle.zip"))
            .output()
            .unwrap();
        assert!(output.status.success());
        let names: Vec<String> = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(names, vec!["a.txt".to_string(), "dir/b.txt".to_string()]);

        let error = toolbox
            .call(
                "archive.create",
                json!({"path": "bundle.zip", "files": ["a.txt"]}),
                false,
            )
            .unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired(_)));
    }
}
