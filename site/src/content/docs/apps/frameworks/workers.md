---
title: Workers & bots
description: Deploy queue consumers, chat bots and cron jobs that have no HTTP endpoint.
---

`funade add worker` writes a `compose.yaml` for this stack into your repository ([the item](/r/worker.json)). They are a starting point you own: edit them like any other file. The recipe below explains each piece.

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
