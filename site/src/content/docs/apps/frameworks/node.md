---
title: Next.js & Node.js
description: Deploy Next.js, Remix, Nuxt, Astro SSR, Express or Hono with Funade.
---

`funade add node` writes a `Dockerfile` and `compose.yaml` for this stack into your repository ([the item](/r/node.json)). They are a starting point you own: edit them like any other file. Then run `funade add proxy --domain <your domain>` for the `Caddyfile`. The recipe below explains each piece.

Works for Next.js (standalone output), Remix, Nuxt, Astro SSR, Express, or Hono.

**`compose.yaml`**
```yaml
services:
  web:
    build: .
    expose:
      - "3000"
    environment:
      NODE_ENV: production
      DATABASE_URL: ${DATABASE_URL}
    healthcheck:
      test: ["CMD", "node", "-e", "fetch('http://localhost:3000/api/health').then(r => process.exit(r.ok ? 0 : 1)).catch(() => process.exit(1))"]
      interval: 5s
      timeout: 3s
      retries: 3
```

**`Caddyfile`**
```txt
app.example.com {
    encode gzip zstd
    import funade/web.caddy
}
```

> **Next.js tip:** Set `output: 'standalone'` in `next.config.mjs` to keep your Docker image small and fast to build, and bind to `HOSTNAME=0.0.0.0`.
