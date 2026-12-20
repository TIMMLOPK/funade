---
title: Replies
description: What Funade's JSON output looks like.
---

Every Funade command prints a single JSON object. The one exception is `funade servers` in a terminal, which prints a table instead. The command exits with `0` when `ok` is `true`, and non-zero when something fails.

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
      "why": "see why the health check never passed"
    }
  ]
}
```

## Fields

| Field | What it means |
| --- | --- |
| `ok` | `true` if the command succeeded, `false` if it failed. |
| `code` | Short error code when `ok` is `false`. See [When a deploy fails](/guides/failures/). |
| `sha` | The commit this command acted on. |
| `live` | The commit currently serving traffic. If a deploy fails, check this to confirm your old version is still up. |
| `detail` | Plain-English explanation of what happened. |
| `next` | Suggested commands to run next (each with `cmd` and `why`). Empty when you're all set. |
| `settled` | On a successful deploy, `false` while the previous version is still running during the 5-minute fallback window. |
