# 部署

## systemd

1. 构建并安装二进制和前端：

   ```bash
   cargo build --release
   sudo install -Dm755 target/release/sujinnd target/release/sujinn target/release/sujinn-mcp /usr/local/bin/
   sudo mkdir -p /srv/sujinn/web /var/lib/sujinn
   sudo cp -r web/dist/. /srv/sujinn/web/
   sudo useradd --system --home /var/lib/sujinn --shell /usr/sbin/nologin sujinn || true
   sudo chown -R sujinn:sujinn /var/lib/sujinn
   ```

2. 安装单元：

   ```bash
   sudo install -Dm644 deploy/sujinnd.service /etc/systemd/system/sujinnd.service
   sudo systemctl daemon-reload
   sudo systemctl enable --now sujinnd
   sudo journalctl -u sujinnd -f
   ```

3. 远程访问优先用内网/Tailscale 或 Caddy/Nginx 做 TLS 反代，保持 `--bind 127.0.0.1`。
   DSH 的模型密钥放服务器上的 `~/.dsh` Models 页，或用 `sujinnd secret set DEEPSEEK_API_KEY` 保存；
   后者只在启动 worker/Lead 子进程时注入，不进入 sujinnd 自己的环境。

## Docker

```bash
docker build -t sujinn .
docker run -d --name sujinn -p 127.0.0.1:8787:8787 -v sujinn-data:/data sujinn
```

镜像里有 `sujinnd`、`sujinn`、`sujinn-mcp`、git 和 Web 前端；**不含 DSH**。
需要 Agent 后端时把 DSH 装进镜像（或挂载），并设置 `--lead dsh`；没有 DSH 时服务端会退回 stub。
容器里沙箱可能不可用；当前版本没有检测沙箱端口，写 worker 的权限仍由 DSH 的 `workspace-write`/
`read-only` 决定，部署到真实环境前请确认 DSH 的沙箱行为。

配置项在 `$SUJINN_HOME` 的数据库里，启动后可以用：

```bash
sujinn settings list
sujinn settings set approval.policy auto
sujinn settings set server.public_url https://sujinn.example.com
```

`server.bind` / `server.port` / `server.public_url` / `server.allowed_origins` / `lead.backend` 在启动时读取；
修改这些项后重启服务。其余审批、预算、限制、记忆设置立即生效。
