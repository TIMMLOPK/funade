---
title: Deploying
description: Ship updates, check what's running, and roll back if something goes wrong.
---

## Automatic deploys

After running `funade init`, a background service (`funade daemon`) watches your server for new commits. Whenever you push to your tracked branch, Funade automatically builds the new version, checks that it's healthy, and switches traffic over.

## Deploying manually

To run a deploy yourself and wait for the result, from your machine or on the server. With more than one stage, it acts on the stage of the branch you have checked out, or the one you name with `--stage`:

```sh
funade deploy
```

Here's what happens behind the scenes:

1. Funade builds your Docker Compose images for the latest commit.
2. It starts the new containers alongside your currently running app.
3. Once your health checks pass, Caddy switches traffic to the new containers.
4. Your previous containers stay running for 5 minutes as a safety net—if the new version crashes or fails health checks during that time, Funade switches traffic back automatically.

In the JSON response:
- `ok: true` means your new version is live.
- `settled: false` just means the 5-minute safety-net timer is still counting down. You don't need to wait for it.
- `ok: false` means something went wrong. Run the first command in `next` to see why (see [When a deploy fails](/guides/failures/)).

## Checking what's live

```sh
funade status
```

Shows which commit is currently serving users, which commit is at the top of your branch, and whether your containers are healthy.

To view recent logs from your live app:

```sh
funade logs
```

You can also filter to one service (`funade logs web`) or just error lines (`funade logs --errors`).

## Rolling back

Sometimes a bug slips past your health check. To switch traffic back to the last working version right away:

```sh
funade rollback
```

You can also pass a specific commit SHA (or short prefix) to roll back to an older version that previously passed.

Traffic switches back immediately without re-running database migrations. Your server stays on the rolled-back version until you push and deploy a new commit.

## Good to know

- **Database migrations:** While traffic switches over, both the old and new versions of your app talk to the same database at the same time—and rolling back won't undo a migration. Make schema changes backward-compatible (add new columns first, and drop old ones in a later deploy).
- **Databases, volumes, and workers:** Services with volumes, background workers, and one-off jobs can't run two copies side by side, so Funade restarts them briefly in place when they change.
- **Networking & environment variables:** See the [Docker Compose](/apps/docker/) and [Caddy & routing](/apps/caddy/) guides for details on ports, networks, and `${NAME}` variables.
