---
title: When a deploy fails
description: What each error means, and how to find out what went wrong.
---

First, the good news: when a deploy fails, your visitors don't notice. Funade only moves traffic to a new version once it's healthy, so a broken build or a crashing app never goes live. If something breaks in the first few minutes after going live, Funade moves traffic back to the old version by itself.

Funade tells you so when it reports the failure:

```txt
3f9a1c0 started but never passed its health check.
Your visitors are still on 81c2d4e.

Try next:
  funade logs --release 3f9a1c0 --errors
    See why the health check never passed.
  funade status
    Check your visitors are still on the previous version.
```

Under "Try next" you'll find the command that's most likely to help. Usually you can just run the first one.

## What each failure means

If you run with `--json`, each failure also has a `code`. Here's what each one means and where to look:

| Code | What happened | What to run |
| --- | --- | --- |
| `build_failed` | Docker couldn't build your images, so nothing was started. | `funade logs --release <commit> --build` |
| `start_failed` | A container crashed as it started, or a migration or other one-off job exited with an error. | `funade logs --release <commit> --errors` |
| `health_failed` | The containers started, but the health check never passed. No visitors were sent to them. | `funade logs --release <commit> --errors` |
| `soak_failed` | The new version went live, then failed its health check within the first few minutes. Visitors were moved back to the old version. | `funade logs --release <commit> --errors` |
| `stalled` | The deploy stopped partway and didn't finish either way. | `funade status` |
| `unavailable` | Funade couldn't reach Docker, Caddy or your Git remote on the server. | Check Docker and Caddy are running. |
| `not_configured` | The settings file on the server is missing or has a mistake in it. | Read `detail`, then fix [the settings file](/reference/configuration/). |
| `refused` | The command asked for something that isn't possible, like rolling back to a commit that never worked. | Read `detail`. |

`--release <commit>` lets you read the logs of a version that never went live, even after Funade has cleaned up its containers.

## Tips for fixing it

**Push a new commit to try again.** Funade remembers which commits failed and won't try the same one twice. Fix the problem, commit, and push.

**You don't need to roll back.** A failed deploy never replaced your live version, and a version that broke after going live has already been switched back. There's nothing to undo.

**If `--errors` shows nothing,** your app probably crashed without printing the word "error". Run the same command without `--errors` to see everything it printed. Funade suggests this itself in `next` when it happens.

**Some problems are the server's, not your code's.** Messages like `no space left on device`, timeouts while downloading images, or permission errors mean the server needs looking at. Pushing new code won't help with those.
