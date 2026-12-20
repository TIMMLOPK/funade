---
title: Using Funade with agents
description: Let AI coding assistants deploy, check logs, and roll back for you.
---

Every Funade command prints a single JSON object with whether it succeeded (`ok`), what's currently live (`live`), and what to run next (`next`). That makes it easy for AI coding assistants like Claude Code or Cursor to deploy your app and debug failures without guessing.

## Add the skill

Funade includes a ready-to-use skill file at [`skills/funade/SKILL.md`](https://github.com/TIMMLOPK/funade/blob/main/skills/funade/SKILL.md). Copy it into your project's skills folder (for example, `.claude/skills/funade/SKILL.md`).

With the skill installed, your agent knows how to:

- Deploy your changes with `funade deploy` and read the result
- Follow `next` commands when a deploy fails, and tell app bugs apart from server problems
- Roll back production first when something breaks, then investigate the cause
- Give you a clear summary of what's live and whether anything needs your attention

## Where your agent runs commands

Your agent runs `funade` in your local repository, just like you do. Funade reaches the server over your `ssh`, using the server that `funade init --server` remembered in `.git/config`. In a fresh clone with no server remembered, the agent gets a `not_configured` reply and asks you for the server's SSH address.

Your agent never sees a password: Funade only logs in with the SSH keys you already have, and it stops instead of answering a `sudo` or host-key prompt, so a person accepts a new server's fingerprint.

## JSON output format

See [Replies](/reference/replies/) for details on every field Funade returns.
