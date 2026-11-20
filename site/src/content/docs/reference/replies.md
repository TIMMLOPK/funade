---
title: Replies
description: The JSON object every Funade command prints.
---

Every command prints one JSON object. Read `ok`, then follow `next`.

```json
{
  "ok": false,
  "code": "health_failed",
  "sha": "3f9a1c0…",
  "live": "81c2d4e…",
  "detail": "the release never passed its health check and took no traffic",
  "next": [
    {"cmd": "funade logs --release 3f9a1c0… --errors", "why": "see why the health check never passed"}
  ]
}
```

| Field | Meaning |
| --- | --- |
| `ok` | Whether the command did what you asked. The exit status is 0 only when it is true. |
| `code` | On failure, what went wrong. See [When a deploy fails](/guides/failures/). |
| `sha` | The release the reply is about. |
| `live` | The release taking traffic right now. On a failed deploy it tells you whether users are affected. |
| `detail` | A sentence explaining the result. |
| `next` | Complete commands to run now, most useful first, each with the reason. Empty when there is nothing more to do. |
| `settled` | On a successful deploy, `false` while the previous release is still kept as a fallback. |
