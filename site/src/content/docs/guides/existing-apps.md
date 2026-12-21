---
title: Move an existing app
description: Hand over an app that already runs on your server with Docker Compose, without losing data.
---

If your app already runs on the server with Docker Compose, you can hand it over to Funade and keep all your data. The first deploy needs a few minutes of downtime while you stop the old app and start the new one. Every deploy after that has none.

If your app doesn't run in Docker yet (say it runs under pm2 or as a systemd service), put it in a container first. The [starter files](/apps/frameworks/) are a good place to begin.

## What will be different

Funade runs your `compose.yaml` slightly differently from how you've been running it by hand. Each of these can catch you out on the first deploy, so it's worth reading them before you start.

| | How it is now | How it is with Funade |
| --- | --- | --- |
| **Project name** | Usually your folder name, like `shop` | `<app>-<stage>`, like `shop-prod`. A `name:` line at the top of `compose.yaml` is ignored. |
| **Named volumes** | `shop_pgdata` | `shop-prod_pgdata`, which is a new, **empty** volume, unless you pin the old name (step 2 below). |
| **Relative bind mounts** | `./uploads` is in your app's folder | It points inside Funade's own copy of your code instead. Use a full path like `/srv/shop/uploads`. |
| **Environment variables** | A `.env` file next to `compose.yaml` | `/var/lib/funade/<app>/<stage>/env` on the server. Your old `.env` isn't read. |
| **Ports 80 and 443** | Your own Nginx, Caddy or Traefik, or the app itself | Funade's Caddy container, `funade-caddy`. Anything else using these ports has to stop. |
| **`ports:` on web services** | Reachable from outside | Removed. Caddy sends traffic to the service instead. |

Funade can't share ports 80 and 443 with another web server yet. If your current one also serves other sites, either move them into your `Caddyfile` too, or keep them on a different server for now.

## 1. Look at what's running

On the server, find the running project, its volumes, and whatever is using ports 80 and 443:

```sh
docker compose ls
docker volume ls
sudo ss -ltnp 'sport = :80 or sport = :443'
```

Write down the project name (say `shop`) and each volume that holds data (say `shop_pgdata`).

## 2. Prepare your repository

Add a `healthcheck` to each web service and add a `Caddyfile`, as described in [Getting started](/guides/getting-started/#the-two-files-funade-needs). If you had an Nginx or Caddy config, copy its domains across into the `Caddyfile`.

Then pin each data volume to the name it has today. This makes Funade reuse your existing data instead of creating a new, empty volume:

```yaml
volumes:
  pgdata:
    name: shop_pgdata
```

Commit and push these changes to wherever you normally keep your code.

## 3. Move your environment variables

Copy your old `.env` file to where Funade looks for it, using your own app and stage names in the path:

```sh
sudo mkdir -p /var/lib/funade/shop/prod
sudo install -m 600 /path/to/old/.env /var/lib/funade/shop/prod/env
```

## 4. Stop the old app

This is where your downtime starts. Stop the old project, and your old web server if you had one:

```sh
docker compose -p shop down
sudo systemctl stop nginx
sudo systemctl disable nginx
```

:::caution
Don't add `-v` to `docker compose down`. It deletes the volumes your data is in.
:::

Stopping the old app first isn't only about freeing the ports. Two databases must never run on the same volume at the same time, or the data can be damaged.

## 5. Set up Funade and deploy

With ports 80 and 443 free, follow [Getting started](/guides/getting-started/) from the beginning. `funade init` starts Caddy, and your first push deploys the app. Keep an eye on it with:

```sh
funade status
```

Your downtime is over once `live` shows your commit.

## If the first deploy fails

Your old app's files haven't been touched, so you can bring it back while you work out what went wrong. On the server, stop what Funade started and start the old project again from its folder:

```sh
sudo systemctl stop funade
docker compose -p shop-prod down
docker stop funade-caddy
cd /path/to/old/app && docker compose up -d
```

[When a deploy fails](/guides/failures/) will help you find the cause. Once it's fixed, repeat steps 4 and 5. `sudo systemctl start funade` turns the background service back on.
