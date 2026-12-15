# NovaDesk 服务端 Docker Compose 部署

包含 `signal`（设备租约与会话撮合）和 `relay`（转发与凭证校验）两个独立容器。

## 启动与验证

```bash
cp .env.example .env
docker compose up -d --build
docker compose ps
```

默认暴露端口：

- `signal`: `http://127.0.0.1:18081`（`/healthz`, `/readyz`, `/info`）
- `relay`: `http://127.0.0.1:18082`（`/healthz`, `/readyz`, `/info`）

## 停止与清理

```bash
docker compose down -v
```
