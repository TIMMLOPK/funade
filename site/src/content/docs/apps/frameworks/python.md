---
title: Python + Postgres
description: Deploy FastAPI or Django with Postgres and a migration step.
---

`funade add python` writes a `Dockerfile` and `compose.yaml` for this stack into your repository ([the item](/r/python.json)). They are a starting point you own: edit them like any other file. Then run `funade add proxy --domain <your domain>` for the `Caddyfile`. The recipe below explains each piece.

Includes a Postgres database with persistent storage and a migration job that runs before the web server starts.

**`compose.yaml`**
```yaml
services:
  db:
    image: postgres:16-alpine
    environment:
      POSTGRES_DB: app
      POSTGRES_USER: app
      POSTGRES_PASSWORD: ${POSTGRES_PASSWORD}
    volumes:
      - pgdata:/var/lib/postgresql/data
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U app"]
      interval: 5s
      timeout: 3s
      retries: 5

  migrate:
    build: .
    command: ["alembic", "upgrade", "head"] # or ["python", "manage.py", "migrate"]
    environment:
      DATABASE_URL: postgresql://app:${POSTGRES_PASSWORD}@db:5432/app
    depends_on:
      db:
        condition: service_healthy

  web:
    build: .
    expose:
      - "8000"
    environment:
      DATABASE_URL: postgresql://app:${POSTGRES_PASSWORD}@db:5432/app
    depends_on:
      migrate:
        condition: service_completed_successfully
    healthcheck:
      test: ["CMD", "python", "-c", "import urllib.request; urllib.request.urlopen('http://localhost:8000/health')"]
      interval: 5s
      timeout: 3s
      retries: 3

volumes:
  pgdata:
```

**`Caddyfile`**
```txt
api.example.com {
    import funade/web.caddy
}
```
