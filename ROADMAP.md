# Roadmap

Funade is in early development. This page says what works today, what's being built now, and what comes later. Plans can change; open an issue if something here matters to you.

✅ Done · 🚧 In progress · ⬜ Planned

## Works today

- ✅ **Push to deploy.** `funade init` sets up a server for an app. A `git push` builds it on the server, waits for the health check, switches traffic through Caddy with no downtime, and rolls back on its own if the new release fails.
- ✅ **See and control releases.** `status`, `plan`, `deploy`, `logs` (with `--errors`, `--build` and `--release`) and `rollback`.
- ✅ **Scripts and agents.** Every command can reply with one JSON object (`--json`), and an agent skill file ships with Funade.
- ✅ **Several servers and stages.** A stage follows one branch, like `main` for `prod`. `funade servers` checks that each stage's server is reachable.
- ✅ **`funade add`.** Copies a Dockerfile, `compose.yaml` and `Caddyfile` for a common stack into your repo, in the spirit of shadcn: the files are yours from then on. Built-in items cover static sites, Node, Python, Go, Rust and workers, and items can come from any URL or namespace. Nothing from an item runs, and no file is overwritten.

## Now

🚧 **Feature branches.** Push a branch and get its own URL, without editing config.

- ⬜ Branch patterns like `feature/*`, or a stage created per branch
- ⬜ A domain per branch stage, like `<branch>.<preview domain>`
- ⬜ A clear error when two stages claim the same domain, with prod staying up
- ⬜ Tear down a branch's stage when the branch is deleted
- ⬜ Pick up stage changes without restarting the daemon

🚧 **Deploy from GitHub.** Push to GitHub instead of the server; the server fetches and deploys.

- ✅ The server fetches the stage's branch from a remote and deploys it
- ⬜ `funade init --remote <url>`
- ⬜ Read access for private repositories, and a plain error when a fetch fails
- ⬜ Docs for this path in Getting started

## Next

⬜ **GitHub Actions.** Deploy from a GitHub Actions workflow, so your repo keeps one git remote: push to GitHub as usual and the workflow hands the release to your server.

⬜ **No-Docker mode.** Run an app straight on the server, without Docker or Compose, for apps that don't need a container.

⬜ **Custom rollout plan.** Choose how a release goes live instead of one fixed switch-over: the steps, their order and the checks between them.

⬜ **Monitoring.** Built-in checks for the problems that take a server down, like a full disk or a restart loop, sent as webhook alerts that name the deploy. A `check` command to run them by hand.

⬜ **Live, as it happens.** Watch in real time instead of asking again:

- ⬜ Deploy status: each step of a deploy as it runs, from build to health check to switch-over
- ⬜ Logs: follow the app's output as it's written (`logs --follow`)
- ⬜ Monitoring: health and checks as they change

⬜ **Dev loop.** `exec` to run a command in a service without an SSH login.

⬜ **More from `add`.**

- ⬜ Items that pull in other items
- ⬜ `diff`: how your files differ from the item they came from

⬜ **Proxy choice.** Funade's core doesn't depend on Caddy; today's setup does. Choose the proxy at `init` (for example Caddy, Nginx or none) so Funade fits a server that already runs one, and keep writing that proxy's own config file.

## First public release

⬜ A stranger can get from a fresh server to a live app using the README alone. Before then: a removal test showing your app keeps running without Funade, a complete README and a short demo.

## Later

- ⬜ Approval for deploys and for secrets
- ⬜ Team features
- ⬜ Data snapshots and backups
- ⬜ Podman
