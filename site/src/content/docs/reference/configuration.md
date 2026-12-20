---
title: Configuration
description: Settings available in /etc/funade/config.json.
---

Funade reads its settings from `/etc/funade/config.json` (or the path in `FUNADE_CONFIG`). `funade init` creates this file for you. If you edit it later—for example, to add a `staging` environment or adjust timeouts—restart the background service with `systemctl restart funade`.

```json
{
  "app": "shop",
  "repo": "/srv/git/shop.git",
  "remote": "origin",
  "proxy": {
    "dir": "/etc/funade/proxy",
    "container": "funade-caddy"
  },
  "stages": {
    "prod": { "branch": "main" }
  }
}
```

## Settings

| Field | Required | What it does |
| --- | --- | --- |
| `app` | yes | Your app's name (lowercase letters, numbers, and hyphens). |
| `repo` | yes | Path to the Git repository on your server. |
| `remote` | no | Git remote to pull updates from (like `origin`). Leave this out if you deploy by running `git push` directly to your server. |
| `proxy.dir` | yes | Folder where Funade writes Caddy route files. |
| `proxy.container` | yes | Name of the Caddy Docker container. |
| `proxy.network` | no | Docker network shared by Caddy and your web services (default: `funade-edge`). |
| `stages` | yes | Your environments (like `prod` or `staging`) and which Git `branch` each one deploys. |
| `root` | no | Where Funade stores release history and logs (default: `/var/lib/funade`). |
| `policy` | no | Custom timeouts and intervals, in seconds (see below). |

Funade will warn you with `not_configured` if the file contains any unknown fields, so typos are caught right away.

## The server, on your machine

The config file above lives on the server. On your own machine, Funade remembers only which server runs each stage, and which branch the stage follows, in your clone's `.git/config`:

```sh
git config funade.prod.server root@203.0.113.7
git config funade.prod.branch main
git config funade.staging.server root@198.51.100.4
git config funade.staging.branch develop
```

`funade init --server` sets these for you. On `develop`, commands go to the staging server, and on `main` they go to prod. To use one server for every stage that has none of its own, set `funade.server`. These settings are never committed or pushed, so each clone sets them once. `--server` and the `FUNADE_SERVER` environment variable override them for one command. Funade stores no passwords or keys of its own: logging in is up to your `ssh`, your keys and `~/.ssh/config`. When the server refuses your keys, `init` in a terminal can copy the server's key file into `~/.ssh` and add a `Host` entry for it, once you agree. `funade servers` shows what each stage's server resolves to and whether logging in works.

## Timeouts & intervals (`policy`)

```json
{
  "policy": {
    "gate_timeout": 120,
    "soak": 300,
    "tick": 2,
    "fetch": 60
  }
}
```

| Field | Default | What it controls |
| --- | --- | --- |
| `gate_timeout` | `120` s | How long to wait for a new release to pass its health check before giving up. |
| `soak` | `300` s | How long to keep the old version running after going live as an automatic fallback. |
| `tick` | `2` s | How often Funade checks for work when idle (must be at least `1`). |
| `fetch` | `60` s | How often `funade daemon` pulls from `remote` (if configured). |
