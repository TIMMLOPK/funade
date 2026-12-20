---
title: Registry items
description: How funade add copies deploy files into your repository, and how to publish your own.
---

`funade add` works like `shadcn add`: it copies files into your repository and steps away. Nothing is installed, nothing runs, and the files are yours to edit from then on.

## Where items come from

```sh
funade add static                              # built into funade
funade add https://acme.dev/r/laravel.json     # any https URL
funade add ./deploy/item.json                  # a file on your machine
funade add @acme/laravel                       # a namespace you map to a URL
```

The built-in items are `static`, `node`, `python`, `go`, `rust` and `worker`. They are also published at [`/r/registry.json`](/r/registry.json), one item per file, such as [`/r/static.json`](/r/static.json).

A namespace comes from the `registries` map in `components.json` at the root of your repository, the same file shadcn uses. `{name}` is replaced by the item's name:

```json
{
  "registries": {
    "@acme": "https://acme.dev/r/{name}.json"
  }
}
```

## Apps in a subfolder

When the app's code lives in a folder of the repository, as in a monorepo, pass `--dir`:

```sh
funade add static --dir site
```

The item's files go into `site/`. A Compose file stays at the root, because funade reads it from there, and its build contexts move to the folder: `build: .` becomes `build: ./site`. Other relative paths in the Compose file, like bind mounts and `env_file`, are left as written.

## Items from other people

Copying deploy files from someone else hands them a say over your server, so `funade add` is careful with anything that isn't built in:

- **It asks first.** In a terminal it lists every file and asks before writing. Without a terminal, as when an agent runs it, it refuses unless you pass `--yes`.
- **`--dry-run` shows everything.** The reply holds every file with its full content and writes nothing.
- **It flags risky Compose settings,** such as `privileged`, `network_mode: host`, mounting the Docker socket, mounting server paths, `cap_add` and `devices`. The reply lists each one under `flags`, with its file and line.
- **It never overwrites a file.** If a file already exists with other content, nothing is written.
- **Files stay inside the repository.** A target that is absolute, climbs out with `..`, or lands inside `.git` is refused.
- **Only files.** An item that asks to install packages or change anything else is refused.

## Publishing an item

An item is a JSON file in shadcn's [`registry-item.json`](https://ui.shadcn.com/schema/registry-item.json) format, served from any static host over https. Each file needs `"type": "registry:file"`, a `target` path relative to the repository root, and its `content`:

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

funade refuses items that set `dependencies`, `devDependencies`, `registryDependencies`, `envVars`, `css`, `cssVars` or `tailwind`.

Include a `healthcheck` for every service that serves HTTP, and `expose` its port, so `funade add proxy` can find it.
