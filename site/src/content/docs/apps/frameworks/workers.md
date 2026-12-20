---
title: Workers & bots
description: Deploy queue consumers, chat bots and cron jobs that have no HTTP endpoint.
---

For apps with no HTTP endpoint, like a queue consumer or a Discord or Telegram bot, leave out the `Caddyfile`. Funade builds and restarts the container in place whenever you push.

**`compose.yaml`**
```yaml
services:
  worker:
    build: .
    restart: unless-stopped
    environment:
      BOT_TOKEN: ${BOT_TOKEN}
```
