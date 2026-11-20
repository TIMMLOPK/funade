---
title: Getting started
description: Install Funade on your server and write its config file.
---

Funade runs on the server that hosts your app. It needs Docker with Compose, a git repository that holds the commits to deploy, and a Caddy container to route traffic.

## Install

From a checkout of the Funade repository:

```sh
cargo install --path .
```

## Configure

On the server, write `/etc/funade/config.json`, or point `FUNADE_CONFIG` at another path:

```json
{
  "app": "shop",
  "repo": "/srv/git/shop.git",
  "proxy": {"dir": "/etc/funade/proxy", "container": "funade-caddy"},
  "stages": {"prod": {"branch": "main"}}
}
```

Each stage deploys the head of its branch. See [Configuration](/reference/configuration/) for every field.

## Prepare your app

- Your repository has a Compose file that describes its services.
- A service takes traffic only if the repository's `Caddyfile` imports `funade/<service>.caddy`.
- Give each such service a `healthcheck` in the Compose file. Without one, Funade can only check that it stays up.

## Check before you deploy

```sh
funade plan
```

`plan` prints the exact changes a deploy would make and changes nothing. When it looks right, [deploy](/guides/deploying/).
