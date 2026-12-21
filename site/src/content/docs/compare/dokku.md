---
title: Funade vs Dokku
description: How Funade compares to Dokku, the Heroku-style git push platform for your own server.
---

Dokku and Funade are the closest relatives here: both turn a Linux server into a place you `git push` to, both deploy without downtime once a health check passes, and both have no dashboard. The difference is how they see your app.

**In short:** Dokku is a Heroku-style platform. It builds one app from buildpacks or a `Dockerfile`, runs its process types from a `Procfile`, and adds databases through plugins. Funade deploys a Docker Compose app as you've written it, every service included.

## At a glance

| | Dokku | Funade |
| --- | --- | --- |
| **Deploy** | `git push dokku main` | `git push` to the server |
| **App definition** | Buildpacks or a `Dockerfile`, with a `Procfile` for process types and `app.json` for health checks | Your existing `compose.yaml` and a `Caddyfile` |
| **Multi-service apps** | One app per repo; databases and caches through plugins, linked to the app | All services in one `compose.yaml`: web, workers, databases, migrations |
| **Configuration** | `dokku` commands on the server (`config:set`, `domains:add`, plugins) | Files in your repo, plus one JSON file on the server |
| **Proxy** | nginx by default, with other proxies available | Caddy, with your own directives |
| **HTTPS** | Let's Encrypt plugin | Automatic, through Caddy |
| **Health gate** | Health checks in `app.json`, or a default wait after start | Each service's Docker `healthcheck` |
| **After going live** | Old containers stop once the new ones pass | Old containers stay up for 5 minutes and traffic switches back automatically if the new ones turn unhealthy |
| **Rollback** | Redeploy an earlier commit or image | `funade rollback` to any earlier release that passed |
| **Output** | Human-readable text | Plain sentences, or JSON with `--json`, with suggested next steps |
| **Maturity** | Over ten years old, with a large plugin ecosystem | Early development |

## Choose Dokku if

- You like the **Heroku model**: push code, let buildpacks figure out how to build it, scale process types.
- You want **databases as plugins** you create and link with a command, with built-in backup commands.
- You want a **mature, well-documented** tool with lots of plugins today.

## Choose Funade if

- Your app is **already a `compose.yaml`**, or has several services that belong together. Funade deploys all of them from one file instead of splitting them into apps and plugins.
- You want your **setup in the repo**, not in commands someone ran on the server. Domains live in the `Caddyfile`, services in `compose.yaml`.
- You want the **same files locally and in production**: `docker compose up` on your laptop runs the same stack.
- You want **automatic rollback after going live**, not only a check before it.
- You want **an AI agent or script to drive deploys**. Every command can answer in JSON with `--json`, including the next commands to run. See [Using an AI agent](/guides/agents/).

## Moving from Dokku

- **Build:** if you use buildpacks, add a `Dockerfile`. The [framework guides](/apps/frameworks/) have starters for common stacks.
- **Processes:** turn each `Procfile` entry into a service in `compose.yaml`. Workers that don't take web traffic are updated in place.
- **Databases:** replace each plugin service with a Compose service and a volume, and move your data across with a dump and restore.
- **Health checks:** move `app.json` checks into a Docker `healthcheck` on each web service. See [compose.yaml](/apps/docker/#add-a-health-check).
- **Domains and config:** turn `domains:add` into `Caddyfile` blocks, and `config:set` values into server environment variables listed under `environment:`.
