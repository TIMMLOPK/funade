---
title: Rust
description: Deploy a Rust binary with a small distroless image and a built-in health check.
---

Build in release mode and copy the binary into a minimal runtime image. Replace `server` with your binary's name.

**`Dockerfile`**
```dockerfile
FROM rust:1-slim AS build
WORKDIR /src
COPY . .
RUN cargo build --release

FROM gcr.io/distroless/cc-debian12
COPY --from=build /src/target/release/server /app/server
ENTRYPOINT ["/app/server"]
```

Distroless images have no `curl` or `wget`, so give your binary a `--healthcheck` subcommand that requests `/health` and exits non-zero on failure. If you'd rather not, use `debian:bookworm-slim` with `curl` installed as the runtime image.

**`compose.yaml`**
```yaml
services:
  api:
    build: .
    expose:
      - "8080"
    healthcheck:
      test: ["CMD", "/app/server", "--healthcheck"]
      interval: 5s
      timeout: 2s
      retries: 3
```

**`Caddyfile`**
```txt
api.example.com {
    import funade/api.caddy
}
```
