---
title: Commands
description: All Funade CLI commands and flags.
---

## Where commands run

Every command works the same from your own machine and on the server. From your machine, Funade runs the command on the server over your `ssh` and prints the server's reply. It picks the server in this order:

1. `--server user@host`
2. The `FUNADE_SERVER` environment variable
3. This machine, if it is a Funade server (it has `/etc/funade/config.json`)
4. The server remembered for the stage in `.git/config` (`funade.<stage>.server`, saved by `funade init`), then `funade.server` if you set one for every stage
5. In a terminal, Funade asks. An agent gets a `not_configured` reply instead.

The stage is `--stage` if you give it. Otherwise it's the remembered stage that follows the branch you have checked out, or the only stage remembered. If several stages are remembered and none follows your branch, Funade asks you to pick one with `--stage` instead of guessing a server.

## Commands

| Command | What it does |
| --- | --- |
| `funade init <app>` | Sets up your server for an app (installs `funade`, creates the Git repo and config, starts Caddy and the background service). Safe to run again. From your machine, it also remembers the server and adds a `funade` git remote. |
| `funade add <item>` | Copies the files of a registry item into this repository: a built-in stack (`static`, `node`, `python`, `go`, `rust`, `worker`), an item at an `https://` URL, a path to an item's JSON, or `@namespace/name`. `funade add proxy --domain <domain>` writes a `Caddyfile` for the service with a port. Runs on your machine only, never overwrites a file and never runs anything from the item. See [Registry items](/reference/registry/). |
| `funade servers` | Lists the server of each stage remembered in this repository: the branch it follows, the host, user and key `ssh` uses for it, and whether logging in works. Runs on your machine only. Prints a table in a terminal and JSON otherwise; `ok` is false when any login fails. |
| `funade deploy` | Builds and deploys the latest commit on the stage's branch, waiting until health checks finish. |
| `funade status` | Shows what's currently live, what commit is on your branch, and container health. |
| `funade logs [service]` | Shows recent logs for the live app (or just one service). |
| `funade rollback [sha]` | Switches traffic back to a previous working release. Leaves out `<sha>` to pick the one before the current release. |
| `funade daemon` | Runs in the background and automatically deploys new commits as they arrive. Runs on the server only; `init` starts it as a service. |
| `funade plan` | Previews what a deploy would change *(coming soon—not implemented yet)*. |

## Flags

| Flag | Used with | What it does |
| --- | --- | --- |
| `--server <user@host>` | all | The server to act on over SSH. Any address `ssh` accepts: `user@host`, `ssh://user@host:2222`, or a `Host` alias. Overrides the remembered one. |
| `--stage <name>` | all | Picks which stage to act on (like `prod` or `staging`). Only needed if you have more than one stage. With `init`, sets the initial stage name (default: `prod`). |
| `--release <sha>` | `logs` | Reads logs from a specific release instead of the live one, including failed deploys that were cleaned up. |
| `--errors` | `logs` | Only shows lines that look like errors. |
| `--build` | `logs` | Shows Docker build output instead of app logs. |
| `--domain <domain>` | `add proxy` | The domain that serves the app, or `:80` for plain HTTP on every address. |
| `--service <name>` | `add proxy` | The Compose service to route. Found from `compose.yaml` when only one service has a port. |
| `--dir <folder>` | `add` | For an app in a subfolder: puts the item's files in that folder. Compose files stay at the root, with their build contexts pointed at the folder. |
| `--dry-run` | `add` | Writes nothing. The reply shows every file with its content, and any flagged setting. |
| `--yes` | `add` | Writes an item that is not built in without asking. Use it only after a person has read the files. |
| `--branch <name>` | `init` | Git branch to deploy from (default: `main`). |
| `--repo <path>` | `init` | Path for the Git repo on your server (default: `/srv/git/<app>.git`). |

Anywhere Funade asks for a commit `<sha>`, you can pass either the full hash or a short unique prefix.
