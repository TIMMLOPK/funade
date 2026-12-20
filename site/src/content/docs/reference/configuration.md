---
title: Configuration
description: The config file that tells Funade about your server.
---

Funade reads one JSON file, from the path in `FUNADE_CONFIG` or from `/etc/funade/config.json`. `funade init` writes it; edit it by hand to add stages or change the timers.

```json
{
  "app": "shop",
  "repo": "/srv/git/shop.git",
  "remote": "origin",
  "proxy": {"dir": "/etc/funade/proxy", "container": "funade-caddy"},
  "stages": {"prod": {"branch": "main"}}
}
```

| Field | Required | Meaning |
| --- | --- | --- |
| `app` | yes | The app's name. |
| `repo` | yes | A git repository on this server that has the commits to deploy. |
| `remote` | no | The git remote of `repo` to fetch each stage's branch from. Without it, commits arrive by `git push` to `repo`. |
| `proxy.dir` | yes | The folder where Funade writes Caddy routes. |
| `proxy.container` | yes | The Caddy container that serves traffic. |
| `proxy.network` | no | The Docker network Caddy shares with the services that take traffic. Defaults to `funade-edge`. |
| `stages` | yes | Each stage's name and the `branch` whose head it deploys. |
| `root` | no | Where releases, verdicts and logs are kept, in a folder per stage. Defaults to `/var/lib/funade`. |
| `policy` | no | The timers, in seconds. |

Unknown fields are rejected.

## Timers

```json
{"policy": {"gate_timeout": 120, "soak": 300, "tick": 2, "fetch": 60}}
```

| Timer | Default | Meaning |
| --- | --- | --- |
| `gate_timeout` | 120 | How long a new release has to pass its health check. |
| `soak` | 300 | How long the previous release stays up after traffic moves, as a fallback. |
| `tick` | 2 | How long the engine waits when there is nothing to do. |
| `fetch` | 60 | How often the daemon fetches from the remote. |
