---
title: When a deploy fails
description: What error codes mean and how to debug a failed deploy.
---

If a deploy fails, **your live app stays up**. Funade removes the broken containers automatically and keeps serving the previous version. You can double-check this in the JSON reply: if `live` still shows the old commit, your users weren't affected.

## Error codes

| `code` | What happened | How to check |
| --- | --- | --- |
| `build_failed` | Docker couldn't build your images. Nothing was started. | `funade logs --release <sha> --build` |
| `start_failed` | A container crashed on startup, or a worker/migration exited with an error. | `funade logs --release <sha> --errors` |
| `health_failed` | Your containers started, but the health check never passed. No traffic was sent to them. | `funade logs --release <sha> --errors` |
| `soak_failed` | The new version went live, then broke shortly after. Traffic was switched back automatically. | `funade logs --release <sha> --errors` |
| `stalled` | The deploy stopped without finishing. | `funade status` |
| `unavailable` | Funade couldn't reach Docker, Caddy, or your Git remote. | Check that Docker and Caddy are running on the server. |
| `not_configured` | Your config file (`/etc/funade/config.json`) is missing or has a typo. | Read `detail` and fix the config file. |
| `refused` | You asked for something invalid (like rolling back to a commit that never worked). | Read `detail` to see what's allowed. |

## Debugging tips

- **Push a new commit to try again.** Funade remembers failed commits and won't retry the exact same commit twice. Once you fix the issue, commit and push a new one.
- **No need to run `funade rollback`.** Since failed deploys don't replace your live app (or are already reverted on `soak_failed`), there's nothing to roll back.
- **Nothing in `--errors`?** The `--errors` flag only shows lines that look like errors. If your app crashed without printing the word "error", run `funade logs --release <sha>` (also listed in `next`) to see the full output.
- **Check if it's a server issue.** Messages like `no space left on device`, registry timeouts, or permission errors mean the server needs attention—pushing new code won't fix them.
