# Funade

> [!WARNING]
> Funade is currently in development. It is not yet ready for production use.

Deploy to a server you own. One command.

## Install

The server needs Docker, git and systemd. Build a static Linux binary on any machine with Docker (`amd64` or `arm64`):

```sh
docker run --rm --platform linux/amd64 -v "$PWD":/src -w /src -e CARGO_TARGET_DIR=/src/target/linux \
  rust:1-alpine sh -c 'apk add -q musl-dev && cargo build --release --locked'
```

Copy `target/linux/release/funade` to the server, then run as root:

```sh
./funade init shop
```

`init` sets up the server for one app and is safe to run again:

- installs itself at `/usr/local/bin/funade`
- creates the bare repository `/srv/git/shop.git` (`--repo` picks another path)
- writes `/etc/funade/config.json` with one stage, `prod`, that deploys `main` (`--stage` and `--branch` change them)
- starts the Caddy proxy on ports 80 and 443
- installs and starts the `funade` systemd service

It prints the `git remote add` and `git push` commands to run in your app's repository. Each push to the branch is deployed. To change the config later, edit `/etc/funade/config.json`, then run `systemctl restart funade`.

The app's repository needs a `compose.yaml` with a `healthcheck` for each web service, and a `Caddyfile` that imports `funade/<service>.caddy`:

```text
example.com {
    import funade/web.caddy
}
```

## Use

```sh
funade init <app>          # set up this server for an app
funade plan                # the exact changes a deploy would make
funade deploy              # deploy the branch head and wait for the verdict
funade status              # what is live and whether it is healthy
funade logs [service]      # recent logs; --errors, --build, --release <sha>
funade rollback [sha]      # go back to a release that passed
funade daemon              # keep every stage on what git wants
```

Every command prints one JSON object with `ok` and a `next` list of commands to run. Add `--stage <name>` to pick a stage.

## Agents

[`skills/funade/SKILL.md`](skills/funade/SKILL.md) teaches a coding agent to deploy, debug and roll back with Funade.

## License

Apache-2.0
