---
title: Caddy & routing
description: Route domains, subdomains, and paths to your services with automatic HTTPS.
---

When you run `funade init`, Funade starts a `funade-caddy` container listening on ports 80 and 443. Caddy handles TLS certificates (via Let's Encrypt) automatically once your domain's DNS points to your server.

## Routing a web service

Add a `Caddyfile` to the root of your app's repository and import `funade/<service>.caddy` for each service that should receive web traffic:

```txt
example.com {
    import funade/web.caddy
}
```

At deploy time, Funade sees `import funade/web.caddy` and generates `funade/web.caddy` containing a `reverse_proxy` directive pointing at the new `web` container. Once the new container passes its health check, Funade reloads Caddy with zero dropped connections.

## Multiple domains or services

You can route as many domains, subdomains, or paths as you want in the same `Caddyfile`—just import the matching service snippet in each block:

```txt
example.com {
    import funade/frontend.caddy
}

api.example.com {
    import funade/api.caddy
}
```

Or route by path under a single domain:

```txt
example.com {
    handle /api/* {
        import funade/api.caddy
    }
    handle {
        import funade/frontend.caddy
    }
}
```

Each imported service (`frontend`, `api`) must exist in your `compose.yaml` and expose a port.

## Extra Caddy features

Because it's a standard `Caddyfile`, you can use normal Caddy directives alongside the import—compression, headers, redirects, or rate limits:

```txt
www.example.com {
    redir https://example.com{uri} permanent
}

example.com {
    encode gzip zstd
    import funade/web.caddy
}
```

## Apps without HTTP (workers, bots, TCP)

If your app doesn't serve web traffic—like a Discord bot, queue worker, or game server—you don't need a `Caddyfile` at all. Funade will still build and deploy your Compose services, updating them in place on every push.
