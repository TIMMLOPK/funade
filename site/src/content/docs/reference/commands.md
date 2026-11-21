---
title: Commands
description: Every Funade command and its options.
---

| Command | What it does |
| --- | --- |
| `funade init <app>` | Sets up this server for an app: its git repository, the config file, the Caddy proxy and the daemon. Run as root. Safe to run again. |
| `funade plan` | The exact changes a deploy would make. Changes nothing. |
| `funade deploy` | Deploys the head of the stage's branch and waits for the verdict. One call is a whole deploy. |
| `funade status` | What is live, what git wants, each running release's health and verdict, and what Funade will do next. Changes nothing. |
| `funade logs [service]` | The last lines of each service of the live release. |
| `funade rollback [sha]` | Moves traffic back to a release that passed. With no commit it picks the one that was live before. |
| `funade daemon` | Keeps every stage on what git wants. |

## Options

| Option | Applies to | Meaning |
| --- | --- | --- |
| `--stage <name>` | all | The stage to act on. Needed when the app has more than one stage. For `init`, the name of the stage it sets up; defaults to `prod`. |
| `--release <sha>` | `logs` | Read another release's logs, including one that failed and was removed. |
| `--errors` | `logs` | Keep only lines that look like errors. |
| `--build` | `logs` | Show the build output. |
| `--branch <name>` | `init` | The branch the stage deploys. Defaults to `main`. |
| `--repo <path>` | `init` | Where the app's git repository lives. Defaults to `/srv/git/<app>.git`. |

A release is named by its full commit; a unique prefix is accepted wherever you pass one.
