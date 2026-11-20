# Funade

> [!WARNING]
> Funade is currently in development. It is not yet ready for production use.

Deploy to a server you own. One command.

A deploy is a git commit. Funade builds it with Docker Compose, starts it beside the live release, and moves traffic only after the new release passes its health check. If it fails, the old release keeps serving.

## Install

```sh
cargo install --path .
```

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

Each stage deploys the head of its branch.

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
