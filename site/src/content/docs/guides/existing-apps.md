---
title: Moving an existing app
description: Hand an app that already runs on your server over to Funade without losing data.
---

If your app already runs on the server with Docker Compose, you can hand it over to Funade. Your data stays, but a few things work differently, and the first deploy has a short downtime. Every deploy after that is zero-downtime.

If the app doesn't run in containers yet (for example under pm2 or systemd), put it in a container first. The [framework guides](/apps/frameworks/) have starter files.

## What changes under Funade

Read these before you start. Each one can surprise you on the first deploy.

| What | Before | Under Funade |
| --- | --- | --- |
| Compose project | Usually your folder name, like `shop` | `<app>-<stage>`, like `shop-prod`. A top-level `name:` in `compose.yaml` is ignored. |
| Named volumes | `shop_pgdata` | `shop-prod_pgdata`, a new and **empty** volume, unless you pin the name (step 2). |
| Bind mounts with relative paths | `./uploads` sits in your app folder | Resolves inside Funade's copy of your repo. Use an absolute path, like `/srv/shop/uploads`. |
| Environment variables | A `.env` file next to `compose.yaml` | `/var/lib/funade/<app>/<stage>/env` on the server. Your old `.env` is not read. |
| Ports 80 and 443 | Your own proxy (Nginx, Caddy, Traefik) or the app itself | Funade's Caddy container, `funade-caddy`. Anything else on these ports has to stop. |
| Published `ports` on web services | Reachable on the host | Removed. Caddy routes to the service instead. |

Funade can't share ports 80 and 443 with another proxy yet. If your proxy also serves other sites, move those into your `Caddyfile` too, or keep them off this server for now.

## 1. Take stock

On the server, find the running project, its volumes and what holds ports 80 and 443:

```sh
docker compose ls
docker volume ls
sudo ss -ltnp 'sport = :80 or sport = :443'
```

Note the project name (say `shop`) and every volume that holds data (say `shop_pgdata`).

## 2. Prepare your repository

Add a `healthcheck` to each web service and a `Caddyfile`, as in [Getting started](/guides/getting-started/#2-add-a-compose-file-and-caddyfile-to-your-app). If you had an Nginx or Caddy config, carry its domains over to the `Caddyfile`.

Then pin each data volume to the name it has today, so Funade reuses it instead of creating an empty one:

```yaml
volumes:
  pgdata:
    name: shop_pgdata
```

Commit and push these changes to wherever you keep your code.

## 3. Move your environment variables

Copy your old `.env` to where Funade reads it. Use your app and stage names in the path:

```sh
sudo mkdir -p /var/lib/funade/shop/prod
sudo install -m 600 /path/to/old/.env /var/lib/funade/shop/prod/env
```

## 4. Stop the old app

Your downtime starts here. Stop the old project and your old proxy, if you had one:

```sh
docker compose -p shop down
sudo systemctl stop nginx
sudo systemctl disable nginx
```

:::caution
Never add `-v` to `docker compose down` here. It deletes the volumes that hold your data.
:::

Stopping first matters for data, not just ports: two databases must never run on the same volume at once.

## 5. Install Funade and deploy

Now that ports 80 and 443 are free, follow [Getting started](/guides/getting-started/) from step 1. `funade init` starts Caddy, and your first push deploys the app.

Watch it go live:

```sh
funade status
```

Your downtime ends when `live` shows your commit.

## If the first deploy fails

Your old app's files are untouched, so you can go back while you fix the problem. On the server, stop what Funade started, then start the old project again from its folder:

```sh
sudo systemctl stop funade
docker compose -p shop-prod down
docker stop funade-caddy
cd /path/to/old/app && docker compose up -d
```

Read [When a deploy fails](/guides/failures/) to find the cause, then repeat steps 4 and 5. `sudo systemctl start funade` brings the background service back.
