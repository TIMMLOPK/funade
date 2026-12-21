---
title: compose.yaml
description: How Funade reads your compose.yaml, including ports, health checks, databases, migrations and environment variables.
---

Funade uses your `compose.yaml` as it is. There's no new file format to learn, and the same file keeps working with plain `docker compose up` on your laptop. This page covers the few things Funade cares about.

## Say which port your web service listens on

Caddy needs to know which port to send visitors to. Use `expose` (or `ports`) on each web service:

```yaml
services:
  web:
    build: .
    expose:
      - "3000"
```

If you keep `ports: ["3000:3000"]` for local development, that's fine. On the server, Funade removes `ports` and `container_name` from web services, because the old and new copies run side by side during a deploy and would otherwise clash.

## Add a health check

Give every web service a `healthcheck`. It's how Funade knows the new version is really ready before sending visitors to it:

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

Without one, Funade can only tell that the container didn't crash. It can't tell whether your app finished starting up, or whether it's answering every request with an error.

:::tip
If your image doesn't have `curl`, use `wget -qO- http://localhost:3000/health`, or a one-liner in your app's language, like `node -e` or `python -c`.
:::

## Databases, volumes and workers

Some services must never run as two copies at once. Funade spots them and restarts them in place instead:

- services with a writable volume, like Postgres, Redis, or a folder of uploads,
- services that use `volumes_from` or `network_mode`,
- workers and anything else that isn't in your `Caddyfile`.

When one of these changes, it restarts briefly, the same as with plain Docker Compose. One rule follows from this: a service that restarts in place can't `depends_on` a web service, because web services are swapped separately.

## Database migrations

Make your migration a normal service, and have your web service wait for it to finish with `condition: service_completed_successfully`. Funade runs it to the end before starting the new version:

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

During a deploy the old and new versions both use the same database for a short while, and a rollback doesn't undo a migration. So make each change one the old version can live with: add new columns before your code reads them, and remove old ones in a later deploy.

## Networks and environment variables

**Networks.** Your own networks work as written. Funade also connects each web service to a network called `funade-edge` so Caddy can reach it, so don't create a network with that name yourself.
**Environment variables.** Put your secrets and settings in `/var/lib/funade/<app>/<stage>/env` on the server. `${NAME}` in `compose.yaml` is filled in from there. Remember to list each variable under `environment:` (or use `env_file:`) for the service that needs it.
