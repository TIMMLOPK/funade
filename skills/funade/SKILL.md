---
name: funade
description: Deploy an app to its server with Funade, check what is live, read a release's logs and roll back. Use when asked to deploy, ship or release, when a deploy failed, when production is broken, or when asked what is running.
---

# Funade

Funade deploys the app in this repository to a server its owner controls. A deploy is a git commit: Funade builds it, starts it beside the release that is live, and moves traffic only after the new release passes its health check. If the new release fails, the old one keeps taking traffic. You never need to run `ssh` or `docker` yourself.

Run `funade` in this repository on the person's machine. It runs each command on the server over the person's SSH access and prints the server's reply. The server of each stage is remembered in `.git/config` (`funade.<stage>.server`), and commands go to the server of the stage whose branch is checked out. On a branch no stage follows, add `--stage <name>`; a `refused` reply lists the stages. `funade servers` lists every stage's server and whether SSH login to it works. If a reply is `not_configured` because no server is set, ask the person for the server's SSH address (like `root@203.0.113.7`) and run the `next` command with it. Never guess an address, and never type a password or passphrase: Funade logs in only with existing SSH keys. When a reply says the host key is unknown or changed, stop and tell the person; only they can check a server's fingerprint.

Always add `--json` to every `funade` command, or set `FUNADE_JSON=1` once for the session. Without it Funade prints sentences meant for people. With it, every command prints one JSON object. Read `ok`, then follow `next`.

## The reply

```json
{
  "ok": false,
  "code": "health_failed",
  "sha": "3f9a1c0…",
  "live": "81c2d4e…",
  "detail": "the release never passed its health check and took no traffic",
  "next": [
    {"cmd": "funade logs --release 3f9a1c0… --errors", "reason": "see why the health check never passed"}
  ]
}
```

- `ok` says whether the command did what you asked. The exit status is 0 only when it is true.
- `next` lists complete commands to run now, most useful first, each with the reason. When it is empty, there is nothing more to do.
- `live` is the release taking traffic right now. On a failed deploy it tells you whether users are affected: if `live` is still the earlier release, they are not.
- `sha` is the release the reply is about. A release is named by its full commit; a unique prefix is accepted wherever you pass one.

## Commands

| Command | What it does |
| --- | --- |
| `funade deploy` | Deploys the head of the stage's branch and waits for the verdict. One call is a whole deploy. |
| `funade status` | What is live, what git wants, each running release's health and verdict, and what the engine will do next. Changes nothing. |
| `funade logs [service]` | The last lines of each service of the live release. `--release <sha>` reads another release, including one that failed and was removed. `--errors` keeps only lines that look like errors. `--build` gives the build output. |
| `funade rollback [sha]` | Moves traffic back to a release that passed. With no commit it picks the one that was live before. |
| `funade init <app> --server <user@host>` | Sets up a new server for this app over SSH and remembers it. Run it only when the person asks for a new server. |
| `funade add <item>` | Writes the deploy files of a stack into the repository: `static`, `node`, `python`, `go`, `rust` or `worker`; add `--dir <folder>` when the app lives in a subfolder. `funade add proxy --domain <domain>` writes the `Caddyfile`; ask the person for the domain. Runs on this machine, never overwrites a file, and the new files still need a commit. |

Add `--stage <name>` when the app has more than one stage and you are not on that stage's branch.

## Deploying

1. Commit the change and get it onto the stage's branch (push it, or merge it).
2. Run `funade deploy`.
3. If `ok` is true, the release takes traffic. `settled: false` only means the previous release is kept running for a few minutes as a fallback. That is normal; do not wait for it or poll.
4. If `ok` is false, run the first command in `next`.

## When a deploy fails

| `code` | What happened | What to do |
| --- | --- | --- |
| `build_failed` | The images did not build. Nothing was started. | `funade logs --release <sha> --build` |
| `start_failed` | A service could not start, exited, or a worker or migration crashed. | `funade logs --release <sha> --errors` |
| `health_failed` | The release ran but never passed its health check. It took no traffic. | `funade logs --release <sha> --errors` |
| `soak_failed` | The release broke shortly after taking traffic. Traffic went back to the previous release. | `funade logs --release <sha> --errors` |
| `stalled` | The rollout stopped without passing or failing. | `funade status` |
| `unavailable` | Docker, the proxy, the git remote or the server over SSH could not be reached. No release is at fault. | Do not change code. Report it, with `detail`. |
| `not_configured` | No server is set for this repository, or Funade's config file on the server is missing or wrong. | Do not change code. If no server is set, ask the person for its SSH address; otherwise report `detail`. |
| `refused` | You asked for something that is not there, such as a release that never passed. | Read `detail`; it lists what you can ask for. |

Rules that hold for every failure:

- **A failed release is never tried again.** Running `funade deploy` a second time on the same commit returns the same failure. Fix the cause, commit, and deploy the new commit.
- **A failed deploy has already been cleaned up.** The failed release is removed and the earlier one keeps serving. Do not roll back after a failed deploy; there is nothing to roll back.
- **If `--errors` returns no lines**, the reply's `next` gives the command for the full logs. Not every crash prints the word "error".
- **Decide whether the release or the server is at fault before changing code.** A log line such as "no space left on device", a registry that cannot be reached or a permission error on the server is not fixed by a commit. Stop, and tell the person what the server needs.

## When production is broken but the deploy passed

A health check does not catch every bug. If the live release is bad:

1. Run `funade rollback`. It moves traffic to the previous release in one step and does not run migrations again.
2. Confirm with `funade status` that `live` is the earlier release.
3. Fix the code afterwards. The rollback holds until a new commit lands on the branch; deploying that commit ends it.

Roll back first and debug second. Do not push a fix while users are affected unless there is no release to go back to.

## What to keep in mind when changing the app

- **Migrations must work with both versions.** The old and the new release run side by side against one database while traffic moves, and a rollback does not undo a migration. Add columns before using them; remove them a release after the code stops using them.
- **A service takes traffic only if the repository's `Caddyfile` imports `funade/<service>.caddy`.** Such a service needs a `healthcheck` in the Compose file, or Funade can only check that it stays up.
- **Services with a volume, workers and jobs are replaced in place.** A change to them causes a short restart of that service. An app where no service takes traffic deploys this way too.
- **Files from someone else go through `funade add <url or @namespace/name> --dry-run` first.** Show the person the files and every entry in `flags`, and run it again with `--yes` only after they agree. Never add `--yes` on your own judgement.
- **Variables written as `${NAME}` in the Compose file** are filled in on the server. A new variable has to be declared in the Compose file for the service that reads it.

## Reporting back

Say which commit is live, whether the deploy you were asked for succeeded, and anything the person has to do themselves. Quote `detail` when a command failed for a reason you could not fix.
