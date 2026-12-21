---
title: Funade vs plain Docker Compose
description: What Funade adds on top of running docker compose up on your server yourself.
---

Funade doesn't replace Docker Compose; it runs it for you. Your `compose.yaml` is the same file in both cases. The difference is what happens between `git push` and your new version serving users.

**In short:** with plain Docker Compose, a deploy is "SSH in, pull, `docker compose up -d --build`, and hope." Funade turns that into a `git push` that builds, health-checks, switches traffic with no downtime, and rolls back on its own if something breaks.

## At a glance

| | Plain Docker Compose | Funade |
| --- | --- | --- |
| **How you deploy** | SSH in, `git pull`, `docker compose up -d --build` (or a script or CI job that does it) | `git push` to your server |
| **Config** | `compose.yaml` | The same `compose.yaml`, plus a short `Caddyfile` |
| **Downtime during deploy** | The old container stops before the new one is ready | None for web services: the new container starts next to the old one |
| **Broken build or crash on start** | Your app can be left down until you fix it | The live version is never touched |
| **Health checks** | Reported by `docker ps`, but nothing waits on them before swapping | Traffic only moves once the new container is healthy |
| **Rollback** | Check out an old commit and rebuild | Automatic for 5 minutes after going live, or `funade rollback` to any earlier release that passed |
| **HTTPS and routing** | Set up a reverse proxy and certificates yourself | Caddy is set up for you, with automatic certificates |
| **Release history** | Whatever you remember or log yourself | Every deployed commit, with its outcome and logs, even after cleanup |
| **Staging** | A second copy of the project, by hand | Add a [stage](/guides/concepts/#a-few-words-youll-see) that tracks another branch |
| **Output for scripts and agents** | Mixed human-readable text | Plain sentences, or JSON with `--json`, with suggested next steps |

## What actually changes in a deploy

When you run `docker compose up -d --build` on a changed service, Compose stops the running container and starts a new one in its place. Between the two, requests fail. If the new image crashes on boot, or starts but returns errors, your app stays broken until you notice.

Funade splits the work so a bad release can't take you down:

1. **Build** the images for the new commit. A failed build stops here; the live app keeps running.
2. **Start** the new web containers next to the live ones.
3. **Wait** for each new container to pass its Docker `healthcheck`. If it doesn't, Funade removes it and stops.
4. **Switch** Caddy over to the new containers without dropping connections.
5. **Keep watching** for 5 minutes with the old containers still running, and switch back automatically if the new ones turn unhealthy.

Databases, services with volumes, and background workers can't safely run two copies, so Funade updates those in place the way Compose would. Migrations run as one-off jobs before the new release starts. See [Which services get zero downtime](/guides/concepts/#which-services-get-zero-downtime).

## What stays the same

- **Your `compose.yaml`.** No new manifest format. Ports, volumes, networks, `depends_on`, and environment variables work as written. See [compose.yaml](/apps/docker/).
- **Your local workflow.** Keep running `docker compose up` on your laptop. Funade strips host-published `ports` and `container_name` only on the server, while two copies run side by side.
- **Your way out.** If you stop using Funade, the same files still work with plain `docker compose up`.

## What you need to add

- A `healthcheck` on each web service, so Funade knows when the new version is ready.
- A `Caddyfile` that imports `funade/<service>.caddy` for each service that should get web traffic. See [Domains and HTTPS](/apps/caddy/).
- A one-time `funade init <app> --server <address>`. See [Getting started](/guides/getting-started/).

## When plain Docker Compose is enough

- It's a personal project and a few seconds of downtime on deploy doesn't matter.
- You deploy rarely and are happy to SSH in and watch it come up.
- The app has no web traffic at all, like a single bot or worker. Funade still helps here with `git push` deploys and release history, but there's no traffic to switch.
- You already have a reverse proxy, a CI pipeline, and a rollback process you trust.

If any of those stop being true, moving to Funade doesn't mean rewriting anything: add the health checks and a `Caddyfile`, and push.
