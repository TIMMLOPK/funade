---
title: Using an AI agent
description: Let Claude Code, Cursor or another coding agent deploy and debug for you.
---

Funade was built to be easy for coding agents to drive. Add `--json` to any command, or set `FUNADE_JSON=1`, and instead of sentences it prints one JSON object that says whether it worked, what's live, and which command to run next. An agent doesn't have to guess what a paragraph means; it can read the answer and act on it.

## Give your agent the Funade skill

Funade comes with a skill file that teaches an agent how to use it: [`skills/funade/SKILL.md`](https://github.com/TIMMLOPK/funade/blob/main/skills/funade/SKILL.md). Copy it into your project's skills folder, for example `.claude/skills/funade/SKILL.md` for Claude Code.

With it, your agent knows to always ask for JSON, and to:

- deploy with `funade deploy` and read the result,
- follow the suggested commands when a deploy fails, and tell a bug in your app apart from a problem with the server,
- roll back first when something is broken in production, and look for the cause afterwards,
- tell you plainly what's live and whether anything needs your attention.

## How your agent reaches the server

Your agent runs `funade` in your repo, the same way you do. Funade connects to the server with your `ssh` and the server that `funade init` remembered. In a fresh clone where no server has been set up yet, the agent gets a `not_configured` reply and will ask you for the server's address.

Your agent never handles a password. Funade only uses SSH keys you already have, and it stops instead of answering a `sudo` prompt or accepting a new server fingerprint. Those stay with you.

## What the replies look like

[JSON output](/reference/replies/) lists every field Funade can return.
