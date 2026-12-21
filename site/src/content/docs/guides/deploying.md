---
title: Deploy, check and roll back
description: The commands you'll use every day once your app is set up.
---

Once your server is set up, deploying is just `git push`. This page covers what happens after that, how to see what's running, and how to go back to an older version if something slips through.

## Deploying

Push to the `funade` remote:

```sh
git push funade main
```

The background service on your server notices the new commit and deploys it. You don't need to do anything else, and you can close your laptop.

If you'd rather watch it happen and get an answer back, run `funade deploy` instead. It deploys the newest commit on your branch and waits until the new version is either live or has failed:

```sh
funade deploy
```

When it's done, it tells you in plain words:

```txt
3f9a1c0 is live.
The previous version keeps running for a few minutes, and Funade switches back to it if this one breaks. You don't need to wait.
```

If it failed, it says what went wrong, confirms your visitors are still on the old version, and suggests a command to find out more. [When a deploy fails](/guides/failures/) goes through each kind of failure.

## Seeing what's running

```sh
funade status
```

This tells you which commit your visitors are seeing, whether that's the newest commit on your branch, what Funade is doing right now, and how each version on the server is doing:

```txt
3f9a1c0 is live. That's the newest commit on your branch.
Databases and workers are healthy.

Versions on the server:
  3f9a1c0  live                  healthy
  81c2d4e  previous, on standby  healthy  worked
```

It never changes anything, so it's always safe to run.

To read your app's recent logs:

```sh
funade logs                # all services
funade logs web            # just one service
funade logs --errors       # only lines that look like errors
```

## Going back to an older version

Sometimes a bug gets past the health check: the app runs fine, but something's wrong. To send visitors back to the previous working version straight away:

```sh
funade rollback
```

To go back further, give it the commit you want. The first few characters of the hash are enough, as long as that version deployed successfully before:

```sh
funade rollback 81c2d4e
```

A rollback is quick because Funade doesn't rebuild anything: the old version's images are still on the server. It doesn't undo database migrations, though, so see the note about databases below. Your app stays on the rolled-back version until you push a new commit.

## Things worth knowing

**Database changes need to work with both versions.** While visitors move from the old version to the new one, both are running and both use the same database. A rollback also won't undo a migration. So make changes in a way that the previous version can live with: add a new column first, start using it in the next deploy, and only remove the old column once nothing reads it.

**Databases and workers restart briefly.** Funade can only run two copies of a service side by side when it's safe to. Databases, anything with a volume, and background workers are restarted in place when they change, the same as plain Docker Compose would do. [How Funade works](/guides/concepts/#which-services-get-zero-downtime) explains which is which.

**More than one stage.** If you have both `prod` and `staging`, Funade acts on whichever one follows the branch you have checked out. Add `--stage staging` to any command to choose explicitly.
