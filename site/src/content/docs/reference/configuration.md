---
title: Server settings
description: The settings file on your server, and what Funade remembers on your computer.
---

Funade keeps its settings in one file on the server: `/etc/funade/config.json`. `funade init` writes it for you, so you only need to open it if you want to add a stage or change a timing. After you edit it, restart the background service so it picks up the change:

```sh
sudo systemctl restart funade
```

Here's what `init` writes for an app called `shop`:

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

## What each setting does

| Setting | Needed? | What it does |
| --- | --- | --- |
| `app` | Yes | Your app's name. Lowercase letters, numbers and dashes. |
| `repo` | Yes | Where the Git repo lives on the server. |
| `remote` | No | A Git remote the server should pull new commits from, like `origin`. Leave it out if you deploy by pushing straight to the server. |
| `proxy.dir` | Yes | The folder where Funade writes Caddy's settings. |
| `proxy.container` | Yes | The name of the Caddy container. |
| `proxy.network` | No | The Docker network Caddy and your web services share. Default: `funade-edge`. |
| `stages` | Yes | Each stage, and the Git `branch` it deploys. |
| `root` | No | Where Funade keeps its history of versions and their logs. Default: `/var/lib/funade`. |
| `policy` | No | Timings, described below. |

If the file has a setting Funade doesn't recognize, it stops and tells you, so a typo can't go unnoticed.

To add a staging stage on the same server, add it under `stages`:

```json
"stages": {
  "prod": { "branch": "main" },
  "staging": { "branch": "develop" }
}
```

You can also point the file somewhere else with the `FUNADE_CONFIG` environment variable.

## Timings

All in seconds:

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

| Setting | Default | What it controls |
| --- | --- | --- |
| `gate_timeout` | `120` | How long a new version has to pass its health check before Funade gives up on it. |
| `soak` | `300` | How long the old version keeps running after the new one goes live, ready to switch back to. |
| `tick` | `2` | How often Funade checks whether there's something to do. At least `1`. |
| `fetch` | `60` | How often the background service pulls from `remote`, if you set one. |

## What's remembered on your computer

Your computer doesn't need a settings file. Funade only remembers which server each stage lives on, and which branch it follows, in your repo's `.git/config`:

```sh
git config funade.prod.server root@203.0.113.7
git config funade.prod.branch main
git config funade.staging.server root@198.51.100.4
git config funade.staging.branch develop
```

`funade init` sets these for you. With the settings above, commands go to the staging server while you're on `develop`, and to the prod server while you're on `main`. If you want one server for every stage, set `funade.server` instead.

`.git/config` is never committed or pushed, so each copy of the repo sets this up once. `funade servers` shows what's remembered and checks that each server still lets you log in.

Funade doesn't store passwords or keys. Logging in is entirely up to `ssh`, your keys and your `~/.ssh/config`.
