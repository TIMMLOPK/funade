---
title: Getting started
description: Install Funade on your server and push your app to it.
---

Funade runs on the server that hosts your app. It needs Docker with Compose, git and systemd. `init` sets up the rest: a git repository for the commits to deploy, and a Caddy container to route traffic.

#### Install

Build Funade for the server, from a checkout of the Funade repository, and copy the binary to the server. Then run, as root on the server:

```sh
./funade init shop
```

`init` installs the binary at `/usr/local/bin/funade`, creates the bare git repository `/srv/git/shop.git`, writes the [config file](/reference/configuration/), starts the Caddy proxy on ports 80 and 443, and installs and starts the `funade` daemon. It is safe to run again: it changes only what is missing or out of date, and restarts the daemon only when something changed.

| Option | Default | Meaning |
| --- | --- | --- |
| `--branch <name>` | `main` | The branch the stage deploys. |
| `--stage <name>` | `prod` | The stage's name. |
| `--repo <path>` | `/srv/git/<app>.git` | Where the app's git repository lives. |

The reply ends with the commands to run in your app's repository on your machine:

```sh
git remote add funade root@your-server:/srv/git/shop.git
git push funade main
```

Each push to the stage's branch is deployed by the daemon.

 Prepare your app

- Your repository has a Compose file that describes its services.
- A service takes traffic only if the repository's `Caddyfile` imports `funade/<service>.caddy`. An app with no such service, like a worker or a TCP server, still deploys: its services are replaced in place.
- Give each such service a `healthcheck` in the Compose file. Without one, Funade can only check that it stays up.

## Check before you deploy

```sh
funade plan
```

`plan` prints the exact changes a deploy would make and changes nothing. When it looks right, [deploy](/guides/deploying/).
