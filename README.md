# Funade

> [!WARNING]
> Funade is still in early development and isn't ready for production yet.

Simple `git push` deploys for your own Linux server. Push your Docker Compose app, and Funade builds it, checks that it's healthy, switches traffic over through Caddy with no downtime, and rolls back automatically if something breaks.

## Install

Make sure your Linux server has Docker (with Docker Compose), Git, and systemd, and that you can `ssh` into it with a key. Install Funade on your own machine (Linux or macOS), then run `init` in your app's repository with the server's SSH address:

```sh
curl -fsSL https://github.com/TIMMLOPK/funade/releases/latest/download/install.sh | sh
funade init shop --server root@203.0.113.7
```

Funade drives the server over your own `ssh`: it never asks for or stores a password or key, it never skips the host-key check, and it remembers the server only in this clone's `.git/config` (`funade.server`), which is never committed. Run `funade` without `--server` in a terminal and it asks for the address.

Prefer to work on the server itself? Install there and run `sudo funade init shop`; every command works the same on the server.

To pin a release, pipe into `FUNADE_VERSION=v0.1.0 sh` instead.

`funade init` sets everything up and is safe to run again later:

- installs `funade` to `/usr/local/bin/funade`
- creates a Git repository at `/srv/git/shop.git` that you can push to (override with `--repo`)
- creates `/etc/funade/config.json` with a `prod` stage tracking `main` (override with `--stage` and `--branch`)
- starts Caddy on ports 80 and 443 to route traffic and handle HTTPS
- starts the `funade` background service so future pushes deploy automatically

Run from your machine, it also adds a `funade` git remote, so `git push funade main` deploys. Run on the server, it prints the `git remote add` command to run in your app's repo. If you edit `/etc/funade/config.json` later, restart the service with `systemctl restart funade`.

Your app repo needs a `compose.yaml` (with a `healthcheck` on each web service) and a `Caddyfile` that imports `funade/<service>.caddy`:

```txt
example.com {
    import funade/web.caddy
}
```

## Commands

```sh
funade init <app> --server user@host   # set up your server for an app over SSH
funade init <app>          # the same, run on the server itself
funade deploy              # deploy the latest commit and wait for health checks
funade status              # see what's live and whether containers are healthy
funade logs [service]      # view recent logs (--errors, --build, --release <sha>)
funade rollback [sha]      # switch traffic back to a previous working release
funade daemon              # watch for new commits and deploy automatically
funade plan                # preview deploy changes (coming soon)
```

Every command outputs a single JSON object with `ok` and a `next` list of suggested follow-up commands. Add `--stage <name>` if your app has multiple stages, and `--server user@host` to act on a server other than the remembered one.

## Using with AI coding agents

Copy [`skills/funade/SKILL.md`](skills/funade/SKILL.md) into your agent's skills folder so it can deploy, check logs, and roll back for you.

## License

Apache-2.0
