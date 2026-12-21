---
title: Funade vs Kamal
description: How Funade compares to Kamal for zero-downtime Docker deploys to your own servers.
---

Kamal and Funade both deploy Docker containers to servers you own, both wait for a health check before switching traffic, and neither needs Kubernetes. They differ in where a deploy starts and what describes your app.

**In short:** Kamal runs from your laptop or CI, builds an image, pushes it to a registry, and rolls it out over SSH to one or many servers, described in its own `config/deploy.yml`. Funade runs on the server, takes a `git push`, and deploys your existing `compose.yaml` on that one machine.

## At a glance

| | Kamal | Funade |
| --- | --- | --- |
| **Where a deploy starts** | `kamal deploy` on your machine or in CI, over SSH | `git push` to the server; it deploys itself |
| **App definition** | `config/deploy.yml`, plus "accessories" for databases and other services | Your existing `compose.yaml` and a `Caddyfile` |
| **Image flow** | Build, push to a container registry, servers pull | Built on the server from the pushed commit; no registry |
| **Servers** | One or many, with roles (web, jobs, and so on) | One server per app |
| **Proxy** | kamal-proxy, with automatic HTTPS | Caddy, with automatic HTTPS and your own directives |
| **Health gate** | Waits for an HTTP health path (`/up` by default) | Waits for each service's Docker `healthcheck` |
| **After going live** | Old container stops once the new one is healthy | Old containers keep running for 5 minutes; traffic switches back automatically if the new ones turn unhealthy |
| **Rollback** | `kamal rollback <version>`, while the old image is still in the registry | `funade rollback` to any earlier release that passed |
| **Migrations** | Usually a hook or a command you run as part of the deploy | A one-off Compose service the web service waits on |
| **Output** | Human-readable logs | Plain sentences, or JSON with `--json`, with suggested next steps |
| **Maturity** | Production-ready, used at 37signals | Early development |

## Choose Kamal if

- You run **more than one server**, or want web and job servers split by role.
- You already **build images in CI** and push to a registry, and want deploys to start from there.
- You want **one config for every environment**, deployed from wherever you are.
- You need something **production-ready today**.

## Choose Funade if

- Your app is **already a `compose.yaml`** and you don't want to describe it again in a second format.
- You'd rather **not run a container registry**. Funade builds on the server from the commit you pushed.
- You want deploys to **happen on push**, with no SSH keys or deploy tooling on each laptop or CI runner.
- You want a **safety net after going live**, not just before: Funade watches the new release for 5 minutes and switches back on its own if it breaks.
- You want **an AI agent or script to drive deploys**. Every command can answer in JSON with `--json`, including the next commands to run. See [Using an AI agent](/guides/agents/).

## Moving from Kamal

- **Services:** turn your Kamal service and each accessory into a service in `compose.yaml`. Accessories like Postgres or Redis become in-place services with a volume. See [compose.yaml](/apps/docker/).
- **Health check:** move the health path into a Docker `healthcheck` on the web service, for example `curl -f http://localhost:3000/up`.
- **Proxy:** replace the `proxy` host settings with a `Caddyfile` block that imports `funade/web.caddy`. See [Domains and HTTPS](/apps/caddy/).
- **Secrets:** values from `.kamal/secrets` become environment variables on the server, listed under `environment:` for the service that reads them.
