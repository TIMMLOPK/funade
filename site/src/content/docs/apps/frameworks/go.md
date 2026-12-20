---
title: Go
description: Deploy a Go binary with a small distroless image and a built-in health check.
---

`funade add go` writes a `Dockerfile` and `compose.yaml` for this stack into your repository ([the item](/r/go.json)). They are a starting point you own: edit them like any other file. Then run `funade add proxy --domain <your domain>` for the `Caddyfile`. The recipe below explains each piece.

Build a static binary in one stage and copy it into a minimal runtime image.

**`Dockerfile`**
```dockerfile
FROM golang:1-alpine AS build
WORKDIR /src
COPY go.mod go.sum ./
RUN go mod download
COPY . .
RUN CGO_ENABLED=0 go build -o /out/server .

FROM gcr.io/distroless/static-debian12
COPY --from=build /out/server /app/server
ENTRYPOINT ["/app/server"]
```

Distroless images have no `curl` or `wget`, so let the binary check itself. Add a `--healthcheck` flag at the top of `main`:

```go
if len(os.Args) > 1 && os.Args[1] == "--healthcheck" {
	resp, err := http.Get("http://localhost:8080/health")
	if err != nil || resp.StatusCode != http.StatusOK {
		os.Exit(1)
	}
	os.Exit(0)
}
```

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

If you'd rather not add the flag, use `alpine` as the runtime image and check with `wget` instead.
