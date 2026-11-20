---
title: When a deploy fails
description: What each failure code means and what to do next.
---

A failed deploy has already been cleaned up: the failed release is removed and the earlier one keeps serving. If `live` in the reply is still the earlier release, users are not affected.

| `code` | What happened | What to do |
| --- | --- | --- |
| `build_failed` | The images did not build. Nothing was started. | `funade logs --release <sha> --build` |
| `start_failed` | A service could not start, exited, or a worker or migration crashed. | `funade logs --release <sha> --errors` |
| `health_failed` | The release ran but never passed its health check. It took no traffic. | `funade logs --release <sha> --errors` |
| `soak_failed` | The release broke shortly after taking traffic. Traffic went back to the previous release. | `funade logs --release <sha> --errors` |
| `stalled` | The rollout stopped without passing or failing. | `funade status` |
| `unavailable` | Docker, the proxy or the git remote could not be reached. No release is at fault. | Fix the server, not the code. |
| `not_configured` | Funade's config file on the server is missing or wrong. | Read `detail` and fix the config. |
| `refused` | You asked for something that is not there, such as a release that never passed. | Read `detail`; it lists what you can ask for. |

## Rules that always hold

- **A failed release is never tried again.** Deploying the same commit returns the same failure. Fix the cause, commit, and deploy the new commit.
- **Don't roll back after a failed deploy.** The failed release never replaced the live one, so there is nothing to roll back.
- **If `--errors` returns no lines**, the reply's `next` gives the command for the full logs. Not every crash prints the word "error".
- **Decide whether the release or the server is at fault.** "No space left on device", an unreachable registry or a permission error on the server is not fixed by a commit.
