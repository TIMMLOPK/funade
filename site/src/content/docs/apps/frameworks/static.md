---
title: Vite & static sites
description: Deploy static sites and SPAs built with Vite, React, Vue or Astro.
---

`funade add static` writes a `Dockerfile` and `compose.yaml` for this stack into your repository ([the item](/r/static.json)). They are a starting point you own: edit them like any other file. Then run `funade add proxy --domain <your domain>` for the `Caddyfile`. The recipe below explains each piece.

Build your static bundle in a multi-stage `Dockerfile` and serve it with a lightweight web server like Caddy or Nginx.

**`Dockerfile`**
```dockerfile
FROM node:22-alpine AS build
WORKDIR /app
COPY package*.json ./
RUN npm ci
COPY . .
RUN npm run build

FROM caddy:2-alpine
COPY --from=build /app/dist /srv
RUN printf ':80 {\n  root * /srv\n  try_files {path} /index.html\n  file_server\n}\n' > /etc/caddy/Caddyfile
```

**`compose.yaml`**
```yaml
services:
  web:
    build: .
    expose:
      - "80"
    healthcheck:
      test: ["CMD", "wget", "-qO-", "http://localhost:80/"]
      interval: 5s
      timeout: 3s
      retries: 3
```

**`Caddyfile`**
```txt
example.com {
    import funade/web.caddy
}
```
