---
title: Using Funade with agents
description: Let a coding agent deploy, debug and roll back with Funade.
---

Funade is designed to be driven by coding agents as well as people. Every command prints one JSON object, and its `next` list says exactly what to run next and why, so an agent never has to guess.

## Install the skill

The repository ships an agent skill at [`skills/funade/SKILL.md`](https://github.com/TIMMLOPK/funade/blob/main/skills/funade/SKILL.md). Copy it into your agent's skills folder, for example `.claude/skills/funade/SKILL.md` in your app's repository.

The skill teaches the agent to:

- deploy with one `funade deploy` call and read the verdict,
- follow `next` when a deploy fails, and tell a broken release from a broken server,
- roll back first and debug second when production is broken,
- report which commit is live and what the person has to do themselves.

## The reply format

See [Replies](/reference/replies/) for the fields every command returns.
