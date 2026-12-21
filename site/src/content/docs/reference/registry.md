---
title: Starter file sources
description: Where funade add gets its files from, how it keeps you safe, and how to publish your own.
---

`funade add` copies a set of starter files into your repo and then gets out of the way. Nothing is installed and nothing runs. The files are yours to edit from then on. If you've used `shadcn add`, it works the same way, and uses the same file format.

## Where the files can come from

```sh
funade add static                              # built into funade
funade add https://acme.dev/r/laravel.json     # any https URL
funade add ./deploy/item.json                  # a file on your machine
funade add @acme/laravel                       # a namespace you map to a URL
```

Funade's own sets are `static`, `node`, `python`, `go`, `rust` and `worker`. They're also published at [`/r/registry.json`](/r/registry.json), one item per file, such as [`/r/static.json`](/r/static.json).

For the `@acme/...` form, Funade looks up `@acme` in a `components.json` file at the root of your repo (the same file shadcn uses). `{name}` is replaced with the name you asked for:

```json
{
  "registries": {
    "@acme": "https://acme.dev/r/{name}.json"
  }
}
```

## Apps in a subfolder

If your app's code lives in a folder of the repo, like in a monorepo, add `--dir`:

```sh
funade add static --dir site
```

The files go into `site/`, except `compose.yaml`, which stays at the root because that's where Funade looks for it. Its build paths are pointed at the folder for you, so `build: .` becomes `build: ./site`. Other paths in it, like bind mounts and `env_file`, are left as they are.

## Files from other people

Deploy files decide what runs on your server, so copying someone else's is a matter of trust. `funade add` is careful with anything that isn't Funade's own:

- **It asks first.** In a terminal it lists every file and asks before writing anything. When there's no terminal, like when an agent runs it, it refuses unless you add `--yes`.
- **`--dry-run` shows you everything.** It prints every file in full and writes nothing.
- **It points out risky settings** that give a container a lot of power over your server, like `privileged`, `network_mode: host`, access to the Docker socket, server folders, `cap_add` and `devices`. Each one is listed with its file and line.
- **It never overwrites a file.** If one of the files already exists with different contents, nothing is written at all.
- **Files stay inside your repo.** A path that's absolute, climbs out with `..`, or points into `.git` is refused.
- **Only files.** A source that asks to install packages or change anything else is refused.

## Publishing your own

A source is a JSON file in shadcn's [`registry-item.json`](https://ui.shadcn.com/schema/registry-item.json) format, served from any static host over https. Each file needs `"type": "registry:file"`, a `target` path relative to the root of the repo, and its `content`:

```json
{
  "$schema": "https://ui.shadcn.com/schema/registry-item.json",
  "name": "laravel",
  "type": "registry:item",
  "description": "Laravel with PHP-FPM, Caddy and MySQL.",
  "files": [
    {
      "path": "laravel/compose.yaml",
      "type": "registry:file",
      "target": "compose.yaml",
      "content": "services:\n  web:\n    build: .\n ..."
    }
  ]
}
```

Funade refuses anything that sets `dependencies`, `devDependencies`, `registryDependencies`, `envVars`, `css`, `cssVars` or `tailwind`.

Give every web service a `healthcheck` and `expose` its port, so `funade add proxy` can find it.
