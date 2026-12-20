---
title: Docker Compose
description: How Funade builds, health-checks, and runs your compose.yaml services.
---

Funade uses your existing `compose.yaml` directly—there is no proprietary manifest format to learn. Here is how Funade handles ports, health checks, databases, migrations, and environment variables.

## Exposing a web service's port

For any service routed through Caddy, declare the container port using either `expose` or `ports`:

```yaml
services:
  web:
    build: .
    expose:
      - "3000"
```

If you keep `ports: ["3000:3000"]` for local development, that works too. When Funade runs two copies of `web` side by side during a deploy, it automatically strips host-published `ports` and `container_name` so the old and new containers don't collide.

## Health checks

Add a `healthcheck` to every web service so Funade knows when the new container is actually ready to serve requests:

```yaml
services:
  web:
    build: .
    expose:
      - "3000"
    healthcheck:
      test: ["CMD", "curl", "-f", "http://localhost:3000/health"]
      interval: 5s
      timeout: 3s
      retries: 3
      start_period: 10s
```

Without a `healthcheck`, Funade can only verify that the container didn't crash on startup—it can't tell whether your app finished booting or is returning 500s.

> **Tip:** If your base image doesn't include `curl`, use `wget -qO- http://localhost:3000/health` or a tiny script in your app's runtime (like `node -e` or `python -c`).

## Databases, volumes, and workers

Funade automatically detects services that shouldn't run two copies at once and updates them in place:

- Services with a writable `volumes` mount (like Postgres, Redis, or file uploads)
- Services using `volumes_from` or `network_mode`
- Background workers or non-HTTP services not imported in your `Caddyfile`

When an in-place service changes, Funade restarts it briefly. Keep in mind that an in-place service cannot `depends_on` a web service (since web services are swapped on a separate zero-downtime schedule).

## Running database migrations (one-off jobs)

Define migrations as a regular Compose service and have your web service wait for it using `condition: service_completed_successfully`:

```yaml
services:
  db:
    image: postgres:16
    volumes:
      - pgdata:/var/lib/postgresql/data
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U postgres"]
      interval: 5s
      timeout: 3s
      retries: 5

  migrate:
    build: .
    command: ["npm", "run", "db:migrate"]
    depends_on:
      db:
        condition: service_healthy

  web:
    build: .
    expose:
      - "3000"
    depends_on:
      migrate:
        condition: service_completed_successfully
```

Because both the old and new versions of `web` run against the same database during a deploy (and rollbacks don't undo migrations), keep schema changes backward-compatible: add new columns before your code reads them, and remove old columns in a later deploy.

## Networks and environment variables

- **Networks:** Your own Compose networks work as written. Funade attaches Caddy-routed services to the shared `funade-edge` network automatically—don't declare a network named `funade-edge` yourself.
- **Environment variables:** `${NAME}` placeholders in `compose.yaml` are resolved from your server's environment. Make sure any new variable is listed under `environment:` (or `env_file:`) for the service that reads it.
