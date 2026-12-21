---
title: Funade vs Coolify
description: How Funade compares to Coolify, a self-hosted platform with a web dashboard.
---

Coolify and Funade both let you host apps on your own server with `git push` deploys and automatic HTTPS. Coolify is a full self-hosted platform with a dashboard; Funade is a small CLI and background service that does one job: deploy a Compose app safely.

**In short:** pick Coolify if you want a web UI to manage many apps, databases, and servers. Pick Funade if you want deploys driven by your repo and your `compose.yaml`, with zero-downtime switches and automatic rollback for Compose apps.

## At a glance

| | Coolify | Funade |
| --- | --- | --- |
| **How you use it** | Web dashboard, plus an API and CLI | A command-line tool that answers in plain sentences (or JSON), plus a background service |
| **What it runs on your server** | The Coolify app, its database, and a proxy, alongside your apps | One binary, a systemd service, and Caddy |
| **Build options** | Nixpacks, Dockerfile, Docker image, or Docker Compose | Docker Compose |
| **Zero-downtime for Compose apps** | No: rolling updates only apply to single-container apps | Yes: web services start alongside the live ones and switch once healthy |
| **After going live** | For single-container apps, the old container is removed once the new one is healthy | Old containers stay up for 5 minutes and traffic switches back automatically if the new ones turn unhealthy |
| **Where config lives** | Mostly in the dashboard's database | In your repo (`compose.yaml`, `Caddyfile`) and one JSON file on the server |
| **Databases** | One-click databases with scheduled backups | Any database you define in `compose.yaml`; backups are up to you |
| **Preview deploys** | Per pull request | One live deploy per configured [stage](/guides/concepts/#a-few-words-youll-see) |
| **Servers** | Manage many servers from one dashboard | One server per app |
| **Proxy** | Traefik or Caddy | Caddy |
| **Maturity** | Widely used | Early development |

## Choose Coolify if

- You want a **dashboard** to see and manage everything, and to share with people who don't use a terminal.
- You host **many apps or servers** and want them in one place.
- You want **one-click databases, backups, and preview deploys** without setting them up yourself.
- Your app doesn't have a `Dockerfile` yet and you want **Nixpacks** to build it.

## Choose Funade if

- Your app is a **Docker Compose app** and you want it deployed **without downtime**. Coolify runs `docker compose up` for Compose apps, which replaces containers in place.
- You want **automatic rollback after going live**, not only a gate before it.
- You want **everything in your repo**. There's no dashboard state to back up or click through; the same files run with plain `docker compose up` if you stop using Funade.
- You want **less running on the server**. Funade adds one binary and Caddy, leaving the server's CPU and memory for your app.
- You want **an AI agent or script to drive deploys**. Every command can answer in JSON with `--json`, including the next commands to run. See [Using an AI agent](/guides/agents/).

## Moving from Coolify

If you deployed with Coolify's Docker Compose build option, your `compose.yaml` mostly carries over:

- **Health checks:** make sure every web service has a Docker `healthcheck`. See [compose.yaml](/apps/docker/#add-a-health-check).
- **Domains:** replace the domains you set in the dashboard with a `Caddyfile` that imports `funade/<service>.caddy`. See [Domains and HTTPS](/apps/caddy/).
- **Environment variables:** move them from the dashboard into the server's environment, and list each one under `environment:` for the service that reads it.
- **Coolify-only variables:** replace magic variables like `SERVICE_FQDN_*` or `SERVICE_PASSWORD_*` with your own values.
