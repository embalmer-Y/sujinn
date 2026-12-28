# 固定 Web 工具（R0 本地策略）

状态（2026-12-28）：`web.fetch` / `web.search` 已在 `sujinn-engine` 和
`sujinn-tools-mcp` 中实现，但还没有接入 Android 原生受控网络代理和审计。
当前实现是 guest 内的本地策略层，不能替代 design-v2 §3.2/§5.2 要求的
原生域名 allowlist 代理；它只作为 R0 固定工具和测试基线。

## 开关与配置

- `Toolbox::with_web(WebConfig)` 才启用这两个工具；默认不配置，调用返回
  `tool unavailable: web tools are not configured for this task`。
- `WebConfig::new(allow_hosts)`：主机名/IP allowlist，匹配本身和任意子域名。
- `WebConfig::with_search(endpoint, api_key_env)`：搜索端点必须在 allowlist 内；
  不配置时 `web.search` 不可用。
- MCP 服务器参数：
  - `--web-allow-host <host>`（可重复）；
  - `--web-search-url <url>`；
  - `--web-search-key-env <ENV>`（搜索 API key 的环境变量名，可为空）。
- `sujinn-eval run` 对应参数：`--web-allow-host`、`--web-search-url`、
  `--web-search-key-env`，会记录在 `meta.json.web` 并透传给 Worker 的 MCP。

## 本地策略

- 只允许 HTTPS 默认端口（443）；拒绝带用户名/密码的 URL。
- `web.fetch` 手工处理重定向（最多 3 跳），每一跳重新检查 allowlist、
  scheme、端口并解析地址；拒绝非公网地址（私网、回环、链路本地、未指定、
  组播、文档地址）。
- 响应大小默认上限 1 MB，文本截断到 50,000 字符；返回 `truncated` 标记。
- 只接受文本类 content type；HTML 去掉脚本/样式/注释后提取正文和 title；
  不执行 JavaScript，不保留 cookie/登录态。
- `web.search` POST `{"query": "...", "count": N}` 到受控端点，期望返回
  `{"results":[{"title","url","snippet"}]}`；结果 URL 也会过滤到 allowlist。
- 网络请求在独立操作系统线程中创建 blocking `reqwest` client，避免在
  Tokio 运行时里创建 blocking 运行时；超时默认 20 秒。

## 尚未完成

- Android 原生网络代理、域名 allowlist、审计日志和用户确认；这是公开版
  的前置条件，当前本地策略只覆盖固定工具调用。
- 浏览器式渲染、登录态、正则提取、PDF/二进制下载；这些不在 R0 Web 工具范围。
- 搜索 provider 的选定和合规审核；默认没有内置外网搜索服务。
- `web.fetch` 当前每次调用新建 TLS client，后续应改为原生代理连接复用。
