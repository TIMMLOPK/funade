# Funade

> [!WARNING]
> Funade is currently in development. It is not yet ready for production use.

Deploy to a server you own. One command.

## Install

The server needs Docker and git. Build a static Linux binary on any machine with Docker (`amd64` or `arm64`):

```sh
docker run --rm --platform linux/amd64 -v "$PWD":/src -w /src -e CARGO_TARGET_DIR=/src/target/linux \
  rust:1-alpine sh -c 'apk add -q musl-dev && cargo build --release --locked'
```

Copy it and the `server/` folder to the server, then run as root:

```sh
sh server/setup.sh ./funade
```

This installs `/usr/local/bin/funade`, starts the Caddy proxy on ports 80 and 443, and installs the `funade` systemd service.

## Configure

On the server, write `/etc/funade/config.json` (or point `FUNADE_CONFIG` at another path):

```json
{
  "app": "shop",
  "repo": "/srv/git/shop.git",
  "proxy": {"dir": "/etc/funade/proxy", "container": "funade-caddy"},
  "stages": {"prod": {"branch": "main"}}
}
```

Each stage deploys the head of its branch. Then start the daemon:

```sh
systemctl enable --now funade
```

The app's repository needs a `compose.yaml` with a `healthcheck` for each web service, and a `Caddyfile` that imports `funade/<service>.caddy`:

```text
example.com {
    import funade/web.caddy
}
```

## Use

```sh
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
