---
title: Deploying
description: Ship a commit, check what is live and roll back.
---

## Deploy a commit

1. Commit the change and get it onto the stage's branch (push it, or merge it).
2. Run `funade deploy`.
3. If `ok` is true, the release takes traffic.
4. If `ok` is false, run the first command in `next`. See [When a deploy fails](/guides/failures/).

One call is a whole deploy: Funade builds the images, starts the new release beside the live one, waits for its health check and then moves traffic.

`settled: false` in a successful reply only means the previous release is kept running for a few minutes as a fallback. That is normal; there is nothing to wait for.

## Keep stages in sync automatically

```sh
funade daemon
```

The daemon keeps every stage on what git wants: when a new commit lands on a stage's branch, it deploys it.

## Check what is live

```sh
funade status
```

`status` shows what is live, what git wants, each running release's health and verdict, and what Funade will do next. It changes nothing.

## Roll back

A health check does not catch every bug. If the live release is bad:

```sh
funade rollback
```

Traffic moves to the previous release that passed, in one step, without running migrations again. Pass a commit to pick another release. The rollback holds until a new commit lands on the branch; deploying that commit ends it.

## Changing your app safely

- **Migrations must work with both versions.** The old and new release run side by side against one database while traffic moves, and a rollback does not undo a migration. Add columns before using them; remove them a release after the code stops using them.
- **Services with a volume, workers and jobs are replaced in place.** A change to them causes a short restart of that service.
- **Your Compose networks and volumes are used as written.** Funade adds one network, `funade-edge`, to the services that take traffic so Caddy can reach them. A service that sets `network_mode` cannot take traffic.
- **Variables written as `${NAME}` in the Compose file** are filled in on the server. Declare a new variable in the Compose file for the service that reads it.
