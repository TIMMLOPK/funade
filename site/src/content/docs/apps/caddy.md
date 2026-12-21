---
title: Domains and HTTPS
description: Send domains, subdomains and paths to your services with a Caddyfile, with HTTPS set up for you.
---

`funade init` starts Caddy, a web server, in a container called `funade-caddy` on ports 80 and 443. You tell it where to send visitors with a `Caddyfile` in your repo. Once your domain's DNS points at the server, Caddy gets HTTPS certificates from Let's Encrypt by itself.

## Send a domain to a service

Add a `Caddyfile` at the root of your repo. For each web service, add an `import funade/<service name>.caddy` line:

```txt
example.com {
    import funade/web.caddy
}
```

You don't write `funade/web.caddy` yourself. Funade writes it on every deploy, pointing at whichever copy of `web` is current, and reloads Caddy without dropping any requests.

## Several domains or services

Add as many domains and subdomains as you like, each importing the service it goes to:

```txt
example.com {
    import funade/frontend.caddy
}

api.example.com {
    import funade/api.caddy
}
```

Or split one domain by path:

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

Each service you import (`frontend` and `api` here) needs to exist in your `compose.yaml` and expose a port.

## Everything else Caddy can do

It's a normal `Caddyfile`, so anything Caddy supports works next to the import lines, like compression, headers and redirects:

```txt
www.example.com {
    redir https://example.com{uri} permanent
}

example.com {
    encode gzip zstd
    import funade/web.caddy
}
```

## Apps without a website

If your app has no web pages, like a Discord bot, a queue worker or a game server, you don't need a `Caddyfile` at all. Funade still builds and deploys it on every push, restarting it in place.
