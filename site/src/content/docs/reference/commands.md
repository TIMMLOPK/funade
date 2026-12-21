---
title: Commands
description: Every Funade command and option.
---

Every command works the same way whether you run it on your own computer or on the server. On your computer, Funade runs the command on the server over SSH and shows you the answer.

## Commands

| Command | What it does |
| --- | --- |
| `funade init <app>` | Sets up a server for your app: installs Funade there, creates the Git repo and settings, and starts Caddy and the background service. From your computer it also remembers the server and adds a `funade` Git remote. Safe to run again. |
| `funade deploy` | Deploys the newest commit on your branch and waits until it's live or has failed. |
| `funade status` | Shows what's live, whether it's the newest commit, what Funade is doing, and how healthy each version is. Changes nothing. |
| `funade logs [service]` | Shows the recent logs of the live version, or of one service. |
| `funade rollback [commit]` | Sends visitors back to an earlier version that worked. With no commit, it goes back to the one before. |
| `funade add <item>` | Copies starter files into your repo: `static`, `node`, `python`, `go`, `rust` or `worker`, or `proxy` for a `Caddyfile`. It can also take a URL or `@namespace/name`; see [Starter file sources](/reference/registry/). Runs on your computer only and never overwrites a file. |
| `funade servers` | Lists the server for each stage this repo knows about, how SSH reaches it, and whether logging in works. Runs on your computer only. |
| `funade daemon` | The background service that deploys new commits. `init` starts it for you; you won't normally run it yourself. |
| `funade plan` | Will show what a deploy would change. Not built yet. |

Anywhere a command takes a commit, you can give the full hash or just the first few characters.

## Options for every command

| Option | What it does |
| --- | --- |
| `--json` | Prints the answer as one JSON object instead of sentences. Useful for scripts and AI agents. Setting `FUNADE_JSON=1` does the same. See [JSON output](/reference/replies/). |
| `--server <address>` | Uses this server instead of the one Funade remembered. Anything `ssh` accepts works: `user@host`, `ssh://user@host:2222`, or a name from `~/.ssh/config`. |
| `--stage <name>` | Picks the stage to act on, like `prod` or `staging`. You only need it if you have more than one. |

## Options for one command

| Option | Command | What it does |
| --- | --- | --- |
| `--release <commit>` | `logs` | Shows the logs of another version, including one that failed and was cleaned up. |
| `--errors` | `logs` | Shows only lines that look like errors. |
| `--build` | `logs` | Shows the Docker build output instead of the app's logs. |
| `--branch <name>` | `init` | The branch to deploy. Default: `main`. |
| `--repo <path>` | `init` | Where the Git repo lives on the server. Default: `/srv/git/<app>.git`. |
| `--domain <domain>` | `add proxy` | The domain your app lives on, or `:80` for plain HTTP on any address. |
| `--service <name>` | `add proxy` | The service to send visitors to. Funade works it out if only one service has a port. |
| `--dir <folder>` | `add` | For an app in a subfolder, like in a monorepo. The files go in that folder; `compose.yaml` stays at the root and builds from the folder. |
| `--dry-run` | `add` | Shows every file and its contents without writing anything. |
| `--yes` | `add` | Writes files from a source other than Funade's own without asking first. Only use it once someone has read them. |

## How Funade picks a server

When you run a command on your computer, Funade decides which server to talk to in this order:

1. The `--server` option, if you gave one.
2. The `FUNADE_SERVER` environment variable.
3. This machine, if it's a Funade server itself (it has `/etc/funade/config.json`).
4. The server `funade init` remembered for the stage, in your repo's `.git/config`.
5. If none of those, Funade asks you in a terminal. A script or agent gets an error instead, explaining how to name one.

To pick the stage, Funade uses `--stage` if you gave it, and otherwise the stage that follows the branch you have checked out. If you have several stages and none follows your branch, it asks you to choose with `--stage` rather than guessing.
