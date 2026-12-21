---
title: JSON output
description: What Funade prints when you ask for JSON, for scripts and AI agents.
---

By default Funade answers in plain sentences. Add `--json` to any command, or set the environment variable `FUNADE_JSON=1`, and it prints a single JSON object instead. That's the format to use in scripts, CI jobs and AI agents, because it won't change shape the way wording might.

The exit code is the same either way: `0` when the command worked, and something else when it didn't.

Here's what a failed deploy looks like:

```json
{
  "ok": false,
  "code": "health_failed",
  "sha": "3f9a1c0…",
  "live": "81c2d4e…",
  "detail": "the release never passed its health check and took no traffic",
  "next": [
    {
      "cmd": "funade logs --release 3f9a1c0… --errors",
      "reason": "see why the health check never passed"
    }
  ]
}
```

## Fields in every reply

| Field | What it means |
| --- | --- |
| `ok` | `true` if the command worked, `false` if it didn't. |
| `next` | Commands worth running next, most useful first. Each one has the command (`cmd`) and a short `reason`. Empty when there's nothing more to do. |

## Fields when something fails

| Field | What it means |
| --- | --- |
| `code` | What kind of failure it was. [When a deploy fails](/guides/failures/#what-each-failure-means) lists them all. |
| `detail` | A sentence explaining what happened. |
| `sha` | The commit the failure is about, if there is one. |
| `live` | The commit your visitors are seeing right now, or `null` if nothing is live. When a deploy fails, this shows they're still on the old version. |

## Fields from `deploy` and `rollback`

| Field | What it means |
| --- | --- |
| `sha` | The commit that's now live. |
| `settled` | `false` while the previous version is still running as a fallback, for a few minutes after going live. Nothing to wait for. |

## Fields from `status`

| Field | What it means |
| --- | --- |
| `live` | The commit your visitors are seeing, or `null`. |
| `want` | The commit Funade is working towards: the newest on your branch, or the one you rolled back to. |
| `pinned` | `true` after a rollback. Funade stays on that commit until you push a new one. |
| `settled` | `true` once the live version is the one Funade wants and has passed its first few minutes. |
| `pending` | What Funade will do next, like `build`, `start` or `retire`, or `null` if nothing. |
| `in_place` | The health of databases and workers: `passing`, `failing` or `unknown`. |
| `releases` | Every version on the server, each with its `sha`, `role` (`live`, `candidate`, `previous` or `failed`), `health`, and `verdict` (`passed`, or what it failed with). |

## `funade servers`

Without `--json`, `funade servers` prints a table. With it, you get one entry per stage under `stages`, each with the `server`, the `branch` it follows, how SSH resolves it (`ssh`), and whether logging in works (`login`). `ok` is `false` if any login fails.
